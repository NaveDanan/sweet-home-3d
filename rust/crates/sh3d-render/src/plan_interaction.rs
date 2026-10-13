//! Plan selection overlays, manipulation handles, feedback, and hit regions.
//!
//! Paint ordering and pixel-constant dimensions follow Java
//! `PlanComponent.paintHomeItems`, its outline / indicator methods, and the
//! feedback pass in `paintContent`. Hit priority and margins follow
//! `PlanController.getSelectableItemsAt`.

use glam::Vec2;
use sh3d_core::{DimensionLine, Home, HomePieceOfFurniture, ObjectId, Polyline, Room, Wall};
use std::collections::{HashMap, HashSet};

use crate::plan_display_list::{
    dimension_line_is_viewable, find_level, furniture_is_viewable, furniture_points,
    ground_elevation, label_is_viewable, polyline_points, simple_item_is_viewable,
    wall_is_viewable, wall_polygon,
};
use crate::{
    Color, DrawPrimitive, DrawStyle, LineCap, LineJoin, ModelRect, PlanDisplayList,
    PlanDisplayOptions, PlanItemKind, PlanLayer, PlanViewport, PrimitiveGeometry, PrimitiveSource,
    StrokeStyle, StyleRole,
};

pub const JAVA_SELECTION_MARGIN_PX: f32 = 4.0;
pub const JAVA_INDICATOR_MARGIN_PX: f32 = 5.0;
/// Java `PlanComponent.INDICATOR_STROKE` width.
pub const JAVA_INDICATOR_STROKE_PX: f32 = 1.5;
pub const JAVA_ALIGNMENT_LINE_OFFSET_PX: f32 = 25.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PointerKind {
    #[default]
    Mouse,
    Touch,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanTextHitRegion {
    pub source: PrimitiveSource,
    /// Backend-computed glyph bounds in model space, in winding order.
    pub points_cm: Vec<Vec2>,
}

impl PlanTextHitRegion {
    /// Derives Java `getTextBounds` polygons from the fixed-profile display
    /// list. Callers may still supply toolkit glyph bounds explicitly; this is
    /// the deterministic fallback used when `text_hit_regions` is empty.
    pub fn from_display_list(display: &PlanDisplayList) -> Vec<Self> {
        display
            .primitives()
            .iter()
            .filter_map(|primitive| {
                let source = primitive.source.clone()?;
                let text = primitive.style.text.as_ref()?;
                let PrimitiveGeometry::Text {
                    position_cm,
                    angle_radians,
                    ..
                } = primitive.geometry
                else {
                    return None;
                };
                Some(Self {
                    source,
                    points_cm: text
                        .layout
                        .transformed_bounds(position_cm, angle_radians)
                        .to_vec(),
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PlanHandleKind {
    Rotate,
    Elevate,
    Resize,
    ResizeHeight,
    ArcExtent,
    MoveText,
    RotateText,
    ChangePower,
    RotatePitch,
    RotateRoll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanTextHandleTarget {
    Name,
    Area,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum HandleHitShape {
    Circle,
    Square,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanHandle {
    pub source: PrimitiveSource,
    pub kind: PlanHandleKind,
    pub text_target: Option<PlanTextHandleTarget>,
    pub point_index: Option<usize>,
    pub position_cm: Vec2,
    pub angle_radians: f32,
    pub hit_radius_cm: f32,
    pub hit_shape: HandleHitShape,
    pub layer: PlanLayer,
}

impl PlanHandle {
    pub fn contains(&self, point_cm: Vec2) -> bool {
        let delta = (point_cm - self.position_cm).abs();
        match self.hit_shape {
            HandleHitShape::Circle => delta.length_squared() <= self.hit_radius_cm.powi(2),
            HandleHitShape::Square => {
                delta.x <= self.hit_radius_cm && delta.y <= self.hit_radius_cm
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlignmentGuide {
    pub from_cm: Vec2,
    pub to_cm: Vec2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignmentObjectKind {
    Wall,
    Room,
    Polyline,
    DimensionLine,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AngleFeedback {
    pub center_cm: Vec2,
    pub first_cm: Vec2,
    pub second_cm: Vec2,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanFeedback {
    pub alignment_guides: Vec<AlignmentGuide>,
    pub snap_point_cm: Option<Vec2>,
    pub angle: Option<AngleFeedback>,
    pub selection_rectangle_cm: Option<ModelRect>,
}

impl PlanFeedback {
    /// Computes Java's nearest horizontal / vertical guides for an edit point.
    pub fn java_alignment(
        home: &Home,
        viewport: PlanViewport,
        kind: AlignmentObjectKind,
        aligned_id: Option<&ObjectId>,
        location_cm: Vec2,
        show_point: bool,
    ) -> Self {
        let excluded_points = if kind == AlignmentObjectKind::Wall {
            aligned_id
                .and_then(|id| home.walls.iter().find(|wall| &wall.id == id))
                .map(|wall| {
                    vec![
                        Vec2::new(wall.x_start, wall.y_start),
                        Vec2::new(wall.x_end, wall.y_end),
                    ]
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let guides = java_alignment_guides(
            home,
            viewport,
            kind,
            aligned_id,
            location_cm,
            &[],
            &excluded_points,
        );
        Self {
            alignment_guides: guides,
            snap_point_cm: show_point.then_some(location_cm),
            angle: None,
            selection_rectangle_cm: None,
        }
    }

    /// Computes wall-creation guides including already committed points from
    /// the current gesture. The final committed point is the current wall's
    /// origin and is excluded, matching Java's `alignedWall` filtering.
    pub fn java_wall_creation_alignment(
        home: &Home,
        viewport: PlanViewport,
        committed_points_cm: &[Vec2],
        location_cm: Vec2,
    ) -> Self {
        let prior_points = &committed_points_cm[..committed_points_cm.len().saturating_sub(1)];
        let excluded_origin = committed_points_cm
            .last()
            .map_or(&[][..], std::slice::from_ref);
        Self {
            alignment_guides: java_alignment_guides(
                home,
                viewport,
                AlignmentObjectKind::Wall,
                None,
                location_cm,
                prior_points,
                excluded_origin,
            ),
            snap_point_cm: None,
            angle: None,
            selection_rectangle_cm: None,
        }
    }

    /// Renderer-side adapter for a controller-resolved snapped location.
    /// Callers pass `PlanSnap::point_cm` from `sh3d-command`; keeping this API
    /// expressed in model space avoids a dependency from rendering back to the
    /// command layer while retaining Java's guide and point paint order.
    pub fn java_snapped_point(
        home: &Home,
        viewport: PlanViewport,
        kind: AlignmentObjectKind,
        aligned_id: Option<&ObjectId>,
        location_cm: Vec2,
    ) -> Self {
        Self::java_alignment(home, viewport, kind, aligned_id, location_cm, true)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanInteractionOptions {
    pub selection_color: Color,
    pub selected_outlines_visible: bool,
    pub resize_handles_visible: bool,
    pub pointer_kind: PointerKind,
    pub text_hit_regions: Vec<PlanTextHitRegion>,
    pub feedback: PlanFeedback,
}

impl Default for PlanInteractionOptions {
    fn default() -> Self {
        Self {
            // Java delegates this color to the active platform theme. Keep it
            // explicit and deterministic while allowing callers to override it.
            selection_color: Color(0xFF38_75D6),
            selected_outlines_visible: true,
            resize_handles_visible: true,
            pointer_kind: PointerKind::Mouse,
            text_hit_regions: Vec::new(),
            feedback: PlanFeedback::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanOverlayDisplayList {
    primitives: Vec<DrawPrimitive>,
    handles: Vec<PlanHandle>,
}

impl PlanOverlayDisplayList {
    pub fn from_home(
        home: &Home,
        viewport: PlanViewport,
        display_options: &PlanDisplayOptions,
        interaction: &PlanInteractionOptions,
    ) -> Self {
        let base = PlanDisplayList::from_home(home, viewport, display_options);
        Self::from_base_display_list(home, &base, viewport, interaction)
    }

    pub fn from_base_display_list(
        home: &Home,
        base: &PlanDisplayList,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) -> Self {
        let derived_interaction = interaction.text_hit_regions.is_empty().then(|| {
            let mut derived = interaction.clone();
            derived.text_hit_regions = PlanTextHitRegion::from_display_list(base);
            derived
        });
        let interaction = derived_interaction.as_ref().unwrap_or(interaction);
        let mut list = Self::default();
        if interaction.selected_outlines_visible {
            list.push_selection_outlines(home, base, viewport, interaction);
            list.push_selected_points(home, viewport, interaction);
        }
        if interaction.resize_handles_visible && home.selected_item_ids().len() == 1 {
            list.push_single_selection_handles(home, viewport, interaction);
        }
        list.push_feedback(viewport, interaction);
        list.primitives.sort_by_key(|primitive| primitive.layer);
        list.handles.sort_by_key(|handle| handle.layer);
        debug_assert!(list.is_layer_ordered());
        list
    }

    pub fn primitives(&self) -> &[DrawPrimitive] {
        &self.primitives
    }

    pub fn handles(&self) -> &[PlanHandle] {
        &self.handles
    }

    pub fn handles_at(&self, point_cm: Vec2) -> impl Iterator<Item = &PlanHandle> {
        self.handles
            .iter()
            .rev()
            .filter(move |handle| handle.contains(point_cm))
    }

    /// Stable merge of base and overlay primitives using Java paint layers.
    pub fn merged_primitives<'a>(&'a self, base: &'a PlanDisplayList) -> Vec<&'a DrawPrimitive> {
        self.merged_primitives_iter(base).collect()
    }

    pub fn merged_primitives_iter<'a>(
        &'a self,
        base: &'a PlanDisplayList,
    ) -> impl Iterator<Item = &'a DrawPrimitive> {
        let mut base = base.primitives().iter().peekable();
        let mut overlay = self.primitives.iter().peekable();
        std::iter::from_fn(move || match (base.peek(), overlay.peek()) {
            (Some(base_primitive), Some(overlay_primitive)) => {
                if base_primitive.layer <= overlay_primitive.layer {
                    base.next()
                } else {
                    overlay.next()
                }
            }
            (Some(_), None) => base.next(),
            (None, Some(_)) => overlay.next(),
            (None, None) => None,
        })
    }

    pub fn is_layer_ordered(&self) -> bool {
        self.primitives
            .windows(2)
            .all(|pair| pair[0].layer <= pair[1].layer)
            && self
                .handles
                .windows(2)
                .all(|pair| pair[0].layer <= pair[1].layer)
    }

    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut writer = InteractionWriter::default();
        writer.bytes.extend_from_slice(b"SH3D-PLAN-OVERLAY\0\x01");
        writer.u32(self.primitives.len() as u32);
        for primitive in &self.primitives {
            writer.primitive(primitive);
        }
        writer.u32(self.handles.len() as u32);
        for handle in &self.handles {
            writer.handle(handle);
        }
        writer.bytes
    }

    pub fn canonical_hash64(&self) -> u64 {
        fnv1a(&self.canonical_bytes())
    }

    fn push_selection_outlines(
        &mut self,
        home: &Home,
        base: &PlanDisplayList,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let pixel_cm = 1.0 / viewport.pixels_per_centimeter;
        let outline_color = with_alpha(interaction.selection_color, 128);
        for primitive in base.primitives() {
            let Some(source) = primitive.source.as_ref() else {
                continue;
            };
            if !home.selected_item_ids().contains(&source.id)
                || matches!(primitive.style.role, StyleRole::PolylineArrow)
                || (source.kind == PlanItemKind::Compass
                    && !matches!(primitive.geometry, PrimitiveGeometry::Circle { .. }))
            {
                continue;
            }
            let Some(layer) = selection_layer(source.kind) else {
                continue;
            };
            if matches!(primitive.geometry, PrimitiveGeometry::Text { .. }) {
                if source.kind == PlanItemKind::Label {
                    self.push_text_selection_region(
                        source,
                        layer,
                        interaction,
                        outline_color,
                        pixel_cm,
                    );
                }
                continue;
            }
            let width = match source.kind {
                PlanItemKind::Polyline => primitive
                    .style
                    .stroke
                    .as_ref()
                    .map_or(4.0 * pixel_cm, |stroke| stroke.width_cm + 4.0 * pixel_cm),
                PlanItemKind::DimensionLine => 4.0 * pixel_cm,
                PlanItemKind::Compass => 5.5 * pixel_cm + 1.0,
                _ => 6.0 * pixel_cm,
            };
            self.primitives.push(DrawPrimitive {
                layer,
                source: Some(source.clone()),
                style: shape_style(
                    StyleRole::SelectionOutline,
                    None,
                    Some(round_stroke(outline_color, width)),
                ),
                geometry: primitive.geometry.clone(),
            });
            if matches!(
                source.kind,
                PlanItemKind::Compass
                    | PlanItemKind::Room
                    | PlanItemKind::Wall
                    | PlanItemKind::Furniture
                    | PlanItemKind::DimensionLine
            ) {
                let mut foreground = primitive.clone();
                foreground.layer = layer;
                foreground.style.fill = None;
                foreground.style.raster_fill = None;
                // Java `paintWallsOutline` redraws the selected walls' outline
                // in the foreground colour; the base wall fill has no stroke.
                if source.kind == PlanItemKind::Wall && foreground.style.stroke.is_none() {
                    foreground.style.stroke = Some(StrokeStyle {
                        color: Color::BLACK,
                        width_cm: pixel_cm,
                        cap: LineCap::Butt,
                        join: LineJoin::Miter,
                        dash_pattern_cm: Vec::new(),
                        dash_offset_cm: 0.0,
                    });
                }
                self.primitives.push(foreground);
            }
        }
    }

    fn push_text_selection_region(
        &mut self,
        source: &PrimitiveSource,
        layer: PlanLayer,
        interaction: &PlanInteractionOptions,
        color: Color,
        pixel_cm: f32,
    ) {
        if let Some(bounds) = text_regions(&interaction.text_hit_regions, source).next() {
            self.primitives.push(DrawPrimitive {
                layer,
                source: Some(source.clone()),
                style: shape_style(
                    StyleRole::SelectionOutline,
                    None,
                    Some(round_stroke(color, 4.0 * pixel_cm)),
                ),
                geometry: PrimitiveGeometry::Polygon {
                    points_cm: bounds.to_vec(),
                },
            });
        }
    }

    fn push_single_selection_handles(
        &mut self,
        home: &Home,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let id = &home.selected_item_ids()[0];
        let selected = home
            .selected_level_id
            .as_ref()
            .and_then(|id| find_level(home, id));
        if let Some(piece) = home.furniture.iter().find(|piece| {
            &piece.id == id && piece.visible && furniture_is_viewable(home, piece, selected)
        }) {
            self.push_furniture_handles(piece, viewport, interaction);
        } else if let Some(wall) = home
            .walls
            .iter()
            .find(|wall| &wall.id == id && wall_is_viewable(home, wall, selected))
        {
            self.push_wall_handles(home, wall, viewport, interaction);
        } else if let Some(room) = home.rooms.iter().find(|room| {
            &room.id == id && simple_item_is_viewable(home, room.level_id.as_ref(), selected)
        }) {
            self.push_room_handles(room, viewport, interaction);
        } else if let Some(polyline) = home.polylines.iter().find(|line| {
            &line.id == id && simple_item_is_viewable(home, line.level_id.as_ref(), selected)
        }) {
            self.push_polyline_handles(polyline, viewport, interaction);
        } else if let Some(line) = home
            .dimension_lines
            .iter()
            .find(|line| &line.id == id && dimension_line_is_viewable(home, line, selected))
        {
            self.push_dimension_handles(line, viewport, interaction);
        } else if let Some(label) = home
            .labels
            .iter()
            .find(|label| &label.id == id && label_is_viewable(home, label, selected))
        {
            let source = source(PlanItemKind::Label, &label.id);
            self.push_handle(
                source.clone(),
                PlanHandleKind::MoveText,
                None,
                Vec2::new(label.x, label.y),
                label.angle,
                PlanLayer::LabelSelection,
                viewport,
                interaction,
                HandleHitShape::Square,
            );
            if let Some(bounds) = text_regions(&interaction.text_hit_regions, &source).next() {
                self.push_handle(
                    source.clone(),
                    PlanHandleKind::RotateText,
                    None,
                    midpoint(bounds[0], bounds[1]),
                    label.angle,
                    PlanLayer::LabelSelection,
                    viewport,
                    interaction,
                    HandleHitShape::Square,
                );
                if label.pitch.is_some() {
                    self.push_handle(
                        source.clone(),
                        PlanHandleKind::Elevate,
                        None,
                        midpoint(bounds[2], bounds[3]),
                        label.angle,
                        PlanLayer::LabelSelection,
                        viewport,
                        interaction,
                        HandleHitShape::Circle,
                    );
                }
            }
        } else if &home.compass.id == id && home.compass.visible {
            self.push_compass_handles(home, viewport, interaction);
        }
    }

    fn push_selected_points(
        &mut self,
        home: &Home,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let selected = home
            .selected_level_id
            .as_ref()
            .and_then(|id| find_level(home, id));
        for wall in &home.walls {
            if home.selected_item_ids().contains(&wall.id) && wall_is_viewable(home, wall, selected)
            {
                let source = source(PlanItemKind::Wall, &wall.id);
                self.push_selection_point(
                    source.clone(),
                    Vec2::new(wall.x_start, wall.y_start),
                    PlanLayer::WallSelection,
                    viewport,
                    interaction,
                );
                self.push_selection_point(
                    source,
                    Vec2::new(wall.x_end, wall.y_end),
                    PlanLayer::WallSelection,
                    viewport,
                    interaction,
                );
            }
        }
        for room in &home.rooms {
            if home.selected_item_ids().contains(&room.id)
                && simple_item_is_viewable(home, room.level_id.as_ref(), selected)
            {
                let source = source(PlanItemKind::Room, &room.id);
                for point in &room.points {
                    self.push_selection_point(
                        source.clone(),
                        *point,
                        PlanLayer::RoomSelection,
                        viewport,
                        interaction,
                    );
                }
            }
        }
    }

    fn push_furniture_handles(
        &mut self,
        piece: &HomePieceOfFurniture,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let points = furniture_points(piece);
        let item_source = source(PlanItemKind::Furniture, &piece.id);
        self.push_handle(
            item_source.clone(),
            PlanHandleKind::Rotate,
            Some(0),
            points[0],
            piece.angle,
            PlanLayer::FurnitureSelection,
            viewport,
            interaction,
            HandleHitShape::Circle,
        );
        self.push_handle(
            item_source.clone(),
            PlanHandleKind::Elevate,
            Some(1),
            points[1],
            piece.angle,
            PlanLayer::FurnitureSelection,
            viewport,
            interaction,
            HandleHitShape::Circle,
        );
        let lower_kind = if piece.pitch != 0.0 {
            PlanHandleKind::RotatePitch
        } else if piece.roll != 0.0 {
            PlanHandleKind::RotateRoll
        } else if matches!(piece.kind, sh3d_core::FurnitureKind::Light(_)) {
            PlanHandleKind::ChangePower
        } else {
            PlanHandleKind::ResizeHeight
        };
        if lower_kind != PlanHandleKind::ResizeHeight || piece.resizable {
            self.push_handle(
                item_source.clone(),
                lower_kind,
                Some(3),
                points[3],
                piece.angle,
                PlanLayer::FurnitureSelection,
                viewport,
                interaction,
                HandleHitShape::Circle,
            );
        }
        if piece.resizable {
            self.push_handle(
                item_source,
                PlanHandleKind::Resize,
                Some(2),
                points[2],
                piece.angle,
                PlanLayer::FurnitureSelection,
                viewport,
                interaction,
                HandleHitShape::Circle,
            );
        }
        if piece.name_visible && !piece.name.trim().is_empty() {
            let name_source = source(PlanItemKind::Furniture, &piece.id);
            self.push_handle(
                name_source.clone(),
                PlanHandleKind::MoveText,
                None,
                Vec2::new(piece.x + piece.name_x_offset, piece.y + piece.name_y_offset),
                piece.name_angle,
                PlanLayer::FurnitureSelection,
                viewport,
                interaction,
                HandleHitShape::Square,
            );
            let rotate_bounds = text_regions(&interaction.text_hit_regions, &name_source)
                .next()
                .map(<[Vec2]>::to_vec);
            if let Some(bounds) = rotate_bounds {
                self.push_handle(
                    name_source,
                    PlanHandleKind::RotateText,
                    None,
                    midpoint(bounds[0], bounds[1]),
                    piece.name_angle,
                    PlanLayer::FurnitureSelection,
                    viewport,
                    interaction,
                    HandleHitShape::Square,
                );
            }
        }
    }

    fn push_wall_handles(
        &mut self,
        home: &Home,
        wall: &Wall,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let source = source(PlanItemKind::Wall, &wall.id);
        let start = Vec2::new(wall.x_start, wall.y_start);
        let end = Vec2::new(wall.x_end, wall.y_end);
        let angle = (end - start).to_angle();
        let (start_resize_angle, end_resize_angle) = wall_resize_indicator_angles(wall, angle);
        self.push_handle(
            source.clone(),
            PlanHandleKind::Resize,
            Some(0),
            start,
            start_resize_angle,
            PlanLayer::WallSelection,
            viewport,
            interaction,
            HandleHitShape::Square,
        );
        self.push_handle(
            source.clone(),
            PlanHandleKind::Resize,
            Some(1),
            end,
            end_resize_angle,
            PlanLayer::WallSelection,
            viewport,
            interaction,
            HandleHitShape::Square,
        );
        let polygon = wall_polygon(home, wall);
        let arc_point = wall_side_midpoint(&polygon).unwrap_or_else(|| midpoint(start, end));
        self.push_handle(
            source,
            PlanHandleKind::ArcExtent,
            None,
            arc_point,
            angle + std::f32::consts::PI,
            PlanLayer::WallSelection,
            viewport,
            interaction,
            HandleHitShape::Square,
        );
    }

    fn push_room_handles(
        &mut self,
        room: &Room,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let source = source(PlanItemKind::Room, &room.id);
        for (index, point) in room.points.iter().copied().enumerate() {
            self.push_handle(
                source.clone(),
                PlanHandleKind::Resize,
                Some(index),
                point,
                vertex_outward_angle(&room.points, index),
                PlanLayer::RoomSelection,
                viewport,
                interaction,
                HandleHitShape::Square,
            );
        }
        if let Some(center) = polygon_bounds_center(&room.points) {
            let mut laid_out_text = text_regions(&interaction.text_hit_regions, &source);
            if room
                .name
                .as_ref()
                .is_some_and(|name| !name.trim().is_empty())
            {
                self.push_text_handle(
                    source.clone(),
                    PlanHandleKind::MoveText,
                    PlanTextHandleTarget::Name,
                    center + Vec2::new(room.name_x_offset, room.name_y_offset),
                    room.name_angle,
                    PlanLayer::RoomSelection,
                    viewport,
                    interaction,
                    HandleHitShape::Square,
                );
                if let Some(bounds) = laid_out_text.next() {
                    self.push_text_handle(
                        source.clone(),
                        PlanHandleKind::RotateText,
                        PlanTextHandleTarget::Name,
                        midpoint(bounds[0], bounds[1]),
                        room.name_angle,
                        PlanLayer::RoomSelection,
                        viewport,
                        interaction,
                        HandleHitShape::Square,
                    );
                }
            }
            if room.area_visible && polygon_area(&room.points) > 0.01 {
                self.push_text_handle(
                    source.clone(),
                    PlanHandleKind::MoveText,
                    PlanTextHandleTarget::Area,
                    center + Vec2::new(room.area_x_offset, room.area_y_offset),
                    room.area_angle,
                    PlanLayer::RoomSelection,
                    viewport,
                    interaction,
                    HandleHitShape::Square,
                );
                if let Some(bounds) = laid_out_text.next() {
                    self.push_text_handle(
                        source.clone(),
                        PlanHandleKind::RotateText,
                        PlanTextHandleTarget::Area,
                        midpoint(bounds[0], bounds[1]),
                        room.area_angle,
                        PlanLayer::RoomSelection,
                        viewport,
                        interaction,
                        HandleHitShape::Square,
                    );
                }
            }
        }
    }

    fn push_polyline_handles(
        &mut self,
        polyline: &Polyline,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let source = source(PlanItemKind::Polyline, &polyline.id);
        for (index, point) in polyline.points.iter().copied().enumerate() {
            self.push_handle(
                source.clone(),
                PlanHandleKind::Resize,
                Some(index),
                point,
                vertex_outward_angle(&polyline.points, index),
                PlanLayer::PolylineSelection,
                viewport,
                interaction,
                HandleHitShape::Square,
            );
        }
    }

    fn push_dimension_handles(
        &mut self,
        line: &DimensionLine,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let source = source(PlanItemKind::DimensionLine, &line.id);
        let (start, end, middle, angle) = dimension_points(line);
        self.push_handle(
            source.clone(),
            PlanHandleKind::Resize,
            Some(0),
            start,
            angle + std::f32::consts::PI,
            PlanLayer::DimensionSelection,
            viewport,
            interaction,
            HandleHitShape::Square,
        );
        if line.elevation_start == line.elevation_end {
            self.push_handle(
                source.clone(),
                PlanHandleKind::Resize,
                Some(1),
                end,
                angle,
                PlanLayer::DimensionSelection,
                viewport,
                interaction,
                HandleHitShape::Square,
            );
        }
        self.push_handle(
            source.clone(),
            PlanHandleKind::Resize,
            None,
            middle,
            angle,
            PlanLayer::DimensionSelection,
            viewport,
            interaction,
            HandleHitShape::Square,
        );
        if line.elevation_start != line.elevation_end {
            if line.x_start == line.x_end && line.y_start == line.y_end {
                self.push_handle(
                    source.clone(),
                    PlanHandleKind::Rotate,
                    None,
                    end,
                    angle,
                    PlanLayer::DimensionSelection,
                    viewport,
                    interaction,
                    HandleHitShape::Circle,
                );
            }
            self.push_handle(
                source.clone(),
                PlanHandleKind::Elevate,
                None,
                start,
                angle,
                PlanLayer::DimensionSelection,
                viewport,
                interaction,
                HandleHitShape::Circle,
            );
            self.push_handle(
                source,
                PlanHandleKind::ResizeHeight,
                None,
                end,
                angle,
                PlanLayer::DimensionSelection,
                viewport,
                interaction,
                HandleHitShape::Circle,
            );
        }
    }

    fn push_compass_handles(
        &mut self,
        home: &Home,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let compass = &home.compass;
        let points = rotated_square(
            Vec2::new(compass.x, compass.y),
            compass.diameter,
            compass.north_direction,
        );
        let source = source(PlanItemKind::Compass, &compass.id);
        self.push_handle(
            source.clone(),
            PlanHandleKind::Rotate,
            None,
            midpoint(points[2], points[3]),
            compass.north_direction,
            PlanLayer::CompassSelection,
            viewport,
            interaction,
            HandleHitShape::Circle,
        );
        self.push_handle(
            source,
            PlanHandleKind::Resize,
            None,
            midpoint(points[1], points[2]),
            compass.north_direction,
            PlanLayer::CompassSelection,
            viewport,
            interaction,
            HandleHitShape::Circle,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_handle(
        &mut self,
        source: PrimitiveSource,
        kind: PlanHandleKind,
        point_index: Option<usize>,
        position_cm: Vec2,
        angle_radians: f32,
        layer: PlanLayer,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
        hit_shape: HandleHitShape,
    ) {
        self.push_handle_with_text_target(
            source,
            kind,
            None,
            point_index,
            position_cm,
            angle_radians,
            layer,
            viewport,
            interaction,
            hit_shape,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_text_handle(
        &mut self,
        source: PrimitiveSource,
        kind: PlanHandleKind,
        text_target: PlanTextHandleTarget,
        position_cm: Vec2,
        angle_radians: f32,
        layer: PlanLayer,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
        hit_shape: HandleHitShape,
    ) {
        self.push_handle_with_text_target(
            source,
            kind,
            Some(text_target),
            None,
            position_cm,
            angle_radians,
            layer,
            viewport,
            interaction,
            hit_shape,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_handle_with_text_target(
        &mut self,
        source: PrimitiveSource,
        kind: PlanHandleKind,
        text_target: Option<PlanTextHandleTarget>,
        point_index: Option<usize>,
        position_cm: Vec2,
        angle_radians: f32,
        layer: PlanLayer,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
        hit_shape: HandleHitShape,
    ) {
        let pixel_cm = 1.0 / viewport.pixels_per_centimeter;
        let hit_radius_cm = JAVA_INDICATOR_MARGIN_PX
            * if interaction.pointer_kind == PointerKind::Touch {
                2.0
            } else {
                1.0
            }
            * pixel_cm;
        let handle = PlanHandle {
            source: source.clone(),
            kind,
            text_target,
            point_index,
            position_cm,
            angle_radians,
            hit_radius_cm,
            hit_shape,
            layer,
        };
        self.push_handle_visual(&handle, interaction.selection_color, pixel_cm);
        self.handles.push(handle);
    }

    fn push_handle_visual(&mut self, handle: &PlanHandle, color: Color, pixel_cm: f32) {
        if handle.source.kind == PlanItemKind::Wall
            && let Some(shapes) = wall_indicator_shapes(handle, pixel_cm)
        {
            let style = shape_style(
                handle_role(handle.kind),
                None,
                Some(round_stroke(color, JAVA_INDICATOR_STROKE_PX * pixel_cm)),
            );
            for shape in shapes {
                self.primitives.push(DrawPrimitive {
                    layer: handle.layer,
                    source: Some(handle.source.clone()),
                    style: style.clone(),
                    geometry: shape,
                });
            }
            return;
        }
        if handle.source.kind == PlanItemKind::Furniture
            && handle.point_index.is_some()
            && let Some(shapes) = furniture_indicator_shapes(handle, pixel_cm)
        {
            let style = shape_style(
                handle_role(handle.kind),
                None,
                Some(round_stroke(color, JAVA_INDICATOR_STROKE_PX * pixel_cm)),
            );
            for shape in shapes {
                self.primitives.push(DrawPrimitive {
                    layer: handle.layer,
                    source: Some(handle.source.clone()),
                    style: style.clone(),
                    geometry: shape,
                });
            }
            return;
        }
        let role = handle_role(handle.kind);
        self.primitives.push(DrawPrimitive {
            layer: handle.layer,
            source: Some(handle.source.clone()),
            style: shape_style(role, None, Some(round_stroke(color, 1.5 * pixel_cm))),
            geometry: PrimitiveGeometry::Circle {
                center_cm: handle.position_cm,
                radius_cm: 1.5 * pixel_cm,
            },
        });
        let direction = Vec2::from_angle(handle.angle_radians);
        self.primitives.push(DrawPrimitive {
            layer: handle.layer,
            source: Some(handle.source.clone()),
            style: shape_style(role, None, Some(round_stroke(color, 1.5 * pixel_cm))),
            geometry: PrimitiveGeometry::Line {
                from_cm: handle.position_cm + direction * 4.0 * pixel_cm,
                to_cm: handle.position_cm + direction * 10.0 * pixel_cm,
            },
        });
    }

    fn push_selection_point(
        &mut self,
        source: PrimitiveSource,
        point: Vec2,
        layer: PlanLayer,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) {
        let pixel_cm = 1.0 / viewport.pixels_per_centimeter;
        self.primitives.push(DrawPrimitive {
            layer,
            source: Some(source),
            style: shape_style(
                StyleRole::SelectionPoint,
                Some(interaction.selection_color),
                None,
            ),
            geometry: PrimitiveGeometry::Circle {
                center_cm: point,
                radius_cm: 3.0 * pixel_cm,
            },
        });
    }

    fn push_feedback(&mut self, viewport: PlanViewport, interaction: &PlanInteractionOptions) {
        let pixel_cm = 1.0 / viewport.pixels_per_centimeter;
        let feedback_stroke = StrokeStyle {
            color: interaction.selection_color,
            width_cm: pixel_cm,
            cap: LineCap::Square,
            join: LineJoin::Bevel,
            dash_pattern_cm: [20.0, 5.0, 5.0, 5.0].map(|value| value * pixel_cm).to_vec(),
            dash_offset_cm: 4.0 * pixel_cm,
        };
        for guide in &interaction.feedback.alignment_guides {
            self.primitives.push(DrawPrimitive {
                layer: PlanLayer::AlignmentFeedback,
                source: None,
                style: shape_style(
                    StyleRole::AlignmentFeedback,
                    None,
                    Some(feedback_stroke.clone()),
                ),
                geometry: PrimitiveGeometry::Polyline {
                    points_cm: vec![guide.from_cm, guide.to_cm],
                    closed: false,
                },
            });
        }
        if let Some(point) = interaction.feedback.snap_point_cm {
            let radius = 12.0 * pixel_cm;
            let selection_rgb = interaction.selection_color.0 & 0x00FF_FFFF;
            let darken = |component: u32| component * 13 / 20;
            let outline_color = Color(
                0xFF00_0000
                    | (darken((selection_rgb >> 16) & 0xFF) << 16)
                    | (darken((selection_rgb >> 8) & 0xFF) << 8)
                    | darken(selection_rgb & 0xFF),
            );
            let style = shape_style(
                StyleRole::SnapPointFeedback,
                Some(Color(0xFF00_0000 | selection_rgb)),
                Some(round_stroke(outline_color, 1.5 * pixel_cm)),
            );
            self.primitives.push(DrawPrimitive {
                layer: PlanLayer::AlignmentFeedback,
                source: None,
                style: style.clone(),
                geometry: PrimitiveGeometry::Circle {
                    center_cm: point,
                    radius_cm: radius,
                },
            });
            self.primitives.push(DrawPrimitive {
                layer: PlanLayer::AlignmentFeedback,
                source: None,
                style: style.clone(),
                geometry: PrimitiveGeometry::Line {
                    from_cm: point - Vec2::Y * radius,
                    to_cm: point + Vec2::Y * radius,
                },
            });
            self.primitives.push(DrawPrimitive {
                layer: PlanLayer::AlignmentFeedback,
                source: None,
                style,
                geometry: PrimitiveGeometry::Line {
                    from_cm: point - Vec2::X * radius,
                    to_cm: point + Vec2::X * radius,
                },
            });
        }
        if let Some(angle) = interaction.feedback.angle {
            self.push_angle_feedback(angle, pixel_cm, interaction.selection_color);
        }
        if let Some(rectangle) = interaction.feedback.selection_rectangle_cm {
            self.primitives.push(DrawPrimitive {
                layer: PlanLayer::SelectionRectangle,
                source: None,
                style: shape_style(
                    StyleRole::SelectionRectangle,
                    Some(with_alpha(interaction.selection_color, 32)),
                    Some(round_stroke(interaction.selection_color, pixel_cm)),
                ),
                geometry: PrimitiveGeometry::Polygon {
                    points_cm: rect_points(rectangle).to_vec(),
                },
            });
        }
    }

    fn push_angle_feedback(&mut self, angle: AngleFeedback, pixel_cm: f32, color: Color) {
        if angle.first_cm == angle.center_cm || angle.second_cm == angle.center_cm {
            return;
        }
        let first = java_angle(angle.center_cm, angle.first_cm);
        let second = java_angle(angle.center_cm, angle.second_cm);
        let extent = if first > second {
            std::f32::consts::TAU + second - first
        } else {
            second - first
        };
        let radius = 20.0 * pixel_cm;
        let steps = 24usize;
        let points = (0..=steps)
            .map(|index| {
                let theta = first + extent * index as f32 / steps as f32;
                angle.center_cm + Vec2::new(theta.cos(), -theta.sin()) * radius
            })
            .collect();
        let style = shape_style(
            StyleRole::AngleFeedback,
            None,
            Some(round_stroke(color, pixel_cm)),
        );
        self.primitives.push(DrawPrimitive {
            layer: PlanLayer::AngleFeedback,
            source: None,
            style: style.clone(),
            geometry: PrimitiveGeometry::Polyline {
                points_cm: points,
                closed: false,
            },
        });
        let outer = radius + 5.0 * pixel_cm;
        for theta in [first, first + extent] {
            self.primitives.push(DrawPrimitive {
                layer: PlanLayer::AngleFeedback,
                source: None,
                style: style.clone(),
                geometry: PrimitiveGeometry::Line {
                    from_cm: angle.center_cm,
                    to_cm: angle.center_cm + Vec2::new(theta.cos(), -theta.sin()) * outer,
                },
            });
        }
    }
}

// Hit testing is defined below independently of a graphics backend.

#[derive(Debug, Clone, PartialEq)]
enum HitGeometry {
    Polygon(Vec<Vec2>),
    TextPolygon(Vec<Vec2>),
    Path {
        points: Vec<Vec2>,
        closed: bool,
        width_cm: f32,
    },
    Segments(Vec<(Vec2, Vec2)>),
    Circle {
        center: Vec2,
        radius: f32,
    },
    Point(Vec2),
}

#[derive(Debug, Clone, PartialEq)]
struct HitItem {
    source: PrimitiveSource,
    geometry: Vec<HitGeometry>,
    ground_elevation: f32,
    ceiling_visible: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanHitTestIndex {
    pixels_per_centimeter: f32,
    pointer_kind: PointerKind,
    items: Vec<HitItem>,
    rectangle_order: Vec<PrimitiveSource>,
    rectangle_item_indices: Vec<usize>,
}

/// The two mouse-down outcomes of Java `PlanController.SelectionState.pressMouse`
/// once every resize/rotation/elevation handle has been ruled out: either the
/// press starts moving the current selection (`SelectionMoveState`), or it
/// starts a marquee (`RectangleSelectionState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressSelectionKind {
    /// Java `SelectionMoveState`: a selectable item is under a non-touch
    /// pointer and shift isn't held, or the pointer is a touch pointer at all
    /// (Java always starts touch presses in the move state and only switches
    /// to panning later if the touched item wasn't already selected).
    Move,
    /// Java `RectangleSelectionState`: shift is held, or nothing selectable
    /// is under a non-touch pointer.
    Rectangle,
}

impl PlanHitTestIndex {
    pub fn from_home(
        home: &Home,
        viewport: PlanViewport,
        display_options: &PlanDisplayOptions,
        interaction: &PlanInteractionOptions,
    ) -> Self {
        let base = PlanDisplayList::from_home(home, viewport, display_options);
        Self::from_base_display_list(home, &base, viewport, interaction)
    }

    pub fn from_base_display_list(
        home: &Home,
        base: &PlanDisplayList,
        viewport: PlanViewport,
        interaction: &PlanInteractionOptions,
    ) -> Self {
        let derived_text_hit_regions;
        let text_hit_regions = if interaction.text_hit_regions.is_empty() {
            derived_text_hit_regions = PlanTextHitRegion::from_display_list(base);
            &derived_text_hit_regions
        } else {
            &interaction.text_hit_regions
        };
        let mut text_regions_by_source =
            HashMap::<(PlanItemKind, &ObjectId), Vec<&[Vec2]>>::with_capacity(
                text_hit_regions.len(),
            );
        for region in text_hit_regions {
            if region.points_cm.len() >= 3 {
                text_regions_by_source
                    .entry((region.source.kind, &region.source.id))
                    .or_default()
                    .push(&region.points_cm);
            }
        }
        let mut items = Vec::new();
        let selected = home
            .selected_level_id
            .as_ref()
            .and_then(|id| find_level(home, id));
        let base_plan_locked = home.base_plan_locked;

        for label in &home.labels {
            let source = source(PlanItemKind::Label, &label.id);
            if !base_plan_locked && label_is_viewable(home, label, selected) {
                let mut geometry = vec![HitGeometry::Point(Vec2::new(label.x, label.y))];
                if let Some(regions) = text_regions_by_source.get(&(source.kind, &source.id)) {
                    for points in regions {
                        geometry.push(HitGeometry::TextPolygon(points.to_vec()));
                    }
                }
                items.push(HitItem {
                    source,
                    geometry,
                    ground_elevation: 0.0,
                    ceiling_visible: false,
                });
            }
        }
        for line in &home.dimension_lines {
            if !base_plan_locked && dimension_line_is_viewable(home, line, selected) {
                items.push(HitItem {
                    source: source(PlanItemKind::DimensionLine, &line.id),
                    geometry: dimension_hit_geometry(line),
                    ground_elevation: 0.0,
                    ceiling_visible: false,
                });
            }
        }
        for polyline in home.polylines.iter().rev() {
            if !base_plan_locked
                && simple_item_is_viewable(home, polyline.level_id.as_ref(), selected)
            {
                items.push(HitItem {
                    source: source(PlanItemKind::Polyline, &polyline.id),
                    geometry: vec![HitGeometry::Path {
                        points: polyline_points(polyline),
                        closed: polyline.closed_path,
                        width_cm: polyline.thickness,
                    }],
                    ground_elevation: 0.0,
                    ceiling_visible: false,
                });
            }
        }

        let mut furniture = home
            .furniture
            .iter()
            .rev()
            .filter(|piece| {
                piece.visible
                    && furniture_is_viewable(home, piece, selected)
                    && (!base_plan_locked || (piece.movable && !piece.door_or_window))
            })
            .map(|piece| {
                let source = source(PlanItemKind::Furniture, &piece.id);
                let mut geometry = vec![HitGeometry::Polygon(furniture_points(piece).to_vec())];
                if piece.name_visible {
                    if let Some(regions) = text_regions_by_source.get(&(source.kind, &source.id)) {
                        geometry.extend(
                            regions
                                .iter()
                                .map(|points| HitGeometry::TextPolygon(points.to_vec())),
                        );
                    }
                }
                HitItem {
                    source,
                    geometry,
                    ground_elevation: ground_elevation(home, piece),
                    ceiling_visible: false,
                }
            })
            .collect::<Vec<_>>();
        furniture.sort_by(|a, b| b.ground_elevation.total_cmp(&a.ground_elevation));
        items.extend(furniture);

        if !base_plan_locked {
            for wall in &home.walls {
                if wall_is_viewable(home, wall, selected) {
                    items.push(HitItem {
                        source: source(PlanItemKind::Wall, &wall.id),
                        geometry: vec![HitGeometry::Polygon(wall_polygon(home, wall))],
                        ground_elevation: 0.0,
                        ceiling_visible: false,
                    });
                }
            }
            for room in home.rooms.iter().rev() {
                if simple_item_is_viewable(home, room.level_id.as_ref(), selected) {
                    let source = source(PlanItemKind::Room, &room.id);
                    let mut geometry = vec![HitGeometry::Polygon(room.points.clone())];
                    if let Some(regions) = text_regions_by_source.get(&(source.kind, &source.id)) {
                        geometry.extend(
                            regions
                                .iter()
                                .map(|points| HitGeometry::TextPolygon(points.to_vec())),
                        );
                    }
                    items.push(HitItem {
                        source,
                        geometry,
                        ground_elevation: 0.0,
                        ceiling_visible: room.ceiling_visible,
                    });
                }
            }
            if home.compass.visible {
                items.push(HitItem {
                    source: source(PlanItemKind::Compass, &home.compass.id),
                    geometry: vec![HitGeometry::Circle {
                        center: Vec2::new(home.compass.x, home.compass.y),
                        radius: home.compass.diameter / 2.0,
                    }],
                    ground_elevation: 0.0,
                    ceiling_visible: false,
                });
            }
        }

        // Terrain and section linework is deliberately indexed after ordinary
        // Home items so rooms, walls and furniture win when they overlap it.
        let mut terrain_indices = HashMap::<(PlanItemKind, ObjectId), usize>::new();
        for primitive in base.primitives() {
            let Some(source) = primitive.source.as_ref().filter(|source| {
                matches!(
                    source.kind,
                    PlanItemKind::TerrainControl
                        | PlanItemKind::TerrainSurveyPoint
                        | PlanItemKind::TerrainSurveyContour
                        | PlanItemKind::TerrainSurveyBreakline
                        | PlanItemKind::TerrainSurveyRegion
                        | PlanItemKind::TerrainSurveyStep
                        | PlanItemKind::TerrainReferenceLine
                        | PlanItemKind::TerrainSketchPoint
                        | PlanItemKind::TerrainSketchLink
                        | PlanItemKind::SectionMarker
                )
            }) else {
                continue;
            };
            let geometry = match &primitive.geometry {
                PrimitiveGeometry::Line { from_cm, to_cm } => {
                    Some(HitGeometry::Segments(vec![(*from_cm, *to_cm)]))
                }
                PrimitiveGeometry::Polyline { points_cm, closed } => Some(HitGeometry::Path {
                    points: points_cm.clone(),
                    closed: *closed,
                    width_cm: primitive
                        .style
                        .stroke
                        .as_ref()
                        .map_or(0.0, |stroke| stroke.width_cm),
                }),
                PrimitiveGeometry::Polygon { points_cm } => Some(HitGeometry::Path {
                    points: points_cm.clone(),
                    closed: true,
                    width_cm: primitive
                        .style
                        .stroke
                        .as_ref()
                        .map_or(0.0, |stroke| stroke.width_cm),
                }),
                PrimitiveGeometry::Circle { center_cm, .. }
                    if matches!(
                        source.kind,
                        PlanItemKind::TerrainSurveyPoint | PlanItemKind::TerrainSketchPoint
                    ) =>
                {
                    Some(HitGeometry::Point(*center_cm))
                }
                PrimitiveGeometry::Circle { .. } | PrimitiveGeometry::Text { .. } => None,
            };
            let Some(geometry) = geometry else {
                continue;
            };
            let key = (source.kind, source.id.clone());
            if let Some(index) = terrain_indices.get(&key).copied() {
                items[index].geometry.push(geometry);
            } else {
                terrain_indices.insert(key, items.len());
                items.push(HitItem {
                    source: source.clone(),
                    geometry: vec![geometry],
                    ground_elevation: f32::NEG_INFINITY,
                    ceiling_visible: false,
                });
            }
        }

        // Ensure every indexed source actually exists in the projected plan,
        // except compass which may be modeled directly by callers' options.
        let projected_sources = base
            .primitives()
            .iter()
            .filter_map(|primitive| primitive.source.as_ref())
            .map(|source| (source.kind, &source.id))
            .collect::<HashSet<_>>();
        items.retain(|item| {
            item.source.kind == PlanItemKind::Compass
                || projected_sources.contains(&(item.source.kind, &item.source.id))
        });
        let mut rectangle_order = java_rectangle_order(home, &items);
        rectangle_order.extend(
            items
                .iter()
                .filter(|item| {
                    matches!(
                        item.source.kind,
                        PlanItemKind::TerrainControl
                            | PlanItemKind::TerrainSurveyPoint
                            | PlanItemKind::TerrainSurveyContour
                            | PlanItemKind::TerrainSurveyBreakline
                            | PlanItemKind::TerrainSurveyRegion
                            | PlanItemKind::TerrainSurveyStep
                            | PlanItemKind::TerrainReferenceLine
                            | PlanItemKind::TerrainSketchPoint
                            | PlanItemKind::TerrainSketchLink
                            | PlanItemKind::SectionMarker
                    )
                })
                .map(|item| item.source.clone()),
        );
        let item_indices = items
            .iter()
            .enumerate()
            .map(|(index, item)| ((item.source.kind, &item.source.id), index))
            .collect::<HashMap<_, _>>();
        let rectangle_item_indices = rectangle_order
            .iter()
            .filter_map(|source| item_indices.get(&(source.kind, &source.id)).copied())
            .collect();
        Self {
            pixels_per_centimeter: viewport.pixels_per_centimeter,
            pointer_kind: interaction.pointer_kind,
            items,
            rectangle_order,
            rectangle_item_indices,
        }
    }

    pub fn selection_margin_cm(&self) -> f32 {
        JAVA_SELECTION_MARGIN_PX
            * if self.pointer_kind == PointerKind::Touch {
                2.0
            } else {
                1.0
            }
            / self.pixels_per_centimeter
    }

    pub fn hits_at(&self, point_cm: Vec2) -> Vec<PrimitiveSource> {
        let margin = self.selection_margin_cm();
        self.items
            .iter()
            .filter(|item| {
                item.geometry
                    .iter()
                    .any(|geometry| geometry_hits_point(geometry, point_cm, margin))
            })
            .map(|item| item.source.clone())
            .collect()
    }

    pub fn first_at(&self, point_cm: Vec2) -> Option<PrimitiveSource> {
        let hits = self.hits_at(point_cm);
        let first_room = hits
            .iter()
            .position(|source| source.kind == PlanItemKind::Room);
        if let Some(room_start) = first_room
            && hits[..room_start].is_empty()
        {
            return hits[room_start..]
                .iter()
                .filter(|source| source.kind == PlanItemKind::Room)
                .find(|source| {
                    self.items
                        .iter()
                        .any(|item| item.source == **source && item.ceiling_visible)
                })
                .cloned()
                .or_else(|| hits.get(room_start).cloned());
        }
        hits.into_iter().next()
    }

    pub fn intersecting_rectangle(&self, rectangle_cm: ModelRect) -> Vec<PrimitiveSource> {
        self.rectangle_item_indices
            .iter()
            .filter_map(|index| {
                let item = &self.items[*index];
                item.geometry
                    .iter()
                    .any(|geometry| geometry_intersects_rect(geometry, rectangle_cm))
                    .then(|| item.source.clone())
            })
            .collect()
    }

    /// Mirrors Java `SelectionState.pressMouse`'s final `if`/`else`, which
    /// decides between `SelectionMoveState` and `RectangleSelectionState`
    /// once every handle (rotate, resize, elevate, ...) has been ruled out.
    /// Callers should test handles (see `PlanOverlayDisplayList::handles_at`)
    /// before falling back to this decision, exactly as Java's long chain of
    /// `getXxxAt` checks precedes the final branch.
    pub fn press_selection_kind(&self, point_cm: Vec2, shift_down: bool) -> PressSelectionKind {
        if !shift_down
            && (self.pointer_kind == PointerKind::Touch || self.first_at(point_cm).is_some())
        {
            PressSelectionKind::Move
        } else {
            PressSelectionKind::Rectangle
        }
    }

    /// Mirrors Java `RectangleSelectionState.enter()`: when no selectable
    /// item is under the press point and shift wasn't held, the previous
    /// selection is cleared (`deselectAll()`); otherwise the current
    /// selection is kept unchanged as the drag's starting point
    /// (`selectedItemsMousePressed`).
    pub fn rectangle_selection_press(
        &self,
        press_point_cm: Vec2,
        shift_down: bool,
        current_selection: &[PrimitiveSource],
    ) -> Vec<PrimitiveSource> {
        if !shift_down && self.first_at(press_point_cm).is_none() {
            Vec::new()
        } else {
            current_selection.to_vec()
        }
    }

    /// Mirrors Java `RectangleSelectionState.updateSelectedItems`: the live
    /// preview selection while the marquee rectangle is being dragged.
    /// `pressed_selection` is the value returned by
    /// [`Self::rectangle_selection_press`] when the drag started. With shift
    /// held, items in the rectangle toggle in/out of that starting selection
    /// (items already selected at press time are removed if re-covered,
    /// others are added); without shift, the rectangle's contents become the
    /// whole selection. The observer camera has no plan representation in
    /// this port, so Java's `if (!(item instanceof Camera))` guard has no
    /// equivalent here.
    pub fn rectangle_selection_drag(
        &self,
        rectangle_cm: ModelRect,
        shift_down: bool,
        pressed_selection: &[PrimitiveSource],
    ) -> Vec<PrimitiveSource> {
        let mut selected = if shift_down {
            pressed_selection.to_vec()
        } else {
            Vec::new()
        };
        for item in self.intersecting_rectangle(rectangle_cm) {
            if shift_down {
                if pressed_selection.contains(&item) {
                    selected.retain(|existing| existing != &item);
                } else if !selected.contains(&item) {
                    selected.push(item);
                }
            } else if !pressed_selection.contains(&item) {
                selected.push(item);
            }
        }
        selected
    }

    /// Mirrors Java `RectangleSelectionState.releaseMouse` for the
    /// zero-movement case: toggles the single item under the cursor (if any)
    /// in `pressed_selection`. When nothing is under the cursor Java leaves
    /// the selection exactly as [`Self::rectangle_selection_press`] left it,
    /// so this returns `pressed_selection` unchanged.
    pub fn rectangle_selection_click(
        &self,
        click_point_cm: Vec2,
        pressed_selection: &[PrimitiveSource],
    ) -> Vec<PrimitiveSource> {
        let Some(item) = self.first_at(click_point_cm) else {
            return pressed_selection.to_vec();
        };
        let mut selected = pressed_selection.to_vec();
        if let Some(index) = selected.iter().position(|existing| existing == &item) {
            selected.remove(index);
        } else {
            selected.push(item);
        }
        selected
    }

    /// Mirrors Java `PlanController.selectAll()`: every selectable, viewable
    /// item at the selected level, already filtered for the base plan lock,
    /// in `Home.getSelectableViewableItems()` order.
    pub fn select_all(&self) -> Vec<PrimitiveSource> {
        self.rectangle_order.clone()
    }

    pub fn canonical_hash64(&self) -> u64 {
        let mut writer = InteractionWriter::default();
        writer.bytes.extend_from_slice(b"SH3D-PLAN-HIT\0\x01");
        writer.f32(self.pixels_per_centimeter);
        writer.u8(self.pointer_kind as u8);
        writer.u32(self.items.len() as u32);
        for item in &self.items {
            writer.source(&item.source);
            writer.f32(item.ground_elevation);
            writer.u8(item.ceiling_visible.into());
            writer.u32(item.geometry.len() as u32);
            for geometry in &item.geometry {
                writer.hit_geometry(geometry);
            }
        }
        writer.u32(self.rectangle_order.len() as u32);
        for source in &self.rectangle_order {
            writer.source(source);
        }
        fnv1a(&writer.bytes)
    }
}

fn selection_layer(kind: PlanItemKind) -> Option<PlanLayer> {
    Some(match kind {
        PlanItemKind::Polyline => PlanLayer::PolylineSelection,
        PlanItemKind::DimensionLine => PlanLayer::DimensionSelection,
        PlanItemKind::Label => PlanLayer::LabelSelection,
        PlanItemKind::Compass => PlanLayer::CompassSelection,
        PlanItemKind::Room => PlanLayer::RoomSelection,
        PlanItemKind::Wall => PlanLayer::WallSelection,
        PlanItemKind::Furniture => PlanLayer::FurnitureSelection,
        PlanItemKind::TerrainControl
        | PlanItemKind::TerrainSurveyPoint
        | PlanItemKind::TerrainSurveyContour
        | PlanItemKind::TerrainSurveyBreakline
        | PlanItemKind::TerrainSurveyRegion
        | PlanItemKind::TerrainSurveyStep
        | PlanItemKind::TerrainReferenceLine
        | PlanItemKind::TerrainSketchPoint
        | PlanItemKind::TerrainSketchLink
        | PlanItemKind::SectionMarker => PlanLayer::TerrainSelection,
    })
}

/// Mirrors the `home.isAllLevelsSelection() && shiftDown` expression that both
/// `RectangleSelectionState.updateSelectedItems` and its `releaseMouse`
/// click-toggle branch pass to `selectItems` to compute the resulting
/// `allLevelsSelection` flag.
pub fn combined_all_levels_selection(current_all_levels_selection: bool, shift_down: bool) -> bool {
    current_all_levels_selection && shift_down
}

/// Mirrors Java `PlanController.toggleItemSelection`: toggles a single item
/// in/out of the current selection, independent of any press/drag state.
pub fn toggle_item_selection(
    item: PrimitiveSource,
    current_selection: &[PrimitiveSource],
) -> Vec<PrimitiveSource> {
    let mut selected = current_selection.to_vec();
    if let Some(index) = selected.iter().position(|existing| existing == &item) {
        selected.remove(index);
    } else {
        selected.push(item);
    }
    selected
}

/// A Java indicator sub-path in screen pixels relative to its anchor.
#[derive(Debug, Clone, PartialEq)]
enum IndicatorShape {
    Path { points: Vec<Vec2>, closed: bool },
    Circle { center: Vec2, radius: f32 },
}

fn indicator_path(points: &[(f32, f32)]) -> IndicatorShape {
    IndicatorShape::Path {
        points: points.iter().map(|&(x, y)| Vec2::new(x, y)).collect(),
        closed: false,
    }
}

fn indicator_closed_path(points: &[(f32, f32)]) -> IndicatorShape {
    IndicatorShape::Path {
        points: points.iter().map(|&(x, y)| Vec2::new(x, y)).collect(),
        closed: true,
    }
}

/// Java `Arc2D.Float(x, y, width, height, start, extent, OPEN)` flattened to
/// a polyline. Java arc angles run counterclockwise on screen (y down).
fn indicator_arc(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    start: f32,
    extent: f32,
) -> IndicatorShape {
    let center = Vec2::new(x + width / 2.0, y + height / 2.0);
    let radii = Vec2::new(width / 2.0, height / 2.0);
    let steps = ((extent.abs() / 15.0).ceil() as usize).max(4);
    IndicatorShape::Path {
        points: (0..=steps)
            .map(|index| {
                let theta = (start + extent * index as f32 / steps as f32).to_radians();
                center + Vec2::new(radii.x * theta.cos(), -radii.y * theta.sin())
            })
            .collect(),
        closed: false,
    }
}

/// Java `POINT_INDICATOR`.
fn point_indicator() -> IndicatorShape {
    IndicatorShape::Circle {
        center: Vec2::ZERO,
        radius: 1.5,
    }
}

/// Java `ELEVATION_POINT_INDICATOR`, `HEIGHT_POINT_INDICATOR` and
/// `LIGHT_POWER_POINT_INDICATOR`.
fn square_point_indicator() -> IndicatorShape {
    indicator_closed_path(&[(-1.5, -1.5), (1.5, -1.5), (1.5, 1.5), (-1.5, 1.5)])
}

/// Java `FURNITURE_ROTATION_INDICATOR`.
fn furniture_rotation_indicator() -> Vec<IndicatorShape> {
    vec![
        point_indicator(),
        indicator_arc(-8.0, -8.0, 16.0, 16.0, 45.0, 180.0),
        indicator_path(&[(2.66, -5.66), (5.66, -5.66), (4.0, -8.3)]),
    ]
}

/// Java `FURNITURE_PITCH_ROTATION_INDICATOR`.
fn furniture_pitch_rotation_indicator() -> Vec<IndicatorShape> {
    vec![
        point_indicator(),
        indicator_path(&[(-4.5, 0.0), (-5.2, 0.0)]),
        indicator_path(&[(-9.0, 0.0), (-10.0, 0.0)]),
        indicator_arc(-12.0, -8.0, 5.0, 16.0, 200.0, 320.0),
        indicator_path(&[(-10.0, -4.5), (-12.3, -2.0), (-12.8, -5.8)]),
    ]
}

/// Java `FURNITURE_ROLL_ROTATION_INDICATOR`: the pitch indicator transformed
/// by `rotate(-PI / 2)` concatenated with `scale(1, -1)`.
fn furniture_roll_rotation_indicator() -> Vec<IndicatorShape> {
    map_indicator_shapes(furniture_pitch_rotation_indicator(), |point| {
        Vec2::new(-point.y, -point.x)
    })
}

/// Java `ELEVATION_INDICATOR`.
fn elevation_indicator() -> Vec<IndicatorShape> {
    vec![
        indicator_path(&[(0.0, -5.0), (0.0, 5.0)]),
        indicator_path(&[(-2.5, 5.0), (2.5, 5.0)]),
        indicator_path(&[(-1.2, 1.5), (0.0, 4.5), (1.2, 1.5)]),
    ]
}

/// Java `FURNITURE_HEIGHT_INDICATOR`.
fn furniture_height_indicator() -> Vec<IndicatorShape> {
    vec![
        indicator_path(&[(0.0, -6.0), (0.0, 6.0)]),
        indicator_path(&[(-2.5, -6.0), (2.5, -6.0)]),
        indicator_path(&[(-2.5, 6.0), (2.5, 6.0)]),
        indicator_path(&[(-1.2, -2.5), (0.0, -5.5), (1.2, -2.5)]),
        indicator_path(&[(-1.2, 2.5), (0.0, 5.5), (1.2, 2.5)]),
    ]
}

/// Java `LIGHT_POWER_INDICATOR`.
fn light_power_indicator() -> Vec<IndicatorShape> {
    vec![
        indicator_closed_path(&[(-8.0, 0.0), (-6.0, 0.0), (-6.0, -1.0)]),
        indicator_closed_path(&[(-3.0, 0.0), (-1.0, 0.0), (-1.0, -2.5), (-3.0, -1.8)]),
        indicator_closed_path(&[(2.0, 0.0), (4.0, 0.0), (4.0, -3.5), (2.0, -2.8)]),
    ]
}

/// Java `FURNITURE_RESIZE_INDICATOR`.
fn furniture_resize_indicator() -> Vec<IndicatorShape> {
    vec![
        square_point_indicator(),
        indicator_path(&[
            (5.0, -4.0),
            (7.0, -4.0),
            (7.0, 7.0),
            (-4.0, 7.0),
            (-4.0, 5.0),
        ]),
        indicator_path(&[(3.5, 3.5), (9.0, 9.0)]),
        indicator_path(&[(7.0, 9.5), (10.0, 10.0), (9.5, 7.0)]),
    ]
}

/// Java `WALL_AND_LINE_RESIZE_INDICATOR`.
fn wall_resize_indicator() -> Vec<IndicatorShape> {
    vec![
        indicator_path(&[(5.0, -2.0), (5.0, 2.0)]),
        indicator_path(&[(6.0, 0.0), (11.0, 0.0)]),
        indicator_path(&[(8.7, -1.8), (12.0, 0.0), (8.7, 1.8)]),
    ]
}

/// Java `WALL_ARC_EXTENT_INDICATOR`.
fn wall_arc_extent_indicator() -> Vec<IndicatorShape> {
    vec![
        indicator_arc(-4.0, 1.0, 8.0, 5.0, 210.0, 120.0),
        indicator_path(&[(0.0, 6.0), (0.0, 11.0)]),
        indicator_path(&[(-1.8, 8.7), (0.0, 12.0), (1.8, 8.7)]),
    ]
}

fn map_indicator_shapes(
    shapes: Vec<IndicatorShape>,
    map: impl Fn(Vec2) -> Vec2,
) -> Vec<IndicatorShape> {
    shapes
        .into_iter()
        .map(|shape| match shape {
            IndicatorShape::Path { points, closed } => IndicatorShape::Path {
                points: points.into_iter().map(&map).collect(),
                closed,
            },
            IndicatorShape::Circle { center, radius } => IndicatorShape::Circle {
                center: map(center),
                radius,
            },
        })
        .collect()
}

/// Geometry of the indicator Java `PlanComponent.paintPieceOFFurnitureIndicators`
/// draws at a furniture corner handle, in model centimeters.
fn furniture_indicator_shapes(
    handle: &PlanHandle,
    pixel_cm: f32,
) -> Option<Vec<PrimitiveGeometry>> {
    let anchor = handle.position_cm;
    let rotation = Vec2::from_angle(handle.angle_radians);
    let rotated = |point: Vec2| rotation.rotate(point);
    // Some indicators are drawn farther from the corner along the rotated
    // piece axes, but without rotating the indicator itself.
    let with_upright_indicator = |offset: Vec2, indicator: Vec<IndicatorShape>| {
        let base = rotated(offset);
        let mut shapes = map_indicator_shapes(vec![square_point_indicator()], rotated);
        shapes.extend(map_indicator_shapes(indicator, |point| base + point));
        shapes
    };
    let shapes = match handle.kind {
        PlanHandleKind::Rotate => map_indicator_shapes(furniture_rotation_indicator(), rotated),
        PlanHandleKind::Elevate => {
            with_upright_indicator(Vec2::new(6.5, -6.5), elevation_indicator())
        }
        PlanHandleKind::RotatePitch => {
            map_indicator_shapes(furniture_pitch_rotation_indicator(), rotated)
        }
        PlanHandleKind::RotateRoll => {
            map_indicator_shapes(furniture_roll_rotation_indicator(), rotated)
        }
        PlanHandleKind::ChangePower => {
            with_upright_indicator(Vec2::new(-7.5, 7.5), light_power_indicator())
        }
        PlanHandleKind::ResizeHeight => {
            with_upright_indicator(Vec2::new(-7.5, 7.5), furniture_height_indicator())
        }
        PlanHandleKind::Resize => map_indicator_shapes(furniture_resize_indicator(), rotated),
        PlanHandleKind::ArcExtent | PlanHandleKind::MoveText | PlanHandleKind::RotateText => {
            return None;
        }
    };
    let to_model = |point: Vec2| anchor + point * pixel_cm;
    Some(
        shapes
            .into_iter()
            .map(|shape| match shape {
                IndicatorShape::Path { points, closed } => PrimitiveGeometry::Polyline {
                    points_cm: points.into_iter().map(to_model).collect(),
                    closed,
                },
                IndicatorShape::Circle { center, radius } => PrimitiveGeometry::Circle {
                    center_cm: to_model(center),
                    radius_cm: radius * pixel_cm,
                },
            })
            .collect(),
    )
}

fn wall_resize_indicator_angles(wall: &Wall, wall_angle: f32) -> (f32, f32) {
    let Some(arc_extent) = wall.arc_extent.filter(|extent| extent.abs() > f32::EPSILON) else {
        return (wall_angle + std::f32::consts::PI, wall_angle);
    };
    let center = wall.arc_circle_center();
    let end = Vec2::new(wall.x_end, wall.y_end);
    let end_angle = (center - end).to_angle()
        + if arc_extent > 0.0 {
            -std::f32::consts::FRAC_PI_2
        } else {
            std::f32::consts::FRAC_PI_2
        };
    (end_angle + std::f32::consts::PI - arc_extent, end_angle)
}

/// Geometry painted by Java `PlanComponent.paintWallResizeIndicators`.
fn wall_indicator_shapes(handle: &PlanHandle, pixel_cm: f32) -> Option<Vec<PrimitiveGeometry>> {
    let shapes = match handle.kind {
        PlanHandleKind::Resize => wall_resize_indicator(),
        PlanHandleKind::ArcExtent => wall_arc_extent_indicator(),
        _ => return None,
    };
    let rotation = Vec2::from_angle(handle.angle_radians);
    let to_model = |point: Vec2| handle.position_cm + rotation.rotate(point) * pixel_cm;
    Some(
        shapes
            .into_iter()
            .map(|shape| match shape {
                IndicatorShape::Path { points, closed } => PrimitiveGeometry::Polyline {
                    points_cm: points.into_iter().map(to_model).collect(),
                    closed,
                },
                IndicatorShape::Circle { center, radius } => PrimitiveGeometry::Circle {
                    center_cm: to_model(center),
                    radius_cm: radius * pixel_cm,
                },
            })
            .collect(),
    )
}

fn handle_role(kind: PlanHandleKind) -> StyleRole {
    match kind {
        PlanHandleKind::Rotate | PlanHandleKind::RotatePitch | PlanHandleKind::RotateRoll => {
            StyleRole::HandleRotation
        }
        PlanHandleKind::Elevate => StyleRole::HandleElevation,
        PlanHandleKind::Resize => StyleRole::HandleResize,
        PlanHandleKind::ResizeHeight | PlanHandleKind::ChangePower => StyleRole::HandleHeight,
        PlanHandleKind::ArcExtent => StyleRole::HandleArcExtent,
        PlanHandleKind::MoveText => StyleRole::HandleMoveText,
        PlanHandleKind::RotateText => StyleRole::HandleRotateText,
    }
}

fn source(kind: PlanItemKind, id: &ObjectId) -> PrimitiveSource {
    PrimitiveSource {
        kind,
        id: id.clone(),
    }
}

fn with_alpha(color: Color, alpha: u8) -> Color {
    Color((u32::from(alpha) << 24) | (color.0 & 0x00FF_FFFF))
}

fn round_stroke(color: Color, width_cm: f32) -> StrokeStyle {
    StrokeStyle {
        color,
        width_cm,
        cap: LineCap::Round,
        join: LineJoin::Round,
        dash_pattern_cm: Vec::new(),
        dash_offset_cm: 0.0,
    }
}

fn shape_style(role: StyleRole, fill: Option<Color>, stroke: Option<StrokeStyle>) -> DrawStyle {
    DrawStyle {
        role,
        fill,
        raster_fill: None,
        stroke,
        text: None,
    }
}

fn text_regions<'a>(
    regions: &'a [PlanTextHitRegion],
    source: &'a PrimitiveSource,
) -> impl Iterator<Item = &'a [Vec2]> + 'a {
    regions
        .iter()
        .filter(move |region| &region.source == source)
        .map(|region| region.points_cm.as_slice())
        .filter(|points| points.len() >= 3)
}

fn java_rectangle_order(home: &Home, items: &[HitItem]) -> Vec<PrimitiveSource> {
    let mut order = Vec::new();
    let item_sources = items
        .iter()
        .map(|item| (item.source.kind, &item.source.id))
        .collect::<HashSet<_>>();
    let mut append = |kind, id: &ObjectId| {
        if item_sources.contains(&(kind, id)) {
            order.push(source(kind, id));
        }
    };
    for wall in &home.walls {
        append(PlanItemKind::Wall, &wall.id);
    }
    for room in &home.rooms {
        append(PlanItemKind::Room, &room.id);
    }
    for line in &home.dimension_lines {
        append(PlanItemKind::DimensionLine, &line.id);
    }
    for polyline in &home.polylines {
        append(PlanItemKind::Polyline, &polyline.id);
    }
    for label in &home.labels {
        append(PlanItemKind::Label, &label.id);
    }
    for piece in &home.furniture {
        append(PlanItemKind::Furniture, &piece.id);
    }
    append(PlanItemKind::Compass, &home.compass.id);
    order
}

fn midpoint(a: Vec2, b: Vec2) -> Vec2 {
    (a + b) / 2.0
}

fn rect_points(rect: ModelRect) -> [Vec2; 4] {
    [
        rect.min,
        Vec2::new(rect.max.x, rect.min.y),
        rect.max,
        Vec2::new(rect.min.x, rect.max.y),
    ]
}

fn rotated_square(center: Vec2, size: f32, angle: f32) -> [Vec2; 4] {
    let half = size / 2.0;
    let (sin, cos) = angle.sin_cos();
    [
        Vec2::new(-half, -half),
        Vec2::new(half, -half),
        Vec2::new(half, half),
        Vec2::new(-half, half),
    ]
    .map(|point| center + Vec2::new(point.x * cos - point.y * sin, point.x * sin + point.y * cos))
}

fn vertex_outward_angle(points: &[Vec2], index: usize) -> f32 {
    if points.len() < 2 {
        return 0.0;
    }
    let previous = points[(index + points.len() - 1) % points.len()];
    let point = points[index];
    let next = points[(index + 1) % points.len()];
    let normal1 = Vec2::new(point.y - previous.y, previous.x - point.x).normalize_or_zero();
    let normal2 = Vec2::new(next.y - point.y, point.x - next.x).normalize_or_zero();
    (normal1 + normal2).to_angle()
}

fn polygon_bounds_center(points: &[Vec2]) -> Option<Vec2> {
    let first = *points.first()?;
    let (min, max) = points[1..]
        .iter()
        .fold((first, first), |(min, max), point| {
            (min.min(*point), max.max(*point))
        });
    Some(midpoint(min, max))
}

fn polygon_area(points: &[Vec2]) -> f32 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum::<f32>()
        .abs()
        / 2.0
}

fn wall_side_midpoint(points: &[Vec2]) -> Option<Vec2> {
    if points.len() < 4 {
        return None;
    }
    let index = points.len() / 4;
    if points.len().is_multiple_of(4) {
        Some(midpoint(points[index - 1], points[index]))
    } else {
        points.get(index).copied()
    }
}

fn dimension_points(line: &DimensionLine) -> (Vec2, Vec2, Vec2, f32) {
    let origin = Vec2::new(line.x_start, line.y_start);
    let model_end = Vec2::new(line.x_end, line.y_end);
    let angle = if line.x_start == line.x_end && line.y_start == line.y_end {
        line.pitch
    } else {
        (model_end - origin).to_angle()
    };
    let length = Vec3Length::of(line);
    let normal = Vec2::new(-angle.sin(), angle.cos()) * line.offset;
    let start = origin + normal;
    let end = if line.elevation_start == line.elevation_end {
        model_end + normal
    } else {
        start + Vec2::from_angle(angle) * length
    };
    (start, end, midpoint(start, end), angle)
}

struct Vec3Length;
impl Vec3Length {
    fn of(line: &DimensionLine) -> f32 {
        let dx = line.x_end - line.x_start;
        let dy = line.y_end - line.y_start;
        let dz = line.elevation_end - line.elevation_start;
        (dx * dx + dy * dy + dz * dz).sqrt()
    }
}

fn dimension_hit_geometry(line: &DimensionLine) -> Vec<HitGeometry> {
    let origin_start = Vec2::new(line.x_start, line.y_start);
    let origin_end = Vec2::new(line.x_end, line.y_end);
    let (start, end, _, _) = dimension_points(line);
    if line.elevation_start == line.elevation_end {
        vec![HitGeometry::Segments(vec![
            (start, end),
            (origin_start, start),
            (origin_end, end),
        ])]
    } else {
        vec![
            HitGeometry::Circle {
                center: start,
                radius: line.end_mark_size / 2.0,
            },
            HitGeometry::Segments(vec![(origin_start, start)]),
        ]
    }
}

fn java_angle(center: Vec2, point: Vec2) -> f32 {
    let mut angle = (center.y - point.y).atan2(point.x - center.x);
    if angle < 0.0 {
        angle += std::f32::consts::TAU;
    }
    angle
}

fn java_alignment_guides(
    home: &Home,
    viewport: PlanViewport,
    kind: AlignmentObjectKind,
    aligned_id: Option<&ObjectId>,
    location: Vec2,
    extra_candidates: &[Vec2],
    excluded_points: &[Vec2],
) -> Vec<AlignmentGuide> {
    if kind == AlignmentObjectKind::Polyline {
        return Vec::new();
    }
    let selected = home
        .selected_level_id
        .as_ref()
        .and_then(|id| find_level(home, id));
    let tolerance = 0.5 / viewport.pixels_per_centimeter;
    let mut candidates = Vec::new();
    let include_rooms = matches!(
        kind,
        AlignmentObjectKind::Room | AlignmentObjectKind::DimensionLine
    );
    let include_walls = true;
    if include_rooms {
        for room in &home.rooms {
            if simple_item_is_viewable(home, room.level_id.as_ref(), selected) {
                candidates.extend(
                    room.points
                        .iter()
                        .copied()
                        .filter(|point| aligned_id != Some(&room.id) || *point != location),
                );
            }
        }
    }
    if kind == AlignmentObjectKind::DimensionLine {
        for line in &home.dimension_lines {
            if aligned_id != Some(&line.id) && dimension_line_is_viewable(home, line, selected) {
                candidates.extend([
                    Vec2::new(line.x_start, line.y_start),
                    Vec2::new(line.x_end, line.y_end),
                ]);
            }
        }
    }
    if include_walls {
        for wall in &home.walls {
            if wall_is_viewable(home, wall, selected) && aligned_id != Some(&wall.id) {
                let polygon = wall_polygon(home, wall);
                if polygon.len() >= 4 {
                    candidates.extend([
                        polygon[0],
                        polygon[polygon.len() / 2 - 1],
                        polygon[polygon.len() / 2],
                        polygon[polygon.len() - 1],
                    ]);
                }
                candidates.extend([
                    Vec2::new(wall.x_start, wall.y_start),
                    Vec2::new(wall.x_end, wall.y_end),
                ]);
            }
        }
    }
    if kind == AlignmentObjectKind::DimensionLine {
        for piece in &home.furniture {
            if piece.visible && furniture_is_viewable(home, piece, selected) {
                candidates.extend(furniture_points(piece));
            }
        }
    }
    candidates.extend_from_slice(extra_candidates);
    if kind == AlignmentObjectKind::Wall {
        candidates.retain(|point| !excluded_points.contains(point));
    }
    let closest_x = candidates
        .iter()
        .filter(|point| (location.x - point.x).abs() < tolerance)
        .min_by(|a, b| {
            (location.y - a.y)
                .abs()
                .total_cmp(&(location.y - b.y).abs())
        })
        .copied();
    let closest_y = candidates
        .iter()
        .filter(|point| (location.y - point.y).abs() < tolerance)
        .min_by(|a, b| {
            (location.x - a.x)
                .abs()
                .total_cmp(&(location.x - b.x).abs())
        })
        .copied();
    let offset = JAVA_ALIGNMENT_LINE_OFFSET_PX / viewport.pixels_per_centimeter;
    let mut guides = Vec::new();
    if let Some(point) = closest_x {
        let direction = if location.y - point.y > 0.0 {
            1.0
        } else {
            -1.0
        };
        guides.push(AlignmentGuide {
            from_cm: location + Vec2::Y * direction * offset,
            to_cm: point - Vec2::Y * direction * offset,
        });
    }
    if let Some(point) = closest_y {
        let direction = if location.x - point.x > 0.0 {
            1.0
        } else {
            -1.0
        };
        guides.push(AlignmentGuide {
            from_cm: location + Vec2::X * direction * offset,
            to_cm: point - Vec2::X * direction * offset,
        });
    }
    guides
}

fn geometry_hits_point(geometry: &HitGeometry, point: Vec2, margin: f32) -> bool {
    match geometry {
        HitGeometry::Polygon(points) => polygon_intersects_rect(
            points,
            ModelRect::new(point - Vec2::splat(margin), point + Vec2::splat(margin)),
        ),
        HitGeometry::TextPolygon(points) => polygon_intersects_rect(
            points,
            ModelRect::new(
                point - Vec2::splat(margin / 2.0),
                point + Vec2::splat(margin / 2.0),
            ),
        ),
        HitGeometry::Path {
            points,
            closed,
            width_cm,
        } => path_segments(points, *closed).any(|(a, b)| {
            segment_distance(point, a, b) <= margin * std::f32::consts::SQRT_2 + width_cm / 2.0
        }),
        HitGeometry::Segments(segments) => segments
            .iter()
            .any(|(a, b)| segment_distance(point, *a, *b) <= margin * std::f32::consts::SQRT_2),
        HitGeometry::Circle { center, radius } => circle_intersects_rect(
            *center,
            *radius,
            ModelRect::new(point - Vec2::splat(margin), point + Vec2::splat(margin)),
        ),
        HitGeometry::Point(anchor) => (point - *anchor).abs().max_element() <= margin,
    }
}

fn geometry_intersects_rect(geometry: &HitGeometry, rectangle: ModelRect) -> bool {
    // Every Java `Selectable.intersectsRectangle` delegates to
    // `Shape.intersects(Rectangle2D)`, whose javadoc guarantees `false` when the
    // rectangle's width or height is zero (or negative). A zero-size marquee
    // (e.g. a press released without any drag) therefore never selects anything.
    if rectangle.max.x <= rectangle.min.x || rectangle.max.y <= rectangle.min.y {
        return false;
    }
    match geometry {
        HitGeometry::Polygon(points) => polygon_intersects_rect(points, rectangle),
        HitGeometry::TextPolygon(points) => polygon_intersects_rect(points, rectangle),
        HitGeometry::Path {
            points,
            closed,
            width_cm,
        } => {
            let expanded = ModelRect::new(
                rectangle.min - Vec2::splat(width_cm / 2.0),
                rectangle.max + Vec2::splat(width_cm / 2.0),
            );
            path_segments(points, *closed).any(|(a, b)| segment_intersects_rect(a, b, expanded))
        }
        HitGeometry::Segments(segments) => segments
            .iter()
            .any(|(a, b)| segment_intersects_rect(*a, *b, rectangle)),
        HitGeometry::Circle { center, radius } => {
            circle_intersects_rect(*center, *radius, rectangle)
        }
        HitGeometry::Point(point) => point_in_rect(*point, rectangle),
    }
}

fn path_segments(points: &[Vec2], closed: bool) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    points.windows(2).map(|pair| (pair[0], pair[1])).chain(
        closed
            .then(|| {
                points
                    .first()
                    .zip(points.last())
                    .map(|(first, last)| (*last, *first))
            })
            .flatten(),
    )
}

fn segment_distance(point: Vec2, start: Vec2, end: Vec2) -> f32 {
    let delta = end - start;
    if delta.length_squared() <= f32::EPSILON {
        return point.distance(start);
    }
    let t = ((point - start).dot(delta) / delta.length_squared()).clamp(0.0, 1.0);
    point.distance(start + delta * t)
}

fn point_in_polygon(point: Vec2, polygon: &[Vec2]) -> bool {
    let mut inside = false;
    for (a, b) in path_segments(polygon, true) {
        if ((a.y > point.y) != (b.y > point.y))
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
    }
    inside
}

fn point_in_rect(point: Vec2, rect: ModelRect) -> bool {
    point.x >= rect.min.x && point.x <= rect.max.x && point.y >= rect.min.y && point.y <= rect.max.y
}

fn polygon_intersects_rect(polygon: &[Vec2], rect: ModelRect) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    polygon.iter().any(|point| point_in_rect(*point, rect))
        || rect_points(rect)
            .iter()
            .any(|point| point_in_polygon(*point, polygon))
        || path_segments(polygon, true).any(|(a, b)| segment_intersects_rect(a, b, rect))
}

fn segment_intersects_rect(start: Vec2, end: Vec2, rect: ModelRect) -> bool {
    if point_in_rect(start, rect) || point_in_rect(end, rect) {
        return true;
    }
    let corners = rect_points(rect);
    [
        (corners[0], corners[1]),
        (corners[1], corners[2]),
        (corners[2], corners[3]),
        (corners[3], corners[0]),
    ]
    .iter()
    .any(|(a, b)| segments_intersect(start, end, *a, *b))
}

fn segments_intersect(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    fn cross(a: Vec2, b: Vec2) -> f32 {
        a.x * b.y - a.y * b.x
    }
    let r = b - a;
    let s = d - c;
    let denominator = cross(r, s);
    if denominator.abs() <= f32::EPSILON {
        return false;
    }
    let t = cross(c - a, s) / denominator;
    let u = cross(c - a, r) / denominator;
    (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)
}

fn circle_intersects_rect(center: Vec2, radius: f32, rect: ModelRect) -> bool {
    let closest = center.clamp(rect.min, rect.max);
    center.distance_squared(closest) <= radius * radius
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[derive(Default)]
struct InteractionWriter {
    bytes: Vec<u8>,
}

impl InteractionWriter {
    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }
    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }
    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }
    fn vec2(&mut self, value: Vec2) {
        self.f32(value.x);
        self.f32(value.y);
    }
    fn string(&mut self, value: &str) {
        self.u32(value.len() as u32);
        self.bytes.extend_from_slice(value.as_bytes());
    }
    fn source(&mut self, source: &PrimitiveSource) {
        self.u8(source.kind as u8);
        self.string(source.id.as_str());
    }
    fn points(&mut self, points: &[Vec2]) {
        self.u32(points.len() as u32);
        for point in points {
            self.vec2(*point);
        }
    }
    fn primitive(&mut self, primitive: &DrawPrimitive) {
        self.u8(primitive.layer as u8);
        match &primitive.source {
            Some(source) => {
                self.u8(1);
                self.source(source);
            }
            None => self.u8(0),
        }
        self.u8(primitive.style.role as u8);
        match primitive.style.fill {
            Some(color) => {
                self.u8(1);
                self.u32(color.0);
            }
            None => self.u8(0),
        }
        match &primitive.style.stroke {
            Some(stroke) => {
                self.u8(1);
                self.u32(stroke.color.0);
                self.f32(stroke.width_cm);
                self.u8(stroke.cap as u8);
                self.u8(stroke.join as u8);
                self.u32(stroke.dash_pattern_cm.len() as u32);
                for dash in &stroke.dash_pattern_cm {
                    self.f32(*dash);
                }
                self.f32(stroke.dash_offset_cm);
            }
            None => self.u8(0),
        }
        match &primitive.geometry {
            PrimitiveGeometry::Line { from_cm, to_cm } => {
                self.u8(0);
                self.vec2(*from_cm);
                self.vec2(*to_cm);
            }
            PrimitiveGeometry::Polyline { points_cm, closed } => {
                self.u8(1);
                self.points(points_cm);
                self.u8((*closed).into());
            }
            PrimitiveGeometry::Polygon { points_cm } => {
                self.u8(2);
                self.points(points_cm);
            }
            PrimitiveGeometry::Circle {
                center_cm,
                radius_cm,
            } => {
                self.u8(3);
                self.vec2(*center_cm);
                self.f32(*radius_cm);
            }
            PrimitiveGeometry::Text {
                position_cm,
                angle_radians,
                value,
            } => {
                self.u8(4);
                self.vec2(*position_cm);
                self.f32(*angle_radians);
                self.string(value);
            }
        }
    }
    fn handle(&mut self, handle: &PlanHandle) {
        self.source(&handle.source);
        self.u8(handle.kind as u8);
        match handle.point_index {
            Some(index) => {
                self.u8(1);
                self.u32(index as u32);
            }
            None => self.u8(0),
        }
        self.vec2(handle.position_cm);
        self.f32(handle.angle_radians);
        self.f32(handle.hit_radius_cm);
        self.u8(handle.hit_shape as u8);
        self.u8(handle.layer as u8);
    }
    fn hit_geometry(&mut self, geometry: &HitGeometry) {
        match geometry {
            HitGeometry::Polygon(points) => {
                self.u8(0);
                self.points(points);
            }
            HitGeometry::TextPolygon(points) => {
                self.u8(5);
                self.points(points);
            }
            HitGeometry::Path {
                points,
                closed,
                width_cm,
            } => {
                self.u8(1);
                self.points(points);
                self.u8((*closed).into());
                self.f32(*width_cm);
            }
            HitGeometry::Segments(segments) => {
                self.u8(2);
                self.u32(segments.len() as u32);
                for (a, b) in segments {
                    self.vec2(*a);
                    self.vec2(*b);
                }
            }
            HitGeometry::Circle { center, radius } => {
                self.u8(3);
                self.vec2(*center);
                self.f32(*radius);
            }
            HitGeometry::Point(point) => {
                self.u8(4);
                self.vec2(*point);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CompassDisplay;
    use sh3d_core::{
        Label, Level, PolylineArrowStyle, PolylineCapStyle, PolylineDashStyle, PolylineJoinStyle,
    };

    fn source(kind: PlanItemKind, id: &str) -> PrimitiveSource {
        PrimitiveSource {
            kind,
            id: id.into(),
        }
    }

    fn wall(id: &str, start: Vec2, end: Vec2, thickness: f32) -> Wall {
        Wall {
            id: id.into(),
            properties: Default::default(),
            x_start: start.x,
            y_start: start.y,
            x_end: end.x,
            y_end: end.y,
            thickness,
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

    fn room(id: &str, min: Vec2, max: Vec2) -> Room {
        Room {
            id: id.into(),
            properties: Default::default(),
            points: vec![min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: false,
            area_x_offset: 0.0,
            area_y_offset: 0.0,
            area_style: None,
            area_angle: 0.0,
            floor_visible: true,
            floor_color: None,
            floor_texture: None,
            floor_shininess: 0.0,
            ceiling_visible: false,
            ceiling_color: None,
            ceiling_texture: None,
            ceiling_shininess: 0.0,
            ceiling_flat: false,
            level_id: None,
        }
    }

    fn polyline(id: &str, y: f32) -> Polyline {
        Polyline {
            id: id.into(),
            properties: Default::default(),
            points: vec![Vec2::new(0.0, y), Vec2::new(100.0, y)],
            thickness: 2.0,
            cap_style: PolylineCapStyle::Butt,
            join_style: PolylineJoinStyle::Miter,
            dash_style: PolylineDashStyle::Solid,
            dash_pattern: None,
            dash_offset: 0.0,
            start_arrow_style: PolylineArrowStyle::None,
            end_arrow_style: PolylineArrowStyle::None,
            closed_path: false,
            color: 0xFF00_0000,
            elevation: None,
            level_id: None,
        }
    }

    fn dimension(id: &str, length: f32, y: f32) -> DimensionLine {
        DimensionLine {
            id: id.into(),
            properties: Default::default(),
            x_start: 0.0,
            y_start: y,
            elevation_start: 0.0,
            x_end: length,
            y_end: y,
            elevation_end: 0.0,
            offset: 0.0,
            end_mark_size: 10.0,
            pitch: 0.0,
            length_style: None,
            color: None,
            visible_in_3d: false,
            level_id: None,
        }
    }

    fn label(id: &str, point: Vec2) -> Label {
        Label {
            id: id.into(),
            properties: Default::default(),
            text: id.to_owned(),
            x: point.x,
            y: point.y,
            style: None,
            color: None,
            outline_color: None,
            angle: 0.0,
            pitch: None,
            elevation: 0.0,
            level_id: None,
        }
    }

    fn piece(id: &str, x: f32, y: f32, width: f32, depth: f32, angle: f32) -> HomePieceOfFurniture {
        let mut piece = HomePieceOfFurniture::new(id, id, width, depth, 30.0);
        piece.x = x;
        piece.y = y;
        piece.angle = angle;
        piece
    }

    fn level(id: &str, elevation: f32, elevation_index: i32, viewable: bool) -> Level {
        Level {
            id: id.into(),
            properties: Default::default(),
            name: id.to_owned(),
            elevation,
            floor_thickness: 12.0,
            height: 250.0,
            elevation_index,
            background_image: None,
            visible: true,
            viewable,
        }
    }

    fn test_home() -> Home {
        let mut home = Home::default();
        // Java's default compass sits at (-100, 50) with a 100cm diameter; hide it
        // so it doesn't accidentally fall inside test rectangles placed near the origin.
        home.compass.visible = false;
        home
    }

    fn viewport() -> PlanViewport {
        PlanViewport::new(
            ModelRect::new(Vec2::splat(-1_000.0), Vec2::splat(1_000.0)),
            1.0,
        )
    }

    fn display_options(home: &Home) -> PlanDisplayOptions {
        PlanDisplayOptions {
            grid_visible: false,
            compass: CompassDisplay::from(&home.compass),
            ..PlanDisplayOptions::default()
        }
    }

    fn build_index(home: &Home) -> PlanHitTestIndex {
        PlanHitTestIndex::from_home(
            home,
            viewport(),
            &display_options(home),
            &PlanInteractionOptions::default(),
        )
    }

    #[test]
    fn room_name_and_area_handles_keep_distinct_text_targets() {
        let mut home = test_home();
        let mut room = room("text-room", Vec2::new(0.0, 0.0), Vec2::new(100.0, 100.0));
        room.name = Some("Room".into());
        room.area_visible = true;
        home.rooms.push(room);
        home.set_selected_items(vec!["text-room".into()]);

        let overlay = PlanOverlayDisplayList::from_home(
            &home,
            viewport(),
            &display_options(&home),
            &PlanInteractionOptions::default(),
        );
        let text_handles = overlay
            .handles()
            .iter()
            .filter(|handle| {
                matches!(
                    handle.kind,
                    PlanHandleKind::MoveText | PlanHandleKind::RotateText
                )
            })
            .map(|handle| (handle.kind, handle.text_target))
            .collect::<Vec<_>>();
        assert_eq!(
            text_handles,
            vec![
                (PlanHandleKind::MoveText, Some(PlanTextHandleTarget::Name)),
                (PlanHandleKind::RotateText, Some(PlanTextHandleTarget::Name)),
                (PlanHandleKind::MoveText, Some(PlanTextHandleTarget::Area)),
                (PlanHandleKind::RotateText, Some(PlanTextHandleTarget::Area)),
            ]
        );
    }

    #[test]
    fn rectangle_selects_fully_inside_and_partially_overlapping_items_but_not_disjoint_ones() {
        let mut home = test_home();
        home.rooms
            .push(room("inside", Vec2::new(10.0, 10.0), Vec2::new(30.0, 30.0)));
        home.rooms.push(room(
            "corner-overlap",
            Vec2::new(90.0, 90.0),
            Vec2::new(150.0, 150.0),
        ));
        home.rooms.push(room(
            "far-away",
            Vec2::new(200.0, 200.0),
            Vec2::new(250.0, 250.0),
        ));
        let index = build_index(&home);
        let selected = index
            .intersecting_rectangle(ModelRect::new(Vec2::new(0.0, 0.0), Vec2::new(100.0, 100.0)));
        assert_eq!(
            selected,
            vec![
                source(PlanItemKind::Room, "inside"),
                source(PlanItemKind::Room, "corner-overlap"),
            ]
        );
    }

    #[test]
    fn rectangle_touching_only_a_shared_border_still_selects_via_inclusive_boundary_test() {
        // Java's `Shape.intersects(Rectangle2D)` contract is deliberately fuzzy at
        // shared boundaries; this port resolves the ambiguity with an inclusive
        // point/segment-in-rectangle test, so a room that only touches the
        // marquee's edge (no interior overlap) is still selected.
        let mut home = test_home();
        home.rooms.push(room(
            "touching",
            Vec2::new(100.0, 0.0),
            Vec2::new(150.0, 50.0),
        ));
        let index = build_index(&home);
        let selected = index
            .intersecting_rectangle(ModelRect::new(Vec2::new(0.0, 0.0), Vec2::new(100.0, 100.0)));
        assert_eq!(selected, vec![source(PlanItemKind::Room, "touching")]);
    }

    #[test]
    fn rotated_furniture_rectangle_intersection_follows_the_true_polygon_not_its_axis_aligned_bounds()
     {
        let mut home = test_home();
        // A 40x40 square rotated 45 degrees becomes a diamond whose corners sit
        // ~28.28cm from its center along the axes; its axis-aligned bounding box
        // corners (e.g. around (280, 280)) fall in the "cut" area outside the
        // diamond itself.
        home.furniture.push(piece(
            "diamond",
            300.0,
            300.0,
            40.0,
            40.0,
            std::f32::consts::FRAC_PI_4,
        ));
        let index = build_index(&home);

        let cut_corner = index.intersecting_rectangle(ModelRect::new(
            Vec2::new(279.0, 279.0),
            Vec2::new(283.0, 283.0),
        ));
        assert!(
            cut_corner.is_empty(),
            "corner of the bounding square must miss the rotated diamond: {cut_corner:?}"
        );

        let top_tip = index.intersecting_rectangle(ModelRect::new(
            Vec2::new(298.0, 270.0),
            Vec2::new(302.0, 273.0),
        ));
        assert_eq!(top_tip, vec![source(PlanItemKind::Furniture, "diamond")]);
    }

    #[test]
    fn diagonal_wall_rectangle_intersection_follows_the_true_wall_band_not_its_bounding_square() {
        let mut home = test_home();
        home.walls.push(wall(
            "diagonal",
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 100.0),
            10.0,
        ));
        let index = build_index(&home);

        // Within the wall's overall bounding square but far from the diagonal band.
        let empty_corner = index
            .intersecting_rectangle(ModelRect::new(Vec2::new(70.0, 5.0), Vec2::new(95.0, 25.0)));
        assert!(
            empty_corner.is_empty(),
            "corner away from the diagonal band must not intersect: {empty_corner:?}"
        );

        // Straddles the diagonal band around its midpoint.
        let crossing = index
            .intersecting_rectangle(ModelRect::new(Vec2::new(40.0, 45.0), Vec2::new(60.0, 55.0)));
        assert_eq!(crossing, vec![source(PlanItemKind::Wall, "diagonal")]);
    }

    #[test]
    fn items_on_a_different_level_are_excluded_from_rectangle_selection() {
        let mut home = test_home();
        let level0 = level("level-0", 0.0, 0, true);
        let level1 = level("level-1", 300.0, 1, true);
        home.selected_level_id = Some(level0.id.clone());
        home.levels.push(level0.clone());
        home.levels.push(level1.clone());

        let mut on_level0 = room("on-level0", Vec2::new(0.0, 0.0), Vec2::new(50.0, 50.0));
        on_level0.level_id = Some(level0.id.clone());
        home.rooms.push(on_level0);

        let mut on_level1 = room("on-level1", Vec2::new(0.0, 0.0), Vec2::new(50.0, 50.0));
        on_level1.level_id = Some(level1.id.clone());
        home.rooms.push(on_level1);

        let index = build_index(&home);
        let selected = index.intersecting_rectangle(ModelRect::new(
            Vec2::new(-10.0, -10.0),
            Vec2::new(60.0, 60.0),
        ));
        assert_eq!(selected, vec![source(PlanItemKind::Room, "on-level0")]);
    }

    #[test]
    fn base_plan_lock_excludes_fixed_types_but_keeps_movable_non_door_furniture() {
        let mut home = test_home();
        home.base_plan_locked = true;
        home.walls.push(wall(
            "wall",
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 0.0),
            10.0,
        ));
        home.rooms
            .push(room("room", Vec2::new(0.0, 0.0), Vec2::new(50.0, 50.0)));
        home.polylines.push(polyline("polyline", 20.0));
        home.dimension_lines
            .push(dimension("dimension", 80.0, 30.0));
        home.labels.push(label("label", Vec2::new(40.0, 40.0)));

        let mut movable_deco = piece("movable-deco", 60.0, 60.0, 20.0, 20.0, 0.0);
        movable_deco.movable = true;
        movable_deco.door_or_window = false;
        home.furniture.push(movable_deco);

        let mut fixed_appliance = piece("fixed-appliance", 70.0, 70.0, 20.0, 20.0, 0.0);
        fixed_appliance.movable = false;
        fixed_appliance.door_or_window = false;
        home.furniture.push(fixed_appliance);

        let mut door = piece("door", 80.0, 80.0, 20.0, 20.0, 0.0);
        door.movable = true;
        door.door_or_window = true;
        home.furniture.push(door);

        let index = build_index(&home);
        let selected = index.intersecting_rectangle(ModelRect::new(
            Vec2::new(-10.0, -10.0),
            Vec2::new(100.0, 100.0),
        ));
        assert_eq!(
            selected,
            vec![source(PlanItemKind::Furniture, "movable-deco")]
        );
    }

    #[test]
    fn zero_size_rectangle_never_selects_anything_even_when_it_sits_inside_an_item() {
        let mut home = test_home();
        home.rooms
            .push(room("room", Vec2::new(0.0, 0.0), Vec2::new(100.0, 100.0)));
        let index = build_index(&home);

        let point_rectangle = ModelRect::new(Vec2::new(50.0, 50.0), Vec2::new(50.0, 50.0));
        assert!(index.intersecting_rectangle(point_rectangle).is_empty());

        let zero_width = ModelRect::new(Vec2::new(50.0, 40.0), Vec2::new(50.0, 60.0));
        assert!(index.intersecting_rectangle(zero_width).is_empty());

        let zero_height = ModelRect::new(Vec2::new(40.0, 50.0), Vec2::new(60.0, 50.0));
        assert!(index.intersecting_rectangle(zero_height).is_empty());

        // Sanity check: a non-degenerate rectangle over the same area does select it.
        let real_rectangle = ModelRect::new(Vec2::new(40.0, 40.0), Vec2::new(60.0, 60.0));
        assert_eq!(
            index.intersecting_rectangle(real_rectangle),
            vec![source(PlanItemKind::Room, "room")]
        );
    }

    #[test]
    fn press_selection_kind_routes_move_vs_rectangle_like_java_selection_state() {
        let mut home = test_home();
        home.rooms
            .push(room("room", Vec2::new(0.0, 0.0), Vec2::new(50.0, 50.0)));
        let index = build_index(&home);
        let on_item = Vec2::new(25.0, 25.0);
        let empty_space = Vec2::new(500.0, 500.0);

        // Non-touch pointer, item under cursor, no shift => move.
        assert_eq!(
            index.press_selection_kind(on_item, false),
            PressSelectionKind::Move
        );
        // Non-touch pointer, item under cursor, shift held => rectangle (so
        // shift+drag over a selected item still starts a marquee, not a move).
        assert_eq!(
            index.press_selection_kind(on_item, true),
            PressSelectionKind::Rectangle
        );
        // Non-touch pointer, empty space, no shift => rectangle.
        assert_eq!(
            index.press_selection_kind(empty_space, false),
            PressSelectionKind::Rectangle
        );
        // Non-touch pointer, empty space, shift held => rectangle.
        assert_eq!(
            index.press_selection_kind(empty_space, true),
            PressSelectionKind::Rectangle
        );

        let touch_interaction = PlanInteractionOptions {
            pointer_kind: PointerKind::Touch,
            ..PlanInteractionOptions::default()
        };
        let touch_index = PlanHitTestIndex::from_home(
            &home,
            viewport(),
            &display_options(&home),
            &touch_interaction,
        );
        // Touch pointer always starts in the move state when shift isn't held,
        // regardless of whether an item sits under the finger.
        assert_eq!(
            touch_index.press_selection_kind(empty_space, false),
            PressSelectionKind::Move
        );
        assert_eq!(
            touch_index.press_selection_kind(on_item, false),
            PressSelectionKind::Move
        );
        assert_eq!(
            touch_index.press_selection_kind(on_item, true),
            PressSelectionKind::Rectangle
        );
    }

    #[test]
    fn rectangle_selection_press_deselects_all_only_on_empty_space_without_shift() {
        let mut home = test_home();
        home.rooms
            .push(room("room", Vec2::new(0.0, 0.0), Vec2::new(50.0, 50.0)));
        let index = build_index(&home);
        let current = vec![source(PlanItemKind::Room, "room")];
        let on_item = Vec2::new(25.0, 25.0);
        let empty_space = Vec2::new(500.0, 500.0);

        assert_eq!(
            index.rectangle_selection_press(empty_space, false, &current),
            Vec::<PrimitiveSource>::new()
        );
        assert_eq!(
            index.rectangle_selection_press(empty_space, true, &current),
            current
        );
        assert_eq!(
            index.rectangle_selection_press(on_item, false, &current),
            current
        );
        assert_eq!(
            index.rectangle_selection_press(on_item, true, &current),
            current
        );
    }

    #[test]
    fn rectangle_selection_drag_combines_pressed_selection_with_rectangle_contents_under_shift() {
        let mut home = test_home();
        home.rooms
            .push(room("a", Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)));
        home.rooms
            .push(room("b", Vec2::new(100.0, 0.0), Vec2::new(110.0, 10.0)));
        home.rooms
            .push(room("c", Vec2::new(200.0, 0.0), Vec2::new(210.0, 10.0)));
        let index = build_index(&home);
        let a = source(PlanItemKind::Room, "a");
        let b = source(PlanItemKind::Room, "b");
        let c = source(PlanItemKind::Room, "c");
        // Rectangle covers b and c, but not a.
        let rectangle = ModelRect::new(Vec2::new(90.0, -10.0), Vec2::new(220.0, 20.0));

        // Shift held: a (not re-covered) stays, b (pressed and re-covered) is
        // toggled off, c (not pressed, covered) is added.
        let pressed = vec![a.clone(), b.clone()];
        let dragged = index.rectangle_selection_drag(rectangle, true, &pressed);
        assert_eq!(dragged, vec![a.clone(), c.clone()]);

        // No shift: the rectangle's contents replace the selection outright.
        let pressed_empty: Vec<PrimitiveSource> = Vec::new();
        let dragged_no_shift = index.rectangle_selection_drag(rectangle, false, &pressed_empty);
        assert_eq!(dragged_no_shift, vec![b.clone(), c.clone()]);

        // Faithful corner case: Java's non-shift branch still special-cases
        // items already present in `selectedItemsMousePressed`, excluding them
        // from the freshly-built list even though it started empty. This can't
        // arise from `rectangle_selection_press` (which always empties
        // `pressed_selection` when shift isn't held) but is exercised here to
        // pin the literal translation of `updateSelectedItems`.
        let dragged_no_shift_with_pressed =
            index.rectangle_selection_drag(rectangle, false, &pressed);
        assert_eq!(dragged_no_shift_with_pressed, vec![c]);
    }

    #[test]
    fn rectangle_selection_click_toggles_the_single_item_under_cursor() {
        let mut home = test_home();
        home.rooms
            .push(room("a", Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)));
        home.rooms
            .push(room("b", Vec2::new(100.0, 0.0), Vec2::new(110.0, 10.0)));
        let index = build_index(&home);
        let a = source(PlanItemKind::Room, "a");
        let b = source(PlanItemKind::Room, "b");
        let on_a = Vec2::new(5.0, 5.0);
        let on_b = Vec2::new(105.0, 5.0);
        let empty_space = Vec2::new(500.0, 500.0);

        // Toggling off an already-selected item under the cursor.
        assert_eq!(
            index.rectangle_selection_click(on_a, std::slice::from_ref(&a)),
            Vec::<PrimitiveSource>::new()
        );
        // Toggling on a new item appends it.
        assert_eq!(
            index.rectangle_selection_click(on_b, std::slice::from_ref(&a)),
            vec![a.clone(), b]
        );
        // Nothing under the cursor leaves the selection untouched.
        assert_eq!(
            index.rectangle_selection_click(empty_space, std::slice::from_ref(&a)),
            vec![a]
        );
        assert_eq!(
            index.rectangle_selection_click(empty_space, &[]),
            Vec::<PrimitiveSource>::new()
        );
    }

    #[test]
    fn shift_click_end_to_end_adds_and_removes_a_single_item_without_disturbing_the_rest() {
        let mut home = test_home();
        home.rooms
            .push(room("a", Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)));
        home.rooms
            .push(room("b", Vec2::new(100.0, 0.0), Vec2::new(110.0, 10.0)));
        let index = build_index(&home);
        let a = source(PlanItemKind::Room, "a");
        let b = source(PlanItemKind::Room, "b");
        let on_b = Vec2::new(105.0, 5.0);
        let on_a = Vec2::new(5.0, 5.0);

        // Shift-clicking b while a is selected adds b to the selection.
        let current = vec![a.clone()];
        let pressed = index.rectangle_selection_press(on_b, true, &current);
        let after_click = index.rectangle_selection_click(on_b, &pressed);
        assert_eq!(after_click, vec![a.clone(), b]);

        // Shift-clicking a again (now part of a multi-selection) removes it.
        let pressed_again = index.rectangle_selection_press(on_a, true, &after_click);
        let after_second_click = index.rectangle_selection_click(on_a, &pressed_again);
        assert_eq!(after_second_click, vec![source(PlanItemKind::Room, "b")]);
    }

    #[test]
    fn plain_press_on_empty_canvas_deselects_then_drag_selects_only_the_new_rectangle() {
        let mut home = test_home();
        home.rooms
            .push(room("a", Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)));
        home.rooms
            .push(room("b", Vec2::new(100.0, 0.0), Vec2::new(110.0, 10.0)));
        home.rooms
            .push(room("c", Vec2::new(200.0, 0.0), Vec2::new(210.0, 10.0)));
        let index = build_index(&home);
        let previous_selection = vec![source(PlanItemKind::Room, "c")];
        let empty_space = Vec2::new(500.0, 500.0);

        let pressed = index.rectangle_selection_press(empty_space, false, &previous_selection);
        assert!(pressed.is_empty());

        let rectangle = ModelRect::new(Vec2::new(-10.0, -10.0), Vec2::new(120.0, 20.0));
        let dragged = index.rectangle_selection_drag(rectangle, false, &pressed);
        assert_eq!(
            dragged,
            vec![
                source(PlanItemKind::Room, "a"),
                source(PlanItemKind::Room, "b"),
            ]
        );
    }

    #[test]
    fn combined_all_levels_selection_matches_java_boolean_and() {
        assert!(combined_all_levels_selection(true, true));
        assert!(!combined_all_levels_selection(true, false));
        assert!(!combined_all_levels_selection(false, true));
        assert!(!combined_all_levels_selection(false, false));
    }

    #[test]
    fn toggle_item_selection_adds_or_removes_independently_of_press_state() {
        let a = source(PlanItemKind::Room, "a");
        let b = source(PlanItemKind::Room, "b");
        let selection = vec![a.clone()];
        let with_b = toggle_item_selection(b.clone(), &selection);
        assert_eq!(with_b, vec![a.clone(), b.clone()]);
        let without_a = toggle_item_selection(a, &with_b);
        assert_eq!(without_a, vec![b]);
    }

    #[test]
    fn select_all_uses_java_rectangle_order_and_respects_base_plan_lock() {
        let mut home = test_home();
        home.compass.visible = true;
        home.walls.push(wall(
            "wall",
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 0.0),
            10.0,
        ));
        home.rooms
            .push(room("room", Vec2::new(0.0, 0.0), Vec2::new(50.0, 50.0)));
        home.dimension_lines
            .push(dimension("dimension", 80.0, 30.0));
        home.polylines.push(polyline("polyline", 20.0));
        home.labels.push(label("label", Vec2::new(40.0, 40.0)));

        let mut movable_deco = piece("movable-deco", 60.0, 60.0, 20.0, 20.0, 0.0);
        movable_deco.movable = true;
        movable_deco.door_or_window = false;
        home.furniture.push(movable_deco);

        let mut fixed_appliance = piece("fixed-appliance", 70.0, 70.0, 20.0, 20.0, 0.0);
        fixed_appliance.movable = false;
        home.furniture.push(fixed_appliance);

        let unlocked_index = build_index(&home);
        assert_eq!(
            unlocked_index.select_all(),
            vec![
                source(PlanItemKind::Wall, "wall"),
                source(PlanItemKind::Room, "room"),
                source(PlanItemKind::DimensionLine, "dimension"),
                source(PlanItemKind::Polyline, "polyline"),
                source(PlanItemKind::Label, "label"),
                source(PlanItemKind::Furniture, "movable-deco"),
                source(PlanItemKind::Furniture, "fixed-appliance"),
                source(PlanItemKind::Compass, home.compass.id.as_str()),
            ]
        );

        home.base_plan_locked = true;
        let locked_index = build_index(&home);
        assert_eq!(
            locked_index.select_all(),
            vec![source(PlanItemKind::Furniture, "movable-deco")]
        );
    }
}
