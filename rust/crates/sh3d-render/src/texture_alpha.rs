//! Conservative opacity classification for regions of a shared color atlas.
use crate::RasterTexture;
use glam::Vec2;

/// One alpha quantization step below full coverage is visually opaque. Model
/// generators commonly encode solid surfaces as 254 after float conversion.
pub const OPAQUE_TEXTURE_ALPHA: u8 = 254;

/// True only when the entire bilinear sampling footprint is opaque. A glass
/// region elsewhere in an atlas must not make the wooden frame translucent.
/// Large or repeating UV footprints conservatively retain transparency.
pub fn texture_region_is_opaque(texture: &RasterTexture, coordinates: [Vec2; 3]) -> bool {
    if texture.width == 0
        || texture.height == 0
        || texture.rgba.len() != texture.width as usize * texture.height as usize * 4
        || coordinates.iter().any(|uv| !uv.is_finite())
    {
        return false;
    }
    let minimum = coordinates
        .into_iter()
        .fold(Vec2::splat(f32::INFINITY), Vec2::min);
    let maximum = coordinates
        .into_iter()
        .fold(Vec2::splat(f32::NEG_INFINITY), Vec2::max);
    // Wrapping is valid, but classifying a repeated texture as opaque using
    // only the wrapped corner coordinates could miss transparent interiors.
    if minimum.x.floor() != maximum.x.floor() || minimum.y.floor() != maximum.y.floor() {
        return false;
    }
    let min_x = (minimum.x.rem_euclid(1.) * texture.width as f32 - 0.5).floor() as i64;
    let max_x = (maximum.x.rem_euclid(1.) * texture.width as f32 - 0.5).floor() as i64 + 1;
    let min_y = ((1. - maximum.y.rem_euclid(1.)) * texture.height as f32 - 0.5).floor() as i64;
    let max_y = ((1. - minimum.y.rem_euclid(1.)) * texture.height as f32 - 0.5).floor() as i64 + 1;
    if (max_x - min_x + 1).saturating_mul(max_y - min_y + 1) > 4096 {
        return false;
    }
    for y in min_y..=max_y {
        let row = y.rem_euclid(i64::from(texture.height)) as usize * texture.width as usize;
        for x in min_x..=max_x {
            let index = (row + x.rem_euclid(i64::from(texture.width)) as usize) * 4 + 3;
            if texture.rgba[index] < OPAQUE_TEXTURE_ALPHA {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn glass_elsewhere_in_an_atlas_does_not_hide_solid_surfaces() {
        let mut texture = RasterTexture {
            key: "cabinet".into(),
            width: 8,
            height: 8,
            rgba: vec![254; 8 * 8 * 4],
        };
        for y in 0..8 {
            for x in 4..8 {
                texture.rgba[(y * 8 + x) * 4 + 3] = 128;
            }
        }
        assert!(texture_region_is_opaque(
            &texture,
            [
                Vec2::new(0.15, 0.3),
                Vec2::new(0.3, 0.3),
                Vec2::new(0.2, 0.6)
            ]
        ));
        assert!(!texture_region_is_opaque(
            &texture,
            [
                Vec2::new(0.65, 0.3),
                Vec2::new(0.8, 0.3),
                Vec2::new(0.7, 0.6)
            ]
        ));
        // Boundary and wrapping samples must retain the glass alpha.
        assert!(!texture_region_is_opaque(
            &texture,
            [
                Vec2::new(0.4, 0.3),
                Vec2::new(0.5, 0.3),
                Vec2::new(0.4, 0.6)
            ]
        ));
        assert!(!texture_region_is_opaque(
            &texture,
            [Vec2::ZERO, Vec2::X, Vec2::Y]
        ));
    }
}
