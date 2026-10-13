//! Adapter between renderer-owned Java handle geometry and command mutations.

use eframe::egui::CursorIcon;
use sh3d_command::{
    PlanEditController, PlanEditControllerError, PlanHandleDrag, PlanHandleOperationKind,
    PlanHandleSession, PlanHandleTargetKind, PlanMoveSession, PlanSnap, PlanSnappingOptions,
    PlanTextTarget,
};
use sh3d_core::{DimensionLine, Home, ObjectId, Wall};
use sh3d_render::{
    PlanHandle, PlanHandleKind, PlanItemKind, PlanTextHandleTarget, PlanTransform, PlanViewport,
};
use sh3d_undo::ContextUndoHistory;

pub(crate) struct ActivePlanHandleDrag {
    session: PlanHandleSession,
    transform: PlanTransform,
    target_kind: PlanHandleTargetKind,
    target_id: sh3d_core::ObjectId,
    operation: PlanHandleOperationKind,
    point_index: Option<usize>,
}

pub(crate) struct ActivePlanMoveDrag {
    session: PlanMoveSession,
    transform: PlanTransform,
    old_selection: Vec<ObjectId>,
}

impl ActivePlanHandleDrag {
    pub(crate) fn begin(
        home: &Home,
        handle: &PlanHandle,
        pointer_cm: glam::Vec2,
        transform: PlanTransform,
        options: PlanSnappingOptions,
    ) -> Result<Self, PlanEditControllerError> {
        let target_kind = target_kind(handle.source.kind);
        let operation_kind = operation_kind(handle.kind);
        let operation = PlanHandleDrag {
            target_kind,
            target_id: handle.source.id.clone(),
            operation: operation_kind,
            point_index: handle.point_index,
            text_target: text_target(handle),
            handle_position_cm: handle.position_cm,
            start_pointer_cm: pointer_cm,
            current_pointer_cm: pointer_cm,
            pixels_per_centimeter: transform.pixels_per_centimeter,
            magnetism_enabled: options.magnetism_enabled(),
            alignment_activated: options.alignment_activated,
        };
        Ok(Self {
            session: PlanEditController::begin_handle_drag_with_snapping(home, operation, options)?,
            transform,
            target_kind,
            target_id: handle.source.id.clone(),
            operation: operation_kind,
            point_index: handle.point_index,
        })
    }

    pub(crate) fn set_snapping_options(&mut self, options: PlanSnappingOptions) {
        self.session.set_snapping_options(options);
    }

    pub(crate) fn screen_to_model(&self, pointer: eframe::egui::Pos2) -> glam::Vec2 {
        self.transform
            .screen_to_model(glam::Vec2::new(pointer.x, pointer.y))
    }

    pub(crate) fn preview(
        &mut self,
        home: &mut Home,
        pointer_cm: glam::Vec2,
    ) -> Result<bool, PlanEditControllerError> {
        self.session.update(home, pointer_cm)
    }

    pub(crate) fn commit(
        self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        pointer_cm: glam::Vec2,
    ) -> Result<bool, PlanEditControllerError> {
        self.session.commit(home, history, pointer_cm)
    }

    pub(crate) fn cancel(self, home: &mut Home) {
        self.session.cancel(home);
    }

    pub(crate) fn snap_feedback(&self) -> Option<&PlanSnap> {
        self.session.snap_feedback()
    }

    pub(crate) fn target_kind(&self) -> PlanHandleTargetKind {
        self.target_kind
    }

    pub(crate) fn target_id(&self) -> &sh3d_core::ObjectId {
        &self.target_id
    }

    pub(crate) fn operation(&self) -> PlanHandleOperationKind {
        self.operation
    }

    pub(crate) fn point_index(&self) -> Option<usize> {
        self.point_index
    }
}

impl ActivePlanMoveDrag {
    pub(crate) fn begin(
        home: &Home,
        pointer_cm: glam::Vec2,
        transform: PlanTransform,
        options: PlanSnappingOptions,
    ) -> Result<Self, PlanEditControllerError> {
        Ok(Self {
            session: PlanEditController::begin_move_with_snapping(home, pointer_cm, options)?,
            transform,
            old_selection: home.selected_item_ids().to_vec(),
        })
    }

    pub(crate) fn screen_to_model(&self, pointer: eframe::egui::Pos2) -> glam::Vec2 {
        self.transform
            .screen_to_model(glam::Vec2::new(pointer.x, pointer.y))
    }

    pub(crate) fn set_snapping_options(&mut self, options: PlanSnappingOptions) {
        self.session.set_snapping_options(options);
    }

    /// Forwards the live Ctrl (Windows/Linux) / Alt (macOS) duplication
    /// modifier state to the session; takes effect on the next `preview` or
    /// `commit` call, matching `SelectionMoveState.setDuplicationActivated`.
    pub(crate) fn set_duplication_requested(&mut self, duplication_requested: bool) {
        self.session
            .set_duplication_requested(duplication_requested);
    }

    /// Whether the last `preview`/`commit` call actually duplicated the
    /// selection, for cursor feedback (`PlanView.CursorType.DUPLICATION`).
    pub(crate) fn is_duplicating(&self) -> bool {
        self.session.is_duplicating()
    }

    pub(crate) fn mouse_moved(&self) -> bool {
        self.session.mouse_moved()
    }

    pub(crate) fn set_old_selection(&mut self, old_selection: Vec<ObjectId>) {
        self.old_selection = old_selection;
    }

    pub(crate) fn old_selection(&self) -> &[ObjectId] {
        &self.old_selection
    }

    pub(crate) fn preview(
        &mut self,
        home: &mut Home,
        pointer_cm: glam::Vec2,
    ) -> Result<usize, PlanEditControllerError> {
        self.session.update(home, pointer_cm)
    }

    pub(crate) fn commit(
        self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        pointer_cm: glam::Vec2,
    ) -> Result<(usize, Option<PlanSnap>), PlanEditControllerError> {
        self.session.commit(home, history, pointer_cm)
    }

    pub(crate) fn cancel(self, home: &mut Home) {
        self.session.cancel(home);
    }

    pub(crate) fn snap_feedback(&self) -> Option<&PlanSnap> {
        self.session.snap_feedback()
    }
}

pub(crate) fn cursor_for_handle(handle: &PlanHandle) -> CursorIcon {
    match handle.kind {
        PlanHandleKind::Rotate
        | PlanHandleKind::RotateText
        | PlanHandleKind::RotatePitch
        | PlanHandleKind::RotateRoll => CursorIcon::Crosshair,
        PlanHandleKind::Elevate | PlanHandleKind::ResizeHeight | PlanHandleKind::ArcExtent => {
            CursorIcon::ResizeVertical
        }
        PlanHandleKind::ChangePower => CursorIcon::ResizeHorizontal,
        PlanHandleKind::MoveText => CursorIcon::Move,
        PlanHandleKind::Resize => resize_cursor(handle.angle_radians),
    }
}

fn resize_cursor(angle: f32) -> CursorIcon {
    let direction = glam::Vec2::from_angle(angle);
    let x = direction.x.abs();
    let y = direction.y.abs();
    if x > y * 2.0 {
        CursorIcon::ResizeHorizontal
    } else if y > x * 2.0 {
        CursorIcon::ResizeVertical
    } else if direction.x * direction.y >= 0.0 {
        CursorIcon::ResizeNwSe
    } else {
        CursorIcon::ResizeNeSw
    }
}

fn target_kind(kind: PlanItemKind) -> PlanHandleTargetKind {
    match kind {
        PlanItemKind::Furniture => PlanHandleTargetKind::Furniture,
        PlanItemKind::Wall => PlanHandleTargetKind::Wall,
        PlanItemKind::Room => PlanHandleTargetKind::Room,
        PlanItemKind::Polyline => PlanHandleTargetKind::Polyline,
        PlanItemKind::DimensionLine => PlanHandleTargetKind::DimensionLine,
        PlanItemKind::Label => PlanHandleTargetKind::Label,
        PlanItemKind::Compass => PlanHandleTargetKind::Compass,
        PlanItemKind::TerrainControl
        | PlanItemKind::TerrainSurveyPoint
        | PlanItemKind::TerrainSurveyContour
        | PlanItemKind::TerrainSurveyBreakline
        | PlanItemKind::TerrainSurveyRegion
        | PlanItemKind::TerrainSurveyStep
        | PlanItemKind::TerrainReferenceLine
        | PlanItemKind::TerrainSketchPoint
        | PlanItemKind::TerrainSketchLink
        | PlanItemKind::SectionMarker => {
            unreachable!("terrain plan handles use TerrainController gestures")
        }
    }
}

fn operation_kind(kind: PlanHandleKind) -> PlanHandleOperationKind {
    match kind {
        PlanHandleKind::Rotate => PlanHandleOperationKind::Rotate,
        PlanHandleKind::Elevate => PlanHandleOperationKind::Elevate,
        PlanHandleKind::Resize => PlanHandleOperationKind::Resize,
        PlanHandleKind::ResizeHeight => PlanHandleOperationKind::ResizeHeight,
        PlanHandleKind::ArcExtent => PlanHandleOperationKind::ArcExtent,
        PlanHandleKind::MoveText => PlanHandleOperationKind::MoveText,
        PlanHandleKind::RotateText => PlanHandleOperationKind::RotateText,
        PlanHandleKind::ChangePower => PlanHandleOperationKind::ChangePower,
        PlanHandleKind::RotatePitch => PlanHandleOperationKind::RotatePitch,
        PlanHandleKind::RotateRoll => PlanHandleOperationKind::RotateRoll,
    }
}

fn text_target(handle: &PlanHandle) -> Option<PlanTextTarget> {
    if handle.source.kind != PlanItemKind::Room
        || !matches!(
            handle.kind,
            PlanHandleKind::MoveText | PlanHandleKind::RotateText
        )
    {
        return None;
    }
    match handle.text_target {
        Some(PlanTextHandleTarget::Name) => Some(PlanTextTarget::Name),
        Some(PlanTextHandleTarget::Area) => Some(PlanTextTarget::Area),
        None => None,
    }
}

/// Java `WallResizeState.getDimensionLinesAlongWall`, using the joined wall
/// outline so inside and outside lengths include endpoint miters.
pub(crate) fn wall_side_dimension_lines(
    home: &Home,
    wall: &Wall,
    viewport: PlanViewport,
) -> Vec<DimensionLine> {
    if wall.arc_extent.unwrap_or_default().abs() > f32::EPSILON {
        return Vec::new();
    }
    let points = home.wall_plan_points(wall);
    if points.len() < 4 {
        return Vec::new();
    }
    let side_indexes = [
        (0, points.len() / 2 - 1, "wall-left-side"),
        (points.len() / 2, points.len() - 1, "wall-right-side"),
    ];
    let offset = -20.0 / viewport.pixels_per_centimeter.max(f32::EPSILON);
    let mut lines = side_indexes
        .into_iter()
        .filter_map(|(start_index, end_index, suffix)| {
            let start = points[start_index];
            let end = points[end_index];
            (start.distance(end) >= 0.01).then(|| DimensionLine {
                id: ObjectId::from(format!("gesture-feedback-{suffix}")),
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
        })
        .collect::<Vec<_>>();
    if lines.len() == 2 {
        let lengths = lines
            .iter()
            .map(|line| {
                let start = glam::Vec2::new(line.x_start, line.y_start);
                let end = glam::Vec2::new(line.x_end, line.y_end);
                start.distance(end)
            })
            .collect::<Vec<_>>();
        if (lengths[0] - lengths[1]).abs() < 0.01 {
            lines.pop();
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::HomePieceOfFurniture;
    use sh3d_render::{HandleHitShape, ModelRect, PlanLayer, PrimitiveSource};
    use std::collections::BTreeMap;

    fn handle(kind: PlanHandleKind, angle: f32) -> PlanHandle {
        PlanHandle {
            source: PrimitiveSource {
                kind: PlanItemKind::Furniture,
                id: "piece".into(),
            },
            kind,
            text_target: None,
            point_index: None,
            position_cm: glam::Vec2::ZERO,
            angle_radians: angle,
            hit_radius_cm: 5.0,
            hit_shape: HandleHitShape::Circle,
            layer: PlanLayer::FurnitureSelection,
        }
    }

    #[test]
    fn java_cursor_semantics_map_to_available_egui_shapes() {
        assert_eq!(
            cursor_for_handle(&handle(PlanHandleKind::Rotate, 0.0)),
            CursorIcon::Crosshair
        );
        assert_eq!(
            cursor_for_handle(&handle(PlanHandleKind::Elevate, 0.0)),
            CursorIcon::ResizeVertical
        );
        assert_eq!(
            cursor_for_handle(&handle(PlanHandleKind::Resize, 0.0)),
            CursorIcon::ResizeHorizontal
        );
        assert_eq!(
            cursor_for_handle(&handle(PlanHandleKind::Resize, std::f32::consts::FRAC_PI_4,)),
            CursorIcon::ResizeNwSe
        );
    }

    #[test]
    fn active_drag_previews_commits_once_and_cancel_restores_press_state() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("piece", "Piece", 100.0, 50.0, 75.0);
        piece.x = 100.0;
        piece.y = 100.0;
        let position = piece.points()[2];
        home.furniture.push(piece);
        home.set_selected_items(vec!["piece".into()]);
        let resize = PlanHandle {
            position_cm: position,
            point_index: Some(2),
            ..handle(PlanHandleKind::Resize, std::f32::consts::FRAC_PI_4)
        };
        let transform = PlanTransform::new(glam::Vec2::ZERO, 1.0);
        let mut active = ActivePlanHandleDrag::begin(
            &home,
            &resize,
            position,
            transform,
            PlanSnappingOptions {
                preference_enabled: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!active.preview(&mut home, position).unwrap());
        let moved = position + glam::Vec2::new(20.0, 10.0);
        assert!(active.preview(&mut home, moved).unwrap());
        assert!((home.furniture[0].width - 120.0).abs() < 1e-4);
        assert!(!active.preview(&mut home, moved).unwrap());
        active.cancel(&mut home);
        assert_eq!(home.furniture[0].width, 100.0);

        let active = ActivePlanHandleDrag::begin(
            &home,
            &resize,
            position,
            transform,
            PlanSnappingOptions {
                preference_enabled: false,
                ..Default::default()
            },
        )
        .unwrap();
        let mut history = ContextUndoHistory::new();
        assert!(
            active
                .commit(
                    &mut home,
                    &mut history,
                    position + glam::Vec2::new(20.0, 10.0),
                )
                .unwrap()
        );
        assert_eq!(history.past_len(), 1);
        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture[0].width, 100.0);
    }

    #[test]
    fn active_move_drag_applies_live_alignment_and_one_undo_transaction() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("piece", "Piece", 100.0, 50.0, 75.0);
        piece.x = 100.0;
        piece.y = 100.0;
        home.furniture.push(piece);
        home.set_selected_items(vec!["piece".into()]);
        let transform = PlanTransform::new(glam::Vec2::new(10.0, 20.0), 2.0);
        let start = glam::Vec2::new(100.0, 100.0);
        let mut active =
            ActivePlanMoveDrag::begin(&home, start, transform, PlanSnappingOptions::default())
                .unwrap();
        active.set_snapping_options(PlanSnappingOptions {
            alignment_activated: true,
            ..Default::default()
        });
        assert_eq!(
            active.screen_to_model(eframe::egui::Pos2::new(250.0, 220.0)),
            glam::Vec2::new(120.0, 100.0)
        );
        active
            .preview(&mut home, glam::Vec2::new(120.0, 108.0))
            .unwrap();
        assert!((home.furniture[0].x - 120.0).abs() < 1e-4);
        assert!((home.furniture[0].y - 100.0).abs() < 1e-4);

        let mut history = ContextUndoHistory::new();
        let (count, _) = active
            .commit(&mut home, &mut history, glam::Vec2::new(120.0, 108.0))
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(history.past_len(), 1);
        history.undo(&mut home).unwrap();
        assert_eq!((home.furniture[0].x, home.furniture[0].y), (100.0, 100.0));
    }

    fn wall(id: &str, start: glam::Vec2, end: glam::Vec2) -> Wall {
        Wall {
            id: id.into(),
            properties: BTreeMap::new(),
            x_start: start.x,
            y_start: start.y,
            x_end: end.x,
            y_end: end.y,
            thickness: 20.0,
            height: None,
            height_at_end: None,
            arc_extent: None,
            level_id: None,
            wall_at_start_id: None,
            wall_at_end_id: None,
            left_side_color: None,
            left_side_texture: None,
            left_side_shininess: 0.0,
            left_side_baseboard: None,
            right_side_color: None,
            right_side_texture: None,
            right_side_shininess: 0.0,
            right_side_baseboard: None,
            symmetric: true,
            pattern: None,
            top_color: None,
        }
    }

    #[test]
    fn wall_side_dimensions_use_joined_interior_and_exterior_lengths() {
        let mut vertical = wall("vertical", glam::Vec2::ZERO, glam::Vec2::new(0.0, 200.0));
        let mut horizontal = wall(
            "horizontal",
            glam::Vec2::new(0.0, 200.0),
            glam::Vec2::new(200.0, 200.0),
        );
        vertical.wall_at_end_id = Some(horizontal.id.clone());
        horizontal.wall_at_start_id = Some(vertical.id.clone());
        let mut home = Home::default();
        home.walls = vec![vertical, horizontal];
        let viewport = PlanViewport::new(
            ModelRect::new(glam::Vec2::ZERO, glam::Vec2::splat(400.0)),
            1.0,
        );

        let lines = wall_side_dimension_lines(&home, &home.walls[0], viewport);

        assert_eq!(lines.len(), 2);
        let mut lengths = lines
            .iter()
            .map(|line| {
                glam::Vec2::new(line.x_start, line.y_start)
                    .distance(glam::Vec2::new(line.x_end, line.y_end))
            })
            .collect::<Vec<_>>();
        lengths.sort_by(f32::total_cmp);
        assert_eq!(lengths, vec![190.0, 210.0]);
        assert!(lines.iter().all(|line| line.offset == -20.0));
    }

    #[test]
    fn equal_wall_side_dimensions_are_not_duplicated() {
        let mut home = Home::default();
        home.walls
            .push(wall("wall", glam::Vec2::ZERO, glam::Vec2::new(200.0, 0.0)));
        let viewport = PlanViewport::new(
            ModelRect::new(glam::Vec2::ZERO, glam::Vec2::splat(400.0)),
            2.0,
        );

        let lines = wall_side_dimension_lines(&home, &home.walls[0], viewport);

        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].offset, -10.0);
    }
}
