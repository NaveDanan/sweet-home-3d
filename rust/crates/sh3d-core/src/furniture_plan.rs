use crate::{HomePieceOfFurniture, PropertyValue};

/// A 3D scene resource may be omitted from the floor plan while retaining its
/// ordinary model, material, archive and furniture-table behavior.
pub const FURNITURE_PLAN_VISIBLE_PROPERTY: &str = "sh3d.furniture.plan-visible";

impl HomePieceOfFurniture {
    #[must_use]
    pub fn plan_visible(&self) -> bool {
        !matches!(
            self.properties.get(FURNITURE_PLAN_VISIBLE_PROPERTY),
            Some(PropertyValue::String(value)) if value == "false"
        )
    }

    /// Restoring visibility removes the extension, preserving legacy defaults.
    /// This does not change `visible`, which controls the actual 3D resource.
    pub fn set_plan_visible(&mut self, visible: bool) -> bool {
        let before = self.properties.get(FURNITURE_PLAN_VISIBLE_PROPERTY).cloned();
        if visible {
            self.properties.remove(FURNITURE_PLAN_VISIBLE_PROPERTY);
        } else {
            self.properties.insert(
                FURNITURE_PLAN_VISIBLE_PROPERTY.into(),
                PropertyValue::String("false".into()),
            );
        }
        before != self.properties.get(FURNITURE_PLAN_VISIBLE_PROPERTY).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_visibility_has_a_legacy_default_and_preserves_scene_visibility() {
        let mut piece = HomePieceOfFurniture::new("bank", "Bank", 80000., 40000., 180.);
        piece.properties.insert("owner".into(), "keep".into());
        assert!(piece.plan_visible());
        assert!(piece.set_plan_visible(false));
        assert!(!piece.set_plan_visible(false));
        assert!(!piece.plan_visible());
        assert!(piece.visible);
        assert!(piece.set_plan_visible(true));
        assert!(!piece.set_plan_visible(true));
        assert!(piece.plan_visible());
        assert_eq!(piece.properties["owner"], PropertyValue::String("keep".into()));
        assert!(!piece.properties.contains_key(FURNITURE_PLAN_VISIBLE_PROPERTY));
        piece.properties.insert(FURNITURE_PLAN_VISIBLE_PROPERTY.into(), "invalid".into());
        assert!(piece.plan_visible());
    }
}
