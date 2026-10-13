//! Private scene adapters; authored environment resources never enter Home furniture.
use sh3d_core::{Home, HomePieceOfFurniture, ObjectId};

pub(crate) const SOURCE_PREFIX: &str = "surroundings-model:";

pub(crate) fn pieces(home: &Home) -> Result<Vec<HomePieceOfFurniture>, String> {
    let instances = home.environment.surroundings_model_instances()?;
    if instances.is_empty() || crate::presented_terrain_state(home).is_some_and(|state| state.1) {
        return Ok(Vec::new());
    }
    let mut result = Vec::with_capacity(instances.len());
    for instance in instances {
        let id = ObjectId::from(format!("{SOURCE_PREFIX}{}", instance.id));
        if contains_id(&home.furniture, &id) {
            return Err(format!(
                "surroundings model source ID collides with Home furniture: {id}"
            ));
        }
        let [width, depth, height] = instance.dimensions_cm;
        let mut piece = HomePieceOfFurniture::new(id, instance.id, width, depth, height);
        piece.model = Some(instance.model);
        [piece.x, piece.y, piece.elevation] = instance.position_cm;
        piece.angle = instance.yaw_radians;
        piece.movable = false;
        result.push(piece);
    }
    Ok(result)
}

fn contains_id(pieces: &[HomePieceOfFurniture], id: &ObjectId) -> bool {
    pieces
        .iter()
        .any(|piece| &piece.id == id || contains_id(&piece.children, id))
}
