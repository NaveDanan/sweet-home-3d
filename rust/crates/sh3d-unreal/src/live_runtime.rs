//! Runtime policy shared by the desktop workflow and the packaged viewer.
//!
//! This module owns the state transitions that must agree across renderers:
//! Model Generation convergence, the Interactive/Settled quality gate, safe
//! Unreal handoff, render suspension, and bounded Visual Asset residency.

use crate::live_ipc::{ModelGeneration, Sha256Digest};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

pub const SETTLED_DELAY: Duration = Duration::from_millis(250);
pub const STATE_UPDATE_BUDGET: Duration = Duration::from_millis(100);
pub const MIXED_GENERATION_BUDGET: Duration = Duration::from_millis(250);
pub const MIN_INTERNAL_HEIGHT: u32 = 720;
pub const MAX_VISUAL_ASSET_CACHE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LiveResource {
    SceneObject(String),
    VisualAsset(Sha256Digest),
    Light(String),
    Environment(String),
    Camera,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityMode {
    Interactive,
    Settled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentationRenderer {
    Wgpu,
    Unreal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateLatencyClass {
    State,
    Geometry,
}

impl UpdateLatencyClass {
    const fn budget(self) -> Duration {
        match self {
            Self::State => STATE_UPDATE_BUDGET,
            Self::Geometry => MIXED_GENERATION_BUDGET,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveViewportObservation {
    Requested {
        generation: ModelGeneration,
        required: BTreeSet<LiveResource>,
        latency_class: UpdateLatencyClass,
    },
    Interaction,
    Panel {
        visible: bool,
        physical_width: u32,
        physical_height: u32,
    },
    Unreal {
        embedded: bool,
        healthy: bool,
        camera_matched: bool,
        hardware_ray_tracing: bool,
    },
}

impl LiveViewportObservation {
    #[must_use]
    pub fn requested(
        generation: ModelGeneration,
        required: BTreeSet<LiveResource>,
        latency_class: UpdateLatencyClass,
    ) -> Self {
        Self::Requested {
            generation,
            required,
            latency_class,
        }
    }

    #[must_use]
    pub const fn interaction() -> Self {
        Self::Interaction
    }

    #[must_use]
    pub const fn panel(visible: bool, physical_width: u32, physical_height: u32) -> Self {
        Self::Panel {
            visible,
            physical_width,
            physical_height,
        }
    }

    #[must_use]
    pub const fn unreal(
        embedded: bool,
        healthy: bool,
        camera_matched: bool,
        hardware_ray_tracing: bool,
    ) -> Self {
        Self::Unreal {
            embedded,
            healthy,
            camera_matched,
            hardware_ray_tracing,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveViewportDecision {
    pub desired_generation: ModelGeneration,
    pub converged: bool,
    pub lagging: BTreeSet<LiveResource>,
    pub mixed_generation_over_budget: bool,
    pub quality: QualityMode,
    pub presentation: PresentationRenderer,
    pub render_suspended: bool,
    pub internal_size: [u32; 2],
    pub hardware_ray_tracing: bool,
}

pub struct LiveViewportPolicy {
    desired_generation: ModelGeneration,
    required: BTreeSet<LiveResource>,
    applied: BTreeMap<LiveResource, ModelGeneration>,
    requested_at: Instant,
    quality_transition_at: Instant,
    panel_visible: bool,
    physical_size: [u32; 2],
    unreal_embedded: bool,
    unreal_healthy: bool,
    unreal_camera_matched: bool,
    unreal_presented: bool,
    hardware_ray_tracing: bool,
    latency_class: UpdateLatencyClass,
}

impl LiveViewportPolicy {
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self {
            desired_generation: ModelGeneration::ZERO,
            required: BTreeSet::new(),
            applied: BTreeMap::new(),
            requested_at: now,
            quality_transition_at: now,
            panel_visible: true,
            physical_size: [1, 1],
            unreal_embedded: false,
            unreal_healthy: false,
            unreal_camera_matched: false,
            unreal_presented: false,
            hardware_ray_tracing: false,
            latency_class: UpdateLatencyClass::Geometry,
        }
    }

    pub fn observe(&mut self, now: Instant, observation: LiveViewportObservation) {
        match observation {
            LiveViewportObservation::Requested {
                generation,
                required,
                latency_class,
            } => {
                if generation < self.desired_generation {
                    return;
                }
                if generation > self.desired_generation || required != self.required {
                    self.desired_generation = generation;
                    self.required = required;
                    self.requested_at = now;
                    self.quality_transition_at = now;
                    self.latency_class = latency_class;
                    self.applied
                        .retain(|resource, _| self.required.contains(resource));
                }
            }
            LiveViewportObservation::Interaction => {
                let was_converged = self.desired_generation != ModelGeneration::ZERO
                    && self.required.iter().all(|resource| {
                        self.applied.get(resource) == Some(&self.desired_generation)
                    })
                    && self.unreal_camera_matched;
                if was_converged {
                    self.requested_at = now;
                    self.latency_class = UpdateLatencyClass::State;
                }
            }
            LiveViewportObservation::Panel {
                visible,
                physical_width,
                physical_height,
            } => {
                self.panel_visible = visible;
                self.physical_size = [physical_width.max(1), physical_height.max(1)];
            }
            LiveViewportObservation::Unreal {
                embedded,
                healthy,
                camera_matched,
                hardware_ray_tracing,
            } => {
                self.unreal_embedded = embedded;
                self.unreal_healthy = healthy;
                self.unreal_camera_matched = camera_matched;
                self.hardware_ray_tracing = hardware_ray_tracing;
            }
        }
    }

    pub fn acknowledge(&mut self, generation: ModelGeneration, resource: &LiveResource) {
        if generation != self.desired_generation || !self.required.contains(resource) {
            return;
        }
        self.applied.insert(resource.clone(), generation);
    }

    pub fn acknowledge_all(&mut self, generation: ModelGeneration) {
        if generation != self.desired_generation {
            return;
        }
        for resource in &self.required {
            self.applied.insert(resource.clone(), generation);
        }
    }

    pub fn renderer_disconnected(&mut self, now: Instant) {
        self.applied.clear();
        self.requested_at = now;
        self.unreal_embedded = false;
        self.unreal_healthy = false;
        self.unreal_camera_matched = false;
        self.unreal_presented = false;
        self.hardware_ray_tracing = false;
    }

    #[must_use]
    pub fn decision(&mut self, now: Instant) -> LiveViewportDecision {
        let lagging = self
            .required
            .iter()
            .filter(|resource| self.applied.get(*resource) != Some(&self.desired_generation))
            .cloned()
            .collect::<BTreeSet<_>>();
        let resources_converged =
            self.desired_generation != ModelGeneration::ZERO && lagging.is_empty();
        let converged = resources_converged && self.unreal_camera_matched;
        let mixed_generation_over_budget = self.desired_generation != ModelGeneration::ZERO
            && !converged
            && now.saturating_duration_since(self.requested_at) > self.latency_class.budget();
        let quality = if resources_converged
            && now.saturating_duration_since(self.quality_transition_at) >= SETTLED_DELAY
        {
            QualityMode::Settled
        } else {
            QualityMode::Interactive
        };
        let safe_handoff =
            self.unreal_embedded && self.unreal_healthy && self.unreal_camera_matched && converged;
        if self.unreal_presented {
            self.unreal_presented = self.unreal_healthy;
        } else if safe_handoff {
            self.unreal_presented = true;
        }
        let presentation = if self.unreal_presented {
            PresentationRenderer::Unreal
        } else {
            PresentationRenderer::Wgpu
        };
        LiveViewportDecision {
            desired_generation: self.desired_generation,
            converged,
            lagging,
            mixed_generation_over_budget,
            quality,
            presentation,
            render_suspended: !self.panel_visible,
            internal_size: internal_size(self.physical_size),
            hardware_ray_tracing: self.hardware_ray_tracing,
        }
    }
}

fn internal_size(physical: [u32; 2]) -> [u32; 2] {
    if physical[1] >= MIN_INTERNAL_HEIGHT {
        return physical;
    }
    let width = (u64::from(physical[0]) * u64::from(MIN_INTERNAL_HEIGHT))
        .div_ceil(u64::from(physical[1]))
        .min(u64::from(u32::MAX)) as u32;
    [width.max(1), MIN_INTERNAL_HEIGHT]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheAccess {
    Uploaded,
    Reused,
    Resident,
    ReloadedFromDisk,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AssetResidency {
    byte_length: u64,
    resident: bool,
    disk_resident: bool,
    last_use: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisualAssetCacheDiagnostics {
    pub budget_bytes: u64,
    pub resident_bytes: u64,
    pub resident: BTreeSet<Sha256Digest>,
    pub pinned: BTreeSet<Sha256Digest>,
    pub reusable: BTreeSet<Sha256Digest>,
    pub disk_resident: BTreeSet<Sha256Digest>,
    pub evicted: Vec<Sha256Digest>,
    pub reloaded: BTreeSet<Sha256Digest>,
    pub reuse_count: u64,
}

pub struct VisualAssetResidencyCache {
    budget_bytes: u64,
    resident_bytes: u64,
    clock: u64,
    assets: BTreeMap<Sha256Digest, AssetResidency>,
    pinned: BTreeSet<Sha256Digest>,
    evicted: Vec<Sha256Digest>,
    reloaded: BTreeSet<Sha256Digest>,
    reuse_count: u64,
}

impl VisualAssetResidencyCache {
    #[must_use]
    pub fn new(dedicated_vram_bytes: u64) -> Self {
        let budget_bytes = dedicated_vram_bytes
            .saturating_mul(35)
            .checked_div(100)
            .unwrap_or(0)
            .min(MAX_VISUAL_ASSET_CACHE_BYTES);
        Self {
            budget_bytes,
            resident_bytes: 0,
            clock: 0,
            assets: BTreeMap::new(),
            pinned: BTreeSet::new(),
            evicted: Vec::new(),
            reloaded: BTreeSet::new(),
            reuse_count: 0,
        }
    }

    pub fn insert(
        &mut self,
        id: Sha256Digest,
        byte_length: u64,
        disk_resident: bool,
    ) -> CacheAccess {
        self.clock = self.clock.wrapping_add(1).max(1);
        if let Some(asset) = self.assets.get_mut(&id) {
            asset.last_use = self.clock;
            asset.disk_resident |= disk_resident;
            self.reuse_count = self.reuse_count.saturating_add(1);
            if asset.resident {
                return CacheAccess::Reused;
            }
            asset.resident = true;
            self.resident_bytes = self.resident_bytes.saturating_add(asset.byte_length);
            let access = if asset.disk_resident {
                self.reloaded.insert(id);
                CacheAccess::ReloadedFromDisk
            } else {
                CacheAccess::Uploaded
            };
            self.evict_to_budget();
            return access;
        }
        self.assets.insert(
            id,
            AssetResidency {
                byte_length,
                resident: true,
                disk_resident,
                last_use: self.clock,
            },
        );
        self.resident_bytes = self.resident_bytes.saturating_add(byte_length);
        self.evict_to_budget();
        CacheAccess::Uploaded
    }

    pub fn set_live_assets(&mut self, assets: impl IntoIterator<Item = Sha256Digest>) {
        self.pinned = assets.into_iter().collect();
        self.evict_to_budget();
    }

    pub fn access(&mut self, id: Sha256Digest) -> CacheAccess {
        self.clock = self.clock.wrapping_add(1).max(1);
        let Some(asset) = self.assets.get_mut(&id) else {
            return CacheAccess::Missing;
        };
        asset.last_use = self.clock;
        if asset.resident {
            return CacheAccess::Resident;
        }
        if !asset.disk_resident {
            return CacheAccess::Missing;
        }
        asset.resident = true;
        self.resident_bytes = self.resident_bytes.saturating_add(asset.byte_length);
        self.reloaded.insert(id);
        self.evict_to_budget();
        CacheAccess::ReloadedFromDisk
    }

    #[must_use]
    pub fn diagnostics(&self) -> VisualAssetCacheDiagnostics {
        let resident = self
            .assets
            .iter()
            .filter_map(|(id, asset)| asset.resident.then_some(*id))
            .collect();
        let disk_resident = self
            .assets
            .iter()
            .filter_map(|(id, asset)| asset.disk_resident.then_some(*id))
            .collect();
        VisualAssetCacheDiagnostics {
            budget_bytes: self.budget_bytes,
            resident_bytes: self.resident_bytes,
            resident,
            pinned: self.pinned.clone(),
            reusable: self.assets.keys().copied().collect(),
            disk_resident,
            evicted: self.evicted.clone(),
            reloaded: self.reloaded.clone(),
            reuse_count: self.reuse_count,
        }
    }

    fn evict_to_budget(&mut self) {
        while self.resident_bytes > self.budget_bytes {
            let candidate = self
                .assets
                .iter()
                .filter(|(id, asset)| asset.resident && !self.pinned.contains(id))
                .min_by_key(|(_, asset)| asset.last_use)
                .map(|(id, _)| *id);
            let Some(id) = candidate else {
                break;
            };
            let asset = self
                .assets
                .get_mut(&id)
                .expect("the eviction candidate came from the cache");
            asset.resident = false;
            self.resident_bytes = self.resident_bytes.saturating_sub(asset.byte_length);
            self.evicted.push(id);
        }
    }
}
