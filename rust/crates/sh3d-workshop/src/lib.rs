//! Furniture Workshop: generating catalog-ready furniture from photographs.
//!
//! This crate holds the model-facing half of the workshop. It is deliberately
//! free of UI so it can be tested end to end without a window:
//!
//! * [`generator`] defines the backend-neutral request, progress, and result
//!   contract.
//! * [`backends`] adapts the local inference servers the workshop can drive.
//! * [`http`] is the small blocking HTTP/1.1 client those backends use.
//! * [`gltf`] decodes the GLB that generators return.
//! * [`asset`] is the editable mesh/material/texture model the user works on.
//! * [`obj`] writes that asset back out as the OBJ bundle the catalog stores.
//!
//! # Backends and licensing
//!
//! The desktop app downloads and manages a local Hunyuan3D mini runtime after
//! explicit first-run consent. Its community licence excludes the EU, the UK
//! and South Korea and is surfaced before download and in the workshop window.
//! The `trellis2cpp` adapter remains available for compatible future servers.
//!
//! # Pipeline
//!
//! ```text
//! photo ──▶ AssetGenerator ──▶ GLB ──▶ WorkshopAsset ──▶ edits ──▶ OBJ bundle
//! ```

pub mod asset;
pub mod backends;
pub mod generator;
pub mod gltf;
pub mod http;
pub mod obj;
pub mod preview;
pub mod testing;

pub use asset::{
    AssetBounds, AssetDimensions, AssetError, AssetLimits, WorkshopAsset, WorkshopMaterial,
    WorkshopMesh, WorkshopTexture,
};
pub use backends::{BackendConfig, BackendKind, Hunyuan3dBackend, Trellis2Backend};
pub use generator::{
    AssetGenerator, GeneratedAsset, GenerationError, GenerationProgress, GenerationQuality,
    GenerationRequest, GenerationStage, SourceImage,
};
pub use gltf::{
    DecodedGltf, GltfDiagnostics, GltfError, GltfExternalFiles, GltfLimits, GltfTextureBinding,
    GltfTextureRole, decode_gltf, decode_gltf_with_external_files, external_uri_relative_path,
};
pub use http::{HttpClient, HttpError, HttpLimits, ServerUrl};
pub use obj::{BundleError, BundleOptions, WorkshopBundle, write_bundle};
pub use preview::{PreviewOptions, render_preview};
