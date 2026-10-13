use crate::{Camera, PropertyValue};

const OFFSET_KEYS: [&str; 2] = [
    "sh3d.camera.projection-offset-x",
    "sh3d.camera.projection-offset-y",
];

impl Camera {
    /// Off-center perspective in clip units. Positive X moves image content
    /// left; positive Y moves it down. A value of one is half a frame.
    /// Invalid external metadata falls back to zero on the affected axis.
    #[must_use]
    pub fn projection_offset(&self) -> [f32; 2] {
        OFFSET_KEYS.map(|key| match self.properties.get(key) {
            Some(PropertyValue::String(value)) => value
                .parse::<f32>()
                .ok()
                .filter(|value| value.is_finite())
                .map(|value| if value == 0.0 { 0.0 } else { value })
                .unwrap_or(0.0),
            _ => 0.0,
        })
    }

    /// Retains the existing XML property format and unrelated metadata.
    /// Zero removes the reserved key, preserving legacy centered files.
    pub fn set_projection_offset(&mut self, offset: [f32; 2]) -> Result<bool, &'static str> {
        if !offset.iter().all(|value| value.is_finite()) {
            return Err("camera projection offset must be finite");
        }
        let previous = self.projection_offset();
        let mut changed = previous != offset;
        for (key, value) in OFFSET_KEYS.into_iter().zip(offset) {
            if value == 0.0 {
                changed |= self.properties.remove(key).is_some();
            } else {
                let value = PropertyValue::String(value.to_string());
                changed |= self.properties.get(key) != Some(&value);
                self.properties.insert(key.to_owned(), value);
            }
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_shift_preserves_custom_metadata_and_removes_centered_keys() {
        let mut camera = Camera::observer();
        camera.properties.insert("owner".into(), "keep".into());
        assert_eq!(camera.projection_offset(), [0.0; 2]);
        assert_eq!(camera.set_projection_offset([0.125, -0.25]), Ok(true));
        assert_eq!(camera.projection_offset(), [0.125, -0.25]);
        assert_eq!(camera.set_projection_offset([0.125, -0.25]), Ok(false));
        assert_eq!(camera.set_projection_offset([0.0; 2]), Ok(true));
        assert_eq!(camera.properties.len(), 1);
        assert_eq!(camera.properties["owner"], PropertyValue::String("keep".into()));
    }

    #[test]
    fn invalid_shift_is_rejected_atomically_and_external_metadata_is_safe() {
        let mut camera = Camera::observer();
        camera.set_projection_offset([0.125, -0.25]).unwrap();
        let unchanged = camera.clone();
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(camera.set_projection_offset([0.5, invalid]).is_err());
            assert_eq!(camera, unchanged);
            camera.properties.insert(OFFSET_KEYS[0].into(), invalid.to_string().into());
            assert_eq!(camera.projection_offset(), [0.0, -0.25]);
            camera = unchanged.clone();
        }
    }
}
