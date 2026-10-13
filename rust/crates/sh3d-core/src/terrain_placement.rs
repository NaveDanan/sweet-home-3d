//! Per-object ground placement stored in Java-compatible custom properties.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::PropertyValue;

pub const PROPERTY_KEY: &str = "com.sweethome3d.rust.terrainPlacement.v1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerrainPlacementMode {
    #[default]
    BuildingLevel,
    FollowTerrain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainPlacement {
    pub mode: TerrainPlacementMode,
    /// Height above the building level or the sampled ground, in centimetres.
    pub offset_cm: f32,
}

impl TerrainPlacement {
    pub fn read(properties: &BTreeMap<String, PropertyValue>) -> Self {
        match properties.get(PROPERTY_KEY) {
            Some(PropertyValue::String(value)) => serde_json::from_str::<Self>(value)
                .ok()
                .filter(|placement| placement.offset_cm.is_finite())
                .unwrap_or_default(),
            _ => Self::default(),
        }
    }

    pub fn write(self, properties: &mut BTreeMap<String, PropertyValue>) {
        if self == Self::default() || !self.offset_cm.is_finite() {
            properties.remove(PROPERTY_KEY);
        } else {
            properties.insert(
                PROPERTY_KEY.to_owned(),
                PropertyValue::String(serde_json::to_string(&self).expect("finite placement")),
            );
        }
    }
}
