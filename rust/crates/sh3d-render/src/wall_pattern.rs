//! Java's built-in wall patterns (`PatternsCatalog` in `DefaultUserPreferences`).
//!
//! `PlanComponent.getWallPaint` turns each 10x10 pattern PNG into a
//! `TexturePaint` whose anchor rectangle is always 10 screen pixels wide at
//! the model origin, so the hatching keeps the same on-screen density at any
//! zoom. `SwingTools.getPatternImage` repaints every opaque pattern pixel with
//! the plan foreground colour over the plan background colour; here the tiles
//! keep only the opaque mask (white pixels with alpha) so a backend can tint
//! them with its own ink and paint them over the wall fill.

use std::sync::{Arc, OnceLock};

use crate::PlanRasterImage;

/// `DefaultUserPreferences.properties` `wallPattern`, also the fallback Java
/// uses for a wall whose own pattern is `null`.
pub const DEFAULT_WALL_PATTERN: &str = "hatchUp";

/// Side of every built-in pattern tile in pixels and, on screen, in pixels.
pub const WALL_PATTERN_TILE_PX: u32 = 10;

/// Pattern names in `PatternsCatalog` order.
pub const WALL_PATTERN_NAMES: [&str; 8] = [
    "foreground",
    "reversedHatchUp",
    "reversedHatchDown",
    "reversedCrossHatch",
    "background",
    "hatchUp",
    "hatchDown",
    "crossHatch",
];

/// Bit masks transcribed from `io/resources/patterns/*.png` (`#` is opaque).
fn pattern_mask(name: &str) -> Option<[&'static str; 10]> {
    Some(match name {
        "foreground" => [
            "##########",
            "##########",
            "##########",
            "##########",
            "##########",
            "##########",
            "##########",
            "##########",
            "##########",
            "##########",
        ],
        "background" => [
            "..........",
            "..........",
            "..........",
            "..........",
            "..........",
            "..........",
            "..........",
            "..........",
            "..........",
            "..........",
        ],
        "hatchUp" => [
            ".........#",
            "........#.",
            ".......#..",
            "......#...",
            ".....#....",
            "....#.....",
            "...#......",
            "..#.......",
            ".#........",
            "#.........",
        ],
        "hatchDown" => [
            "#.........",
            ".#........",
            "..#.......",
            "...#......",
            "....#.....",
            ".....#....",
            "......#...",
            ".......#..",
            "........#.",
            ".........#",
        ],
        "crossHatch" => [
            "#........#",
            ".#......#.",
            "..#....#..",
            "...#..#...",
            "....##....",
            "....##....",
            "...#..#...",
            "..#....#..",
            ".#......#.",
            "#........#",
        ],
        "reversedHatchUp" => [
            "#########.",
            "########.#",
            "#######.##",
            "######.###",
            "#####.####",
            "####.#####",
            "###.######",
            "##.#######",
            "#.########",
            ".#########",
        ],
        "reversedHatchDown" => [
            ".#########",
            "#.########",
            "##.#######",
            "###.######",
            "####.#####",
            "#####.####",
            "######.###",
            "#######.##",
            "########.#",
            "#########.",
        ],
        "reversedCrossHatch" => [
            ".########.",
            "#.######.#",
            "##.####.##",
            "###.##.###",
            "####..####",
            "####..####",
            "###.##.###",
            "##.####.##",
            "#.######.#",
            ".########.",
        ],
        _ => return None,
    })
}

fn build_pattern_image(name: &str) -> Option<PlanRasterImage> {
    let mask = pattern_mask(name)?;
    let side = WALL_PATTERN_TILE_PX as usize;
    let mut rgba8 = Vec::with_capacity(side * side * 4);
    for row in mask {
        debug_assert_eq!(row.len(), side);
        for cell in row.bytes() {
            let alpha = if cell == b'#' { 0xFF } else { 0x00 };
            rgba8.extend_from_slice(&[0xFF, 0xFF, 0xFF, alpha]);
        }
    }
    Some(PlanRasterImage::from_rgba8(
        format!("sh3d:wall-pattern/{name}"),
        WALL_PATTERN_TILE_PX,
        WALL_PATTERN_TILE_PX,
        rgba8,
    ))
}

fn pattern_images() -> &'static [(&'static str, Arc<PlanRasterImage>)] {
    static IMAGES: OnceLock<Vec<(&'static str, Arc<PlanRasterImage>)>> = OnceLock::new();
    IMAGES.get_or_init(|| {
        WALL_PATTERN_NAMES
            .iter()
            .map(|name| {
                (
                    *name,
                    Arc::new(build_pattern_image(name).expect("built-in pattern")),
                )
            })
            .collect()
    })
}

/// Whether `name` is one of Java's built-in pattern names.
#[must_use]
pub fn is_builtin_wall_pattern(name: &str) -> bool {
    WALL_PATTERN_NAMES.contains(&name)
}

/// Java resolves unknown pattern names against the catalog and falls back to
/// the preferences' wall pattern; this mirrors that lookup.
#[must_use]
pub fn effective_wall_pattern<'a>(pattern: Option<&'a str>, default: &'a str) -> &'a str {
    match pattern {
        Some(name) if is_builtin_wall_pattern(name) => name,
        _ => {
            if is_builtin_wall_pattern(default) {
                default
            } else {
                DEFAULT_WALL_PATTERN
            }
        }
    }
}

/// Alpha-mask tile for a built-in pattern, shared across display lists.
#[must_use]
pub fn wall_pattern_image(name: &str) -> Option<Arc<PlanRasterImage>> {
    pattern_images()
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, image)| Arc::clone(image))
}

/// Every built-in pattern tile, for backends that upload textures up front.
pub fn wall_pattern_images() -> impl Iterator<Item = (&'static str, Arc<PlanRasterImage>)> {
    pattern_images()
        .iter()
        .map(|(name, image)| (*name, Arc::clone(image)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_pattern_decodes_to_a_ten_pixel_tile() {
        for name in WALL_PATTERN_NAMES {
            let image = wall_pattern_image(name).expect(name);
            assert_eq!((image.width_px, image.height_px), (10, 10), "{name}");
            assert_eq!(image.rgba8.len(), 400, "{name}");
        }
        assert!(wall_pattern_image("nope").is_none());
    }

    #[test]
    fn hatch_up_matches_java_png_diagonal() {
        let image = wall_pattern_image("hatchUp").unwrap();
        let alpha = |x: usize, y: usize| image.rgba8[(y * 10 + x) * 4 + 3];
        for index in 0..10 {
            assert_eq!(alpha(9 - index, index), 0xFF);
        }
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(5, 5), 0);
        let cross = wall_pattern_image("crossHatch").unwrap();
        assert_eq!(cross.rgba8[(4 * 10 + 4) * 4 + 3], 0xFF);
        assert_eq!(cross.rgba8[(4 * 10 + 5) * 4 + 3], 0xFF);
    }

    #[test]
    fn unknown_or_missing_patterns_fall_back_like_java_preferences() {
        assert_eq!(effective_wall_pattern(None, "crossHatch"), "crossHatch");
        assert_eq!(
            effective_wall_pattern(Some("hatchDown"), "crossHatch"),
            "hatchDown"
        );
        assert_eq!(
            effective_wall_pattern(Some("custom"), "crossHatch"),
            "crossHatch"
        );
        assert_eq!(
            effective_wall_pattern(Some("custom"), "other"),
            DEFAULT_WALL_PATTERN
        );
    }

    #[test]
    fn shared_tiles_are_identical_across_lookups() {
        let first = wall_pattern_image("hatchUp").unwrap();
        let second = wall_pattern_image("hatchUp").unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(wall_pattern_images().count(), WALL_PATTERN_NAMES.len());
    }
}
