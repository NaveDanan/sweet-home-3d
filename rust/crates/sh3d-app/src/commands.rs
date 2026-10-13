use eframe::egui;
use sh3d_app::theme;
use sh3d_command::{ActionId, ActionStates, Placement, PlacementSurface, registry};
use std::collections::HashMap;
use std::io::Cursor;
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuDefinition {
    pub id: &'static str,
    pub name: &'static str,
    pub mnemonic: &'static str,
    pub small_icon: Option<&'static str>,
}

pub const MENU_DEFINITIONS: [MenuDefinition; 15] = [
    MenuDefinition {
        id: "FILE_MENU",
        name: "File",
        mnemonic: "F",
        small_icon: None,
    },
    MenuDefinition {
        id: "EDIT_MENU",
        name: "Edit",
        mnemonic: "E",
        small_icon: None,
    },
    MenuDefinition {
        id: "FURNITURE_MENU",
        name: "Furniture",
        mnemonic: "U",
        small_icon: None,
    },
    MenuDefinition {
        id: "PLAN_MENU",
        name: "Plan",
        mnemonic: "P",
        small_icon: None,
    },
    MenuDefinition {
        id: "VIEW_3D_MENU",
        name: "3D view",
        mnemonic: "V",
        small_icon: None,
    },
    MenuDefinition {
        id: "HELP_MENU",
        name: "Help",
        mnemonic: "H",
        small_icon: None,
    },
    MenuDefinition {
        id: "OPEN_RECENT_HOME_MENU",
        name: "Open recent home",
        mnemonic: "H",
        small_icon: Some("resources/actions/document-open-recent.png"),
    },
    MenuDefinition {
        id: "ALIGN_OR_DISTRIBUTE_MENU",
        name: "Align or distribute furniture",
        mnemonic: "A",
        small_icon: None,
    },
    MenuDefinition {
        id: "SORT_HOME_FURNITURE_MENU",
        name: "Sort by",
        mnemonic: "S",
        small_icon: Some("resources/actions/sort-by.png"),
    },
    MenuDefinition {
        id: "DISPLAY_HOME_FURNITURE_PROPERTY_MENU",
        name: "Display column",
        mnemonic: "C",
        small_icon: Some("resources/actions/display-column.png"),
    },
    MenuDefinition {
        id: "MODIFY_TEXT_STYLE",
        name: "Modify text style",
        mnemonic: "E",
        small_icon: None,
    },
    MenuDefinition {
        id: "LEVELS_MENU",
        name: "Levels",
        mnemonic: "V",
        small_icon: None,
    },
    MenuDefinition {
        id: "GO_TO_POINT_OF_VIEW",
        name: "Go to point of view",
        mnemonic: "G",
        small_icon: Some("resources/actions/view3d-go-to-point-of-view.png"),
    },
    MenuDefinition {
        id: "SELECT_OBJECT_MENU",
        name: "Select object",
        mnemonic: "O",
        small_icon: None,
    },
    MenuDefinition {
        id: "TOGGLE_SELECTION_MENU",
        name: "Toggle selection",
        mnemonic: "O",
        small_icon: None,
    },
];

const ROOT_MENU_IDS: [&str; 6] = [
    "FILE_MENU",
    "EDIT_MENU",
    "FURNITURE_MENU",
    "PLAN_MENU",
    "VIEW_3D_MENU",
    "HELP_MENU",
];

fn menu_definition(id: &str) -> &'static MenuDefinition {
    MENU_DEFINITIONS
        .iter()
        .find(|definition| definition.id == id)
        .unwrap_or_else(|| panic!("missing source menu definition {id}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundImageState {
    Missing,
    Visible,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuContext {
    pub is_macos: bool,
    pub mac_screen_menu_bar: bool,
    pub has_home_examples: bool,
    pub has_plan_view: bool,
    pub has_3d_view: bool,
    pub base_plan_locked: bool,
    pub background_image: BackgroundImageState,
    pub selected_level_viewable: Option<bool>,
    pub view_3d_attached: bool,
    pub has_stored_cameras: bool,
    pub magnetism_enabled: bool,
    pub wide_enough_for_magnetism: bool,
}

impl Default for MenuContext {
    fn default() -> Self {
        Self {
            is_macos: cfg!(target_os = "macos"),
            mac_screen_menu_bar: false,
            has_home_examples: true,
            has_plan_view: true,
            has_3d_view: true,
            base_plan_locked: false,
            background_image: BackgroundImageState::Missing,
            selected_level_viewable: None,
            view_3d_attached: true,
            has_stored_cameras: false,
            magnetism_enabled: true,
            wide_enough_for_magnetism: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuAction {
    pub id: ActionId,
    pub presentation: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    Action(MenuAction),
    Separator,
    Submenu(SourceMenu),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMenu {
    pub definition: &'static MenuDefinition,
    pub enabled: bool,
    pub entries: Vec<MenuEntry>,
}

#[derive(Clone, Copy)]
struct OrderedPlacement {
    id: ActionId,
    placement: &'static Placement,
}

pub fn placement_count(surface: PlacementSurface) -> usize {
    registry()
        .iter()
        .flat_map(|metadata| metadata.placements)
        .filter(|placement| placement.surface == surface)
        .count()
}

fn placement_visible(placement: &Placement, context: &MenuContext) -> bool {
    let condition_visible = match placement.condition {
        None | Some("action name resource is non-null") => true,
        Some("preferences.getHomeExamples().size() > 0") => context.has_home_examples,
        Some("!OperatingSystem.isMacOSX()") => !context.is_macos,
        Some("!OperatingSystem.isMacOSX() || !apple.laf.useScreenMenuBar") => {
            !context.is_macos || !context.mac_screen_menu_bar
        }
        Some(
            "open recent home menu exists; item is appended after runtime recent-home entries",
        ) => true,
        Some(condition) if condition.starts_with("selected alternative depends") => true,
        Some(_) => false,
    };
    let container_visible = match placement.container_condition {
        None => true,
        Some("controller.getPlanController().getView() != null") => context.has_plan_view,
        Some("controller.getHomeController3D().getView() != null") => context.has_3d_view,
        Some(_) => false,
    };
    condition_visible && container_visible
}

fn ordered_placements(path: &[&str], context: &MenuContext) -> Vec<OrderedPlacement> {
    let mut placements = registry()
        .iter()
        .flat_map(|metadata| {
            metadata
                .placements
                .iter()
                .map(move |placement| OrderedPlacement {
                    id: metadata.id,
                    placement,
                })
        })
        .filter(|item| {
            item.placement.surface == PlacementSurface::MainMenu
                && item.placement.menu_path == path
                && item.placement.source_call_order.is_some()
                && placement_visible(item.placement, context)
        })
        .collect::<Vec<_>>();
    placements.sort_by_key(|item| item.placement.source_call_order);
    placements
}

fn action(item: OrderedPlacement) -> MenuEntry {
    MenuEntry::Action(MenuAction {
        id: item.id,
        presentation: item.placement.presentation,
    })
}

fn dynamic_action(id: ActionId, surface: PlacementSurface) -> MenuEntry {
    let placement = id
        .metadata()
        .placements
        .iter()
        .find(|placement| {
            placement.surface == surface && placement.presentation == "dynamic_alternative"
        })
        .unwrap_or_else(|| panic!("{id} has no dynamic {surface:?} placement"));
    MenuEntry::Action(MenuAction {
        id,
        presentation: placement.presentation,
    })
}

fn append_range(
    target: &mut Vec<MenuEntry>,
    source: &[OrderedPlacement],
    range: RangeInclusive<u16>,
) {
    target.extend(
        source
            .iter()
            .copied()
            .filter(|item| {
                item.placement
                    .source_call_order
                    .is_some_and(|order| range.contains(&order))
            })
            .map(action),
    );
}

fn submenu(id: &str, entries: Vec<MenuEntry>, enabled: bool) -> MenuEntry {
    MenuEntry::Submenu(SourceMenu {
        definition: menu_definition(id),
        enabled,
        entries,
    })
}

fn nested_menu(id: &str, path: &[&str], context: &MenuContext) -> MenuEntry {
    submenu(
        id,
        ordered_placements(path, context)
            .into_iter()
            .map(action)
            .collect(),
        true,
    )
}

fn file_menu(context: &MenuContext) -> SourceMenu {
    let source = ordered_placements(&["File"], context);
    let mut entries = Vec::new();
    append_range(&mut entries, &source, 1..=3);
    entries.push(submenu(
        "OPEN_RECENT_HOME_MENU",
        vec![MenuEntry::Action(MenuAction {
            id: ActionId::DELETE_RECENT_HOMES,
            presentation: "action",
        })],
        true,
    ));
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 4..=7);
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 8..=11);
    if source
        .iter()
        .any(|item| item.placement.source_call_order == Some(12))
    {
        entries.push(MenuEntry::Separator);
        append_range(&mut entries, &source, 12..=12);
    }
    if source
        .iter()
        .any(|item| item.placement.source_call_order == Some(13))
    {
        entries.push(MenuEntry::Separator);
        append_range(&mut entries, &source, 13..=13);
    }
    SourceMenu {
        definition: menu_definition("FILE_MENU"),
        enabled: true,
        entries,
    }
}

fn edit_menu(context: &MenuContext) -> SourceMenu {
    let source = ordered_placements(&["Edit"], context);
    let mut entries = Vec::new();
    append_range(&mut entries, &source, 1..=2);
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 3..=7);
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 8..=10);
    SourceMenu {
        definition: menu_definition("EDIT_MENU"),
        enabled: true,
        entries,
    }
}

fn furniture_menu(context: &MenuContext) -> SourceMenu {
    let source = ordered_placements(&["Furniture"], context);
    let mut entries = Vec::new();
    append_range(&mut entries, &source, 1..=5);
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 6..=17);
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 18..=21);
    entries.push(MenuEntry::Separator);

    let mut sort_entries = ordered_placements(&["Furniture", "Sort by"], context)
        .into_iter()
        .map(action)
        .collect::<Vec<_>>();
    let descending = sort_entries.pop();
    if let Some(descending) = descending {
        sort_entries.push(MenuEntry::Separator);
        sort_entries.push(descending);
    }
    entries.push(submenu("SORT_HOME_FURNITURE_MENU", sort_entries, true));
    entries.push(nested_menu(
        "DISPLAY_HOME_FURNITURE_PROPERTY_MENU",
        &["Furniture", "Display column"],
        context,
    ));
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 22..=22);
    SourceMenu {
        definition: menu_definition("FURNITURE_MENU"),
        enabled: true,
        entries,
    }
}

fn plan_menu(context: &MenuContext) -> SourceMenu {
    let source = ordered_placements(&["Plan"], context);
    let mut entries = Vec::new();
    append_range(&mut entries, &source, 1..=7);
    entries.push(MenuEntry::Separator);
    entries.push(dynamic_action(
        if context.base_plan_locked {
            ActionId::UNLOCK_BASE_PLAN
        } else {
            ActionId::LOCK_BASE_PLAN
        },
        PlacementSurface::MainMenu,
    ));
    append_range(&mut entries, &source, 8..=18);

    let text_source = ordered_placements(&["Plan", "Modify text style"], context);
    let mut text_entries = Vec::new();
    append_range(&mut text_entries, &text_source, 1..=2);
    text_entries.push(MenuEntry::Separator);
    append_range(&mut text_entries, &text_source, 3..=4);
    entries.push(submenu("MODIFY_TEXT_STYLE", text_entries, true));
    entries.push(MenuEntry::Separator);

    entries.push(dynamic_action(
        if context.background_image == BackgroundImageState::Missing {
            ActionId::IMPORT_BACKGROUND_IMAGE
        } else {
            ActionId::MODIFY_BACKGROUND_IMAGE
        },
        PlacementSurface::MainMenu,
    ));
    if context.background_image != BackgroundImageState::Missing {
        entries.push(dynamic_action(
            match context.background_image {
                BackgroundImageState::Visible => ActionId::HIDE_BACKGROUND_IMAGE,
                BackgroundImageState::Hidden => ActionId::SHOW_BACKGROUND_IMAGE,
                BackgroundImageState::Missing => unreachable!("checked above"),
            },
            PlacementSurface::MainMenu,
        ));
    }
    append_range(&mut entries, &source, 19..=19);
    entries.push(MenuEntry::Separator);

    let level_source = ordered_placements(&["Plan", "Levels"], context);
    let mut level_entries = Vec::new();
    append_range(&mut level_entries, &level_source, 1..=2);
    if let Some(viewable) = context.selected_level_viewable {
        level_entries.push(dynamic_action(
            if viewable {
                ActionId::MAKE_LEVEL_UNVIEWABLE
            } else {
                ActionId::MAKE_LEVEL_VIEWABLE
            },
            PlacementSurface::MainMenu,
        ));
    }
    append_range(&mut level_entries, &level_source, 3..=6);
    entries.push(submenu("LEVELS_MENU", level_entries, true));
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 20..=21);
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 22..=22);

    SourceMenu {
        definition: menu_definition("PLAN_MENU"),
        enabled: context.has_plan_view,
        entries,
    }
}

fn view_3d_menu(context: &MenuContext) -> SourceMenu {
    let source = ordered_placements(&["3D view"], context);
    let mut entries = Vec::new();
    append_range(&mut entries, &source, 1..=4);
    entries.push(submenu(
        "GO_TO_POINT_OF_VIEW",
        Vec::new(),
        context.has_stored_cameras,
    ));
    append_range(&mut entries, &source, 5..=5);
    entries.push(MenuEntry::Separator);
    entries.push(dynamic_action(
        if context.view_3d_attached {
            ActionId::DETACH_3D_VIEW
        } else {
            ActionId::ATTACH_3D_VIEW
        },
        PlacementSurface::MainMenu,
    ));
    append_range(&mut entries, &source, 6..=8);
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 9..=11);
    entries.push(MenuEntry::Separator);
    append_range(&mut entries, &source, 12..=12);
    SourceMenu {
        definition: menu_definition("VIEW_3D_MENU"),
        enabled: context.has_3d_view,
        entries,
    }
}

fn help_menu(context: &MenuContext) -> SourceMenu {
    SourceMenu {
        definition: menu_definition("HELP_MENU"),
        enabled: true,
        entries: ordered_placements(&["Help"], context)
            .into_iter()
            .map(action)
            .collect(),
    }
}

pub fn main_menus(context: &MenuContext) -> Vec<SourceMenu> {
    debug_assert_eq!(placement_count(PlacementSurface::MainMenu), 149);
    let menus = [
        file_menu(context),
        edit_menu(context),
        furniture_menu(context),
        plan_menu(context),
        view_3d_menu(context),
        help_menu(context),
    ];
    menus
        .into_iter()
        .filter(|menu| {
            ROOT_MENU_IDS.contains(&menu.definition.id)
                && (menu.enabled || !matches!(menu.definition.id, "PLAN_MENU" | "VIEW_3D_MENU"))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolbarAction {
    pub id: ActionId,
    pub group: u16,
    pub presentation: &'static str,
}

pub fn toolbar_actions(context: &MenuContext) -> Vec<ToolbarAction> {
    let mut actions = registry()
        .iter()
        .flat_map(|metadata| {
            metadata.placements.iter().filter_map(move |placement| {
                (placement.surface == PlacementSurface::Toolbar
                    && placement.source_call_order.is_some()
                    && placement_visible(placement, context))
                .then_some((
                    placement.source_call_order.unwrap_or_default(),
                    ToolbarAction {
                        id: metadata.id,
                        group: placement.separator_group.unwrap_or_default(),
                        presentation: placement.presentation,
                    },
                ))
            })
        })
        .collect::<Vec<_>>();
    actions.sort_by_key(|(order, _)| *order);

    let dynamic_id = if context.magnetism_enabled {
        ActionId::DISABLE_MAGNETISM
    } else {
        ActionId::ENABLE_MAGNETISM
    };
    if (!context.is_macos || context.wide_enough_for_magnetism)
        && dynamic_id.metadata().placements.iter().any(|placement| {
            placement.surface == PlacementSurface::Toolbar
                && placement.presentation == "dynamic_alternative"
        })
    {
        let insertion = actions
            .iter()
            .position(|(_, action)| action.id == ActionId::CREATE_PHOTO)
            .unwrap_or(actions.len());
        actions.insert(
            insertion,
            (
                23,
                ToolbarAction {
                    id: dynamic_id,
                    group: 3,
                    presentation: "dynamic_alternative",
                },
            ),
        );
    }
    actions.into_iter().map(|(_, action)| action).collect()
}

pub fn preferred_accelerator(id: ActionId) -> Option<&'static str> {
    let platform = if cfg!(target_os = "macos") {
        "Mac OS X"
    } else {
        "default"
    };
    id.metadata()
        .accelerators
        .iter()
        .find(|accelerator| accelerator.platform == platform)
        .or_else(|| id.metadata().accelerators.first())
        .map(|accelerator| accelerator.value)
}

pub fn accelerator_text(id: ActionId) -> String {
    let Some(accelerator) = preferred_accelerator(id) else {
        return String::new();
    };
    accelerator
        .split_whitespace()
        .filter(|token| !matches!(*token, "typed" | "pressed"))
        .map(|token| match token.to_ascii_lowercase().as_str() {
            "control" => "Ctrl".to_owned(),
            "shift" => "Shift".to_owned(),
            "alt" => "Alt".to_owned(),
            "meta" => "Meta".to_owned(),
            "delete" => "Delete".to_owned(),
            "escape" => "Esc".to_owned(),
            _ => token.to_ascii_uppercase(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

pub fn keyboard_shortcut(id: ActionId) -> Option<egui::KeyboardShortcut> {
    let accelerator = preferred_accelerator(id)?;
    let mut modifiers = egui::Modifiers::NONE;
    let mut key = None;
    for token in accelerator.split_whitespace() {
        match token.to_ascii_lowercase().as_str() {
            "control" => modifiers |= egui::Modifiers::CTRL,
            "shift" => modifiers |= egui::Modifiers::SHIFT,
            "alt" => modifiers |= egui::Modifiers::ALT,
            "meta" => modifiers |= egui::Modifiers::MAC_CMD,
            "typed" | "pressed" => {}
            value => key = parse_key(value),
        }
    }
    key.map(|key| egui::KeyboardShortcut::new(modifiers, key))
}

fn parse_key(value: &str) -> Option<egui::Key> {
    Some(match value.to_ascii_uppercase().as_str() {
        "A" => egui::Key::A,
        "B" => egui::Key::B,
        "C" => egui::Key::C,
        "D" => egui::Key::D,
        "E" => egui::Key::E,
        "F" => egui::Key::F,
        "G" => egui::Key::G,
        "H" => egui::Key::H,
        "I" => egui::Key::I,
        "J" => egui::Key::J,
        "K" => egui::Key::K,
        "L" => egui::Key::L,
        "M" => egui::Key::M,
        "N" => egui::Key::N,
        "O" => egui::Key::O,
        "P" => egui::Key::P,
        "Q" => egui::Key::Q,
        "R" => egui::Key::R,
        "S" => egui::Key::S,
        "T" => egui::Key::T,
        "U" => egui::Key::U,
        "V" => egui::Key::V,
        "W" => egui::Key::W,
        "X" => egui::Key::X,
        "Y" => egui::Key::Y,
        "Z" => egui::Key::Z,
        "0" => egui::Key::Num0,
        "1" => egui::Key::Num1,
        "2" => egui::Key::Num2,
        "3" => egui::Key::Num3,
        "4" => egui::Key::Num4,
        "5" => egui::Key::Num5,
        "6" => egui::Key::Num6,
        "7" => egui::Key::Num7,
        "8" => egui::Key::Num8,
        "9" => egui::Key::Num9,
        "F1" => egui::Key::F1,
        "F2" => egui::Key::F2,
        "F3" => egui::Key::F3,
        "F4" => egui::Key::F4,
        "F5" => egui::Key::F5,
        "F6" => egui::Key::F6,
        "F7" => egui::Key::F7,
        "F8" => egui::Key::F8,
        "F9" => egui::Key::F9,
        "F10" => egui::Key::F10,
        "F11" => egui::Key::F11,
        "F12" => egui::Key::F12,
        "DELETE" => egui::Key::Delete,
        "ESCAPE" => egui::Key::Escape,
        "SPACE" => egui::Key::Space,
        "+" => egui::Key::Plus,
        "-" => egui::Key::Minus,
        _ => return None,
    })
}

pub fn shortcut_specificity(shortcut: &egui::KeyboardShortcut) -> u8 {
    let modifiers = shortcut.modifiers;
    u8::from(modifiers.alt)
        + u8::from(modifiers.ctrl)
        + u8::from(modifiers.shift)
        + u8::from(modifiers.mac_cmd)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActionUiContext {
    pub selected_mode: ActionId,
    pub has_home_examples: bool,
    pub catalog_item_selected: bool,
    pub furniture_selection_present: bool,
    pub home_furniture_modification_enabled: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub top_camera_active: bool,
    pub all_levels_displayed: bool,
    pub plan_scale: f32,
    pub level_count: usize,
    pub selected_level_present: bool,
    pub selected_level_viewable: bool,
    pub plan_modification_in_progress: bool,
}

pub fn update_action_states(states: &mut ActionStates, context: ActionUiContext) {
    for id in ActionId::ALL {
        states.set_enabled(id, false);
        states.set_selected(id, false);
    }

    states.set_enabled(ActionId::NEW_HOME, true);
    states.set_enabled(ActionId::NEW_HOME_FROM_EXAMPLE, context.has_home_examples);
    states.set_enabled(ActionId::CLOSE, true);
    states.set_enabled(ActionId::OPEN, true);
    states.set_enabled(ActionId::SAVE, true);
    states.set_enabled(ActionId::SAVE_AS, true);
    states.set_enabled(ActionId::SAVE_AND_COMPRESS, true);
    states.set_enabled(ActionId::IMPORT_FURNITURE, true);
    states.set_enabled(ActionId::IMPORT_FURNITURE_LIBRARY, true);
    states.set_enabled(ActionId::IMPORT_TEXTURE, true);
    states.set_enabled(ActionId::IMPORT_TEXTURES_LIBRARY, true);
    states.set_enabled(ActionId::EXPORT_TO_CSV, true);
    states.set_enabled(ActionId::EXPORT_TO_SVG, true);
    states.set_enabled(ActionId::EXPORT_TO_OBJ, true);
    states.set_enabled(ActionId::PAGE_SETUP, true);
    states.set_enabled(ActionId::PRINT_PREVIEW, true);
    states.set_enabled(ActionId::PRINT, true);
    states.set_enabled(ActionId::PRINT_TO_PDF, true);
    states.set_enabled(ActionId::PREFERENCES, true);
    states.set_enabled(ActionId::EXIT, true);
    states.set_enabled(ActionId::CREATE_PHOTO, true);
    states.set_enabled(ActionId::CREATE_VIDEO, true);
    states.set_enabled(ActionId::HELP, true);
    states.set_enabled(ActionId::ABOUT, true);
    states.set_enabled(ActionId::ENABLE_MAGNETISM, true);
    states.set_enabled(ActionId::DISABLE_MAGNETISM, true);
    states.set_enabled(ActionId::ADD_HOME_FURNITURE, context.catalog_item_selected);
    states.set_enabled(
        ActionId::MODIFY_FURNITURE,
        context.home_furniture_modification_enabled,
    );
    states.set_enabled(ActionId::DELETE, context.furniture_selection_present);
    states.set_enabled(ActionId::UNDO, context.can_undo);
    states.set_enabled(ActionId::REDO, context.can_redo);
    states.set_enabled(ActionId::SELECT, true);
    states.set_enabled(ActionId::PAN, true);
    states.set_enabled(ActionId::CREATE_WALLS, context.selected_level_viewable);
    states.set_enabled(ActionId::CREATE_ROOMS, context.selected_level_viewable);
    states.set_enabled(ActionId::ZOOM_IN, context.plan_scale < 10.0);
    states.set_enabled(ActionId::ZOOM_OUT, context.plan_scale > 0.01);

    // HomeController.enableLevelActions derives this group from the plan's
    // modification state, level count and selected level.
    let multiple_levels_with_selection = context.level_count > 1 && context.selected_level_present;
    states.set_enabled(ActionId::ADD_LEVEL, !context.plan_modification_in_progress);
    states.set_enabled(
        ActionId::ADD_LEVEL_AT_SAME_ELEVATION,
        !context.plan_modification_in_progress,
    );
    states.set_enabled(
        ActionId::MAKE_LEVEL_VIEWABLE,
        !context.plan_modification_in_progress && multiple_levels_with_selection,
    );
    states.set_enabled(
        ActionId::MAKE_LEVEL_UNVIEWABLE,
        !context.plan_modification_in_progress && multiple_levels_with_selection,
    );
    states.set_enabled(
        ActionId::MAKE_LEVEL_ONLY_VIEWABLE_ONE,
        multiple_levels_with_selection,
    );
    states.set_enabled(ActionId::MAKE_ALL_LEVELS_VIEWABLE, context.level_count > 1);
    states.set_enabled(ActionId::MODIFY_LEVEL, multiple_levels_with_selection);
    states.set_enabled(
        ActionId::DELETE_LEVEL,
        !context.plan_modification_in_progress && multiple_levels_with_selection,
    );
    for mode in [
        ActionId::SELECT,
        ActionId::PAN,
        ActionId::CREATE_WALLS,
        ActionId::CREATE_ROOMS,
        ActionId::CREATE_POLYLINES,
        ActionId::CREATE_DIMENSION_LINES,
        ActionId::CREATE_LABELS,
    ] {
        states.set_selected(mode, mode == context.selected_mode);
    }
    states.set_selected(ActionId::VIEW_FROM_TOP, context.top_camera_active);
    states.set_selected(ActionId::VIEW_FROM_OBSERVER, !context.top_camera_active);
    states.set_selected(ActionId::DISPLAY_ALL_LEVELS, context.all_levels_displayed);
    states.set_selected(
        ActionId::DISPLAY_SELECTED_LEVEL,
        !context.all_levels_displayed,
    );
    for column in [
        ActionId::DISPLAY_HOME_FURNITURE_NAME,
        ActionId::DISPLAY_HOME_FURNITURE_WIDTH,
        ActionId::DISPLAY_HOME_FURNITURE_DEPTH,
        ActionId::DISPLAY_HOME_FURNITURE_HEIGHT,
        ActionId::DISPLAY_HOME_FURNITURE_VISIBLE,
    ] {
        states.set_selected(column, true);
    }
}

#[derive(Default)]
pub struct ActionIconStore {
    bytes: HashMap<&'static str, Arc<[u8]>>,
    /// The same icons re-lit for the dark themes.
    ///
    /// Most of Sweet Home 3D's action icons are black outlines around white
    /// fills, which disappear on a `#262626` button. Inverting the lightness of
    /// the grey pixels turns them into white outlines around dark fills, which
    /// keeps the contrast inside each icon, while coloured pixels only get
    /// lifted so they keep their hue.
    lit_bytes: HashMap<&'static str, Arc<[u8]>>,
}

impl ActionIconStore {
    pub fn load(source_root: &Path) -> Self {
        let swing_root = source_root.join("com/eteks/sweethome3d/swing");
        let paths = registry()
            .iter()
            .flat_map(|metadata| [metadata.small_icon, metadata.toolbar_icon])
            .flatten()
            .chain(
                MENU_DEFINITIONS
                    .iter()
                    .filter_map(|definition| definition.small_icon),
            );
        let mut bytes = HashMap::new();
        let mut lit_bytes = HashMap::new();
        for path in paths {
            if bytes.contains_key(path) {
                continue;
            }
            // The ribbon paints icons larger than 16 px and HiDPI screens
            // double that, so the `@2x` artwork keeps them sharp.
            let hidpi = path
                .strip_suffix(".png")
                .map(|stem| swing_root.join(format!("{stem}@2x.png")));
            if let Ok(contents) = hidpi
                .and_then(|hidpi| std::fs::read(hidpi).ok())
                .map_or_else(|| std::fs::read(swing_root.join(path)), Ok)
            {
                if let Some(lit) = lighten_ink(&contents) {
                    lit_bytes.insert(path, Arc::<[u8]>::from(lit));
                }
                bytes.insert(path, Arc::<[u8]>::from(contents));
            }
        }
        Self { bytes, lit_bytes }
    }

    fn image(&self, path: &'static str) -> Option<egui::Image<'static>> {
        let dark = theme::current().is_dark();
        let (prefix, bytes) = if dark && self.lit_bytes.contains_key(path) {
            ("lit", self.lit_bytes.get(path))
        } else {
            ("ink", self.bytes.get(path))
        };
        bytes.cloned().map(|bytes| {
            egui::Image::from_bytes(format!("bytes://sh3d/{prefix}/{path}"), bytes)
                .fit_to_exact_size(egui::Vec2::splat(16.0))
        })
    }

    pub fn action_image(&self, id: ActionId, toolbar: bool) -> Option<egui::Image<'static>> {
        let metadata = id.metadata();
        let path = if toolbar {
            metadata.toolbar_icon.or(metadata.small_icon)
        } else {
            metadata.small_icon
        }?;
        self.image(path)
    }

    pub fn menu_image(&self, definition: &MenuDefinition) -> Option<egui::Image<'static>> {
        self.image(definition.small_icon?)
    }
}

/// Re-encodes one icon for a dark background, keeping hue, saturation and
/// alpha. Black ink becomes white and white fills become black, and coloured
/// pixels are only lifted to a readable lightness.
fn lighten_ink(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut icon = image::load_from_memory(bytes).ok()?.to_rgba8();
    for pixel in icon.pixels_mut() {
        let [red, green, blue, alpha] = pixel.0;
        if alpha == 0 {
            continue;
        }
        let [red, green, blue] = dark_theme_ink([red, green, blue]);
        pixel.0 = [red, green, blue, alpha];
    }
    let mut encoded = Vec::new();
    icon.write_to(&mut Cursor::new(&mut encoded), image::ImageFormat::Png)
        .ok()?;
    Some(encoded)
}

fn dark_theme_ink([red, green, blue]: [u8; 3]) -> [u8; 3] {
    let (hue, saturation, lightness) = to_hsl(red, green, blue);
    // Blend between inverting greys and lifting colours so that anti-aliased
    // edges between the two don't band.
    let colour = ((saturation - 0.15) / 0.35).clamp(0.0, 1.0);
    let lightness = (1.0 - lightness) * (1.0 - colour) + lightness.max(0.45) * colour;
    from_hsl(hue, saturation, lightness)
}

pub(crate) fn to_hsl(red: u8, green: u8, blue: u8) -> (f32, f32, f32) {
    let (red, green, blue) = (
        f32::from(red) / 255.0,
        f32::from(green) / 255.0,
        f32::from(blue) / 255.0,
    );
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let lightness = (max + min) / 2.0;
    let range = max - min;
    if range <= f32::EPSILON {
        return (0.0, 0.0, lightness);
    }
    let saturation = range / (1.0 - (2.0 * lightness - 1.0).abs());
    let hue = if max == red {
        60.0 * (((green - blue) / range) % 6.0)
    } else if max == green {
        60.0 * ((blue - red) / range + 2.0)
    } else {
        60.0 * ((red - green) / range + 4.0)
    };
    (hue.rem_euclid(360.0), saturation, lightness)
}

pub(crate) fn from_hsl(hue: f32, saturation: f32, lightness: f32) -> [u8; 3] {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue / 60.0;
    let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (red, green, blue) = match sector as u32 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let offset = lightness - chroma / 2.0;
    [red, green, blue].map(|channel| ((channel + offset).clamp(0.0, 1.0) * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn action_ids(entries: &[MenuEntry]) -> Vec<ActionId> {
        entries
            .iter()
            .filter_map(|entry| match entry {
                MenuEntry::Action(action) => Some(action.id),
                _ => None,
            })
            .collect()
    }

    fn collect_action_ids(entries: &[MenuEntry], target: &mut HashSet<ActionId>) {
        for entry in entries {
            match entry {
                MenuEntry::Action(action) => {
                    target.insert(action.id);
                }
                MenuEntry::Submenu(menu) => collect_action_ids(&menu.entries, target),
                MenuEntry::Separator => {}
            }
        }
    }

    #[test]
    fn source_menu_definitions_are_complete_and_ordered() {
        assert_eq!(MENU_DEFINITIONS.len(), 15);
        assert_eq!(
            MENU_DEFINITIONS
                .iter()
                .take(6)
                .map(|definition| definition.name)
                .collect::<Vec<_>>(),
            ["File", "Edit", "Furniture", "Plan", "3D view", "Help"]
        );
        assert_eq!(menu_definition("SORT_HOME_FURNITURE_MENU").mnemonic, "S");
        assert_eq!(
            menu_definition("OPEN_RECENT_HOME_MENU").small_icon,
            Some("resources/actions/document-open-recent.png")
        );
    }

    #[test]
    fn manifest_placement_inventory_is_not_reduced_by_the_ui_model() {
        assert_eq!(placement_count(PlacementSurface::MainMenu), 149);
        assert_eq!(placement_count(PlacementSurface::Toolbar), 28);
    }

    #[test]
    fn every_main_menu_placement_is_reachable_in_a_source_context() {
        let contexts = [
            MenuContext::default(),
            MenuContext {
                base_plan_locked: true,
                background_image: BackgroundImageState::Visible,
                selected_level_viewable: Some(true),
                view_3d_attached: false,
                ..MenuContext::default()
            },
            MenuContext {
                background_image: BackgroundImageState::Hidden,
                selected_level_viewable: Some(false),
                ..MenuContext::default()
            },
        ];
        let mut reachable = HashSet::new();
        for context in contexts {
            for menu in main_menus(&context) {
                collect_action_ids(&menu.entries, &mut reachable);
            }
        }
        let placed = registry()
            .iter()
            .filter(|metadata| {
                metadata
                    .placements
                    .iter()
                    .any(|placement| placement.surface == PlacementSurface::MainMenu)
            })
            .map(|metadata| metadata.id)
            .collect::<HashSet<_>>();
        assert_eq!(reachable, placed);
        assert_eq!(reachable.len(), 149);
    }

    #[test]
    fn visible_root_order_matches_home_pane_source() {
        let menus = main_menus(&MenuContext::default());
        assert_eq!(
            menus
                .iter()
                .map(|menu| menu.definition.name)
                .collect::<Vec<_>>(),
            ["File", "Edit", "Furniture", "Plan", "3D view", "Help"]
        );
        assert_eq!(
            action_ids(&menus[1].entries),
            [
                ActionId::UNDO,
                ActionId::REDO,
                ActionId::CUT,
                ActionId::COPY,
                ActionId::PASTE,
                ActionId::PASTE_TO_GROUP,
                ActionId::PASTE_STYLE,
                ActionId::DELETE,
                ActionId::SELECT_ALL,
                ActionId::SELECT_ALL_AT_ALL_LEVELS,
            ]
        );
        assert_eq!(
            &action_ids(&menus[3].entries)[..7],
            &[
                ActionId::SELECT,
                ActionId::PAN,
                ActionId::CREATE_WALLS,
                ActionId::CREATE_ROOMS,
                ActionId::CREATE_POLYLINES,
                ActionId::CREATE_DIMENSION_LINES,
                ActionId::CREATE_LABELS,
            ]
        );
    }

    #[test]
    fn labels_and_shortcuts_come_from_action_metadata() {
        assert_eq!(ActionId::NEW_HOME.metadata().name, Some("New"));
        assert_eq!(
            ActionId::IMPORT_FURNITURE_LIBRARY.metadata().name,
            Some("Import furniture library...")
        );
        assert_eq!(
            ActionId::IMPORT_TEXTURES_LIBRARY.metadata().name,
            Some("Import textures library...")
        );
        assert_eq!(accelerator_text(ActionId::NEW_HOME), "Ctrl+N");
        assert_eq!(accelerator_text(ActionId::PREFERENCES), "Ctrl+M");
        assert_eq!(accelerator_text(ActionId::CLOSE), "Alt+F4");
        assert_eq!(accelerator_text(ActionId::PASTE_STYLE), "Ctrl+Alt+V");
        assert_eq!(accelerator_text(ActionId::HELP), "F1");
        assert!(keyboard_shortcut(ActionId::PREFERENCES).is_some());
        assert!(keyboard_shortcut(ActionId::CLOSE).is_some());
        assert!(keyboard_shortcut(ActionId::CREATE_DIMENSION_LINES).is_some());
    }

    #[test]
    fn toolbar_uses_all_static_placements_and_one_dynamic_alternative() {
        let toolbar = toolbar_actions(&MenuContext::default());
        assert_eq!(toolbar.len(), 27);
        assert_eq!(toolbar[0].id, ActionId::NEW_HOME);
        assert_eq!(toolbar[3].id, ActionId::PREFERENCES);
        assert_eq!(toolbar[22].id, ActionId::ZOOM_OUT);
        assert_eq!(toolbar[23].id, ActionId::DISABLE_MAGNETISM);
        assert_eq!(toolbar[24].id, ActionId::CREATE_PHOTO);
        assert_eq!(toolbar[26].id, ActionId::HELP);
        assert!(
            toolbar
                .iter()
                .all(|action| action.id.metadata().small_icon.is_some())
        );
    }

    #[test]
    fn dark_theme_icons_invert_grey_ink_and_keep_colours_readable() {
        assert_eq!(dark_theme_ink([0, 0, 0]), [255, 255, 255]);
        assert_eq!(dark_theme_ink([255, 255, 255]), [0, 0, 0]);
        let [red, green, blue] = dark_theme_ink([20, 40, 160]);
        assert!(blue > red && blue > green, "hue kept: {red} {green} {blue}");
        assert!(u16::from(red) + u16::from(green) + u16::from(blue) > 200);
    }

    #[test]
    fn every_visible_toolbar_icon_loads_from_the_source_snapshot() {
        let source_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src");
        let icons = ActionIconStore::load(&source_root);
        assert!(
            toolbar_actions(&MenuContext::default())
                .into_iter()
                .all(|action| icons.action_image(action.id, true).is_some())
        );
    }

    #[test]
    fn only_currently_executable_actions_are_enabled() {
        let mut states = ActionStates::new();
        update_action_states(
            &mut states,
            ActionUiContext {
                selected_mode: ActionId::SELECT,
                has_home_examples: true,
                catalog_item_selected: false,
                furniture_selection_present: false,
                home_furniture_modification_enabled: false,
                can_undo: false,
                can_redo: false,
                top_camera_active: true,
                all_levels_displayed: false,
                plan_scale: 0.5,
                level_count: 0,
                selected_level_present: false,
                selected_level_viewable: true,
                plan_modification_in_progress: false,
            },
        );
        assert!(states[ActionId::NEW_HOME].enabled);
        assert!(states[ActionId::NEW_HOME_FROM_EXAMPLE].enabled);
        assert!(states[ActionId::CLOSE].enabled);
        assert!(states[ActionId::PREFERENCES].enabled);
        assert!(states[ActionId::EXIT].enabled);
        assert!(states[ActionId::ABOUT].enabled);
        assert!(states[ActionId::SELECT].enabled);
        assert!(states[ActionId::PAN].enabled);
        assert!(states[ActionId::ZOOM_IN].enabled);
        assert!(states[ActionId::ZOOM_OUT].enabled);
        assert!(states[ActionId::SELECT].selected);
        assert!(!states[ActionId::CREATE_WALLS].selected);
        assert!(!states[ActionId::ADD_HOME_FURNITURE].enabled);
        assert!(!states[ActionId::DELETE].enabled);
        assert!(states[ActionId::OPEN].enabled);
        assert!(states[ActionId::SAVE].enabled);
        assert!(states[ActionId::SAVE_AS].enabled);
        assert!(states[ActionId::SAVE_AND_COMPRESS].enabled);
        assert!(states[ActionId::IMPORT_FURNITURE].enabled);
        assert!(states[ActionId::IMPORT_FURNITURE_LIBRARY].enabled);
        assert!(states[ActionId::IMPORT_TEXTURE].enabled);
        assert!(states[ActionId::IMPORT_TEXTURES_LIBRARY].enabled);
        assert!(states[ActionId::EXPORT_TO_CSV].enabled);
        assert!(states[ActionId::EXPORT_TO_SVG].enabled);
        assert!(states[ActionId::EXPORT_TO_OBJ].enabled);
        assert!(states[ActionId::PAGE_SETUP].enabled);
        assert!(states[ActionId::PRINT_PREVIEW].enabled);
        assert!(states[ActionId::PRINT].enabled);
        assert!(states[ActionId::PRINT_TO_PDF].enabled);
        assert!(states[ActionId::CREATE_VIDEO].enabled);
        assert!(states[ActionId::HELP].enabled);

        update_action_states(
            &mut states,
            ActionUiContext {
                selected_mode: ActionId::CREATE_WALLS,
                has_home_examples: true,
                catalog_item_selected: true,
                furniture_selection_present: true,
                home_furniture_modification_enabled: true,
                can_undo: true,
                can_redo: true,
                top_camera_active: true,
                all_levels_displayed: false,
                plan_scale: 0.5,
                level_count: 0,
                selected_level_present: false,
                selected_level_viewable: true,
                plan_modification_in_progress: false,
            },
        );
        assert!(states[ActionId::ADD_HOME_FURNITURE].enabled);
        assert!(states[ActionId::MODIFY_FURNITURE].enabled);
        assert!(states[ActionId::DELETE].enabled);
        assert!(states[ActionId::UNDO].enabled);
        assert!(states[ActionId::REDO].enabled);
        assert!(states[ActionId::CREATE_WALLS].selected);
        assert!(states[ActionId::CREATE_WALLS].enabled);
        assert!(states[ActionId::CREATE_ROOMS].enabled);
        assert!(!states[ActionId::SELECT].selected);
    }

    #[test]
    fn implemented_level_action_state_matches_home_controller_enablement_rules() {
        let mut states = ActionStates::new();
        let mut context = ActionUiContext {
            selected_mode: ActionId::SELECT,
            has_home_examples: true,
            catalog_item_selected: false,
            furniture_selection_present: false,
            home_furniture_modification_enabled: false,
            can_undo: false,
            can_redo: false,
            top_camera_active: true,
            all_levels_displayed: false,
            plan_scale: 0.5,
            level_count: 1,
            selected_level_present: true,
            selected_level_viewable: true,
            plan_modification_in_progress: false,
        };
        update_action_states(&mut states, context);
        assert!(states[ActionId::ADD_LEVEL].enabled);
        assert!(states[ActionId::ADD_LEVEL_AT_SAME_ELEVATION].enabled);
        assert!(!states[ActionId::MODIFY_LEVEL].enabled);
        assert!(!states[ActionId::DELETE_LEVEL].enabled);

        context.level_count = 3;
        update_action_states(&mut states, context);
        for id in [
            ActionId::MAKE_LEVEL_VIEWABLE,
            ActionId::MAKE_LEVEL_UNVIEWABLE,
            ActionId::MAKE_LEVEL_ONLY_VIEWABLE_ONE,
            ActionId::MAKE_ALL_LEVELS_VIEWABLE,
            ActionId::MODIFY_LEVEL,
            ActionId::DELETE_LEVEL,
        ] {
            assert!(states[id].enabled, "{} should be enabled", id.as_str());
        }
        assert!(!states[ActionId::SELECT_ALL_AT_ALL_LEVELS].enabled);
        assert!(!states[ActionId::DISPLAY_ALL_LEVELS].enabled);
        assert!(!states[ActionId::DISPLAY_SELECTED_LEVEL].enabled);

        context.plan_modification_in_progress = true;
        update_action_states(&mut states, context);
        assert!(!states[ActionId::ADD_LEVEL].enabled);
        assert!(!states[ActionId::DELETE_LEVEL].enabled);
        assert!(!states[ActionId::MAKE_LEVEL_VIEWABLE].enabled);
        assert!(states[ActionId::MODIFY_LEVEL].enabled);
        assert!(states[ActionId::MAKE_ALL_LEVELS_VIEWABLE].enabled);
        assert!(!states[ActionId::CREATE_POLYLINES].enabled);
        assert!(!states[ActionId::CREATE_DIMENSION_LINES].enabled);
        assert!(!states[ActionId::CREATE_LABELS].enabled);

        context.plan_modification_in_progress = false;
        context.selected_level_viewable = false;
        update_action_states(&mut states, context);
        assert!(!states[ActionId::CREATE_WALLS].enabled);
        assert!(!states[ActionId::CREATE_ROOMS].enabled);
        assert!(!states[ActionId::CREATE_POLYLINES].enabled);
        assert!(!states[ActionId::CREATE_DIMENSION_LINES].enabled);
        assert!(!states[ActionId::CREATE_LABELS].enabled);
    }

    #[test]
    fn levels_submenu_keeps_java_order_and_swaps_only_viewability_action() {
        let level_ids = |viewable| {
            let menus = main_menus(&MenuContext {
                selected_level_viewable: Some(viewable),
                ..MenuContext::default()
            });
            let plan = menus
                .iter()
                .find(|menu| menu.definition.id == "PLAN_MENU")
                .unwrap();
            let levels = plan
                .entries
                .iter()
                .find_map(|entry| match entry {
                    MenuEntry::Submenu(menu) if menu.definition.id == "LEVELS_MENU" => Some(menu),
                    _ => None,
                })
                .unwrap();
            action_ids(&levels.entries)
        };
        assert_eq!(
            level_ids(true),
            [
                ActionId::ADD_LEVEL,
                ActionId::ADD_LEVEL_AT_SAME_ELEVATION,
                ActionId::MAKE_LEVEL_UNVIEWABLE,
                ActionId::MAKE_LEVEL_ONLY_VIEWABLE_ONE,
                ActionId::MAKE_ALL_LEVELS_VIEWABLE,
                ActionId::MODIFY_LEVEL,
                ActionId::DELETE_LEVEL,
            ]
        );
        assert_eq!(
            level_ids(false)[2],
            ActionId::MAKE_LEVEL_VIEWABLE,
            "only the dynamic alternative changes"
        );
    }

    #[test]
    fn go_to_point_of_view_container_tracks_the_runtime_camera_list() {
        let submenu_enabled = |has_stored_cameras| {
            let menus = main_menus(&MenuContext {
                has_stored_cameras,
                ..MenuContext::default()
            });
            let view_3d = menus
                .iter()
                .find(|menu| menu.definition.id == "VIEW_3D_MENU")
                .unwrap();
            view_3d
                .entries
                .iter()
                .find_map(|entry| match entry {
                    MenuEntry::Submenu(menu) if menu.definition.id == "GO_TO_POINT_OF_VIEW" => {
                        Some(menu.enabled)
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert!(!submenu_enabled(false));
        assert!(submenu_enabled(true));

        let source = String::from_utf8_lossy(include_bytes!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/HomePane.java"
        ));
        assert!(source.contains("goToPointOfViewMenu.setEnabled(false)"));
        assert!(source.contains("goToPointOfViewMenu.setEnabled(true)"));
    }
}
