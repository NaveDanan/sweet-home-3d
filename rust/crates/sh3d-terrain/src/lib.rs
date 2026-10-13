//! Derived terrain geometry shared by every consumer of the Home Model.
//!
//! The authored model lives in [`sh3d_core::terrain`]. This crate evaluates it
//! into deterministic surfaces (constrained Delaunay TINs built with `spade`)
//! and provides the shared operations every presentation must use: elevation
//! and normal sampling, contours, slopes, sections, mesh generation, survey
//! import, and cut/fill comparison. Nothing here depends on egui, Unreal or
//! file dialogs.
pub mod evaluate;
pub mod import;
pub mod issue;
pub mod path;
pub mod polygon;
pub mod surface;
mod tin;
pub mod volume;
pub mod wall;

pub use evaluate::{
    TerrainEvaluation, analysis_region, cached_evaluation, evaluate, evaluate_cached,
    evaluate_cached_cancellable, evaluate_cancellable, last_valid_evaluation, sample_sketch_link,
    source_hash,
};
pub use issue::{IssueCode, Severity, TerrainIssue};
pub use surface::{
    ContourLine, FlowArrow, Grade, ProfileRun, Slope, Surface, TerrainMesh, format_grade,
    grade_between,
};
pub use tin::Z_TOLERANCE_CM;
pub use volume::{CutFill, cut_fill};
pub use wall::{PathGeometry, RetainingWallGeometry, Strip};
