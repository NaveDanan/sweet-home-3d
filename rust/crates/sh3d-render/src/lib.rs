//! Backend-neutral geometry for the 2D plan and 3D viewport.

mod background_image;
pub mod drawing_view;
pub mod elevation_format;
mod finish_displacement;
mod finish_tile_joints;
mod label3d;
mod plan_assets;
mod plan_display_list;
mod plan_interaction;
mod plan_ruler;
mod plan_text;
pub mod plan_wheel;
mod raster3d;
mod terrain_plan;
pub mod text_fonts;
mod texture_alpha;
mod wall_pattern;
pub mod wall_view;

pub use background_image::*;
pub use plan_assets::*;
pub use plan_display_list::*;
pub use plan_interaction::*;
pub use plan_ruler::*;
pub use plan_text::*;
pub use raster3d::*;
pub use terrain_plan::*;
pub use texture_alpha::*;
pub use wall_pattern::*;

use glam::Vec2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanTransform {
    pub origin_px: Vec2,
    pub pixels_per_centimeter: f32,
    pub rotation_radians: f32,
    pub rotation_center_px: Vec2,
    pub view_offset_px: Vec2,
}

impl PlanTransform {
    pub fn new(origin_px: Vec2, pixels_per_centimeter: f32) -> Self {
        assert!(pixels_per_centimeter.is_finite() && pixels_per_centimeter > 0.0);
        Self {
            origin_px,
            pixels_per_centimeter,
            rotation_radians: 0.0,
            rotation_center_px: Vec2::ZERO,
            view_offset_px: Vec2::ZERO,
        }
    }

    pub fn with_view(mut self, rotation_radians: f32, center_px: Vec2, offset_px: Vec2) -> Self {
        self.rotation_radians = rotation_radians;
        self.rotation_center_px = center_px;
        self.view_offset_px = offset_px;
        self
    }

    fn rotate(vector: Vec2, angle: f32) -> Vec2 {
        let (sin, cos) = angle.sin_cos();
        Vec2::new(
            vector.x * cos - vector.y * sin,
            vector.x * sin + vector.y * cos,
        )
    }

    pub fn model_to_screen(self, point_cm: Vec2) -> Vec2 {
        self.rotation_center_px
            + Self::rotate(
                self.origin_px + point_cm * self.pixels_per_centimeter - self.rotation_center_px,
                self.rotation_radians,
            )
            + self.view_offset_px
    }

    pub fn screen_to_model(self, point_px: Vec2) -> Vec2 {
        (self.rotation_center_px
            + Self::rotate(
                point_px - self.view_offset_px - self.rotation_center_px,
                -self.rotation_radians,
            )
            - self.origin_px)
            / self.pixels_per_centimeter
    }

    pub fn zoom_about(&mut self, screen_anchor: Vec2, factor: f32) {
        let model_anchor = self.screen_to_model(screen_anchor);
        self.pixels_per_centimeter = (self.pixels_per_centimeter * factor).clamp(0.01, 10.0);
        let before = self.model_to_screen(model_anchor);
        self.origin_px += Self::rotate(screen_anchor - before, -self.rotation_radians);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_transform_round_trips() {
        let transform = PlanTransform::new(Vec2::new(20.0, 30.0), 0.5);
        let model = Vec2::new(160.0, -20.0);
        let screen = transform.model_to_screen(model);
        assert!((transform.screen_to_model(screen) - model).length() < 0.0001);
    }

    #[test]
    fn zoom_keeps_anchor_stable() {
        let mut transform = PlanTransform::new(Vec2::new(10.0, 20.0), 0.5);
        let anchor = Vec2::new(250.0, 180.0);
        let model_before = transform.screen_to_model(anchor);
        transform.zoom_about(anchor, 2.0);
        assert!((transform.model_to_screen(model_before) - anchor).length() < 0.0001);
    }

    #[test]
    fn rotated_plan_transform_round_trips_and_keeps_zoom_anchor() {
        let mut transform = PlanTransform::new(Vec2::new(20.0, 30.0), 0.5).with_view(
            std::f32::consts::FRAC_PI_2,
            Vec2::new(400.0, 300.0),
            Vec2::new(75.0, -40.0),
        );
        let model = Vec2::new(160.0, -20.0);
        let screen = transform.model_to_screen(model);
        assert!((transform.screen_to_model(screen) - model).length() < 0.0001);
        transform.zoom_about(screen, 1.5);
        assert!((transform.model_to_screen(model) - screen).length() < 0.0001);
    }
}
