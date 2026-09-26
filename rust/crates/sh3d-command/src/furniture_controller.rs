use sh3d_core::{Home, HomePieceOfFurniture, ObjectId};
use sh3d_undo::{ContextEdit, ContextUndoHistory};
use std::error::Error;
use std::fmt;

/// Source-derived top-level furniture controller milestone.
pub struct FurnitureController;

pub const FURNITURE_PROPERTIES_ORDER: [&str; 23] = [
    "CATALOG_ID",
    "NAME",
    "DESCRIPTION",
    "CREATOR",
    "LICENSE",
    "WIDTH",
    "DEPTH",
    "HEIGHT",
    "X",
    "Y",
    "ELEVATION",
    "ANGLE",
    "LEVEL",
    "MODEL_SIZE",
    "COLOR",
    "TEXTURE",
    "MOVABLE",
    "DOOR_OR_WINDOW",
    "VISIBLE",
    "PRICE",
    "VALUE_ADDED_TAX_PERCENTAGE",
    "VALUE_ADDED_TAX",
    "PRICE_VALUE_ADDED_TAX_INCLUDED",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FurnitureControllerError {
    BeforePieceNotFound(ObjectId),
}

impl fmt::Display for FurnitureControllerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforePieceNotFound(id) => {
                write!(formatter, "before-piece {id} isn't top-level furniture")
            }
        }
    }
}

impl Error for FurnitureControllerError {}

impl FurnitureController {
    /// Implements the Furniture menu radio behavior: selecting the active
    /// property removes sorting, while selecting another property preserves
    /// the current ascending / descending choice.
    pub fn toggle_sort(home: &mut Home, property_name: &str) -> bool {
        let sorted_property =
            if home.furniture_sorted_property_name.as_deref() == Some(property_name) {
                None
            } else {
                Some(property_name.to_owned())
            };
        if home.furniture_sorted_property_name == sorted_property {
            return false;
        }
        home.furniture_sorted_property_name = sorted_property;
        home.modified = true;
        true
    }

    /// Implements a table-header click: ascending, descending, then insertion
    /// order on three consecutive clicks of the same property.
    pub fn sort_from_header(home: &mut Home, property_name: &str) -> bool {
        let old_property = home.furniture_sorted_property_name.as_deref();
        let old_descending = home.furniture_descending_sorted;
        let (property, descending) = if old_property == Some(property_name) {
            if old_descending {
                (None, false)
            } else {
                (Some(property_name.to_owned()), true)
            }
        } else {
            (Some(property_name.to_owned()), false)
        };
        if home.furniture_sorted_property_name == property
            && home.furniture_descending_sorted == descending
        {
            return false;
        }
        home.furniture_sorted_property_name = property;
        home.furniture_descending_sorted = descending;
        home.modified = true;
        true
    }

    pub fn toggle_sort_order(home: &mut Home) -> bool {
        if home.furniture_sorted_property_name.is_none() {
            return false;
        }
        home.furniture_descending_sorted = !home.furniture_descending_sorted;
        home.modified = true;
        true
    }

    pub fn set_visible_properties(home: &mut Home, property_names: Vec<String>) -> bool {
        let property_names = if property_names.is_empty() {
            vec!["NAME".to_owned()]
        } else {
            property_names
        };
        if home.furniture_visible_property_names == property_names {
            return false;
        }
        home.furniture_visible_property_names = property_names;
        home.modified = true;
        true
    }

    pub fn toggle_visible_property(home: &mut Home, property_name: &str) -> bool {
        let mut visible = home.furniture_visible_property_names.clone();
        if let Some(index) = visible.iter().position(|name| name == property_name) {
            visible.remove(index);
            if visible.is_empty() {
                visible.push("NAME".to_owned());
            }
        } else {
            let property_order = FURNITURE_PROPERTIES_ORDER
                .iter()
                .position(|name| *name == property_name)
                .unwrap_or(FURNITURE_PROPERTIES_ORDER.len());
            let insert_index = (0..property_order)
                .rev()
                .find_map(|order| {
                    visible
                        .iter()
                        .position(|name| name == FURNITURE_PROPERTIES_ORDER[order])
                        .map(|index| index + 1)
                })
                .unwrap_or(0);
            visible.insert(insert_index, property_name.to_owned());
        }
        Self::set_visible_properties(home, visible)
    }

    pub fn set_home_property(home: &mut Home, name: &str, value: String) -> bool {
        if home.properties.get(name) == Some(&value) {
            return false;
        }
        home.properties.insert(name.to_owned(), value);
        home.modified = true;
        true
    }

    /// Adds top-level furniture and posts Java's `FurnitureAdditionUndoableEdit` state.
    pub fn add_furniture(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        furniture: Vec<HomePieceOfFurniture>,
        before_piece_id: Option<&ObjectId>,
    ) -> Result<(), FurnitureControllerError> {
        let insert_index = before_piece_id.map_or(Ok(home.furniture.len()), |before_id| {
            home.furniture
                .iter()
                .position(|piece| &piece.id == before_id)
                .ok_or_else(|| FurnitureControllerError::BeforePieceNotFound(before_id.clone()))
        })?;
        let indices = (insert_index..insert_index + furniture.len()).collect::<Vec<_>>();
        let old_selection = home.selected_item_ids().to_vec();
        let old_base_plan_locked = home.base_plan_locked;
        let old_all_levels_selection = home.all_levels_selection;
        let furniture_level_id = home.selected_level_id.clone();
        let new_base_plan_locked = old_base_plan_locked
            && furniture
                .iter()
                .all(|piece| piece.movable && !piece.door_or_window);

        let edit = FurnitureAdditionEdit {
            old_selection,
            old_base_plan_locked,
            old_all_levels_selection,
            furniture,
            indices,
            furniture_level_id,
            new_base_plan_locked,
        };
        edit.apply_forward(home);
        history.post_edit(edit);
        Ok(())
    }

    /// Deletes selected top-level furniture and posts Java's deletion edit.
    /// Nested group deletion is kept explicit as a later controller milestone.
    pub fn delete_selection(home: &mut Home, history: &mut ContextUndoHistory<Home>) -> usize {
        let old_selection = home.selected_item_ids().to_vec();
        let old_base_plan_locked = home.base_plan_locked;
        let old_all_levels_selection = home.all_levels_selection;
        let mut indexed_furniture = home
            .furniture
            .iter()
            .enumerate()
            .filter(|(_, piece)| old_selection.contains(&piece.id))
            .map(|(index, piece)| (index, piece.clone()))
            .collect::<Vec<_>>();
        if indexed_furniture.is_empty() {
            return 0;
        }
        indexed_furniture.sort_by_key(|(index, _)| *index);
        let edit = FurnitureDeletionEdit {
            old_selection,
            old_base_plan_locked,
            old_all_levels_selection,
            indexed_furniture,
        };
        let deleted = edit.indexed_furniture.len();
        edit.apply_forward(home);
        history.post_edit(edit);
        deleted
    }
}

#[derive(Debug, Clone)]
pub struct FurnitureAdditionEdit {
    old_selection: Vec<ObjectId>,
    old_base_plan_locked: bool,
    old_all_levels_selection: bool,
    furniture: Vec<HomePieceOfFurniture>,
    indices: Vec<usize>,
    furniture_level_id: Option<ObjectId>,
    new_base_plan_locked: bool,
}

impl FurnitureAdditionEdit {
    fn apply_forward(&self, home: &mut Home) {
        for (piece, &index) in self.furniture.iter().zip(&self.indices) {
            home.add_piece_at(piece.clone(), index);
            home.furniture[index].level_id = self.furniture_level_id.clone();
        }
        home.base_plan_locked = self.new_base_plan_locked;
        home.set_selected_items(
            self.furniture
                .iter()
                .map(|piece| piece.id.clone())
                .collect(),
        );
        home.all_levels_selection = false;
        home.modified = true;
    }
}

impl ContextEdit<Home> for FurnitureAdditionEdit {
    fn undo(&mut self, home: &mut Home) {
        for piece in &self.furniture {
            home.delete_piece(&piece.id);
        }
        home.base_plan_locked = self.old_base_plan_locked;
        home.all_levels_selection = self.old_all_levels_selection;
        home.set_selected_items(self.old_selection.clone());
        home.modified = true;
    }

    fn redo(&mut self, home: &mut Home) {
        self.apply_forward(home);
    }

    fn presentation_key(&self) -> &str {
        "FurnitureController.undoAddFurnitureName"
    }
}

#[derive(Debug, Clone)]
pub struct FurnitureDeletionEdit {
    old_selection: Vec<ObjectId>,
    old_base_plan_locked: bool,
    old_all_levels_selection: bool,
    indexed_furniture: Vec<(usize, HomePieceOfFurniture)>,
}

impl FurnitureDeletionEdit {
    fn apply_forward(&self, home: &mut Home) {
        home.set_selected_items(
            self.indexed_furniture
                .iter()
                .map(|(_, piece)| piece.id.clone())
                .collect(),
        );
        for (_, piece) in &self.indexed_furniture {
            home.delete_piece(&piece.id);
        }
        home.base_plan_locked = self.old_base_plan_locked;
        home.all_levels_selection = false;
        home.modified = true;
    }
}

impl ContextEdit<Home> for FurnitureDeletionEdit {
    fn undo(&mut self, home: &mut Home) {
        for (index, piece) in &self.indexed_furniture {
            let level_id = piece.level_id.clone();
            home.add_piece_at(piece.clone(), *index);
            home.furniture[*index].level_id = level_id;
        }
        home.base_plan_locked = self.old_base_plan_locked;
        home.all_levels_selection = self.old_all_levels_selection;
        home.set_selected_items(self.old_selection.clone());
        home.modified = true;
    }

    fn redo(&mut self, home: &mut Home) {
        self.apply_forward(home);
    }

    fn presentation_key(&self) -> &str {
        "FurnitureController.undoDeleteSelectionName"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::Level;

    #[test]
    fn addition_undo_redo_preserves_java_controller_state() {
        let mut home = Home::default();
        home.levels.push(Level {
            id: "ground".into(),
            properties: Default::default(),
            name: "Ground".into(),
            elevation: 0.0,
            floor_thickness: 12.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        home.selected_level_id = Some("ground".into());
        home.furniture.push(HomePieceOfFurniture::new(
            "existing", "Existing", 10.0, 10.0, 10.0,
        ));
        home.set_selected_items(vec!["existing".into()]);
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        let mut history = ContextUndoHistory::new();
        let mut chair = HomePieceOfFurniture::new("chair", "Chair", 45.0, 45.0, 90.0);
        chair.movable = false;

        FurnitureController::add_furniture(&mut home, &mut history, vec![chair], None).unwrap();
        assert_eq!(
            home.furniture
                .iter()
                .map(|piece| piece.id.as_str())
                .collect::<Vec<_>>(),
            ["existing", "chair"]
        );
        assert_eq!(
            home.furniture[1].level_id.as_ref().map(ObjectId::as_str),
            Some("ground")
        );
        assert_eq!(home.selected_item_ids(), &[ObjectId::from("chair")]);
        assert!(!home.base_plan_locked);
        assert!(!home.all_levels_selection);
        assert_eq!(
            history.undo_presentation_key(),
            Some("FurnitureController.undoAddFurnitureName")
        );

        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture.len(), 1);
        assert_eq!(home.selected_item_ids(), &[ObjectId::from("existing")]);
        assert!(home.base_plan_locked);
        assert!(home.all_levels_selection);

        history.redo(&mut home).unwrap();
        assert_eq!(home.furniture[1].id, "chair");
        assert_eq!(
            home.furniture[1].level_id.as_ref().map(ObjectId::as_str),
            Some("ground")
        );
        assert_eq!(home.selected_item_ids(), &[ObjectId::from("chair")]);
        assert!(!home.base_plan_locked);
        assert!(!home.all_levels_selection);
    }

    #[test]
    fn before_piece_indices_remain_stable_across_undo_redo() {
        let mut home = Home::default();
        home.furniture.push(HomePieceOfFurniture::new(
            "first", "First", 10.0, 10.0, 10.0,
        ));
        home.furniture
            .push(HomePieceOfFurniture::new("last", "Last", 10.0, 10.0, 10.0));
        let mut history = ContextUndoHistory::new();
        FurnitureController::add_furniture(
            &mut home,
            &mut history,
            vec![
                HomePieceOfFurniture::new("a", "A", 10.0, 10.0, 10.0),
                HomePieceOfFurniture::new("b", "B", 10.0, 10.0, 10.0),
            ],
            Some(&ObjectId::from("last")),
        )
        .unwrap();
        let ids = |home: &Home| {
            home.furniture
                .iter()
                .map(|piece| piece.id.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&home), ["first", "a", "b", "last"]);
        history.undo(&mut home).unwrap();
        assert_eq!(ids(&home), ["first", "last"]);
        history.redo(&mut home).unwrap();
        assert_eq!(ids(&home), ["first", "a", "b", "last"]);
    }

    #[test]
    fn deletion_undo_redo_preserves_indices_selection_levels_and_lock_state() {
        let mut home = Home::default();
        home.selected_level_id = Some("current-level".into());
        for id in ["a", "b", "c", "d"] {
            let mut piece = HomePieceOfFurniture::new(id, id, 10.0, 10.0, 10.0);
            piece.level_id = Some(format!("{id}-level").into());
            home.furniture.push(piece);
        }
        home.set_selected_items(vec!["d".into(), "b".into()]);
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            FurnitureController::delete_selection(&mut home, &mut history),
            2
        );
        assert_eq!(
            home.furniture
                .iter()
                .map(|piece| piece.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert!(home.selected_item_ids().is_empty());
        assert!(home.base_plan_locked);
        assert!(!home.all_levels_selection);
        assert_eq!(
            history.undo_presentation_key(),
            Some("FurnitureController.undoDeleteSelectionName")
        );

        history.undo(&mut home).unwrap();
        assert_eq!(
            home.furniture
                .iter()
                .map(|piece| piece.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c", "d"]
        );
        assert_eq!(
            home.furniture[1].level_id.as_ref().map(ObjectId::as_str),
            Some("b-level")
        );
        assert_eq!(
            home.furniture[3].level_id.as_ref().map(ObjectId::as_str),
            Some("d-level")
        );
        assert_eq!(
            home.selected_item_ids(),
            &[ObjectId::from("d"), ObjectId::from("b")]
        );
        assert!(home.all_levels_selection);

        history.redo(&mut home).unwrap();
        assert_eq!(
            home.furniture
                .iter()
                .map(|piece| piece.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert!(home.selected_item_ids().is_empty());
    }

    #[test]
    fn menu_and_header_sort_transitions_match_java_controller_contracts() {
        let mut home = Home::default();
        assert!(FurnitureController::toggle_sort(&mut home, "NAME"));
        assert_eq!(home.furniture_sorted_property_name.as_deref(), Some("NAME"));
        assert!(!home.furniture_descending_sorted);
        assert!(FurnitureController::toggle_sort_order(&mut home));
        assert!(home.furniture_descending_sorted);
        assert!(FurnitureController::toggle_sort(&mut home, "WIDTH"));
        assert_eq!(
            home.furniture_sorted_property_name.as_deref(),
            Some("WIDTH")
        );
        assert!(home.furniture_descending_sorted);
        assert!(FurnitureController::toggle_sort(&mut home, "WIDTH"));
        assert_eq!(home.furniture_sorted_property_name, None);
        assert!(!FurnitureController::toggle_sort_order(&mut home));

        assert!(FurnitureController::sort_from_header(&mut home, "NAME"));
        assert_eq!(home.furniture_sorted_property_name.as_deref(), Some("NAME"));
        assert!(!home.furniture_descending_sorted);
        assert!(FurnitureController::sort_from_header(&mut home, "NAME"));
        assert!(home.furniture_descending_sorted);
        assert!(FurnitureController::sort_from_header(&mut home, "NAME"));
        assert_eq!(home.furniture_sorted_property_name, None);
        assert!(!home.furniture_descending_sorted);
    }

    #[test]
    fn visible_property_toggle_preserves_java_order_and_one_column_minimum() {
        let mut home = Home::default();
        home.furniture_visible_property_names = vec!["NAME".into(), "VISIBLE".into()];
        assert!(FurnitureController::toggle_visible_property(
            &mut home, "WIDTH"
        ));
        assert_eq!(
            home.furniture_visible_property_names,
            ["NAME", "WIDTH", "VISIBLE"]
        );
        assert!(FurnitureController::toggle_visible_property(
            &mut home, "NAME"
        ));
        assert_eq!(home.furniture_visible_property_names, ["WIDTH", "VISIBLE"]);
        assert!(FurnitureController::toggle_visible_property(
            &mut home, "WIDTH"
        ));
        assert!(FurnitureController::toggle_visible_property(
            &mut home, "VISIBLE"
        ));
        assert_eq!(home.furniture_visible_property_names, ["NAME"]);
    }
}
