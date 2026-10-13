//! Java-derived transient feedback for plan creation gestures.

use glam::Vec2;
use sh3d_catalog::PreferenceLengthUnit;
use sh3d_command::{
    JAVA_PLAN_SNAP_MARGIN_PX, PlanEditController, PlanLengthUnit, PlanSnap, PlanSnapService,
    PlanSnapTarget, PlanSnappingOptions,
};
use sh3d_core::{DimensionLine, Home, ObjectId, Room};
use sh3d_i18n::{FormatArg, LocaleFormats, LocaleId};
use sh3d_render::{AlignmentObjectKind, AngleFeedback, PlanFeedback, PlanViewport};

use crate::plan_dialog_localization::{PLAN_CONTROLLER, PlanDialogLocalization};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanCreationMode {
    Walls,
    Rooms,
    Dimensions,
    Polylines,
    Labels,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanGestureFeedback {
    pub raw_point_cm: Vec2,
    pub resolved_point_cm: Vec2,
    pub snap: Option<PlanSnap>,
    pub renderer: PlanFeedback,
    pub dimension_lines: Vec<DimensionLine>,
    pub tooltip: Option<String>,
}

#[must_use]
pub const fn plan_length_unit(unit: PreferenceLengthUnit) -> PlanLengthUnit {
    match unit {
        PreferenceLengthUnit::Millimeter => PlanLengthUnit::Millimeter,
        PreferenceLengthUnit::Centimeter => PlanLengthUnit::Centimeter,
        PreferenceLengthUnit::Meter => PlanLengthUnit::Meter,
        PreferenceLengthUnit::Inch => PlanLengthUnit::Inch,
        PreferenceLengthUnit::InchFraction => PlanLengthUnit::InchFraction,
        PreferenceLengthUnit::InchDecimals => PlanLengthUnit::InchDecimals,
        PreferenceLengthUnit::FootDecimals => PlanLengthUnit::FootDecimals,
    }
}

#[must_use]
pub fn creation_feedback(
    home: &Home,
    mode: PlanCreationMode,
    committed_points_cm: &[Vec2],
    raw_point_cm: Vec2,
    options: PlanSnappingOptions,
    viewport: PlanViewport,
    strings: &PlanDialogLocalization,
    wall_thickness_cm: f32,
) -> PlanGestureFeedback {
    let snap = resolve_creation_snap(home, mode, committed_points_cm, raw_point_cm, options);
    let resolved_point_cm = snap
        .as_ref()
        .map_or(raw_point_cm, |feedback| feedback.point_cm);
    let show_point = matches!(
        snap.as_ref().map(|feedback| &feedback.target),
        Some(
            PlanSnapTarget::WallCorner { .. }
                | PlanSnapTarget::RoomPoint { .. }
                | PlanSnapTarget::WallEndpoint { .. }
        )
    ) && mode == PlanCreationMode::Rooms;
    let renderer_kind = match mode {
        PlanCreationMode::Walls => Some(AlignmentObjectKind::Wall),
        PlanCreationMode::Rooms => Some(AlignmentObjectKind::Room),
        PlanCreationMode::Dimensions => Some(AlignmentObjectKind::DimensionLine),
        PlanCreationMode::Polylines => Some(AlignmentObjectKind::Polyline),
        PlanCreationMode::Labels => None,
    };
    let mut renderer = if mode == PlanCreationMode::Walls {
        PlanFeedback::java_wall_creation_alignment(
            home,
            viewport,
            committed_points_cm,
            resolved_point_cm,
        )
    } else {
        renderer_kind.map_or_else(PlanFeedback::default, |kind| {
            PlanFeedback::java_alignment(home, viewport, kind, None, resolved_point_cm, show_point)
        })
    };
    renderer.angle = angle_feedback(committed_points_cm, resolved_point_cm, mode);
    let dimension_lines = if mode == PlanCreationMode::Dimensions && committed_points_cm.is_empty()
    {
        PlanEditController::measuring_dimension_line_at(
            home,
            raw_point_cm,
            options.model_tolerance_cm(JAVA_PLAN_SNAP_MARGIN_PX),
            options,
        )
        .into_iter()
        .collect()
    } else {
        feedback_dimension_lines(mode, committed_points_cm, resolved_point_cm, viewport)
    };
    let tooltip = feedback_tooltip(
        mode,
        committed_points_cm,
        resolved_point_cm,
        strings,
        wall_thickness_cm,
    );
    PlanGestureFeedback {
        raw_point_cm,
        resolved_point_cm,
        snap,
        renderer,
        dimension_lines,
        tooltip,
    }
}

/// Formats the Java geometry tooltip for an already-snapped or resized shape.
#[must_use]
pub fn geometry_tooltip(
    strings: &PlanDialogLocalization,
    mode: PlanCreationMode,
    points: &[Vec2],
    wall_thickness_cm: f32,
) -> Option<String> {
    if points.len() < 2 {
        return None;
    }
    feedback_tooltip(
        mode,
        &points[..points.len() - 1],
        *points.last().expect("checked non-empty points"),
        strings,
        wall_thickness_cm,
    )
}

#[must_use]
pub fn geometry_dimension_lines(
    mode: PlanCreationMode,
    points: &[Vec2],
    viewport: PlanViewport,
) -> Vec<DimensionLine> {
    if points.len() < 2 {
        return Vec::new();
    }
    feedback_dimension_lines(
        mode,
        &points[..points.len() - 1],
        *points.last().expect("checked non-empty points"),
        viewport,
    )
}

#[must_use]
pub fn geometry_angle_feedback(mode: PlanCreationMode, points: &[Vec2]) -> Option<AngleFeedback> {
    if points.len() < 3 {
        return None;
    }
    angle_feedback(
        &points[..points.len() - 1],
        *points.last().expect("checked non-empty points"),
        mode,
    )
}

#[must_use]
pub fn in_progress_room(committed_points_cm: &[Vec2], current_point_cm: Vec2) -> Option<Room> {
    let mut points = committed_points_cm.to_vec();
    points.push(current_point_cm);
    if points.len() < 3 || points.iter().any(|point| !point.is_finite()) {
        return None;
    }

    let mut twice_signed_area = 0.0_f64;
    let mut centroid_x = 0.0_f64;
    let mut centroid_y = 0.0_f64;
    for index in 0..points.len() {
        let point = points[index];
        let next = points[(index + 1) % points.len()];
        let cross = f64::from(point.x) * f64::from(next.y) - f64::from(next.x) * f64::from(point.y);
        twice_signed_area += cross;
        centroid_x += f64::from(point.x + next.x) * cross;
        centroid_y += f64::from(point.y + next.y) * cross;
    }
    if twice_signed_area.abs() <= 0.02 {
        return None;
    }

    let centroid = Vec2::new(
        (centroid_x / (3.0 * twice_signed_area)) as f32,
        (centroid_y / (3.0 * twice_signed_area)) as f32,
    );
    let min = points
        .iter()
        .copied()
        .reduce(Vec2::min)
        .expect("checked non-empty points");
    let max = points
        .iter()
        .copied()
        .reduce(Vec2::max)
        .expect("checked non-empty points");
    let bounds_center = (min + max) / 2.0;

    Some(Room {
        id: "room-creation-preview".into(),
        properties: Default::default(),
        points,
        name: None,
        name_x_offset: 0.0,
        name_y_offset: -40.0,
        name_style: None,
        name_angle: 0.0,
        area_visible: true,
        area_x_offset: centroid.x - bounds_center.x,
        area_y_offset: centroid.y - bounds_center.y,
        area_style: None,
        area_angle: 0.0,
        floor_visible: true,
        floor_color: None,
        floor_texture: None,
        floor_shininess: 0.0,
        ceiling_visible: true,
        ceiling_color: None,
        ceiling_texture: None,
        ceiling_shininess: 0.0,
        ceiling_flat: true,
        level_id: None,
    })
}

fn resolve_creation_snap(
    home: &Home,
    mode: PlanCreationMode,
    points: &[Vec2],
    raw: Vec2,
    options: PlanSnappingOptions,
) -> Option<PlanSnap> {
    match mode {
        PlanCreationMode::Walls => {
            let origin = points.last().copied().unwrap_or(raw);
            let prior_points = &points[..points.len().saturating_sub(1)];
            PlanSnapService::wall_endpoint_with_alignment_points(
                home,
                None,
                origin,
                raw,
                prior_points,
                options,
            )
        }
        PlanCreationMode::Rooms => {
            let previous = points.last().copied().unwrap_or(raw);
            PlanSnapService::room_point(home, None, None, previous, raw, options)
        }
        PlanCreationMode::Dimensions if points.len() == 1 => {
            angle_length_snap(points[0], raw, options)
        }
        PlanCreationMode::Polylines if !points.is_empty() => {
            angle_length_snap(*points.last().expect("checked nonempty"), raw, options)
        }
        PlanCreationMode::Dimensions | PlanCreationMode::Polylines | PlanCreationMode::Labels => {
            None
        }
    }
}

fn angle_length_snap(origin: Vec2, raw: Vec2, options: PlanSnappingOptions) -> Option<PlanSnap> {
    if !options.magnetism_enabled() && !options.alignment_activated {
        return None;
    }
    let resolved = PlanSnapService::angle_and_length(origin, raw, options);
    (resolved != raw).then_some(PlanSnap {
        original_point_cm: raw,
        point_cm: resolved,
        target: PlanSnapTarget::AngleAndLength,
        tolerance_cm: options.pixel_length_cm(),
    })
}

fn angle_feedback(points: &[Vec2], current: Vec2, mode: PlanCreationMode) -> Option<AngleFeedback> {
    if !matches!(
        mode,
        PlanCreationMode::Walls | PlanCreationMode::Rooms | PlanCreationMode::Polylines
    ) || points.len() < 2
    {
        return None;
    }
    let center = *points.last()?;
    let first = points[points.len() - 2];
    (center != first && center != current).then_some(AngleFeedback {
        center_cm: center,
        first_cm: first,
        second_cm: current,
    })
}

fn feedback_dimension_lines(
    mode: PlanCreationMode,
    committed: &[Vec2],
    current: Vec2,
    viewport: PlanViewport,
) -> Vec<DimensionLine> {
    match mode {
        PlanCreationMode::Dimensions if committed.len() == 1 => {
            dimension_between(committed[0], current, 0.0, 0)
                .into_iter()
                .collect()
        }
        PlanCreationMode::Dimensions if committed.len() >= 2 => {
            let start = committed[0];
            let end = committed[1];
            let segment = end - start;
            if segment.length_squared() <= f32::EPSILON {
                return Vec::new();
            }
            let offset = -segment.perp_dot(current - start) / segment.length();
            dimension_between(start, end, offset, 0)
                .into_iter()
                .collect()
        }
        PlanCreationMode::Rooms if !committed.is_empty() => {
            let mut points = committed.to_vec();
            points.push(current);
            room_dimensions(&points, 20.0 / viewport.pixels_per_centimeter)
        }
        _ => Vec::new(),
    }
}

fn room_dimensions(points: &[Vec2], offset: f32) -> Vec<DimensionLine> {
    if points.len() < 2 {
        return Vec::new();
    }
    let index = points.len() - 1;
    let current = points[index];
    let previous = points[index - 1];
    let mut lines = Vec::new();
    if let Some(line) = dimension_between(previous, current, offset, lines.len()) {
        lines.push(line);
    }
    if points.len() > 2 {
        let first = points[0];
        if let Some(line) = dimension_between(current, first, offset, lines.len()) {
            lines.push(line);
        }
        let other = if points.len() == 3 {
            first
        } else {
            points[index - 2]
        };
        if let Some(line) = dimension_between(
            if points.len() == 3 { previous } else { current },
            other,
            0.0,
            lines.len(),
        ) {
            lines.push(line);
        }
    }
    lines
}

fn dimension_between(start: Vec2, end: Vec2, offset: f32, index: usize) -> Option<DimensionLine> {
    (start.distance_squared(end) > f32::EPSILON).then(|| DimensionLine {
        id: ObjectId::from(format!("gesture-feedback-dimension-{index}")),
        properties: Default::default(),
        x_start: start.x,
        y_start: start.y,
        elevation_start: 0.0,
        x_end: end.x,
        y_end: end.y,
        elevation_end: 0.0,
        offset,
        end_mark_size: 10.0,
        pitch: 0.0,
        length_style: None,
        color: Some(0x38_75D6),
        visible_in_3d: false,
        level_id: None,
    })
}

fn feedback_tooltip(
    mode: PlanCreationMode,
    points: &[Vec2],
    current: Vec2,
    strings: &PlanDialogLocalization,
    wall_thickness_cm: f32,
) -> Option<String> {
    let previous = points.last().copied()?;
    let length = strings.format_length(previous.distance(current));
    let mut lines = Vec::new();
    let (length_key, angle_key) = match mode {
        PlanCreationMode::Walls => ("wallLengthToolTipFeedback", "wallAngleToolTipFeedback"),
        PlanCreationMode::Rooms => (
            "roomSideLengthToolTipFeedback",
            "roomSideAngleToolTipFeedback",
        ),
        PlanCreationMode::Polylines => (
            "polylineSegmentLengthToolTipFeedback",
            "polylineSegmentAngleToolTipFeedback",
        ),
        PlanCreationMode::Dimensions | PlanCreationMode::Labels => return None,
    };
    lines.push(strings.format_text(PLAN_CONTROLLER, length_key, &[FormatArg::String(&length)]));
    if mode == PlanCreationMode::Rooms && points.len() >= 2 {
        let diagonal = strings.format_length(points[points.len() - 2].distance(current));
        lines.push(strings.format_text(
            PLAN_CONTROLLER,
            "roomDiagonalLengthToolTipFeedback",
            &[FormatArg::String(&diagonal)],
        ));
    }
    lines.push(strings.format_text(
        PLAN_CONTROLLER,
        angle_key,
        &[FormatArg::Integer(segment_angle_degrees(points, current))],
    ));
    if mode == PlanCreationMode::Walls {
        let thickness = strings.format_length(wall_thickness_cm);
        lines.push(strings.format_text(
            PLAN_CONTROLLER,
            "wallThicknessToolTipFeedback",
            &[FormatArg::String(&thickness)],
        ));
    }
    Some(lines.join("\n"))
}

fn segment_angle_degrees(points: &[Vec2], current: Vec2) -> i64 {
    let previous = *points.last().expect("tooltip requires a previous point");
    if points.len() >= 2 {
        let before = points[points.len() - 2];
        let current_vector = current - previous;
        let previous_vector = previous - before;
        if current_vector.length_squared() > f32::EPSILON
            && previous_vector.length_squared() > f32::EPSILON
        {
            let current_vector = current_vector.normalize();
            let previous_vector = previous_vector.normalize();
            let mut angle = (180.0
                - current_vector
                    .perp_dot(previous_vector)
                    .atan2(current_vector.dot(previous_vector))
                    .to_degrees())
            .round() as i64;
            if angle > 180 {
                angle -= 360;
            }
            return angle;
        }
    }
    if previous == current {
        0
    } else {
        (previous.y - current.y)
            .atan2(current.x - previous.x)
            .to_degrees()
            .round() as i64
    }
}

// ---------------------------------------------------------------------------------------------
// Tooltip edition ("press Enter to type exact values") state machine.
//
// Java: `PlanController.EditableProperty` plus `setEditionActivated`/`updateEditableProperty`/
// `setToolTipEditedProperties`/`toggleEditionActivated` overrides in `WallDrawingState`,
// `RoomDrawingState`, `DimensionLineDrawingState` and `PolylineDrawingState`. `LabelCreationState`
// never activates edition (label placement is dialog-based), matching `PlanCreationMode::Labels`
// returning `None` everywhere else in this file.
// ---------------------------------------------------------------------------------------------

/// `PlanController.EditableProperty`: the complete, fixed set of eight fields the tooltip edition
/// UI can show. This is a flat enum shared by every drawing state; each state only ever exposes a
/// subset of it (see [`PlanEditionStep::properties`]), in the exact order Java lists them, which is
/// also the `Tab` order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditableProperty {
    X,
    Y,
    Length,
    Diagonal,
    Angle,
    Thickness,
    Offset,
    ArcExtent,
}

impl EditableProperty {
    /// English field label, `PlanComponent` resource strings (`toolTipXFieldLabel.text`, etc.):
    /// `"X:"`, `"Y:"`, `"Length:"`, `"Diagonal:"`, `"Angle:"`, `"Thickness:"`, `"Offset:"`,
    /// `"Arc extent:"`. This port only ships the built-in English wording for the fixed set of
    /// edition labels (unlike the fully-localized read-only tooltip text).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::X => "X:",
            Self::Y => "Y:",
            Self::Length => "Length:",
            Self::Diagonal => "Diagonal:",
            Self::Angle => "Angle:",
            Self::Thickness => "Thickness:",
            Self::Offset => "Offset:",
            Self::ArcExtent => "Arc extent:",
        }
    }

    /// Clamps a live/committed value the way each drawing state's `updateEditableProperty` does
    /// before applying it to the model (e.g. `WallDrawingState`: `Math.max(0.001f, Math.min(value,
    /// preferences.getLengthUnit().getMaximumLength()))` for `LENGTH`, a fixed `[0.01, 1000]` for
    /// `THICKNESS`, `[-270, 270]` for `ARC_EXTENT`). `Angle` and `Diagonal` are intentionally left
    /// unclamped here: Java lets the angle wrap freely through `cos`/`sin`, and an out-of-range
    /// diagonal is rejected wholesale by [`resolve_diagonal_point`] instead of being clamped to a
    /// number.
    #[must_use]
    pub fn clamp(self, value: f64, max_length_cm: f64) -> f64 {
        match self {
            Self::X | Self::Y | Self::Offset => value.clamp(-max_length_cm, max_length_cm),
            Self::Length => value.clamp(0.001, max_length_cm),
            Self::Thickness => value.clamp(0.01, 1000.0),
            Self::ArcExtent => value.clamp(-270.0, 270.0),
            Self::Angle | Self::Diagonal => value,
        }
    }
}

/// `LengthUnit#getMaximumLength()`: `100000` for the metric units, `footToCentimeter(3280)` for
/// every imperial one. Used to clamp `X`, `Y`, `Length` and `Offset` edits.
#[must_use]
pub fn maximum_length_cm(unit: PlanLengthUnit) -> f64 {
    if unit.is_metric() {
        100_000.0
    } else {
        3_280.0 * 30.48
    }
}

/// One step of the tooltip edition state machine, i.e. one (state, phase) pair from
/// `WallDrawingState`, `RoomDrawingState`, `DimensionLineDrawingState` or `PolylineDrawingState`.
/// Each variant owns the ordered list of [`EditableProperty`] fields Java shows for it via
/// [`Self::properties`] (the `Tab` order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanEditionStep {
    /// No wall committed yet (`newWalls.isEmpty()`): editing the point about to start the wall.
    WallStartPoint,
    /// A wall segment is being drawn (`wallArcExtent == null`): length, angle and thickness.
    WallSegment,
    /// `roundWall` turned the pending segment into a circular arc (`wallArcExtent != null`).
    WallArc,
    /// No room committed yet: editing the point about to start the room.
    RoomStartPoint,
    /// The very first room side (exactly two points exist, so there is no diagonal yet).
    RoomFirstSide,
    /// Any later room side (three points or more): length, diagonal (to the point before last) and
    /// angle.
    RoomSide,
    /// No dimension line committed yet: editing its start point.
    DimensionStartPoint,
    /// The dimension line's single segment (`offsetChoice == false`): length and angle.
    DimensionSegment,
    /// `offsetChoice == true`: how far the extension lines are offset from the segment. The last
    /// step; validating it finishes the dimension line.
    DimensionOffset,
    /// No polyline committed yet: editing the point about to start it.
    PolylineStartPoint,
    /// A polyline segment is being drawn: length and angle only (no thickness/diagonal).
    PolylineSegment,
}

impl PlanEditionStep {
    /// The ordered fields Java's `setToolTipEditedProperties` shows for this step; this is also the
    /// `Tab` order (`PlanComponent#setToolTipEditedProperties` builds the focus-traversal policy
    /// from this same array).
    #[must_use]
    pub const fn properties(self) -> &'static [EditableProperty] {
        use EditableProperty::{Angle, ArcExtent, Diagonal, Length, Offset, Thickness, X, Y};
        match self {
            Self::WallStartPoint
            | Self::RoomStartPoint
            | Self::DimensionStartPoint
            | Self::PolylineStartPoint => &[X, Y],
            Self::WallSegment => &[Length, Angle, Thickness],
            Self::WallArc => &[ArcExtent],
            Self::RoomFirstSide | Self::DimensionSegment | Self::PolylineSegment => {
                &[Length, Angle]
            }
            Self::RoomSide => &[Length, Diagonal, Angle],
            Self::DimensionOffset => &[Offset],
        }
    }

    /// Which [`PlanCreationMode`] this step belongs to.
    #[must_use]
    pub const fn mode(self) -> PlanCreationMode {
        match self {
            Self::WallStartPoint | Self::WallSegment | Self::WallArc => PlanCreationMode::Walls,
            Self::RoomStartPoint | Self::RoomFirstSide | Self::RoomSide => PlanCreationMode::Rooms,
            Self::DimensionStartPoint | Self::DimensionSegment | Self::DimensionOffset => {
                PlanCreationMode::Dimensions
            }
            Self::PolylineStartPoint | Self::PolylineSegment => PlanCreationMode::Polylines,
        }
    }
}

/// `WallDrawingState#setEditionActivated`: Enter on [`PlanEditionStep::WallStartPoint`] always
/// creates the first wall and moves to `WallSegment`. Enter on `WallSegment` moves to `WallArc`
/// only the first time a round wall is toggled on for this segment (`this.roundWall &&
/// this.wallArcExtent == null`); every other case -- including from `WallArc`, since
/// `endWallCreation` always resets `wallArcExtent` back to `null` -- starts the next straight
/// segment. Quick double-Enter cancellation and loop-closure detection are left to the caller
/// (they need `Home`/timing context this pure function doesn't have).
#[must_use]
pub fn wall_next_step(current: PlanEditionStep, round_wall_pending: bool) -> PlanEditionStep {
    match current {
        PlanEditionStep::WallStartPoint => PlanEditionStep::WallSegment,
        PlanEditionStep::WallSegment if round_wall_pending => PlanEditionStep::WallArc,
        _ => PlanEditionStep::WallSegment,
    }
}

/// `RoomDrawingState#setEditionActivated`: Enter on the start point creates the room's first side
/// (`RoomFirstSide`, exactly two points). Enter on any side always lands on `RoomSide`, because
/// `createNextSide` appends a point unconditionally and `points.length > 2` is then true for every
/// side after the first one.
#[must_use]
pub fn room_next_step(current: PlanEditionStep) -> PlanEditionStep {
    match current {
        PlanEditionStep::RoomStartPoint => PlanEditionStep::RoomFirstSide,
        _ => PlanEditionStep::RoomSide,
    }
}

/// `DimensionLineDrawingState#setEditionActivated`: a dimension line only ever has one segment and
/// one offset, so the sequence is strictly linear and terminates (`None`) once the offset step
/// itself is validated (`validateDrawnDimensionLine`).
#[must_use]
pub fn dimension_next_step(current: PlanEditionStep) -> Option<PlanEditionStep> {
    match current {
        PlanEditionStep::DimensionStartPoint => Some(PlanEditionStep::DimensionSegment),
        PlanEditionStep::DimensionSegment => Some(PlanEditionStep::DimensionOffset),
        PlanEditionStep::DimensionOffset => None,
        _ => None,
    }
}

/// `PolylineDrawingState#setEditionActivated`: same repeating shape as [`room_next_step`], minus
/// the diagonal field -- both the start point and every later segment lead back to
/// `PolylineSegment`.
#[must_use]
pub fn polyline_next_step(current: PlanEditionStep) -> PlanEditionStep {
    let _ = current;
    PlanEditionStep::PolylineSegment
}

const DEGREE_SIGN: &str = "\u{b0}";

/// Replicates `PlanComponent`'s inch/foot-and-inch fraction rendering (eighths of an inch, rounded)
/// for the `Inch` (`foot_inch = true`, e.g. `3'3⅜"`) and `InchFraction` (`foot_inch = false`, e.g.
/// `39⅜"`) units. Kept as a private duplicate of `plan_dialog_localization::format_inches` (which
/// operates on `f32` display lengths and isn't `pub`) since edition values are tracked as `f64`.
fn format_inch_fraction(centimeters: f64, foot_inch: bool) -> String {
    let negative = centimeters.is_sign_negative();
    let eighths = (centimeters.abs() / 2.54 * 8.0).round() as i64;
    let total_inches = eighths / 8;
    let remainder = (eighths % 8) as usize;
    let fraction = ["", "⅛", "¼", "⅜", "½", "⅝", "¾", "⅞"][remainder];
    let value = if foot_inch {
        let feet = total_inches / 12;
        let inches = total_inches % 12;
        if remainder == 0 && inches == 0 {
            format!("{feet}'")
        } else {
            format!("{feet}'{inches}{fraction}\"")
        }
    } else {
        format!("{total_inches}{fraction}\"")
    };
    if negative { format!("-{value}") } else { value }
}

/// The unit-suffix-less numeric text for a length-like value, i.e. `LengthUnit#getFormat()` (as
/// opposed to `getFormatWithUnit()`): every `EditableProperty` other than `Angle` reuses this,
/// including `ArcExtent` (see [`format_editable_value`]).
fn format_length_field(unit: PlanLengthUnit, value_cm: f64, formats: &LocaleFormats) -> String {
    match unit {
        PlanLengthUnit::Millimeter => formats.format_decimal(value_cm * 10.0, 0, 0, true),
        PlanLengthUnit::Centimeter => formats.format_decimal(value_cm, 0, 1, true),
        PlanLengthUnit::Meter => formats.format_decimal(value_cm / 100.0, 2, 3, true),
        PlanLengthUnit::InchDecimals => formats.format_decimal(value_cm / 2.54, 0, 3, true),
        PlanLengthUnit::FootDecimals => formats.format_decimal(value_cm / 30.48, 0, 3, true),
        PlanLengthUnit::Inch => format_inch_fraction(value_cm, true),
        PlanLengthUnit::InchFraction => format_inch_fraction(value_cm, false),
    }
}

/// Formats a single edition field's numeric text exactly like the `JFormattedTextField` Java builds
/// in `PlanComponent#updateToolTipTextFieldFormatterFactory`: `Angle` always uses a fixed
/// locale-decimal-separator, no-grouping, `0`-to-`1`-fraction-digit pattern (`new
/// DecimalFormat("0.#", ...)`) regardless of the preferred unit, while every other property --
/// including `ArcExtent`, a genuine (and deliberately replicated) Java quirk -- reuses
/// `preferences.getLengthUnit().getFormat()`, i.e. the same unit-suffix-less number the read-only
/// tooltip's `strings.format_length` would show. The separate unit suffix Java renders in its own
/// `JLabel` is available from [`editable_unit_suffix`].
#[must_use]
pub fn format_editable_value(
    property: EditableProperty,
    unit: PlanLengthUnit,
    value: f64,
    formats: &LocaleFormats,
) -> String {
    if property == EditableProperty::Angle {
        formats.format_decimal(value, 0, 1, false)
    } else {
        format_length_field(unit, value, formats)
    }
}

/// The separate unit-suffix `JLabel` text Java shows next to an edition field, or `None` if it
/// shows none. `Angle`/`ArcExtent` always get `"°"`. Every other property gets the active length
/// unit's short name, but only when it `isMetric()`: `Inch`/`InchFraction` bake their unit into the
/// number itself (see [`format_inch_fraction`]) and `InchDecimals`/`FootDecimals` show no suffix at
/// all -- both are genuine Java quirks, faithfully replicated here.
#[must_use]
pub fn editable_unit_suffix(
    property: EditableProperty,
    unit: PlanLengthUnit,
) -> Option<&'static str> {
    match property {
        EditableProperty::Angle | EditableProperty::ArcExtent => Some(DEGREE_SIGN),
        _ => match unit {
            PlanLengthUnit::Millimeter => Some("mm"),
            PlanLengthUnit::Centimeter => Some("cm"),
            PlanLengthUnit::Meter => Some("m"),
            PlanLengthUnit::Inch
            | PlanLengthUnit::InchFraction
            | PlanLengthUnit::InchDecimals
            | PlanLengthUnit::FootDecimals => None,
        },
    }
}

/// Whether typing `ch` into a field whose buffer currently reads `buffer` is a change
/// `DecimalFormat` could ever accept: digits are always fine, `-` only as the very first character,
/// and a single decimal separator (this port pragmatically accepts both `.` and `,`, since there is
/// no public, file-I/O-free API to query the true per-locale separator character -- see the
/// module's edition report for details). Everything else is rejected outright, matching how a
/// `JFormattedTextField` swallows keystrokes its `DocumentFilter` disallows.
fn is_acceptable_edit_char(ch: char, buffer: &str) -> bool {
    match ch {
        '0'..='9' => true,
        '-' => buffer.is_empty(),
        '.' | ',' => !buffer.contains('.') && !buffer.contains(','),
        _ => false,
    }
}

/// Parses a typed buffer the way Java's lenient `DecimalFormat#parse` would, without going through
/// `str::parse` (which rejects things `DecimalFormat` accepts, like a trailing separator, and
/// accepts things it doesn't, like exponents). A buffer with no digits at all (`""`, `"-"`, `"."`)
/// fails to parse, matching `JFormattedTextField#commitEdit` throwing `ParseException` -- which is
/// exactly why every `updateEditableProperty` switch in Java defaults its value to `0` when this
/// happens (see [`PlanEditionState::live_value`]).
fn parse_edit_buffer(buffer: &str) -> Option<f64> {
    if !buffer.chars().any(|character| character.is_ascii_digit()) {
        return None;
    }
    let negative = buffer.starts_with('-');
    let mut integer_part = String::new();
    let mut fraction_part = String::new();
    let mut seen_separator = false;
    for character in buffer.chars() {
        match character {
            '0'..='9' => {
                if seen_separator {
                    fraction_part.push(character);
                } else {
                    integer_part.push(character);
                }
            }
            '.' | ',' => seen_separator = true,
            '-' => {}
            _ => return None,
        }
    }
    let integer_value: f64 = if integer_part.is_empty() {
        0.0
    } else {
        integer_part.parse().ok()?
    };
    let fraction_value: f64 = if fraction_part.is_empty() {
        0.0
    } else {
        fraction_part.parse::<f64>().ok()? / 10f64.powi(fraction_part.len() as i32)
    };
    let value = integer_value + fraction_value;
    Some(if negative { -value } else { value })
}

#[derive(Debug, Clone)]
struct PlanEditionField {
    property: EditableProperty,
    text: String,
    committed_value: f64,
    /// Java calls `selectAll()` when a field gains focus, so the very next keystroke replaces the
    /// whole buffer instead of appending to it; this flag models that "freshly focused" state.
    select_all: bool,
}

/// Drives the tooltip edition workflow (`setEditionActivated` / `updateEditableProperty` /
/// `setToolTipEditedProperties` / `toggleEditionActivated`) as pure state: which fields are shown
/// for the active [`PlanEditionStep`], their typed text, `Tab`/`Shift+Tab` focus cycling, and
/// per-keystroke parsing/clamping. The caller (UI layer) owns raw key dispatch and all `Home`
/// geometry (creating walls/rooms/points, loop-closure and quick-cancel timing); this type only
/// tracks what the user has typed so far and how it should be displayed, and exposes clamped
/// numeric values the caller applies with the [`resolve_length_point`]/[`resolve_angle_point`]/
/// [`resolve_diagonal_point`] geometry helpers below.
#[derive(Debug, Clone)]
pub struct PlanEditionState {
    step: Option<PlanEditionStep>,
    fields: Vec<PlanEditionField>,
    focused: usize,
    unit: PlanLengthUnit,
    formats: LocaleFormats,
}

impl Default for PlanEditionState {
    fn default() -> Self {
        Self {
            step: None,
            fields: Vec::new(),
            focused: 0,
            unit: PlanLengthUnit::default(),
            formats: LocaleFormats::new(LocaleId {
                language: "en".to_owned(),
                country: None,
            }),
        }
    }
}

impl PlanEditionState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses `formats` (decimal separator, digit grouping) for every field this state formats,
    /// instead of the default English rules -- mirroring how Java's `NumberFormatter`s follow
    /// whichever locale the application is running under.
    #[must_use]
    pub fn with_locale(formats: LocaleFormats) -> Self {
        Self {
            formats,
            ..Self::default()
        }
    }

    /// `newWall != null` (or the room/dimension line/polyline equivalent): whether the tooltip is
    /// currently in its editable form.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.step.is_some()
    }

    #[must_use]
    pub const fn step(&self) -> Option<PlanEditionStep> {
        self.step
    }

    #[must_use]
    pub const fn unit(&self) -> PlanLengthUnit {
        self.unit
    }

    /// Mirrors `setToolTipEditedProperties`: activates `step`, pre-filling each of its ordered
    /// [`EditableProperty`] fields from `initial_values` (same order as `step.properties()`, e.g.
    /// the length/angle/thickness the read-only tooltip would already be showing) and giving focus
    /// to the first field in a freshly-selected state, so the very next typed character replaces it
    /// instead of appending.
    ///
    /// # Panics
    /// Panics in debug builds if `initial_values.len()` doesn't match `step.properties().len()`.
    pub fn activate(
        &mut self,
        step: PlanEditionStep,
        initial_values: &[f64],
        unit: PlanLengthUnit,
    ) {
        let properties = step.properties();
        debug_assert_eq!(
            properties.len(),
            initial_values.len(),
            "activate() must supply exactly one initial value per editable property"
        );
        self.unit = unit;
        self.fields = properties
            .iter()
            .zip(initial_values.iter())
            .map(|(&property, &value)| PlanEditionField {
                property,
                text: format_editable_value(property, unit, value, &self.formats),
                committed_value: value,
                select_all: true,
            })
            .collect();
        self.focused = 0;
        self.step = Some(step);
    }

    /// Re-activates the state for a new step while it is already active, reusing the same `unit`
    /// (`WallSegment` -> `WallArc` -> `WallSegment`, `RoomFirstSide`/`RoomSide` -> `RoomSide`,
    /// dimension line's linear chain, or any polyline segment -> segment step). This is the Enter
    /// behavior once edition is already on: Java doesn't call `setEditionActivated(false)` then
    /// `true` again, it directly reassigns `toolTipEditedProperties` for the new phase.
    pub fn advance(&mut self, step: PlanEditionStep, initial_values: &[f64]) {
        let unit = self.unit;
        self.activate(step, initial_values, unit);
    }

    /// `setEditionActivated(false)`/`escape()` with nothing left to validate: clears every field.
    /// The caller is responsible for the accompanying `Home` mutation (deleting the pending
    /// wall/room/dimension line/polyline, or removing its last point), matching each drawing
    /// state's `escape()` override.
    pub fn deactivate(&mut self) {
        self.step = None;
        self.fields.clear();
        self.focused = 0;
    }

    /// Alias for [`Self::deactivate`] kept for callers driven directly by an Escape key event.
    pub fn escape(&mut self) {
        self.deactivate();
    }

    /// The active step's fields, in `Tab` order.
    #[must_use]
    pub fn properties(&self) -> Vec<EditableProperty> {
        self.fields.iter().map(|field| field.property).collect()
    }

    #[must_use]
    pub fn focused_property(&self) -> Option<EditableProperty> {
        self.fields.get(self.focused).map(|field| field.property)
    }

    /// The raw text currently displayed for `property`'s field: exactly what a `JFormattedTextField`
    /// shows -- untouched typed characters while the user is still typing, or the canonically
    /// reformatted value once focus has moved away from it (see [`Self::tab`]).
    #[must_use]
    pub fn field_text(&self, property: EditableProperty) -> Option<&str> {
        self.fields
            .iter()
            .find(|field| field.property == property)
            .map(|field| field.text.as_str())
    }

    fn focused_field_mut(&mut self) -> Option<&mut PlanEditionField> {
        self.fields.get_mut(self.focused)
    }

    /// Types one character into the currently focused field, replacing its whole (select-all) text
    /// if this is the first keystroke since it gained focus. Returns `false` without changing
    /// anything for characters `DecimalFormat` could never accept -- a second decimal separator, a
    /// `-` that isn't the very first character, or any non-numeric character -- matching how a
    /// formatted text field silently swallows disallowed input instead of inserting it.
    pub fn type_char(&mut self, ch: char) -> bool {
        let Some(field) = self.focused_field_mut() else {
            return false;
        };
        let candidate_buffer = if field.select_all {
            ""
        } else {
            field.text.as_str()
        };
        if !is_acceptable_edit_char(ch, candidate_buffer) {
            return false;
        }
        if field.select_all {
            field.text.clear();
            field.select_all = false;
        }
        field.text.push(ch);
        if let Some(value) = parse_edit_buffer(&field.text) {
            field.committed_value = value;
        }
        true
    }

    /// Deletes one character from the focused field's text, or clears the whole field if it is
    /// still in its post-focus "select all" state (matching a text field's default
    /// select-all-then-backspace/type-over behavior).
    pub fn backspace(&mut self) {
        let Some(field) = self.focused_field_mut() else {
            return;
        };
        if field.select_all {
            field.text.clear();
            field.select_all = false;
        } else {
            field.text.pop();
        }
        if let Some(value) = parse_edit_buffer(&field.text) {
            field.committed_value = value;
        }
    }

    fn reformat_focused(&mut self) {
        let unit = self.unit;
        let formats = self.formats.clone();
        if let Some(field) = self.focused_field_mut() {
            if let Some(value) = parse_edit_buffer(&field.text) {
                field.committed_value = value;
            }
            field.text =
                format_editable_value(field.property, unit, field.committed_value, &formats);
        }
    }

    /// `Tab`/`Shift+Tab` focus cycling between the active step's fields
    /// (`KeyboardFocusManager`'s forward/backward traversal keys, wired up in
    /// `PlanComponent#setToolTipEditedProperties`). Reformats the field losing focus -- Java's
    /// `JFormattedTextField` commits (or, on invalid text, reverts to) its last valid value on blur
    /// -- and marks the field gaining focus as freshly select-all'd.
    pub fn tab(&mut self, shift: bool) {
        if self.fields.is_empty() {
            return;
        }
        self.reformat_focused();
        let count = self.fields.len();
        self.focused = if shift {
            (self.focused + count - 1) % count
        } else {
            (self.focused + 1) % count
        };
        if let Some(field) = self.fields.get_mut(self.focused) {
            field.select_all = true;
        }
    }

    /// The value Java's `updateEditableProperty` would currently be using for `property`: the
    /// buffer parsed and clamped, or `0` (then still clamped) if it doesn't parse yet -- exactly
    /// like every drawing state's `value != null ? ((Number) value).floatValue() : 0`. Returns `0.0`
    /// if `property` isn't part of the active step.
    #[must_use]
    pub fn live_value(&self, property: EditableProperty) -> f64 {
        let max_length = maximum_length_cm(self.unit);
        self.fields
            .iter()
            .find(|field| field.property == property)
            .map_or(0.0, |field| {
                let parsed = parse_edit_buffer(&field.text).unwrap_or(0.0);
                property.clamp(parsed, max_length)
            })
    }

    /// All active fields' [`Self::live_value`], in `Tab` order. This is what the caller reads when
    /// the user presses Enter to validate the current step (and, via
    /// [`resolve_length_point`]/[`resolve_angle_point`]/[`resolve_diagonal_point`], to compute the
    /// point to commit) before moving to the next step with [`Self::advance`].
    #[must_use]
    pub fn current_values(&self) -> Vec<(EditableProperty, f64)> {
        self.properties()
            .into_iter()
            .map(|property| (property, self.live_value(property)))
            .collect()
    }
}

/// The angle the read-only tooltip currently displays for the segment `previous -> current`,
/// wrapping the existing private [`segment_angle_degrees`] helper so the edition field's initial
/// value is pre-filled with *exactly* the same number (same rounding, same sign convention) already
/// shown before Enter was pressed -- fulfilling the "reuse the same formatting" requirement without
/// duplicating that function's logic.
#[must_use]
pub fn editable_angle_degrees(points: &[Vec2], current: Vec2) -> i64 {
    segment_angle_degrees(points, current)
}

/// Resolves a `Length` edit: keeps the segment's current direction (`previous -> current_end`) and
/// rescales its magnitude to `length_cm`. Matches Java's `WallDrawingState`/`RoomDrawingState`/
/// `DimensionLineDrawingState`/`PolylineDrawingState` `updateEditableProperty(LENGTH, ...)`, which
/// is direction-preserving and therefore has no sign-convention ambiguity to resolve.
#[must_use]
pub fn resolve_length_point(previous: Vec2, current_end: Vec2, length_cm: f32) -> Vec2 {
    let direction = current_end - previous;
    if direction.length_squared() <= f32::EPSILON {
        return current_end;
    }
    previous + direction.normalize() * length_cm
}

/// Resolves an `Angle` edit for the segment starting at `previous`, given its `reference` point
/// (the point *before* `previous`, i.e. `points[points.len() - 2]` in [`segment_angle_degrees`]'s
/// terms) or `None` for the very first segment of a shape (or any dimension line, which never
/// chains a previous segment).
///
/// With no `reference`, this is Java's plain absolute-angle formula (`x = xStart +
/// length*cos(angle)`, `y = yStart - length*sin(angle)`) and matches [`segment_angle_degrees`]'s own
/// no-previous-segment fallback exactly.
///
/// With a `reference`, this deliberately does **not** use Java's literal
/// `getWallAngleInDegrees`/`getRoomSideAngle` construction: that formula's cross-term sign is the
/// negation of what this port's pre-existing [`segment_angle_degrees`] already computes (verified
/// against concrete coordinates, e.g. a previous segment heading East then turning to heading North
/// yields Java `-90°` but this file's `segment_angle_degrees` returns `+90°`). Since the edition
/// field's initial value is always pre-filled from `segment_angle_degrees` itself (via
/// [`editable_angle_degrees`]), re-deriving the point from a typed angle must invert *that* same
/// convention for round-tripping to be exact (type the value already shown, press Enter, get back
/// the same point) -- so this function solves for the point using this port's own sign convention
/// instead of literal Java's.
#[must_use]
pub fn resolve_angle_point(
    previous: Vec2,
    reference: Option<Vec2>,
    length_cm: f32,
    angle_deg: f32,
) -> Vec2 {
    let angle = angle_deg.to_radians();
    match reference {
        None => previous + length_cm * Vec2::new(angle.cos(), -angle.sin()),
        Some(reference) => {
            if (previous - reference).length_squared() <= f32::EPSILON {
                return previous + length_cm * Vec2::new(angle.cos(), -angle.sin());
            }
            let gamma = (previous.y - reference.y).atan2(previous.x - reference.x);
            let beta = angle + gamma - std::f32::consts::PI;
            previous + length_cm * Vec2::new(beta.cos(), beta.sin())
        }
    }
}

/// Resolves a `Diagonal` edit for a room side: `reference` is the point before `previous`
/// (`points[points.len() - 3]`), `previous` is the room's last committed point, and `current` is the
/// point currently being dragged/edited (whose *distance from `previous`*, i.e. the side length,
/// this preserves). Returns `None` when `diagonal_cm` is geometrically impossible for a triangle
/// with the existing `reference -> previous` and `previous -> current` side lengths -- mirroring
/// Java's `RoomDrawingState#updateEditableProperty(DIAGONAL, ...)`, which silently leaves the room
/// unchanged (no exception, no clamp) when `newDiagonal < sideLength || newDiagonal >
/// sideLength + previousSideLength`.
#[must_use]
pub fn resolve_diagonal_point(
    reference: Vec2,
    previous: Vec2,
    current: Vec2,
    diagonal_cm: f32,
) -> Option<Vec2> {
    let side_length = previous.distance(current);
    let previous_side_length = reference.distance(previous);
    if side_length <= f32::EPSILON || previous_side_length <= f32::EPSILON {
        return None;
    }
    if diagonal_cm < side_length || diagonal_cm > side_length + previous_side_length {
        return None;
    }
    let cos_angle = ((previous_side_length * previous_side_length + side_length * side_length
        - diagonal_cm * diagonal_cm)
        / (2.0 * previous_side_length * side_length))
        .clamp(-1.0, 1.0);
    let angle_at_previous = cos_angle.acos();
    let sign = (current - previous).perp_dot(previous - reference).signum();
    let gamma = (previous.y - reference.y).atan2(previous.x - reference.x);
    let beta = gamma + std::f32::consts::PI + sign * angle_at_previous;
    Some(previous + side_length * Vec2::new(beta.cos(), beta.sin()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_i18n::LabelPlatform;
    use sh3d_render::{
        ModelRect, PlanDisplayList, PlanDisplayOptions, PlanInteractionOptions,
        PlanOverlayDisplayList,
    };
    use std::path::{Path, PathBuf};

    fn source_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src")
    }

    fn strings() -> PlanDialogLocalization {
        PlanDialogLocalization::load(
            &source_root(),
            "en",
            PreferenceLengthUnit::Centimeter,
            "Windows 11",
            LabelPlatform::Other,
        )
        .unwrap()
    }

    #[test]
    fn wall_room_and_dimension_feedback_are_deterministic() {
        let mut home = Home::default();
        let mut piece = sh3d_core::HomePieceOfFurniture::new("piece", "Piece", 100.0, 50.0, 75.0);
        piece.x = 100.0;
        piece.y = 100.0;
        home.furniture.push(piece);
        let viewport = PlanViewport::new(
            ModelRect::new(Vec2::splat(-500.0), Vec2::splat(1_500.0)),
            1.0,
        );
        let options = PlanSnappingOptions::default();
        let wall = creation_feedback(
            &home,
            PlanCreationMode::Walls,
            &[Vec2::ZERO],
            Vec2::new(103.2, 1.0),
            options,
            viewport,
            &strings(),
            7.5,
        );
        assert_eq!(wall.resolved_point_cm, Vec2::new(103.0, 0.0));
        assert!(wall.tooltip.as_deref().unwrap().contains("Length: 103 cm"));
        assert_eq!(wall.dimension_lines.len(), 0);

        let room = creation_feedback(
            &home,
            PlanCreationMode::Rooms,
            &[Vec2::ZERO, Vec2::new(100.0, 0.0)],
            Vec2::new(100.0, 100.0),
            options,
            viewport,
            &strings(),
            0.0,
        );
        assert_eq!(room.dimension_lines.len(), 3);
        assert!(room.renderer.angle.is_some());
        assert_eq!(
            geometry_angle_feedback(
                PlanCreationMode::Rooms,
                &[Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(100.0, 100.0),],
            )
            .unwrap(),
            AngleFeedback {
                center_cm: Vec2::new(100.0, 0.0),
                first_cm: Vec2::ZERO,
                second_cm: Vec2::new(100.0, 100.0),
            }
        );

        let dimension = creation_feedback(
            &home,
            PlanCreationMode::Dimensions,
            &[Vec2::ZERO, Vec2::new(100.0, 0.0)],
            Vec2::new(50.0, 30.0),
            options,
            viewport,
            &strings(),
            0.0,
        );
        assert_eq!(dimension.dimension_lines[0].offset, -30.0);

        let measured = creation_feedback(
            &home,
            PlanCreationMode::Dimensions,
            &[],
            Vec2::new(100.0, 75.5),
            PlanSnappingOptions {
                preference_enabled: false,
                ..Default::default()
            },
            viewport,
            &strings(),
            0.0,
        );
        assert_eq!(measured.dimension_lines.len(), 1);
        assert!(
            (Vec2::new(
                measured.dimension_lines[0].x_start,
                measured.dimension_lines[0].y_start,
            )
            .distance(Vec2::new(
                measured.dimension_lines[0].x_end,
                measured.dimension_lines[0].y_end,
            )) - 100.0)
                .abs()
                < 1e-4
        );
    }

    #[test]
    fn in_progress_room_uses_live_point_and_centers_its_area() {
        let room = in_progress_room(
            &[Vec2::ZERO, Vec2::new(400.0, 0.0)],
            Vec2::new(400.0, 200.0),
        )
        .expect("the live point completes a non-empty room");

        assert_eq!(
            room.points,
            vec![Vec2::ZERO, Vec2::new(400.0, 0.0), Vec2::new(400.0, 200.0)]
        );
        assert!((room.area() - 40_000.0).abs() < 0.001);
        assert!((room.area_x_offset - 200.0 / 3.0).abs() < 0.001);
        assert!((room.area_y_offset + 100.0 / 3.0).abs() < 0.001);
        assert!(room.area_visible);
        assert!(room.floor_visible);
        assert_eq!(room.floor_color, None);

        assert!(in_progress_room(&[Vec2::ZERO, Vec2::X], Vec2::new(2.0, 0.0)).is_none());
    }

    #[test]
    fn wall_creation_feedback_aligns_with_first_sequence_point_but_not_current_origin() {
        let viewport = PlanViewport::new(
            ModelRect::new(Vec2::splat(-500.0), Vec2::splat(1_500.0)),
            1.0,
        );
        let feedback = creation_feedback(
            &Home::default(),
            PlanCreationMode::Walls,
            &[Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(100.0, 100.0)],
            Vec2::new(1.0, 100.0),
            PlanSnappingOptions::default(),
            viewport,
            &strings(),
            7.5,
        );
        assert_eq!(feedback.resolved_point_cm, Vec2::new(0.0, 100.0));
        assert_eq!(
            feedback.renderer.alignment_guides,
            [sh3d_render::AlignmentGuide {
                from_cm: Vec2::new(0.0, 125.0),
                to_cm: Vec2::new(0.0, -25.0),
            }]
        );

        let closing = creation_feedback(
            &Home::default(),
            PlanCreationMode::Walls,
            &[
                Vec2::ZERO,
                Vec2::new(100.0, 0.0),
                Vec2::new(100.0, 100.0),
                Vec2::new(0.0, 100.0),
            ],
            Vec2::splat(1.0),
            PlanSnappingOptions::default(),
            viewport,
            &strings(),
            7.5,
        );
        assert_eq!(closing.resolved_point_cm, Vec2::ZERO);
        assert_eq!(
            closing.renderer.alignment_guides,
            [
                sh3d_render::AlignmentGuide {
                    from_cm: Vec2::new(0.0, -25.0),
                    to_cm: Vec2::new(0.0, 25.0),
                },
                sh3d_render::AlignmentGuide {
                    from_cm: Vec2::new(-25.0, 0.0),
                    to_cm: Vec2::new(25.0, 0.0),
                },
            ]
        );

        let first_segment = creation_feedback(
            &Home::default(),
            PlanCreationMode::Walls,
            &[Vec2::ZERO],
            Vec2::new(0.0, 100.0),
            PlanSnappingOptions::default(),
            viewport,
            &strings(),
            7.5,
        );
        assert!(first_segment.renderer.alignment_guides.is_empty());
    }

    #[test]
    fn representative_feedback_overlay_hashes_pin_scale_profiles() {
        let home = Home::default();
        let strings = strings();
        let mut hashes = Vec::new();
        for scale in [0.5, 1.0, 2.0] {
            let viewport = PlanViewport::new(
                ModelRect::new(Vec2::splat(-500.0), Vec2::splat(1_500.0)),
                scale,
            );
            let feedback = creation_feedback(
                &home,
                PlanCreationMode::Rooms,
                &[Vec2::ZERO, Vec2::new(100.0, 0.0)],
                Vec2::new(100.0, 100.0),
                PlanSnappingOptions {
                    pixels_per_centimeter: scale,
                    ..Default::default()
                },
                viewport,
                &strings,
                0.0,
            );
            let base = PlanDisplayList::from_home(&home, viewport, &PlanDisplayOptions::default());
            let overlay = PlanOverlayDisplayList::from_base_display_list(
                &home,
                &base,
                viewport,
                &PlanInteractionOptions {
                    feedback: feedback.renderer,
                    ..Default::default()
                },
            );
            hashes.push(overlay.canonical_hash64());
        }
        assert_eq!(
            hashes,
            vec![
                17_577_945_259_534_156_599,
                724_749_974_053_945_060,
                10_477_553_726_917_146_630,
            ]
        );
    }

    #[test]
    fn java_creation_feedback_oracle_fragments_are_present() {
        let source = String::from_utf8_lossy(
            &std::fs::read(
                source_root().join("com/eteks/sweethome3d/viewcontroller/PlanController.java"),
            )
            .unwrap(),
        )
        .into_owned();
        for fragment in [
            "preferences.isMagnetismEnabled()\n                              ^ magnetismToggled",
            "planView.setToolTipFeedback(getToolTipFeedbackText(this.newWall, false), x, y);",
            "planView.setDimensionLinesFeedback(getTriangulationDimensionLines",
            "planView.makePointVisible(x, y);",
            "if (clickCount == 2)",
        ] {
            assert!(source.contains(fragment), "missing Java oracle {fragment}");
        }
    }

    #[test]
    fn java_edition_oracle_fragments_are_present() {
        let source = String::from_utf8_lossy(
            &std::fs::read(
                source_root().join("com/eteks/sweethome3d/viewcontroller/PlanController.java"),
            )
            .unwrap(),
        )
        .into_owned();
        for fragment in [
            "public static enum EditableProperty {X, Y, LENGTH, DIAGONAL, ANGLE, THICKNESS, OFFSET, ARC_EXTENT}",
            "public void setEditionActivated(boolean editionActivated) {\n    this.state.setEditionActivated(editionActivated);",
            "public void updateEditableProperty(EditableProperty editableProperty, Object value) {\n    this.state.updateEditableProperty(editableProperty, value);",
        ] {
            assert!(source.contains(fragment), "missing Java oracle {fragment}");
        }
    }

    // --- EditableProperty -----------------------------------------------------------------

    #[test]
    fn editable_property_labels_match_java_english_resources() {
        assert_eq!(EditableProperty::X.label(), "X:");
        assert_eq!(EditableProperty::Y.label(), "Y:");
        assert_eq!(EditableProperty::Length.label(), "Length:");
        assert_eq!(EditableProperty::Diagonal.label(), "Diagonal:");
        assert_eq!(EditableProperty::Angle.label(), "Angle:");
        assert_eq!(EditableProperty::Thickness.label(), "Thickness:");
        assert_eq!(EditableProperty::Offset.label(), "Offset:");
        assert_eq!(EditableProperty::ArcExtent.label(), "Arc extent:");
    }

    #[test]
    fn editable_property_clamp_matches_java_bounds() {
        let max = maximum_length_cm(PlanLengthUnit::Centimeter);
        assert_eq!(EditableProperty::X.clamp(200_000.0, max), max);
        assert_eq!(EditableProperty::X.clamp(-200_000.0, max), -max);
        assert_eq!(EditableProperty::Y.clamp(200_000.0, max), max);
        assert_eq!(EditableProperty::Offset.clamp(-200_000.0, max), -max);
        assert_eq!(EditableProperty::Length.clamp(0.0, max), 0.001);
        assert_eq!(EditableProperty::Length.clamp(-5.0, max), 0.001);
        assert_eq!(EditableProperty::Length.clamp(200_000.0, max), max);
        assert_eq!(EditableProperty::Thickness.clamp(0.0, max), 0.01);
        assert_eq!(EditableProperty::Thickness.clamp(5_000.0, max), 1_000.0);
        assert_eq!(EditableProperty::ArcExtent.clamp(300.0, max), 270.0);
        assert_eq!(EditableProperty::ArcExtent.clamp(-300.0, max), -270.0);
        // Angle and Diagonal are never numerically clamped by this port (Java wraps angle through
        // cos/sin, and an out-of-range diagonal is rejected wholesale, not clamped).
        assert_eq!(EditableProperty::Angle.clamp(720.0, max), 720.0);
        assert_eq!(EditableProperty::Diagonal.clamp(-50.0, max), -50.0);
    }

    #[test]
    fn maximum_length_matches_java_length_unit_maximum() {
        assert_eq!(maximum_length_cm(PlanLengthUnit::Millimeter), 100_000.0);
        assert_eq!(maximum_length_cm(PlanLengthUnit::Centimeter), 100_000.0);
        assert_eq!(maximum_length_cm(PlanLengthUnit::Meter), 100_000.0);
        assert!((maximum_length_cm(PlanLengthUnit::Inch) - 99_974.4).abs() < 1e-9);
        assert!((maximum_length_cm(PlanLengthUnit::InchFraction) - 99_974.4).abs() < 1e-9);
        assert!((maximum_length_cm(PlanLengthUnit::InchDecimals) - 99_974.4).abs() < 1e-9);
        assert!((maximum_length_cm(PlanLengthUnit::FootDecimals) - 99_974.4).abs() < 1e-9);
    }

    // --- PlanEditionStep: Tab order and transitions, exactly matching the Java drawing states ---

    #[test]
    fn wall_tab_order_matches_java_wall_drawing_state() {
        use EditableProperty::{Angle, ArcExtent, Length, Thickness, X, Y};
        assert_eq!(PlanEditionStep::WallStartPoint.properties(), [X, Y]);
        assert_eq!(
            PlanEditionStep::WallSegment.properties(),
            [Length, Angle, Thickness]
        );
        assert_eq!(PlanEditionStep::WallArc.properties(), [ArcExtent]);
        assert_eq!(
            PlanEditionStep::WallStartPoint.mode(),
            PlanCreationMode::Walls
        );
        assert_eq!(PlanEditionStep::WallSegment.mode(), PlanCreationMode::Walls);
        assert_eq!(PlanEditionStep::WallArc.mode(), PlanCreationMode::Walls);
    }

    #[test]
    fn room_tab_order_matches_java_room_drawing_state() {
        use EditableProperty::{Angle, Diagonal, Length, X, Y};
        assert_eq!(PlanEditionStep::RoomStartPoint.properties(), [X, Y]);
        assert_eq!(PlanEditionStep::RoomFirstSide.properties(), [Length, Angle]);
        assert_eq!(
            PlanEditionStep::RoomSide.properties(),
            [Length, Diagonal, Angle]
        );
    }

    #[test]
    fn dimension_tab_order_matches_java_dimension_line_drawing_state() {
        use EditableProperty::{Angle, Length, Offset, X, Y};
        assert_eq!(PlanEditionStep::DimensionStartPoint.properties(), [X, Y]);
        assert_eq!(
            PlanEditionStep::DimensionSegment.properties(),
            [Length, Angle]
        );
        assert_eq!(PlanEditionStep::DimensionOffset.properties(), [Offset]);
    }

    #[test]
    fn polyline_tab_order_matches_java_polyline_drawing_state() {
        use EditableProperty::{Angle, Length, X, Y};
        assert_eq!(PlanEditionStep::PolylineStartPoint.properties(), [X, Y]);
        assert_eq!(
            PlanEditionStep::PolylineSegment.properties(),
            [Length, Angle]
        );
    }

    #[test]
    fn wall_next_step_matches_java_set_edition_activated() {
        use PlanEditionStep::{WallArc, WallSegment, WallStartPoint};
        assert_eq!(wall_next_step(WallStartPoint, false), WallSegment);
        assert_eq!(wall_next_step(WallStartPoint, true), WallSegment);
        assert_eq!(wall_next_step(WallSegment, false), WallSegment);
        assert_eq!(wall_next_step(WallSegment, true), WallArc);
        // Ending an arc always resets `wallArcExtent` to `null` in Java, so the next Enter always
        // starts a new straight segment regardless of `roundWall`.
        assert_eq!(wall_next_step(WallArc, true), WallSegment);
        assert_eq!(wall_next_step(WallArc, false), WallSegment);
    }

    #[test]
    fn room_next_step_matches_java_set_edition_activated() {
        use PlanEditionStep::{RoomFirstSide, RoomSide, RoomStartPoint};
        assert_eq!(room_next_step(RoomStartPoint), RoomFirstSide);
        assert_eq!(room_next_step(RoomFirstSide), RoomSide);
        assert_eq!(room_next_step(RoomSide), RoomSide);
    }

    #[test]
    fn dimension_next_step_matches_java_linear_sequence() {
        use PlanEditionStep::{DimensionOffset, DimensionSegment, DimensionStartPoint};
        assert_eq!(
            dimension_next_step(DimensionStartPoint),
            Some(DimensionSegment)
        );
        assert_eq!(dimension_next_step(DimensionSegment), Some(DimensionOffset));
        assert_eq!(dimension_next_step(DimensionOffset), None);
    }

    #[test]
    fn polyline_next_step_always_repeats_segment() {
        use PlanEditionStep::{PolylineSegment, PolylineStartPoint};
        assert_eq!(polyline_next_step(PolylineStartPoint), PolylineSegment);
        assert_eq!(polyline_next_step(PolylineSegment), PolylineSegment);
    }

    // --- Formatting -------------------------------------------------------------------------

    fn english_formats() -> LocaleFormats {
        LocaleFormats::new(LocaleId {
            language: "en".to_owned(),
            country: None,
        })
    }

    #[test]
    fn angle_field_uses_fixed_pattern_regardless_of_unit() {
        let formats = english_formats();
        for unit in [
            PlanLengthUnit::Millimeter,
            PlanLengthUnit::Meter,
            PlanLengthUnit::InchFraction,
        ] {
            assert_eq!(
                format_editable_value(EditableProperty::Angle, unit, 45.6, &formats),
                "45.6"
            );
            assert_eq!(
                format_editable_value(EditableProperty::Angle, unit, 45.0, &formats),
                "45"
            );
            assert_eq!(
                format_editable_value(EditableProperty::Angle, unit, -90.0, &formats),
                "-90"
            );
        }
    }

    #[test]
    fn length_like_fields_use_the_active_unit_length_format() {
        let formats = english_formats();
        assert_eq!(
            format_editable_value(
                EditableProperty::Length,
                PlanLengthUnit::Millimeter,
                12.34,
                &formats
            ),
            "123"
        );
        assert_eq!(
            format_editable_value(
                EditableProperty::Length,
                PlanLengthUnit::Centimeter,
                1_234.5,
                &formats
            ),
            "1,234.5"
        );
        assert_eq!(
            format_editable_value(
                EditableProperty::Length,
                PlanLengthUnit::Meter,
                250.0,
                &formats
            ),
            "2.50"
        );
        assert_eq!(
            format_editable_value(
                EditableProperty::Length,
                PlanLengthUnit::InchDecimals,
                12.7,
                &formats
            ),
            "5"
        );
        assert_eq!(
            format_editable_value(
                EditableProperty::Length,
                PlanLengthUnit::FootDecimals,
                76.2,
                &formats
            ),
            "2.5"
        );
        assert_eq!(
            format_editable_value(
                EditableProperty::Length,
                PlanLengthUnit::Inch,
                100.0,
                &formats
            ),
            "3'3⅜\""
        );
        assert_eq!(
            format_editable_value(
                EditableProperty::Length,
                PlanLengthUnit::InchFraction,
                100.0,
                &formats
            ),
            "39⅜\""
        );
    }

    #[test]
    fn arc_extent_reuses_the_length_format_java_quirk() {
        // Genuine Java quirk, faithfully replicated: `ARC_EXTENT` is a degree value but its text
        // field is wired up with the active *length* unit's formatter, not a degree formatter.
        let formats = english_formats();
        assert_eq!(
            format_editable_value(
                EditableProperty::ArcExtent,
                PlanLengthUnit::Millimeter,
                45.0,
                &formats
            ),
            "450"
        );
        assert_eq!(
            format_editable_value(
                EditableProperty::ArcExtent,
                PlanLengthUnit::Meter,
                45.0,
                &formats
            ),
            "0.45"
        );
    }

    #[test]
    fn unit_suffix_rules_match_java_metric_only_label() {
        assert_eq!(
            editable_unit_suffix(EditableProperty::Angle, PlanLengthUnit::Millimeter),
            Some(DEGREE_SIGN)
        );
        assert_eq!(
            editable_unit_suffix(EditableProperty::ArcExtent, PlanLengthUnit::Meter),
            Some(DEGREE_SIGN)
        );
        assert_eq!(
            editable_unit_suffix(EditableProperty::Length, PlanLengthUnit::Millimeter),
            Some("mm")
        );
        assert_eq!(
            editable_unit_suffix(EditableProperty::Length, PlanLengthUnit::Centimeter),
            Some("cm")
        );
        assert_eq!(
            editable_unit_suffix(EditableProperty::Length, PlanLengthUnit::Meter),
            Some("m")
        );
        for unit in [
            PlanLengthUnit::Inch,
            PlanLengthUnit::InchFraction,
            PlanLengthUnit::InchDecimals,
            PlanLengthUnit::FootDecimals,
        ] {
            assert_eq!(editable_unit_suffix(EditableProperty::Length, unit), None);
        }
    }

    // --- Character-level typing / parsing ----------------------------------------------------

    #[test]
    fn parse_edit_buffer_matches_java_decimal_format_leniency() {
        assert_eq!(parse_edit_buffer(""), None);
        assert_eq!(parse_edit_buffer("-"), None);
        assert_eq!(parse_edit_buffer("."), None);
        assert_eq!(parse_edit_buffer("-."), None);
        assert_eq!(parse_edit_buffer("12."), Some(12.0));
        assert_eq!(parse_edit_buffer(".5"), Some(0.5));
        assert_eq!(parse_edit_buffer("-.5"), Some(-0.5));
        assert_eq!(parse_edit_buffer("-5.5"), Some(-5.5));
        assert_eq!(parse_edit_buffer("300"), Some(300.0));
        assert_eq!(parse_edit_buffer("0"), Some(0.0));
    }

    #[test]
    fn typing_replaces_selected_text_then_appends_digits() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::WallSegment,
            &[300.0, 0.0, 20.0],
            PlanLengthUnit::Centimeter,
        );
        assert_eq!(state.field_text(EditableProperty::Length), Some("300"));
        assert!(state.type_char('5'));
        assert_eq!(state.field_text(EditableProperty::Length), Some("5"));
        assert!(state.type_char('0'));
        assert_eq!(state.field_text(EditableProperty::Length), Some("50"));
        assert_eq!(state.live_value(EditableProperty::Length), 50.0);
    }

    #[test]
    fn typing_minus_sign_and_decimal_separator() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::WallStartPoint,
            &[0.0, 0.0],
            PlanLengthUnit::Centimeter,
        );
        assert!(state.type_char('-'));
        // A second minus sign is rejected: it is only accepted as the very first character.
        assert!(!state.type_char('-'));
        assert!(state.type_char('5'));
        assert!(state.type_char('.'));
        assert!(state.type_char('5'));
        assert_eq!(state.field_text(EditableProperty::X), Some("-5.5"));
        assert_eq!(state.live_value(EditableProperty::X), -5.5);
        // A second decimal separator is rejected.
        assert!(!state.type_char('.'));
        assert_eq!(state.field_text(EditableProperty::X), Some("-5.5"));
    }

    #[test]
    fn typing_rejects_non_numeric_characters() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::WallStartPoint,
            &[0.0, 0.0],
            PlanLengthUnit::Centimeter,
        );
        assert!(!state.type_char('a'));
        assert!(!state.type_char('+'));
        assert!(!state.type_char(' '));
        // The field's select-all state survives rejected keystrokes.
        assert_eq!(state.field_text(EditableProperty::X), Some("0"));
        assert!(state.type_char('7'));
        assert_eq!(state.field_text(EditableProperty::X), Some("7"));
    }

    #[test]
    fn invalid_buffer_defaults_live_value_to_zero_then_clamps() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::WallSegment,
            &[300.0, 0.0, 20.0],
            PlanLengthUnit::Centimeter,
        );
        state.backspace(); // still select-all: clears the whole field to ""
        assert_eq!(state.field_text(EditableProperty::Length), Some(""));
        // `Length` defaults an unparsable buffer to 0, then clamps to its minimum (0.001), exactly
        // like `WallDrawingState#updateEditableProperty` defaulting a null-parsed value to 0.
        assert_eq!(state.live_value(EditableProperty::Length), 0.001);
        assert!(state.type_char('-'));
        assert_eq!(state.live_value(EditableProperty::Length), 0.001);
    }

    #[test]
    fn backspace_clears_selected_field_then_deletes_characters() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::WallSegment,
            &[300.0, 0.0, 20.0],
            PlanLengthUnit::Centimeter,
        );
        state.backspace();
        assert_eq!(state.field_text(EditableProperty::Length), Some(""));
        assert!(state.type_char('1'));
        assert!(state.type_char('2'));
        assert!(state.type_char('3'));
        assert_eq!(state.field_text(EditableProperty::Length), Some("123"));
        state.backspace();
        assert_eq!(state.field_text(EditableProperty::Length), Some("12"));
        assert_eq!(state.live_value(EditableProperty::Length), 12.0);
    }

    #[test]
    fn tab_and_shift_tab_cycle_only_the_active_fields() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::WallSegment,
            &[300.0, 45.0, 20.0],
            PlanLengthUnit::Centimeter,
        );
        assert_eq!(state.focused_property(), Some(EditableProperty::Length));
        state.tab(false);
        assert_eq!(state.focused_property(), Some(EditableProperty::Angle));
        state.tab(false);
        assert_eq!(state.focused_property(), Some(EditableProperty::Thickness));
        // Wraps back around to the first field.
        state.tab(false);
        assert_eq!(state.focused_property(), Some(EditableProperty::Length));
        // Shift+Tab wraps backward.
        state.tab(true);
        assert_eq!(state.focused_property(), Some(EditableProperty::Thickness));
    }

    #[test]
    fn tab_reformats_the_field_losing_focus() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::WallSegment,
            &[300.0, 0.0, 20.0],
            PlanLengthUnit::Centimeter,
        );
        assert!(state.type_char('5'));
        assert!(state.type_char('.'));
        assert_eq!(state.field_text(EditableProperty::Length), Some("5."));
        state.tab(false);
        // Blurring reformats the trailing-separator buffer into its canonical display text.
        assert_eq!(state.field_text(EditableProperty::Length), Some("5"));
    }

    // --- Activation / deactivation per mode --------------------------------------------------

    #[test]
    fn activate_wall_start_point_shows_x_y_with_initial_values() {
        let mut state = PlanEditionState::new();
        assert!(!state.is_active());
        state.activate(
            PlanEditionStep::WallStartPoint,
            &[12.0, 34.0],
            PlanLengthUnit::Centimeter,
        );
        assert!(state.is_active());
        assert_eq!(state.step(), Some(PlanEditionStep::WallStartPoint));
        assert_eq!(
            state.properties(),
            vec![EditableProperty::X, EditableProperty::Y]
        );
        assert_eq!(state.focused_property(), Some(EditableProperty::X));
        assert_eq!(state.field_text(EditableProperty::X), Some("12"));
        assert_eq!(state.field_text(EditableProperty::Y), Some("34"));
    }

    #[test]
    fn escape_clears_edition_state_entirely() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::RoomSide,
            &[300.0, 400.0, 90.0],
            PlanLengthUnit::Centimeter,
        );
        assert!(state.type_char('9'));
        state.escape();
        assert!(!state.is_active());
        assert_eq!(state.step(), None);
        assert!(state.properties().is_empty());
        assert_eq!(state.focused_property(), None);
        assert_eq!(state.field_text(EditableProperty::Length), None);
    }

    #[test]
    fn wall_edition_enter_flow_activates_arc_then_returns_to_segment() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::WallStartPoint,
            &[0.0, 0.0],
            PlanLengthUnit::Centimeter,
        );
        let next = wall_next_step(state.step().unwrap(), false);
        state.advance(next, &[300.0, 0.0, 20.0]);
        assert_eq!(state.step(), Some(PlanEditionStep::WallSegment));

        // The user toggles round-wall duplication on and presses Enter: moves to the arc step.
        let next = wall_next_step(state.step().unwrap(), true);
        assert_eq!(next, PlanEditionStep::WallArc);
        state.advance(next, &[180.0]);
        assert_eq!(state.properties(), vec![EditableProperty::ArcExtent]);
        assert_eq!(state.field_text(EditableProperty::ArcExtent), Some("180"));

        // Ending the arc always returns to a plain straight segment.
        let next = wall_next_step(state.step().unwrap(), false);
        assert_eq!(next, PlanEditionStep::WallSegment);
        state.advance(next, &[300.0, 0.0, 20.0]);
        assert_eq!(state.step(), Some(PlanEditionStep::WallSegment));
        assert_eq!(state.focused_property(), Some(EditableProperty::Length));
    }

    #[test]
    fn room_edition_enter_flow_reveals_diagonal_from_second_side_onward() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::RoomStartPoint,
            &[0.0, 0.0],
            PlanLengthUnit::Centimeter,
        );
        let next = room_next_step(state.step().unwrap());
        state.advance(next, &[300.0, 0.0]);
        assert_eq!(state.step(), Some(PlanEditionStep::RoomFirstSide));
        assert_eq!(
            state.properties(),
            vec![EditableProperty::Length, EditableProperty::Angle]
        );

        let next = room_next_step(state.step().unwrap());
        state.advance(next, &[300.0, 424.26, 90.0]);
        assert_eq!(state.step(), Some(PlanEditionStep::RoomSide));
        assert_eq!(
            state.properties(),
            vec![
                EditableProperty::Length,
                EditableProperty::Diagonal,
                EditableProperty::Angle
            ]
        );

        // Later sides always keep the diagonal field.
        let next = room_next_step(state.step().unwrap());
        assert_eq!(next, PlanEditionStep::RoomSide);
    }

    #[test]
    fn dimension_edition_enter_flow_is_linear_and_terminates() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::DimensionStartPoint,
            &[0.0, 0.0],
            PlanLengthUnit::Centimeter,
        );
        let next = dimension_next_step(state.step().unwrap()).unwrap();
        state.advance(next, &[100.0, 0.0]);
        assert_eq!(state.step(), Some(PlanEditionStep::DimensionSegment));

        let next = dimension_next_step(state.step().unwrap()).unwrap();
        state.advance(next, &[0.0]);
        assert_eq!(state.step(), Some(PlanEditionStep::DimensionOffset));
        assert_eq!(state.properties(), vec![EditableProperty::Offset]);

        assert_eq!(dimension_next_step(state.step().unwrap()), None);
        state.deactivate();
        assert!(!state.is_active());
    }

    #[test]
    fn polyline_edition_enter_flow_repeats_the_segment_step() {
        let mut state = PlanEditionState::new();
        state.activate(
            PlanEditionStep::PolylineStartPoint,
            &[0.0, 0.0],
            PlanLengthUnit::Centimeter,
        );
        let next = polyline_next_step(state.step().unwrap());
        state.advance(next, &[300.0, 0.0]);
        assert_eq!(state.step(), Some(PlanEditionStep::PolylineSegment));
        assert_eq!(
            state.properties(),
            vec![EditableProperty::Length, EditableProperty::Angle]
        );
        let next = polyline_next_step(state.step().unwrap());
        assert_eq!(next, PlanEditionStep::PolylineSegment);
    }

    #[test]
    fn label_creation_mode_never_activates_edition() {
        // `LabelCreationState` has no `setToolTipEditedProperties` override in Java: labels are
        // placed by a single click that opens a dialog, never through the tooltip edition flow.
        // Every `PlanEditionStep` therefore belongs to one of the other four modes.
        for step in [
            PlanEditionStep::WallStartPoint,
            PlanEditionStep::WallSegment,
            PlanEditionStep::WallArc,
            PlanEditionStep::RoomStartPoint,
            PlanEditionStep::RoomFirstSide,
            PlanEditionStep::RoomSide,
            PlanEditionStep::DimensionStartPoint,
            PlanEditionStep::DimensionSegment,
            PlanEditionStep::DimensionOffset,
            PlanEditionStep::PolylineStartPoint,
            PlanEditionStep::PolylineSegment,
        ] {
            assert_ne!(step.mode(), PlanCreationMode::Labels);
        }
    }

    // --- Geometry resolvers -------------------------------------------------------------------

    #[test]
    fn editable_angle_degrees_matches_the_existing_read_only_tooltip_helper() {
        let points = [Vec2::ZERO, Vec2::new(100.0, 0.0)];
        assert_eq!(
            editable_angle_degrees(&points, Vec2::new(100.0, 100.0)),
            segment_angle_degrees(&points, Vec2::new(100.0, 100.0))
        );
    }

    #[test]
    fn resolve_length_point_rescales_without_changing_direction() {
        let previous = Vec2::new(0.0, 0.0);
        let current_end = Vec2::new(100.0, 0.0);
        assert_eq!(
            resolve_length_point(previous, current_end, 250.0),
            Vec2::new(250.0, 0.0)
        );
        // A degenerate (zero-length) segment has no direction to preserve: return the point as-is.
        assert_eq!(resolve_length_point(previous, previous, 250.0), previous);
    }

    #[test]
    fn resolve_angle_point_absolute_case_round_trips_with_no_reference() {
        let previous = Vec2::new(0.0, 0.0);
        for current in [
            Vec2::new(0.0, 100.0),
            Vec2::new(100.0, 0.0),
            Vec2::new(0.0, -100.0),
            Vec2::new(-100.0, 0.0),
        ] {
            let points = [previous];
            let angle = editable_angle_degrees(&points, current);
            let length = previous.distance(current);
            let resolved = resolve_angle_point(previous, None, length, angle as f32);
            assert!(
                resolved.distance(current) < 1e-3,
                "expected {current:?}, got {resolved:?} for angle {angle}"
            );
        }
    }

    #[test]
    fn resolve_angle_point_chained_case_round_trips_with_a_reference() {
        let before = Vec2::new(0.0, 0.0);
        let previous = Vec2::new(100.0, 0.0);
        for current in [
            Vec2::new(300.0, 0.0),   // straight continuation
            Vec2::new(100.0, 100.0), // turn
            Vec2::new(100.0, -50.0), // turn the other way
            Vec2::new(0.0, 0.0),     // full reversal back onto `before`
        ] {
            let points = [before, previous];
            let angle = editable_angle_degrees(&points, current);
            let length = previous.distance(current);
            let resolved = resolve_angle_point(previous, Some(before), length, angle as f32);
            assert!(
                resolved.distance(current) < 1e-2,
                "expected {current:?}, got {resolved:?} for angle {angle}"
            );
        }
    }

    #[test]
    fn resolve_angle_point_falls_back_to_absolute_when_reference_coincides_with_previous() {
        let previous = Vec2::new(10.0, 10.0);
        let resolved = resolve_angle_point(previous, Some(previous), 100.0, 0.0);
        assert_eq!(resolved, previous + Vec2::new(100.0, 0.0));
    }

    #[test]
    fn resolve_diagonal_point_completes_a_square_room() {
        let reference = Vec2::new(100.0, 0.0);
        let previous = Vec2::new(100.0, 100.0);
        let current = Vec2::new(0.0, 100.0);
        let diagonal = reference.distance(current);
        let resolved = resolve_diagonal_point(reference, previous, current, diagonal).unwrap();
        assert!(
            resolved.distance(current) < 1e-2,
            "expected {current:?}, got {resolved:?}"
        );
    }

    #[test]
    fn resolve_diagonal_point_rejects_out_of_range_values() {
        let reference = Vec2::new(100.0, 0.0);
        let previous = Vec2::new(100.0, 100.0);
        let current = Vec2::new(0.0, 100.0);
        let side_length = previous.distance(current);
        let previous_side_length = reference.distance(previous);
        assert!(resolve_diagonal_point(reference, previous, current, side_length - 1.0).is_none());
        assert!(
            resolve_diagonal_point(
                reference,
                previous,
                current,
                side_length + previous_side_length + 1.0
            )
            .is_none()
        );
    }

    #[test]
    fn resolve_diagonal_point_rejects_degenerate_sides() {
        let reference = Vec2::new(100.0, 0.0);
        let previous = Vec2::new(100.0, 100.0);
        assert!(resolve_diagonal_point(reference, previous, previous, 50.0).is_none());
        assert!(resolve_diagonal_point(previous, previous, Vec2::new(0.0, 100.0), 50.0).is_none());
    }
}
