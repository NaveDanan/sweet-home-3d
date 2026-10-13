//! Authored environment models with archive-aware content and absolute placement.
use crate::{ContentProperty, HomeEnvironment, PropertyValue};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const SURROUNDINGS_MODEL_INSTANCES_PROPERTY: &str = "sh3d.surroundings.model-instances.v1";
const CONTENT_PREFIX: &str = "sh3d.surroundings.model-instances.v1.content.";

/// An environment resource, independent of Home furniture and the Site Boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurroundingsModelInstance {
    pub id: String,
    pub model: ContentProperty,
    /// Home plan X/Y and absolute base elevation Z, in centimetres.
    pub position_cm: [f32; 3],
    /// Width, depth and height, in centimetres.
    pub dimensions_cm: [f32; 3],
    /// Home furniture yaw about the vertical axis, in radians.
    pub yaw_radians: f32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Placement {
    id: String,
    model_property: String,
    position_cm: [f32; 3],
    dimensions_cm: [f32; 3],
    yaw_radians: f32,
}

fn model_property(id: &str) -> String {
    let mut key = CONTENT_PREFIX.to_owned();
    for byte in id.as_bytes() {
        use std::fmt::Write;
        write!(key, "{byte:02x}").expect("writing a String cannot fail");
    }
    key
}

pub fn validate_surroundings_model_instances(
    instances: &[SurroundingsModelInstance],
) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    for instance in instances {
        if instance.id.is_empty()
            || instance.id.trim() != instance.id
            || instance.id.chars().any(char::is_control)
        {
            return Err(
                "surroundings model ID is empty, padded or contains control characters".into(),
            );
        }
        if !ids.insert(&instance.id) {
            return Err(format!("duplicate surroundings model ID {}", instance.id));
        }
        if instance.model.0.trim().is_empty() {
            return Err(format!(
                "surroundings model {} has no content locator",
                instance.id
            ));
        }
        if !instance.position_cm.iter().all(|value| value.is_finite())
            || !instance.yaw_radians.is_finite()
            || instance
                .dimensions_cm
                .iter()
                .any(|value| !value.is_finite() || *value <= 0.0)
        {
            return Err(format!(
                "invalid surroundings model transform {}",
                instance.id
            ));
        }
    }
    Ok(())
}

impl HomeEnvironment {
    /// Missing metadata means no authored models. Malformed placement or typed
    /// content is reported, including orphaned content owned by this schema.
    pub fn surroundings_model_instances(&self) -> Result<Vec<SurroundingsModelInstance>, String> {
        let owned_keys: BTreeSet<_> = self
            .properties
            .keys()
            .filter(|key| key.starts_with(CONTENT_PREFIX))
            .collect();
        let Some(value) = self.properties.get(SURROUNDINGS_MODEL_INSTANCES_PROPERTY) else {
            return if owned_keys.is_empty() {
                Ok(Vec::new())
            } else {
                Err("surroundings model content has no placement metadata".into())
            };
        };
        let PropertyValue::String(json) = value else {
            return Err("surroundings model metadata must be a JSON string".into());
        };
        let placements: Vec<Placement> = serde_json::from_str(json)
            .map_err(|error| format!("invalid surroundings model metadata: {error}"))?;
        let mut instances = Vec::with_capacity(placements.len());
        let mut referenced = BTreeSet::new();
        for placement in placements {
            if placement.model_property != model_property(&placement.id) {
                return Err(format!(
                    "invalid surroundings model content property for {}",
                    placement.id
                ));
            }
            let Some(PropertyValue::Content(model)) =
                self.properties.get(&placement.model_property)
            else {
                return Err(format!(
                    "missing typed surroundings model content for {}",
                    placement.id
                ));
            };
            referenced.insert(placement.model_property);
            instances.push(SurroundingsModelInstance {
                id: placement.id,
                model: model.clone(),
                position_cm: placement.position_cm,
                dimensions_cm: placement.dimensions_cm,
                yaw_radians: placement.yaw_radians,
            });
        }
        if owned_keys.iter().any(|key| !referenced.contains(*key)) {
            return Err("orphaned surroundings model content property".into());
        }
        validate_surroundings_model_instances(&instances)?;
        instances.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(instances)
    }

    /// Transactionally persist canonical placements and typed model content.
    /// Archive locator rewriting affects only content properties, so the saved
    /// JSON continues to reference the same stable keys after save/reopen.
    pub fn set_surroundings_model_instances(
        &mut self,
        instances: &[SurroundingsModelInstance],
    ) -> Result<(), String> {
        validate_surroundings_model_instances(instances)?;
        let mut instances = instances.to_vec();
        instances.sort_by(|a, b| a.id.cmp(&b.id));
        let placements: Vec<_> = instances
            .iter()
            .map(|instance| Placement {
                id: instance.id.clone(),
                model_property: model_property(&instance.id),
                position_cm: instance.position_cm,
                dimensions_cm: instance.dimensions_cm,
                yaw_radians: instance.yaw_radians,
            })
            .collect();
        let json = serde_json::to_string(&placements).map_err(|error| error.to_string())?;
        self.properties.retain(|key, _| {
            key != SURROUNDINGS_MODEL_INSTANCES_PROPERTY && !key.starts_with(CONTENT_PREFIX)
        });
        if !instances.is_empty() {
            self.properties.insert(
                SURROUNDINGS_MODEL_INSTANCES_PROPERTY.into(),
                PropertyValue::String(json),
            );
            for instance in instances {
                self.properties.insert(
                    model_property(&instance.id),
                    PropertyValue::Content(instance.model),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str) -> SurroundingsModelInstance {
        SurroundingsModelInstance {
            id: id.into(),
            model: ContentProperty("models/shore.obj".into()),
            position_cm: [100.0, 20000.0, -50.0],
            dimensions_cm: [1000.0, 2000.0, 30.0],
            yaw_radians: 0.2,
        }
    }

    #[test]
    fn canonical_placements_keep_typed_content_separate_and_clear_owned_state() {
        let mut environment = HomeEnvironment::default();
        let empty = environment.clone();
        assert_eq!(environment.surroundings_model_instances().unwrap(), []);
        environment
            .set_surroundings_model_instances(&[model("β"), model("a")])
            .unwrap();
        let properties = environment.properties.clone();
        assert_eq!(
            environment.surroundings_model_instances().unwrap(),
            [model("a"), model("β")]
        );
        environment
            .set_surroundings_model_instances(&[model("a"), model("β")])
            .unwrap();
        assert_eq!(environment.properties, properties);
        let PropertyValue::String(json) = &properties[SURROUNDINGS_MODEL_INSTANCES_PROPERTY] else {
            panic!()
        };
        assert!(!json.contains("models/shore.obj"));
        assert_eq!(
            properties[&model_property("β")],
            PropertyValue::Content(model("β").model)
        );
        let decoded: HomeEnvironment =
            serde_json::from_slice(&serde_json::to_vec(&environment).unwrap()).unwrap();
        assert_eq!(
            decoded.surroundings_model_instances().unwrap(),
            environment.surroundings_model_instances().unwrap()
        );
        environment.set_surroundings_model_instances(&[]).unwrap();
        assert_eq!(environment, empty);
    }

    #[test]
    fn validation_is_transactional_and_rejects_invalid_dimensions_and_identity() {
        let mut environment = HomeEnvironment::default();
        environment
            .set_surroundings_model_instances(&[model("valid")])
            .unwrap();
        let before = environment.clone();
        let mut invalid = vec![model(""), model(" padded "), model("bad\nID")];
        let mut missing = model("missing");
        missing.model.0.clear();
        invalid.push(missing);
        for axis in 0..3 {
            for value in [0.0, -1.0, f32::NAN, f32::INFINITY] {
                let mut instance = model("size");
                instance.dimensions_cm[axis] = value;
                invalid.push(instance);
            }
            let mut instance = model("position");
            instance.position_cm[axis] = f32::INFINITY;
            invalid.push(instance);
        }
        let mut yaw = model("yaw");
        yaw.yaw_radians = f32::NAN;
        invalid.push(yaw);
        for instance in invalid {
            assert!(
                environment
                    .set_surroundings_model_instances(&[instance])
                    .is_err()
            );
            assert_eq!(environment, before);
        }
        assert!(
            environment
                .set_surroundings_model_instances(&[model("same"), model("same")])
                .is_err()
        );
        assert_eq!(environment, before);
    }

    #[test]
    fn saved_metadata_reports_malformed_missing_wrong_and_orphaned_content() {
        let mut valid = HomeEnvironment::default();
        valid
            .set_surroundings_model_instances(&[model("valid")])
            .unwrap();
        for json in ["{}", "[{}]", "not json"] {
            let mut environment = valid.clone();
            environment
                .properties
                .insert(SURROUNDINGS_MODEL_INSTANCES_PROPERTY.into(), json.into());
            assert!(environment.surroundings_model_instances().is_err());
        }
        for value in [None, Some(PropertyValue::String("models/shore.obj".into()))] {
            let mut environment = valid.clone();
            environment.properties.remove(&model_property("valid"));
            if let Some(value) = value {
                environment
                    .properties
                    .insert(model_property("valid"), value);
            }
            assert!(environment.surroundings_model_instances().is_err());
        }
        let mut orphaned = valid.clone();
        orphaned
            .properties
            .remove(SURROUNDINGS_MODEL_INSTANCES_PROPERTY);
        assert!(orphaned.surroundings_model_instances().is_err());
        valid.properties.insert(
            model_property("orphan"),
            PropertyValue::Content(model("orphan").model),
        );
        assert!(valid.surroundings_model_instances().is_err());
    }
}
