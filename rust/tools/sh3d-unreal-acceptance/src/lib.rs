//! Versioned report types for packaged Unreal viewer acceptance runs.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const REPORT_SCHEMA_VERSION: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FixtureDescription {
    pub name: String,
    pub version: u32,
    pub path: String,
    pub wall_count: usize,
    pub room_count: usize,
    pub furniture_count: usize,
    pub scene_object_count: usize,
    pub visible_triangle_count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GpuController {
    pub name: String,
    pub driver_version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AcceptanceMeasurements {
    pub initial_generation_ready_ms: Metric<f64>,
    pub state_updates: BTreeMap<String, LatencyDistribution>,
    pub geometry_updates: BTreeMap<String, LatencyDistribution>,
    pub restart_recovery_ms: Metric<f64>,
    pub wgpu_fallback_ms: Metric<f64>,
    pub embedding_state: Metric<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LatencyDistribution {
    pub sample_count: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub peak_ms: f64,
    pub budget_ms: f64,
    pub target_met: bool,
}

impl LatencyDistribution {
    #[must_use]
    pub fn from_samples(samples: &[f64], budget_ms: f64) -> Option<Self> {
        if samples.is_empty() || !budget_ms.is_finite() || budget_ms <= 0.0 {
            return None;
        }
        let mut ordered = samples
            .iter()
            .copied()
            .filter(|sample| sample.is_finite() && *sample >= 0.0)
            .collect::<Vec<_>>();
        if ordered.is_empty() {
            return None;
        }
        ordered.sort_by(f64::total_cmp);
        let percentile = |percent: usize| {
            let index = (ordered.len() * percent).div_ceil(100).saturating_sub(1);
            ordered[index]
        };
        let p95_ms = percentile(95);
        Some(Self {
            sample_count: ordered.len(),
            p50_ms: percentile(50),
            p95_ms,
            peak_ms: *ordered.last().expect("samples are non-empty"),
            budget_ms,
            target_met: p95_ms <= budget_ms,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FrameDistribution {
    pub sample_count: usize,
    pub sample_window_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub peak_ms: f64,
    pub average_fps: f64,
    pub target_met: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct QualityTransitionEvidence {
    pub interactive_observed: bool,
    pub settle_delay_ms: f64,
    pub settled_observed: bool,
    pub convergence_gate_matched: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProtocolPathEvidence {
    pub live_update_paths: u32,
    pub recovery_snapshot_paths: u32,
    pub routine_full_scene_rebuilds: u64,
    pub rebuilt_scene_objects: u64,
    pub retained_scene_objects: u64,
    pub runtime_shader_compiles: u64,
    pub camera_continuity: bool,
    pub converged_recovery: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CacheEvidence {
    pub live_assets: u64,
    pub pinned_assets: u64,
    pub resident_assets: u64,
    pub reusable_assets: u64,
    pub evicted_assets: u64,
    pub disk_resident_assets: u64,
    pub reloaded_assets: u64,
    pub reuses: u64,
    pub resident_bytes: u64,
    pub budget_bytes: u64,
    pub disk_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AcceptanceReport {
    pub schema_version: u32,
    pub generated_unix_ms: u128,
    pub platform: String,
    pub app_executable: String,
    pub viewer_executable: String,
    pub session_directory: String,
    pub fixture: FixtureDescription,
    pub gpu_controllers: Metric<Vec<GpuController>>,
    pub renderer: RendererSample,
    pub measurements: AcceptanceMeasurements,
    pub navigation_frames: Metric<FrameDistribution>,
    pub quality_transition: Metric<QualityTransitionEvidence>,
    pub protocol_paths: Metric<ProtocolPathEvidence>,
    pub cache: Metric<CacheEvidence>,
    pub automated_workflow_coverage: Vec<String>,
    pub target_misses: Vec<String>,
    pub accepted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum Metric<T> {
    Available { value: T },
    Unavailable { reason: String },
}

impl<T> Metric<T> {
    #[must_use]
    pub fn available(value: T) -> Self {
        Self::Available { value }
    }

    #[must_use]
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable {
            reason: reason.into(),
        }
    }

    #[must_use]
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Available { value } => Some(value),
            Self::Unavailable { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RendererCapabilities {
    pub hardware_ray_tracing: Metric<bool>,
    pub lumen_global_illumination: Metric<bool>,
    pub lumen_reflections: Metric<bool>,
    pub lumen_hit_lighting: Metric<bool>,
    pub nanite: Metric<bool>,
    pub virtual_shadow_maps: Metric<bool>,
    pub megalights: Metric<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RendererViewport {
    pub quality_state: Metric<String>,
    pub convergence_gate: Metric<String>,
    pub internal_width: Metric<u64>,
    pub internal_height: Metric<u64>,
    pub lumen_mode: Metric<String>,
    pub rendering_suspended: Metric<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RendererSample {
    pub protocol_version: u64,
    pub renderer: String,
    pub ready: bool,
    pub rhi: Metric<String>,
    pub triangle_count: Metric<u64>,
    pub section_count: Metric<u64>,
    pub frames_per_second: Metric<f64>,
    pub average_frame_ms: Metric<f64>,
    pub peak_frame_ms: Metric<f64>,
    pub viewer_scene_build_ms: Metric<f64>,
    pub viewport: RendererViewport,
    pub capabilities: RendererCapabilities,
}

pub fn assess_report(report: &mut AcceptanceReport) {
    let mut misses = Vec::new();
    if report.fixture.scene_object_count < 1_000 {
        misses.push(format!(
            "fixture has {} Scene Objects; target is 1000",
            report.fixture.scene_object_count
        ));
    }
    if report.fixture.visible_triangle_count < 5_000_000 {
        misses.push(format!(
            "fixture has {} visible triangles; target is 5000000",
            report.fixture.visible_triangle_count
        ));
    }
    if report.renderer.section_count.value().copied().unwrap_or(0) < 1_000 {
        misses.push("renderer did not load 1000 target-scale sections".to_owned());
    }
    if report.renderer.triangle_count.value().copied().unwrap_or(0) < 5_000_000 {
        misses.push("renderer did not load 5000000 target-scale triangles".to_owned());
    }
    if !matches!(&report.gpu_controllers, Metric::Available { value } if !value.is_empty()) {
        misses.push("GPU and driver evidence was not available".to_owned());
    }
    for (name, metric) in [
        (
            "hardware ray tracing",
            &report.renderer.capabilities.hardware_ray_tracing,
        ),
        (
            "Lumen global illumination",
            &report.renderer.capabilities.lumen_global_illumination,
        ),
        (
            "Lumen reflections",
            &report.renderer.capabilities.lumen_reflections,
        ),
        (
            "Lumen Hit Lighting",
            &report.renderer.capabilities.lumen_hit_lighting,
        ),
    ] {
        if metric.value() != Some(&true) {
            misses.push(format!("renderer did not demonstrate {name}"));
        }
    }
    if report
        .renderer
        .viewport
        .internal_height
        .value()
        .copied()
        .unwrap_or(0)
        < 720
    {
        misses.push("renderer did not preserve the 720-internal-pixel floor".to_owned());
    }
    if report
        .renderer
        .viewport
        .quality_state
        .value()
        .map(String::as_str)
        != Some("Settled")
    {
        misses.push("renderer did not finish in Settled Quality".to_owned());
    }
    if report
        .renderer
        .viewport
        .lumen_mode
        .value()
        .map(String::as_str)
        != Some("hit_lighting")
    {
        misses.push("renderer did not report the hit_lighting Lumen mode".to_owned());
    }
    for class in [
        "camera",
        "transform",
        "visibility",
        "selection",
        "hover",
        "material_parameter",
        "cached_texture",
        "individual_light",
        "environment_scalar",
    ] {
        if !report.measurements.state_updates.contains_key(class) {
            misses.push(format!("state-update evidence is missing {class}"));
        }
    }
    for class in [
        "furniture",
        "wall",
        "room",
        "opening",
        "mesh",
        "new_texture",
        "shader_family",
    ] {
        if !report.measurements.geometry_updates.contains_key(class) {
            misses.push(format!("geometry-update evidence is missing {class}"));
        }
    }
    for (class, latency) in &report.measurements.state_updates {
        if latency.sample_count < 20 {
            misses.push(format!("{class} has fewer than 20 state-update samples"));
        }
        if !latency.target_met {
            misses.push(format!(
                "{class} p95 {:.3} ms exceeds {:.0} ms",
                latency.p95_ms, latency.budget_ms
            ));
        }
    }
    for (class, latency) in &report.measurements.geometry_updates {
        if latency.sample_count < 8 {
            misses.push(format!("{class} has fewer than 8 geometry-update samples"));
        }
        if !latency.target_met {
            misses.push(format!(
                "{class} p95 {:.3} ms exceeds {:.0} ms",
                latency.p95_ms, latency.budget_ms
            ));
        }
    }
    match &report.navigation_frames {
        Metric::Available { value }
            if value.sample_count > 0 && value.sample_window_ms >= 2_000.0 && value.target_met => {}
        Metric::Available { value } => misses.push(format!(
            "navigation evidence missed its target: {} samples over {:.0} ms, {:.2} FPS, {:.3} ms p95",
            value.sample_count, value.sample_window_ms, value.average_fps, value.p95_ms
        )),
        Metric::Unavailable { reason } => {
            misses.push(format!("navigation evidence unavailable: {reason}"));
        }
    }
    match &report.quality_transition {
        Metric::Available { value }
            if value.interactive_observed
                && value.settle_delay_ms >= 250.0
                && value.settled_observed
                && value.convergence_gate_matched => {}
        Metric::Available { value } => misses.push(format!(
            "quality transition evidence is incomplete: interactive={} settle_ms={:.3} settled={} converged={}",
            value.interactive_observed,
            value.settle_delay_ms,
            value.settled_observed,
            value.convergence_gate_matched
        )),
        Metric::Unavailable { reason } => {
            misses.push(format!("quality transition evidence unavailable: {reason}"));
        }
    }
    for (name, metric, budget) in [
        (
            "initial generation readiness",
            &report.measurements.initial_generation_ready_ms,
            3_000.0,
        ),
        (
            "wgpu fallback",
            &report.measurements.wgpu_fallback_ms,
            500.0,
        ),
    ] {
        match metric {
            Metric::Available { value } if *value <= budget => {}
            Metric::Available { value } => misses.push(format!(
                "{name} took {value:.3} ms; target is {budget:.0} ms"
            )),
            Metric::Unavailable { reason } => {
                misses.push(format!("{name} was not demonstrated: {reason}"));
            }
        }
    }
    if !matches!(report.measurements.restart_recovery_ms, Metric::Available { value } if value > 0.0)
    {
        misses.push("Unreal restart recovery was not demonstrated".to_owned());
    }
    if report
        .measurements
        .embedding_state
        .value()
        .map(String::as_str)
        != Some("embedded")
    {
        misses.push("native packaged viewer embedding was not demonstrated".to_owned());
    }
    match &report.protocol_paths {
        Metric::Available { value }
            if value.live_update_paths == 1
                && value.recovery_snapshot_paths == 1
                && value.routine_full_scene_rebuilds == 0
                && value.runtime_shader_compiles == 0
                && value.camera_continuity
                && value.converged_recovery => {}
        Metric::Available { value } => misses.push(format!(
            "protocol-path evidence is invalid: live={} recovery={} rebuilds={} shader_compiles={} camera_continuity={} converged_recovery={}",
            value.live_update_paths,
            value.recovery_snapshot_paths,
            value.routine_full_scene_rebuilds,
            value.runtime_shader_compiles,
            value.camera_continuity,
            value.converged_recovery
        )),
        Metric::Unavailable { reason } => {
            misses.push(format!("protocol-path evidence unavailable: {reason}"));
        }
    }
    match &report.cache {
        Metric::Available { value }
            if value.live_assets > 0
                && value.pinned_assets == value.live_assets
                && value.resident_assets > 0
                && value.reusable_assets > 0
                && value.disk_resident_assets > 0
                && value.reuses > 0
                && value.resident_bytes <= value.budget_bytes
                && value.budget_bytes > 0 => {}
        Metric::Available { value } => misses.push(format!(
            "asset-cache evidence is incomplete: live={} pinned={} resident={} reusable={} disk={} reuses={} bytes={}/{}",
            value.live_assets,
            value.pinned_assets,
            value.resident_assets,
            value.reusable_assets,
            value.disk_resident_assets,
            value.reuses,
            value.resident_bytes,
            value.budget_bytes
        )),
        Metric::Unavailable { reason } => {
            misses.push(format!("asset-cache evidence unavailable: {reason}"));
        }
    }
    report.target_misses = misses;
    report.accepted = report.target_misses.is_empty();
}

impl RendererSample {
    pub fn from_status(status: &Value) -> Result<Self, String> {
        let protocol_version = status
            .get("protocol_version")
            .and_then(Value::as_u64)
            .ok_or_else(|| "renderer status has no protocol_version".to_owned())?;
        let renderer = status
            .get("renderer")
            .and_then(Value::as_str)
            .ok_or_else(|| "renderer status has no renderer name".to_owned())?
            .to_owned();
        let ready = status
            .get("ready")
            .and_then(Value::as_bool)
            .ok_or_else(|| "renderer status has no ready state".to_owned())?;

        Ok(Self {
            protocol_version,
            renderer,
            ready,
            rhi: string_metric(status, "rhi"),
            triangle_count: u64_metric(status, "triangle_count"),
            section_count: u64_metric(status, "section_count"),
            frames_per_second: f64_metric(status, "fps"),
            average_frame_ms: f64_metric(status, "average_frame_ms"),
            peak_frame_ms: f64_metric(status, "peak_frame_ms"),
            viewer_scene_build_ms: f64_metric(status, "scene_build_ms"),
            viewport: RendererViewport {
                quality_state: string_metric(status, "quality_mode"),
                convergence_gate: string_metric(status, "convergence_gate"),
                internal_width: u64_metric(status, "internal_width"),
                internal_height: u64_metric(status, "internal_height"),
                lumen_mode: string_metric(status, "lumen_mode"),
                rendering_suspended: bool_metric(status, "rendering_suspended"),
            },
            capabilities: RendererCapabilities {
                hardware_ray_tracing: bool_metric(status, "hardware_ray_tracing"),
                lumen_global_illumination: bool_metric(status, "lumen_global_illumination"),
                lumen_reflections: bool_metric(status, "lumen_reflections"),
                lumen_hit_lighting: bool_metric(status, "lumen_hit_lighting"),
                nanite: bool_metric(status, "nanite"),
                virtual_shadow_maps: bool_metric(status, "virtual_shadow_maps"),
                megalights: bool_metric(status, "megalights"),
            },
        })
    }
}

fn missing(field: &str) -> String {
    format!("renderer status protocol does not expose {field}")
}

fn string_metric(value: &Value, field: &str) -> Metric<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(|value| Metric::available(value.to_owned()))
        .unwrap_or_else(|| Metric::unavailable(missing(field)))
}

fn u64_metric(value: &Value, field: &str) -> Metric<u64> {
    value
        .get(field)
        .and_then(Value::as_u64)
        .map(Metric::available)
        .unwrap_or_else(|| Metric::unavailable(missing(field)))
}

fn f64_metric(value: &Value, field: &str) -> Metric<f64> {
    value
        .get(field)
        .and_then(Value::as_f64)
        .map(Metric::available)
        .unwrap_or_else(|| Metric::unavailable(missing(field)))
}

fn bool_metric(value: &Value, field: &str) -> Metric<bool> {
    value
        .get(field)
        .and_then(Value::as_bool)
        .map(Metric::available)
        .unwrap_or_else(|| Metric::unavailable(missing(field)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_metrics_keep_a_machine_readable_reason() {
        let metric = Metric::<f64>::unavailable("protocol does not expose it");
        let json = serde_json::to_value(metric).unwrap();

        assert_eq!(json["status"], "unavailable");
        assert_eq!(json["reason"], "protocol does not expose it");
        assert!(json.get("value").is_none());
    }

    #[test]
    fn renderer_status_maps_current_baseline_fields() {
        let status = serde_json::json!({
            "protocol_version": 3,
            "renderer": "unreal-engine",
            "ready": true,
            "rhi": "D3D12",
            "triangle_count": 1234,
            "section_count": 17,
            "fps": 59.8,
            "average_frame_ms": 16.2,
            "peak_frame_ms": 22.1,
            "scene_build_ms": 8.4,
            "hardware_ray_tracing": true,
            "lumen_global_illumination": true,
            "lumen_reflections": true,
            "lumen_hit_lighting": true,
            "nanite": false,
            "virtual_shadow_maps": true,
            "megalights": false,
            "quality_mode": "Settled",
            "convergence_gate": "0000000000000007",
            "internal_width": 1280,
            "internal_height": 720,
            "lumen_mode": "hit_lighting",
            "rendering_suspended": false
        });

        let sample = RendererSample::from_status(&status).unwrap();

        assert_eq!(sample.protocol_version, 3);
        assert_eq!(sample.triangle_count.value(), Some(&1234));
        assert_eq!(sample.frames_per_second.value(), Some(&59.8));
        assert_eq!(
            sample.capabilities.hardware_ray_tracing.value(),
            Some(&true)
        );
        assert_eq!(sample.capabilities.lumen_hit_lighting.value(), Some(&true));
        assert_eq!(
            sample.viewport.quality_state.value(),
            Some(&"Settled".to_owned())
        );
        assert_eq!(sample.viewport.internal_height.value(), Some(&720));
    }

    #[test]
    fn latency_distribution_uses_nearest_rank_percentiles_and_budget() {
        let samples = (1..=20).map(f64::from).collect::<Vec<_>>();
        let distribution = LatencyDistribution::from_samples(&samples, 19.0).unwrap();

        assert_eq!(distribution.sample_count, 20);
        assert_eq!(distribution.p50_ms, 10.0);
        assert_eq!(distribution.p95_ms, 19.0);
        assert_eq!(distribution.peak_ms, 20.0);
        assert!(distribution.target_met);
    }

    #[test]
    fn report_json_keeps_every_acceptance_field() {
        let sample = RendererSample::from_status(&serde_json::json!({
            "protocol_version": 3,
            "renderer": "unreal-engine",
            "ready": true,
            "triangle_count": 50,
            "section_count": 4
        }))
        .unwrap();
        let report = AcceptanceReport {
            schema_version: REPORT_SCHEMA_VERSION,
            generated_unix_ms: 1,
            platform: "windows".to_owned(),
            app_executable: "app.exe".to_owned(),
            viewer_executable: "viewer.exe".to_owned(),
            session_directory: "session".to_owned(),
            fixture: FixtureDescription {
                name: "fixture".to_owned(),
                version: 1,
                path: "fixture.sh3d".to_owned(),
                wall_count: 8,
                room_count: 3,
                furniture_count: 12,
                scene_object_count: 1_000,
                visible_triangle_count: 5_000_000,
            },
            gpu_controllers: Metric::available(vec![GpuController {
                name: "GPU".to_owned(),
                driver_version: "1.2.3".to_owned(),
            }]),
            renderer: sample,
            measurements: AcceptanceMeasurements {
                initial_generation_ready_ms: Metric::available(125.0),
                state_updates: BTreeMap::from([(
                    "camera".to_owned(),
                    LatencyDistribution::from_samples(&[4.0, 5.0], 100.0).unwrap(),
                )]),
                geometry_updates: BTreeMap::from([(
                    "wall".to_owned(),
                    LatencyDistribution::from_samples(&[14.0, 15.0], 250.0).unwrap(),
                )]),
                restart_recovery_ms: Metric::available(400.0),
                wgpu_fallback_ms: Metric::available(1.0),
                embedding_state: Metric::available("embedded".to_owned()),
            },
            navigation_frames: Metric::available(FrameDistribution {
                sample_count: 120,
                sample_window_ms: 2_000.0,
                p50_ms: 10.0,
                p95_ms: 16.0,
                peak_ms: 19.0,
                average_fps: 80.0,
                target_met: true,
            }),
            quality_transition: Metric::available(QualityTransitionEvidence {
                interactive_observed: true,
                settle_delay_ms: 250.0,
                settled_observed: true,
                convergence_gate_matched: true,
            }),
            protocol_paths: Metric::available(ProtocolPathEvidence {
                live_update_paths: 1,
                recovery_snapshot_paths: 1,
                routine_full_scene_rebuilds: 0,
                rebuilt_scene_objects: 1,
                retained_scene_objects: 999,
                runtime_shader_compiles: 0,
                camera_continuity: true,
                converged_recovery: true,
            }),
            cache: Metric::available(CacheEvidence {
                live_assets: 1,
                pinned_assets: 1,
                resident_assets: 1,
                reusable_assets: 0,
                evicted_assets: 0,
                disk_resident_assets: 1,
                reloaded_assets: 0,
                reuses: 999,
                resident_bytes: 1,
                budget_bytes: 2,
                disk_bytes: 1,
            }),
            automated_workflow_coverage: vec!["snapshots".to_owned()],
            target_misses: Vec::new(),
            accepted: false,
        };

        let json = serde_json::to_value(report).unwrap();
        assert_eq!(json["schema_version"], 2);
        assert_eq!(
            json["gpu_controllers"]["value"][0]["driver_version"],
            "1.2.3"
        );
        assert_eq!(json["renderer"]["triangle_count"]["value"], 50);
        assert_eq!(
            json["renderer"]["frames_per_second"]["status"],
            "unavailable"
        );
        assert_eq!(json["measurements"]["embedding_state"]["value"], "embedded");
        assert_eq!(
            json["measurements"]["state_updates"]["camera"]["p95_ms"],
            5.0
        );
    }
}
