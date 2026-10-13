use crate::{PropertyValue, Room};

/// Optional flat ceiling finish height above its room's level, in centimetres.
/// Structural level heights and wall tops remain independent.
pub const ROOM_CEILING_HEIGHT_PROPERTY: &str = "sh3d.room.ceiling-height-cm";

impl Room {
    #[must_use]
    pub fn ceiling_height_override_cm(&self) -> Option<f32> {
        match self.properties.get(ROOM_CEILING_HEIGHT_PROPERTY) {
            Some(PropertyValue::String(value)) => value
                .parse::<f32>()
                .ok()
                .filter(|height| height.is_finite() && *height > 0.0),
            _ => None,
        }
    }

    /// None restores the inherited ceiling. Invalid input leaves all metadata
    /// unchanged; malformed external metadata is ignored by the getter.
    pub fn set_ceiling_height_override_cm(
        &mut self,
        height: Option<f32>,
    ) -> Result<bool, &'static str> {
        if height.is_some_and(|height| !height.is_finite() || height <= 0.0) {
            return Err("room ceiling height must be finite and positive");
        }
        let value = height.map(|height| PropertyValue::String(height.to_string()));
        let changed = self.properties.get(ROOM_CEILING_HEIGHT_PROPERTY) != value.as_ref();
        if let Some(value) = value {
            self.properties
                .insert(ROOM_CEILING_HEIGHT_PROPERTY.to_owned(), value);
        } else {
            self.properties.remove(ROOM_CEILING_HEIGHT_PROPERTY);
        }
        Ok(changed)
    }
}
