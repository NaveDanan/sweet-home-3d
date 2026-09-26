//! Deterministic bounded offline photo renderer for Sweet Home 3D scenes.
//!
//! Geometry and content are accepted from `sh3d-scene`; the real-time raster
//! API remains independent. Coordinates use Java's X/elevation/plan-Y world.

mod render;
mod scene;
mod sunsky;

pub use render::{
    CancellationToken, PhotoCameraRay, PhotoDiagnostics, PhotoError, PhotoImage, PhotoProgress,
    PhotoQuality, PhotoRenderOptions, render, render_with_sun_sky, sunflow_camera_ray,
};
pub use scene::{
    PhotoCamera, PhotoCullFace, PhotoLens, PhotoLight, PhotoMaterial, PhotoScene, PhotoTexture,
    PhotoTriangle, PhotoVertex,
};
pub use sunsky::{PhotoSunSky, PhotoSunSkyError, PhotoTimeZoneResolution};

/// Source-audited gaps relative to the Java Sunflow and YafaRay backends.
pub const PHOTO_RENDERER_COMPATIBILITY_GAPS: &[&str] = &[
    "Sunflow's spectral direct-sun attenuation and histogram importance sampling are approximated by Perez sky color and deterministic fixed sampling",
    "Sunflow's distant sphere-light radiometry is integrated as a four-sample angular disk rather than traced as geometry",
    "sky-texture image-based lighting, path GI, and observer/aerial renderer reinitialization after an active-camera kind change aren't implemented",
    "a missing platform-default compass time zone falls back deterministically to UTC",
    "IANA rules come from the locked chrono-tz database; DST gap/overlap handling may differ from the JRE time-zone database",
    "room ceiling lights use projected room height instead of the nearest top-level wall height",
    "furniture sphere-light radiance uses SceneGraph's projected color because raw source power isn't retained",
    "Sunflow photon caustics aren't implemented; untextured transparent materials use matching ETA/color absorption ray refraction",
    "thin-lens focus distance and radius are caller options because photo-dialog values aren't in SceneGraph",
    "YafaRay integration, adaptive Sunflow bucket sampling, and renderer-specific photo dialog settings aren't implemented",
];
