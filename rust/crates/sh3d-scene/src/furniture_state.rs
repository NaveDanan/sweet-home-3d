use std::collections::{BTreeMap, BTreeSet};

use sh3d_core::{Home, ObjectId};

use crate::{
    SceneFurnitureClass, SceneFurnitureModels, SceneGraph, SceneNode, SceneNodeKind, SceneTransform,
};

/// Renderer-neutral state for every renderable furniture leaf in a home.
#[derive(Clone, Debug, PartialEq)]
pub struct FurnitureObjectState {
    pub id: ObjectId,
    pub parent_group_id: Option<ObjectId>,
    pub class: SceneFurnitureClass,
    pub transform: SceneTransform,
    pub effective_visible: bool,
    /// Index into the matching [`SceneFurnitureModels`] projection, when its
    /// model content resolved successfully.
    pub model_instance_index: Option<usize>,
}

/// Stable hierarchy state for a furniture group. Children are immediate and
/// may name either another group or a renderable leaf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FurnitureGroupState {
    pub id: ObjectId,
    pub parent_group_id: Option<ObjectId>,
    pub child_ids: Vec<ObjectId>,
    pub effective_visible: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FurnitureInteractionState {
    /// Hover is a validated, visible renderable leaf. Groups are never hover targets.
    pub hovered_leaf: Option<ObjectId>,
    /// Exact furniture roots selected by the host, including groups.
    pub selected_roots: Vec<ObjectId>,
    /// Renderable leaves after recursively expanding selected groups.
    pub highlighted_leaves: Vec<ObjectId>,
}

/// One canonical projection shared by all 3D backends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FurnitureSceneState {
    pub objects: Vec<FurnitureObjectState>,
    pub groups: Vec<FurnitureGroupState>,
    pub interaction: FurnitureInteractionState,
}

impl FurnitureSceneState {
    #[must_use]
    pub fn project(
        home: &Home,
        graph: &SceneGraph,
        models: &SceneFurnitureModels,
        hovered: Option<&ObjectId>,
        editing_enabled: bool,
    ) -> Self {
        let model_indices: BTreeMap<_, _> = models
            .instances
            .iter()
            .enumerate()
            .map(|(index, instance)| (instance.source_id.clone(), index))
            .collect();
        let mut state = Self::default();
        collect_furniture(
            &graph.root,
            None,
            &model_indices,
            &mut state.objects,
            &mut state.groups,
        );

        let object_ids: BTreeSet<_> = state
            .objects
            .iter()
            .map(|object| object.id.clone())
            .collect();
        let group_ids: BTreeSet<_> = state.groups.iter().map(|group| group.id.clone()).collect();
        state.interaction.selected_roots = home
            .selected_item_ids()
            .iter()
            .filter(|id| object_ids.contains(*id) || group_ids.contains(*id))
            .cloned()
            .collect();

        if editing_enabled {
            state.interaction.hovered_leaf = hovered
                .filter(|id| {
                    state
                        .objects
                        .iter()
                        .any(|object| &object.id == *id && object.effective_visible)
                })
                .cloned();
            let selected: BTreeSet<_> = state.interaction.selected_roots.iter().cloned().collect();
            collect_highlighted_leaves(
                &graph.root,
                false,
                &selected,
                &mut state.interaction.highlighted_leaves,
            );
        }
        state
    }

    #[must_use]
    pub fn object(&self, id: &ObjectId) -> Option<&FurnitureObjectState> {
        self.objects.iter().find(|object| &object.id == id)
    }

    /// Stable renderer-neutral revision for transform, visibility, hierarchy,
    /// and interaction state. Geometry content is deliberately not included.
    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        let mut hash = StableHash::new();
        hash.text("SH3D-FURNITURE-STATE-v1");
        hash.usize(self.objects.len());
        for object in &self.objects {
            hash.text(object.id.as_str());
            hash.option_id(object.parent_group_id.as_ref());
            hash.byte(object.class as u8);
            for value in object
                .transform
                .translation_cm
                .to_array()
                .into_iter()
                .chain([
                    object.transform.yaw_y_radians,
                    object.transform.pitch_x_radians,
                    object.transform.roll_z_radians,
                ])
                .chain(object.transform.scale.to_array())
            {
                hash.bytes(&value.to_bits().to_le_bytes());
            }
            hash.byte(u8::from(object.effective_visible));
        }
        hash.usize(self.groups.len());
        for group in &self.groups {
            hash.text(group.id.as_str());
            hash.option_id(group.parent_group_id.as_ref());
            hash.usize(group.child_ids.len());
            for child in &group.child_ids {
                hash.text(child.as_str());
            }
            hash.byte(u8::from(group.effective_visible));
        }
        hash.option_id(self.interaction.hovered_leaf.as_ref());
        for ids in [
            &self.interaction.selected_roots,
            &self.interaction.highlighted_leaves,
        ] {
            hash.usize(ids.len());
            for id in ids {
                hash.text(id.as_str());
            }
        }
        hash.finish()
    }
}

struct StableHash(u64);

impl StableHash {
    const fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn byte(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    fn usize(&mut self, value: usize) {
        self.bytes(&(value as u64).to_le_bytes());
    }

    fn text(&mut self, value: &str) {
        self.usize(value.len());
        self.bytes(value.as_bytes());
    }

    fn option_id(&mut self, value: Option<&ObjectId>) {
        self.byte(u8::from(value.is_some()));
        if let Some(value) = value {
            self.text(value.as_str());
        }
    }

    const fn finish(self) -> u64 {
        self.0
    }
}

fn collect_furniture(
    node: &SceneNode,
    parent_group_id: Option<&ObjectId>,
    model_indices: &BTreeMap<ObjectId, usize>,
    objects: &mut Vec<FurnitureObjectState>,
    groups: &mut Vec<FurnitureGroupState>,
) {
    match &node.kind {
        SceneNodeKind::Furniture(furniture) => {
            let Some(id) = node.source_id.clone() else {
                return;
            };
            objects.push(FurnitureObjectState {
                model_instance_index: model_indices.get(&id).copied(),
                id,
                parent_group_id: parent_group_id.cloned(),
                class: furniture.class,
                transform: node.transform,
                effective_visible: node.visibility.effective,
            });
        }
        SceneNodeKind::FurnitureGroup(_) => {
            let Some(id) = node.source_id.clone() else {
                return;
            };
            let child_ids = node
                .children
                .iter()
                .filter_map(|child| match child.kind {
                    SceneNodeKind::Furniture(_) | SceneNodeKind::FurnitureGroup(_) => {
                        child.source_id.clone()
                    }
                    _ => None,
                })
                .collect();
            groups.push(FurnitureGroupState {
                id: id.clone(),
                parent_group_id: parent_group_id.cloned(),
                child_ids,
                effective_visible: node.visibility.effective,
            });
            for child in &node.children {
                collect_furniture(child, Some(&id), model_indices, objects, groups);
            }
            return;
        }
        _ => {}
    }
    for child in &node.children {
        collect_furniture(child, parent_group_id, model_indices, objects, groups);
    }
}

fn collect_highlighted_leaves(
    node: &SceneNode,
    ancestor_selected: bool,
    selected: &BTreeSet<ObjectId>,
    highlighted: &mut Vec<ObjectId>,
) {
    let selected_here = node
        .source_id
        .as_ref()
        .is_some_and(|id| selected.contains(id));
    let selected_branch = ancestor_selected || selected_here;
    if matches!(node.kind, SceneNodeKind::Furniture(_)) {
        if selected_branch && let Some(id) = &node.source_id {
            highlighted.push(id.clone());
        }
        return;
    }
    for child in &node.children {
        collect_highlighted_leaves(child, selected_branch, selected, highlighted);
    }
}
