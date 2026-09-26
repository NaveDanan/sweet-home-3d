//! Desktop ownership and focus coordination for the typed home clipboard.
//!
//! Java delegates the payload to AWT's process clipboard. The Rust desktop
//! keeps the same typed, identity-safe [`HomeClipboard`] in process because a
//! text clipboard representation can't preserve model/content references.

use sh3d_command::{
    ActionStates, ClipboardActionContext, ClipboardActionStateCoordinator, ClipboardController,
    ClipboardControllerError, ClipboardFocus, HomeClipboard,
};
use sh3d_core::Home;
use sh3d_undo::ContextUndoHistory;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AppClipboardFocus {
    Furniture,
    #[default]
    Plan,
    View3D,
    Other,
}

impl AppClipboardFocus {
    const fn controller_focus(self) -> ClipboardFocus {
        match self {
            Self::Furniture => ClipboardFocus::Furniture,
            Self::Plan => ClipboardFocus::Plan,
            Self::View3D => ClipboardFocus::View3D,
            Self::Other => ClipboardFocus::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClipboardOutcome {
    pub item_count: usize,
    pub mutated: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AppClipboardCoordinator {
    clipboard: Option<HomeClipboard>,
    focus: AppClipboardFocus,
    editing_in_3d_view_enabled: bool,
}

impl AppClipboardCoordinator {
    pub const fn focus(&self) -> AppClipboardFocus {
        self.focus
    }

    pub fn set_focus(&mut self, focus: AppClipboardFocus) {
        self.focus = focus;
    }

    pub fn set_editing_in_3d_view_enabled(&mut self, enabled: bool) {
        self.editing_in_3d_view_enabled = enabled;
    }

    pub fn has_content(&self) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|clipboard| !clipboard.is_empty())
    }

    pub fn clipboard(&self) -> Option<&HomeClipboard> {
        self.clipboard.as_ref()
    }

    pub fn synchronize_actions(
        &self,
        home: &Home,
        modification_in_progress: bool,
        states: &mut ActionStates,
    ) {
        ClipboardActionStateCoordinator::synchronize(
            home,
            self.clipboard.as_ref(),
            ClipboardActionContext {
                focus: self.focus.controller_focus(),
                modification_state: modification_in_progress,
                editing_in_3d_view_enabled: self.editing_in_3d_view_enabled,
            },
            states,
        );
    }

    pub fn copy(&mut self, home: &Home) -> ClipboardOutcome {
        let clipboard = ClipboardController::copy_selection(home, self.focus.controller_focus());
        let item_count = clipboard.len();
        if !clipboard.is_empty() {
            self.clipboard = Some(clipboard);
        }
        ClipboardOutcome {
            item_count,
            mutated: false,
        }
    }

    pub fn cut(
        &mut self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> ClipboardOutcome {
        let history_len = history.past_len();
        let clipboard =
            ClipboardController::cut_selection(home, history, self.focus.controller_focus());
        let item_count = clipboard.len();
        if !clipboard.is_empty() {
            self.clipboard = Some(clipboard);
        }
        ClipboardOutcome {
            item_count,
            mutated: history.past_len() > history_len,
        }
    }

    pub fn paste(
        &mut self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> ClipboardOutcome {
        let Some(clipboard) = self.clipboard.as_ref() else {
            return ClipboardOutcome::default();
        };
        let item_count = ClipboardController::paste(home, history, clipboard);
        ClipboardOutcome {
            item_count,
            mutated: item_count != 0,
        }
    }

    pub fn paste_style(
        &mut self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> ClipboardOutcome {
        let Some(clipboard) = self.clipboard.as_ref() else {
            return ClipboardOutcome::default();
        };
        let item_count = ClipboardController::paste_style(home, history, clipboard);
        ClipboardOutcome {
            item_count,
            mutated: item_count != 0,
        }
    }

    pub fn paste_to_group(
        &mut self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<ClipboardOutcome, ClipboardControllerError> {
        let Some(clipboard) = self.clipboard.as_ref() else {
            return Ok(ClipboardOutcome::default());
        };
        let item_count = ClipboardController::paste_to_selected_group(home, history, clipboard)?;
        Ok(ClipboardOutcome {
            item_count,
            mutated: item_count != 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_command::ActionId;
    use sh3d_core::{FurnitureKind, HomePieceOfFurniture, ObjectId};
    use sh3d_io::{read_home, read_home_xml};
    use std::{fs::File, io::Cursor, path::Path};

    fn official_home() -> Home {
        read_home_xml(Cursor::new(include_str!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml"
        )))
        .unwrap()
        .home
    }

    #[test]
    fn official_selection_focus_and_payload_drive_java_action_states() {
        let mut home = official_home();
        let selected = home.furniture[0].id.clone();
        home.set_selected_items(vec![selected]);
        let mut coordinator = AppClipboardCoordinator::default();
        let mut states = ActionStates::new();

        coordinator.synchronize_actions(&home, false, &mut states);
        assert!(states[ActionId::COPY].enabled);
        assert!(states[ActionId::CUT].enabled);
        assert!(!states[ActionId::PASTE].enabled);

        assert_eq!(coordinator.copy(&home).item_count, 1);
        coordinator.synchronize_actions(&home, false, &mut states);
        assert!(states[ActionId::PASTE].enabled);

        coordinator.set_focus(AppClipboardFocus::View3D);
        coordinator.synchronize_actions(&home, false, &mut states);
        assert!(!states[ActionId::COPY].enabled);
        assert!(!states[ActionId::CUT].enabled);
        assert!(!states[ActionId::PASTE].enabled);

        coordinator.set_editing_in_3d_view_enabled(true);
        coordinator.synchronize_actions(&home, true, &mut states);
        assert!(!states[ActionId::COPY].enabled);
        coordinator.synchronize_actions(&home, false, &mut states);
        assert!(states[ActionId::COPY].enabled);
        assert!(states[ActionId::PASTE].enabled);
    }

    #[test]
    fn desktop_clipboard_cut_paste_and_undo_share_one_history() {
        let mut home = official_home();
        let selected = home.furniture[0].id.clone();
        home.set_selected_items(vec![selected.clone()]);
        let original_count = home.furniture.len();
        let mut coordinator = AppClipboardCoordinator::default();
        let mut history = ContextUndoHistory::new();

        let cut = coordinator.cut(&mut home, &mut history);
        assert_eq!(cut.item_count, 1);
        assert!(cut.mutated);
        assert_eq!(home.furniture.len(), original_count - 1);
        assert_eq!(history.past_len(), 1);

        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture.len(), original_count);
        assert_eq!(home.selected_item_ids(), std::slice::from_ref(&selected));

        let pasted = coordinator.paste(&mut home, &mut history);
        assert_eq!(pasted.item_count, 1);
        assert!(pasted.mutated);
        assert_eq!(
            history.past_len(),
            1,
            "undo invalidation leaves the paste edit"
        );
        assert_eq!(home.furniture.len(), original_count + 1);
        let pasted_id = home.selected_item_ids()[0].clone();
        assert_ne!(pasted_id, selected);
        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture.len(), original_count);
        history.redo(&mut home).unwrap();
        assert_eq!(home.selected_item_ids(), &[pasted_id]);
    }

    #[test]
    fn desktop_clipboard_paste_style_restyles_selection_and_supports_undo() {
        let mut home = official_home();
        let source_id = home.furniture[0].id.clone();
        let target_id = home.furniture[1].id.clone();
        home.furniture[0].color = Some(0x00_44_55_66);
        let before_target_color = home.furniture[1].color;
        home.set_selected_items(vec![source_id.clone()]);
        let mut coordinator = AppClipboardCoordinator::default();
        assert_eq!(coordinator.copy(&home).item_count, 1);

        // Pasting style with nothing selected that matches the clipboard's
        // class is a no-op, mirroring `enablePasteStyleAction()`.
        home.set_selected_items(vec![home.compass.id.clone()]);
        let mut history = ContextUndoHistory::new();
        let no_op = coordinator.paste_style(&mut home, &mut history);
        assert_eq!(no_op.item_count, 0);
        assert!(!no_op.mutated);
        assert_eq!(history.past_len(), 0);

        home.set_selected_items(vec![target_id.clone()]);
        let outcome = coordinator.paste_style(&mut home, &mut history);
        assert_eq!(outcome.item_count, 1);
        assert!(outcome.mutated);
        assert_eq!(history.past_len(), 1);
        let target = home
            .furniture
            .iter()
            .find(|piece| piece.id == target_id)
            .unwrap();
        assert_eq!(target.color, Some(0x00_44_55_66));

        history.undo(&mut home).unwrap();
        let target = home
            .furniture
            .iter()
            .find(|piece| piece.id == target_id)
            .unwrap();
        assert_eq!(target.color, before_target_color);
    }

    #[test]
    fn furniture_focus_enables_typed_paste_into_the_selected_group() {
        let mut home = Home::default();
        let source = HomePieceOfFurniture::new("source", "Source", 20.0, 20.0, 20.0);
        home.furniture.push(source);
        home.set_selected_items(vec![ObjectId::from("source")]);
        let mut coordinator = AppClipboardCoordinator::default();
        coordinator.set_focus(AppClipboardFocus::Furniture);
        assert_eq!(coordinator.copy(&home).item_count, 1);

        let mut group = HomePieceOfFurniture::new("group", "Group", 100.0, 100.0, 100.0);
        group.kind = FurnitureKind::Group;
        home.furniture.push(group);
        home.set_selected_items(vec![ObjectId::from("group")]);
        let mut states = ActionStates::new();
        coordinator.synchronize_actions(&home, false, &mut states);
        assert!(states[ActionId::PASTE_TO_GROUP].enabled);

        let mut history = ContextUndoHistory::new();
        let outcome = coordinator.paste_to_group(&mut home, &mut history).unwrap();
        assert_eq!(outcome.item_count, 1);
        assert!(outcome.mutated);
        assert_eq!(home.furniture[1].children.len(), 1);
        assert_eq!(history.past_len(), 1);
    }

    #[test]
    fn java_sources_pin_focus_enablement_and_select_show_contracts() {
        let home_controller = include_str!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/HomeController.java"
        );
        let plan_controller = String::from_utf8_lossy(include_bytes!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/PlanController.java"
        ));
        assert!(
            home_controller.contains(
                "view.setEnabled(HomeView.ActionType.COPY, homeSelectionContainsFurniture)"
            )
        );
        assert!(
            home_controller.contains("view.setEnabled(HomeView.ActionType.PASTE, pasteEnabled)")
        );
        assert!(
            home_controller.contains(
                "view.setEnabled(HomeView.ActionType.PASTE_TO_GROUP, pasteToGroupEnabled)"
            )
        );
        assert!(plan_controller.contains("selectAndShowItems(Arrays.asList(this.items))"));
    }

    #[test]
    fn real_fixture_probe_and_copy_are_read_only() {
        let source = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !source.is_file() {
            return;
        }
        let before = std::fs::metadata(source).unwrap().len();
        let mut home = read_home(File::open(source).unwrap()).unwrap().home;
        let original_home = home.clone();
        let selected = home
            .furniture
            .first()
            .expect("real fixture has furniture")
            .id
            .clone();
        home.set_selected_items(vec![selected]);
        let expected = home.clone();
        let mut coordinator = AppClipboardCoordinator::default();
        assert_eq!(coordinator.copy(&home).item_count, 1);
        assert!(coordinator.has_content());
        assert_eq!(home, expected);
        assert_eq!(std::fs::metadata(source).unwrap().len(), before);
        assert_eq!(original_home.furniture.len(), home.furniture.len());
    }
}
