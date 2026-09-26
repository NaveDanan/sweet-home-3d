//! Deterministic Sweet Home 3D camera-path and MJPEG QuickTime foundation.

mod jpeg;
mod movie;
mod path;
mod render;

pub use jpeg::{
    JavaJfifDensityUnit, JavaJpegMetadata, JavaJpegSubsampling, JavaJpegWriteOptions,
    JdkImageIoConfig, JdkImageIoEncoder, JdkImageIoError, JdkImageIoProvider,
};
pub use movie::{
    MjpegFrame, MovieError, QuickTimeMode, QuickTimeMovie, QuickTimeOptions, mux_mjpeg_mov,
};
pub use path::{
    VideoFrameCamera, VideoPath, VideoPathError, VideoPathOptions, interpolate_camera_path,
};
pub use render::{
    EncodedVideo, HomeEncodedVideo, HomeVideoError, HomeVideoExportOptions, JpegEncoderMode,
    VideoError, VideoExportOptions, VideoLightingMode, VideoProgress, VideoQuality,
    VideoRenderPath, export_home_mjpeg_video, export_mjpeg_video,
    export_mjpeg_video_with_frame_renderer, export_projected_home_mjpeg_video,
    export_raster_mjpeg_video,
};

pub const VIDEO_EXPORT_COMPATIBILITY_GAPS: &[&str] = &[
    "JMF Processor/DataSink runtime negotiation is replaced by an exact self-contained JMF atom-layout compatibility mode",
    "modern movies use deterministic Rust JPEG by default; JMF compatibility mode uses the exact bundled JDK 8 ImageIO JPEG provider",
    "the Java exporter is JPEG-only and silent; non-JPEG codecs, audio tracks, edit lists, metadata, and files above 4 GiB aren't supported",
    "the app implements VideoPanel presets, progress/cancellation, and save; exact Swing path playback/preview pixels and platform media registration remain open",
    "per-frame compass/time sunsky is available through the home-aware export entry points; export_mjpeg_video intentionally keeps static lighting",
    "per-frame animated furniture, level visibility, and other non-lighting scene mutations aren't implemented",
    "video sunsky inherits sh3d-photo's documented spectral, sky-texture IBL, and time-zone edge-case approximations",
];
