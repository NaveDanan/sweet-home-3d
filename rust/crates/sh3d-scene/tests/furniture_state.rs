use sh3d_core::{
    DoorOrWindowData, FurnitureKind, Home, HomePieceOfFurniture, LightData, ObjectId, ShelfUnitData,
};
use sh3d_scene::{FurnitureSceneState, SceneFurnitureClass, SceneFurnitureModels, SceneGraph};

#[test]
fn projects_nested_furniture_identity_visibility_and_interaction() {
    let mut chair = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
    chair.visible = true;

    let mut door = HomePieceOfFurniture::new("door", "Door", 90.0, 20.0, 210.0);
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());

    let mut lamp = HomePieceOfFurniture::new("lamp", "Lamp", 30.0, 30.0, 120.0);
    lamp.kind = FurnitureKind::Light(LightData::default());

    let mut shelf = HomePieceOfFurniture::new("shelf", "Shelf", 100.0, 40.0, 180.0);
    shelf.kind = FurnitureKind::ShelfUnit(ShelfUnitData::default());

    let mut nested = HomePieceOfFurniture::new("nested", "Nested", 1.0, 1.0, 1.0);
    nested.kind = FurnitureKind::Group;
    nested.visible = false;
    nested.children.extend([door, lamp, shelf]);

    let mut outer = HomePieceOfFurniture::new("outer", "Outer", 1.0, 1.0, 1.0);
    outer.kind = FurnitureKind::Group;
    outer.children.extend([chair, nested]);

    let mut home = Home::default();
    home.furniture.push(outer);
    home.set_selected_items(vec![ObjectId::from("outer")]);
    let graph = SceneGraph::from_home(&home);

    let state = FurnitureSceneState::project(
        &home,
        &graph,
        &SceneFurnitureModels::default(),
        Some(&ObjectId::from("door")),
        true,
    );

    assert_eq!(state.objects.len(), 4);
    assert_eq!(state.groups.len(), 2);
    assert_eq!(state.objects[0].id, ObjectId::from("chair"));
    assert_eq!(state.objects[0].class, SceneFurnitureClass::Piece);
    assert_eq!(state.objects[1].class, SceneFurnitureClass::DoorOrWindow);
    assert_eq!(state.objects[2].class, SceneFurnitureClass::Light);
    assert_eq!(state.objects[3].class, SceneFurnitureClass::ShelfUnit);
    assert_eq!(
        state.objects[1].parent_group_id,
        Some(ObjectId::from("nested"))
    );
    assert!(!state.objects[1].effective_visible);
    assert_eq!(
        state.groups[0].child_ids,
        vec![ObjectId::from("chair"), ObjectId::from("nested")]
    );
    assert_eq!(
        state.groups[1].parent_group_id,
        Some(ObjectId::from("outer"))
    );
    assert_eq!(
        state.interaction.hovered_leaf, None,
        "hidden leaves cannot be hovered"
    );
    assert_eq!(
        state.interaction.selected_roots,
        vec![ObjectId::from("outer")]
    );
    assert_eq!(
        state.interaction.highlighted_leaves,
        vec![
            ObjectId::from("chair"),
            ObjectId::from("door"),
            ObjectId::from("lamp"),
            ObjectId::from("shelf"),
        ]
    );
}

#[test]
fn rejects_group_or_disabled_hover_and_maps_resolved_instance_indices() {
    let leaf = HomePieceOfFurniture::new("leaf", "Leaf", 10.0, 10.0, 10.0);
    let mut group = HomePieceOfFurniture::new("group", "Group", 1.0, 1.0, 1.0);
    group.kind = FurnitureKind::Group;
    group.children.push(leaf);
    let mut home = Home::default();
    home.furniture.push(group);
    let graph = SceneGraph::from_home(&home);

    let state = FurnitureSceneState::project(
        &home,
        &graph,
        &SceneFurnitureModels::default(),
        Some(&ObjectId::from("group")),
        true,
    );
    assert_eq!(state.interaction.hovered_leaf, None);

    let disabled = FurnitureSceneState::project(
        &home,
        &graph,
        &SceneFurnitureModels::default(),
        Some(&ObjectId::from("leaf")),
        false,
    );
    assert_eq!(disabled.interaction.hovered_leaf, None);
    assert!(disabled.interaction.highlighted_leaves.is_empty());
    let enabled = FurnitureSceneState::project(
        &home,
        &graph,
        &SceneFurnitureModels::default(),
        Some(&ObjectId::from("leaf")),
        true,
    );
    assert_eq!(
        enabled.interaction.hovered_leaf,
        Some(ObjectId::from("leaf"))
    );
    assert_ne!(enabled.semantic_hash64(), disabled.semantic_hash64());
}
