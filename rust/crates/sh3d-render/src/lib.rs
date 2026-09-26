//! Backend-neutral geometry for the 2D plan and 3D viewport.

mod background_image;
mod plan_assets;
mod plan_display_list;
mod plan_interaction;
mod plan_ruler;
mod plan_text;
pub mod plan_wheel;
mod raster3d;
mod label3d;
pub mod text_fonts;

pub use background_image::*;
pub use plan_assets::*;
pub use plan_display_list::*;
pub use plan_interaction::*;
pub use plan_ruler::*;
pub use plan_text::*;
pub use raster3d::*;

use glam::Vec2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanTransform {
    pub origin_px: Vec2,
    pub pixels_per_centimeter: f32,
}

impl PlanTransform {
    pub fn new(origin_px: Vec2, pixels_per_centimeter: f32) -> Self {
        assert!(pixels_per_centimeter.is_finite() && pixels_per_centimeter > 0.0);
        Self {
            origin_px,
            pixels_per_centimeter,
        }
    }

    pub fn model_to_screen(self, point_cm: Vec2) -> Vec2 {
        self.origin_px + point_cm * self.pixels_per_centimeter
    }

    pub fn screen_to_model(self, point_px: Vec2) -> Vec2 {
        (point_px - self.origin_px) / self.pixels_per_centimeter
    }

    pub fn zoom_about(&mut self, screen_anchor: Vec2, factor: f32) {
        let model_anchor = self.screen_to_model(screen_anchor);
        self.pixels_per_centimeter = (self.pixels_per_centimeter * factor).clamp(0.01, 10.0);
        self.origin_px = screen_anchor - model_anchor * self.pixels_per_centimeter;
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
}
