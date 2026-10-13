//! Explicit placement of shipped vegetation, independent of Site furniture.
use crate::{HomeEnvironment, PropertyValue};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const SURROUNDINGS_VEGETATION_INSTANCES_PROPERTY: &str =
    "sh3d.surroundings.vegetation-instances.v1";
pub const BROADLEAF_TREE_SMALL_02_RESOURCE_KEY: &str = "broadleaf-tree-small-02";

/// A stable instance of a shipped resource. It is environment content, not a
/// Home furniture object; it does not change the Site Boundary or plan geometry.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SurroundingsVegetationInstance {
    pub id: String,
    pub resource_key: String,
    /// Home plan X/Y and absolute elevation from building reference zero, in cm.
    /// These map directly to the Unreal world's X/Y/Z centimetres.
    pub position_cm: [f32; 3],
    /// Counterclockwise rotation about the vertical axis, in radians.
    pub yaw_radians: f32,
    /// Positive uniform scale relative to the shipped resource's natural size.
    pub scale: f32,
}

pub fn validate_surroundings_vegetation_instances(
    instances: &[SurroundingsVegetationInstance],
) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    for instance in instances {
        if instance.id.is_empty() || instance.id.trim() != instance.id {
            return Err("surroundings vegetation instance ID is empty or padded".into());
        }
        if !ids.insert(&instance.id) {
            return Err(format!(
                "duplicate surroundings vegetation ID {}",
                instance.id
            ));
        }
        if instance.resource_key != BROADLEAF_TREE_SMALL_02_RESOURCE_KEY {
            return Err(format!(
                "unknown shipped vegetation resource {}",
                instance.resource_key
            ));
        }
        if !instance.position_cm.iter().all(|value| value.is_finite())
            || !instance.yaw_radians.is_finite()
            || !instance.scale.is_finite()
            || instance.scale <= 0.0
        {
            return Err(format!(
                "invalid surroundings vegetation transform {}",
                instance.id
            ));
        }
    }
    Ok(())
}

impl HomeEnvironment {
    /// Missing metadata means no explicit vegetation. Invalid saved metadata
    /// is reported rather than treated as a tree or an arbitrary asset path.
    pub fn surroundings_vegetation_instances(
        &self,
    ) -> Result<Vec<SurroundingsVegetationInstance>, String> {
        let Some(value) = self
            .properties
            .get(SURROUNDINGS_VEGETATION_INSTANCES_PROPERTY)
        else {
            return Ok(Vec::new());
        };
        let PropertyValue::String(json) = value else {
            return Err("surroundings vegetation metadata must be a JSON string".into());
        };
        let mut instances: Vec<SurroundingsVegetationInstance> = serde_json::from_str(json)
            .map_err(|error| format!("invalid surroundings vegetation metadata: {error}"))?;
        validate_surroundings_vegetation_instances(&instances)?;
        instances.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(instances)
    }

    /// Transactionally save validated placement metadata. Canonical ID order
    /// gives identical placements the same scene identity, independent of input order.
    pub fn set_surroundings_vegetation_instances(
        &mut self,
        instances: &[SurroundingsVegetationInstance],
    ) -> Result<(), String> {
        validate_surroundings_vegetation_instances(instances)?;
        if instances.is_empty() {
            self.properties
                .remove(SURROUNDINGS_VEGETATION_INSTANCES_PROPERTY);
        } else {
            let mut instances = instances.to_vec();
            instances.sort_by(|a, b| a.id.cmp(&b.id));
            let json = serde_json::to_string(&instances).map_err(|error| error.to_string())?;
            self.properties.insert(
                SURROUNDINGS_VEGETATION_INSTANCES_PROPERTY.into(),
                PropertyValue::String(json),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(id: &str) -> SurroundingsVegetationInstance {
        SurroundingsVegetationInstance {
            id: id.into(),
            resource_key: BROADLEAF_TREE_SMALL_02_RESOURCE_KEY.into(),
            position_cm: [-420.0, 1040.0, -25.0],
            yaw_radians: 0.28,
            scale: 1.25,
        }
    }

    #[test]
    fn vegetation_defaults_empty_and_valid_records_roundtrip_canonically() {
        let mut environment = HomeEnvironment::default();
        assert!(
            environment
                .surroundings_vegetation_instances()
                .unwrap()
                .is_empty()
        );
        environment
            .set_surroundings_vegetation_instances(&[tree("b"), tree("a")])
            .unwrap();
        let before = environment.properties.clone();
        assert_eq!(
            environment.surroundings_vegetation_instances().unwrap(),
            [tree("a"), tree("b")]
        );
        environment
            .set_surroundings_vegetation_instances(&[tree("a"), tree("b")])
            .unwrap();
        assert_eq!(environment.properties, before);
        let encoded = serde_json::to_vec(&environment).unwrap();
        let decoded: HomeEnvironment = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(
            decoded.surroundings_vegetation_instances().unwrap(),
            [tree("a"), tree("b")]
        );
        environment
            .set_surroundings_vegetation_instances(&[])
            .unwrap();
        assert!(
            !environment
                .properties
                .contains_key(SURROUNDINGS_VEGETATION_INSTANCES_PROPERTY)
        );
    }

    #[test]
    fn vegetation_rejects_invalid_identity_resources_and_transforms_without_mutation() {
        let mut environment = HomeEnvironment::default();
        environment
            .set_surroundings_vegetation_instances(&[tree("valid")])
            .unwrap();
        let before = environment.clone();
        let mut invalid = vec![tree(""), tree(" padded ")];
        let mut unknown = tree("unknown");
        unknown.resource_key = "/Game/ArbitraryAsset".into();
        invalid.push(unknown);
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let mut value = tree("scale");
            value.scale = scale;
            invalid.push(value);
        }
        for axis in 0..3 {
            let mut value = tree("position");
            value.position_cm[axis] = f32::INFINITY;
            invalid.push(value);
        }
        let mut yaw = tree("yaw");
        yaw.yaw_radians = f32::NAN;
        invalid.push(yaw);
        for value in invalid {
            assert!(
                environment
                    .set_surroundings_vegetation_instances(&[value])
                    .is_err()
            );
            assert_eq!(environment, before);
        }
        assert!(
            environment
                .set_surroundings_vegetation_instances(&[tree("same"), tree("same")])
                .is_err()
        );
        assert_eq!(environment, before);
    }

    #[test]
    fn saved_vegetation_rejects_malformed_schema_and_unknown_fields() {
        let mut environment = HomeEnvironment::default();
        for json in [
            "{}",
            "[{}]",
            "not json",
            r#"[{"id":"tree","resource_key":"broadleaf-tree-small-02","position_cm":[1,2,3],"yaw_radians":0,"scale":1,"asset_path":"bad"}]"#,
        ] {
            environment.properties.insert(
                SURROUNDINGS_VEGETATION_INSTANCES_PROPERTY.into(),
                json.into(),
            );
            assert!(environment.surroundings_vegetation_instances().is_err());
        }
    }
}
