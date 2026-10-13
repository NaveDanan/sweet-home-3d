//! Testable desktop coordination modules kept separate from the native entry point.

pub mod asset_licence_review;
pub mod background_image_dialog;
pub mod camera_dialog;
pub mod camera_photos;
pub mod cinematic_render;
pub mod sky_controls;
pub mod clipboard;
pub mod color_chooser;
pub mod dialog_theme;
pub mod door_window_deformation;
pub mod drawing_set_ui_helpers;
pub mod fab_import;
pub mod fab_library;
pub mod furniture_workshop;
pub mod furniture_workshop_ui;
pub mod help_ui;
pub mod home_furniture_dialog;
pub mod import_wizard;
pub mod level_ui;
pub mod live_viewport;
pub mod materials;
mod materials_preview;
pub mod materials_ui;
pub mod native_print;
pub mod page_setup_dialog;
pub mod picker_history;
pub mod plan_dialog_localization;
pub mod plan_gesture_feedback;
pub mod plan_paint;
pub mod plan_property_dialog;
mod preview_mesh;
pub mod print_preview;
pub mod recovery_coordinator;
pub mod system_fonts;
pub mod terrain_workspace;
pub mod text_completion;
pub mod texture_images;
pub mod theme;
pub mod viewport_navigation;
pub mod window_chrome;
pub mod workshop_runtime;
pub mod workshop_server;

#[cfg(test)]
mod recovery_coordinator_tests;

mod live_bridge_worker;
