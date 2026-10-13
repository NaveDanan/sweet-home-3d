//! Classify edits that can retain all current geometry and texture resources.
use sh3d_core::{FurnitureKind, Home, HomePieceOfFurniture};

pub(crate) fn state_only(before: &Home, after: &Home) -> bool {
    if before.levels != after.levels
        || before.walls != after.walls
        || before.rooms != after.rooms
        || before.labels != after.labels
        || before.environment != after.environment
        || before.site != after.site
        || before.terrain != after.terrain
        || before.selected_level_id != after.selected_level_id
        || before.wall_height != after.wall_height
        || before.dimension_lines != after.dimension_lines
    {
        return false;
    }
    // Crossing the Site Boundary changes membership, not just placement.
    if before.off_site_ids() != after.off_site_ids() {
        return false;
    }
    pieces_match(&before.furniture, &after.furniture)
}

fn pieces_match(before: &[HomePieceOfFurniture], after: &[HomePieceOfFurniture]) -> bool {
    before.len() == after.len()
        && before.iter().zip(after).all(|(before, after)| {
            if before == after {
                return true;
            }
            // Openings change wall meshes. Lights change the lighting buffers.
            if matches!(
                before.kind,
                FurnitureKind::DoorOrWindow(_) | FurnitureKind::Light(_)
            ) {
                return false;
            }
            if !pieces_match(&before.children, &after.children) {
                return false;
            }
            let mut unchanged = after.clone();
            unchanged.x = before.x;
            unchanged.y = before.y;
            unchanged.elevation = before.elevation;
            unchanged.angle = before.angle;
            unchanged.width = before.width;
            unchanged.height = before.height;
            unchanged.depth = before.depth;
            unchanged.width_in_plan = before.width_in_plan;
            unchanged.height_in_plan = before.height_in_plan;
            unchanged.depth_in_plan = before.depth_in_plan;
            unchanged.pitch = before.pitch;
            unchanged.roll = before.roll;
            unchanged.model_mirrored = before.model_mirrored;
            unchanged.color = before.color;
            unchanged.shininess = before.shininess;
            // Changing texture content still goes through the asset loader.
            if before
                .materials
                .iter()
                .chain(&after.materials)
                .any(|material| {
                    let old = before
                        .materials
                        .iter()
                        .find(|old| old.name == material.name);
                    let new = after.materials.iter().find(|new| new.name == material.name);
                    old.and_then(|m| m.texture.as_ref()) != new.and_then(|m| m.texture.as_ref())
                        || old
                            .and_then(|m| m.color)
                            .is_some_and(|color| color & 0xff00_0000 == 0)
                            != new
                                .and_then(|m| m.color)
                                .is_some_and(|color| color & 0xff00_0000 == 0)
                })
            {
                return false;
            }
            unchanged.materials = before.materials.clone();
            unchanged.children = before.children.clone();
            unchanged == *before
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_requires_geometry_but_drawing_set_does_not() {
        let before = Home::default();
        let mut terrain_edit = before.clone();
        terrain_edit.terrain = Some(sh3d_core::Terrain::default());
        assert!(!state_only(&before, &terrain_edit));

        let mut drawing_edit = before.clone();
        drawing_edit.drawing_set = Some(sh3d_core::DrawingSet::default());
        assert!(state_only(&before, &drawing_edit));
    }
}
