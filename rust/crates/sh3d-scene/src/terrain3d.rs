use std::sync::Arc;

use sh3d_core::terrain::{Terrain, TerrainTarget};
use sh3d_terrain::{Surface, TerrainEvaluation, evaluate_cached, last_valid_evaluation};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum TerrainSurfaceState {
    CurrentExisting,
    CurrentProposed,
    LastValidProposed,
    FallbackExisting,
}

pub(crate) struct TerrainSurfaceChoice {
    pub evaluation: Arc<TerrainEvaluation>,
    pub surface: Arc<Surface>,
    pub state: TerrainSurfaceState,
}

pub(crate) struct TerrainSurfaceResolution {
    pub current: Arc<TerrainEvaluation>,
    pub selected: Option<TerrainSurfaceChoice>,
}

pub(crate) fn resolve_terrain_surface(terrain: &Terrain) -> TerrainSurfaceResolution {
    let current = evaluate_cached(terrain);
    let selected = match terrain.display.active_target {
        TerrainTarget::Existing => current
            .existing
            .as_ref()
            .map(|surface| TerrainSurfaceChoice {
                evaluation: Arc::clone(&current),
                surface: Arc::clone(surface),
                state: TerrainSurfaceState::CurrentExisting,
            }),
        TerrainTarget::Proposed => current.proposed.as_ref().map_or_else(
            || {
                last_valid_evaluation(terrain)
                    .and_then(|evaluation| {
                        let surface = Arc::clone(evaluation.proposed.as_ref()?);
                        Some(TerrainSurfaceChoice {
                            evaluation,
                            surface,
                            state: TerrainSurfaceState::LastValidProposed,
                        })
                    })
                    .or_else(|| {
                        current
                            .existing
                            .as_ref()
                            .map(|surface| TerrainSurfaceChoice {
                                evaluation: Arc::clone(&current),
                                surface: Arc::clone(surface),
                                state: TerrainSurfaceState::FallbackExisting,
                            })
                    })
            },
            |surface| {
                Some(TerrainSurfaceChoice {
                    evaluation: Arc::clone(&current),
                    surface: Arc::clone(surface),
                    state: TerrainSurfaceState::CurrentProposed,
                })
            },
        ),
    };
    TerrainSurfaceResolution { current, selected }
}
