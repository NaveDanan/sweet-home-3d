//! Java HomePane.createPlanView3DPane's plan popup, in source order.
//! Build once when the popup opens. In particular, room geometry queries must
//! never run while hovering a menu or repainting the idle plan.
use crate::commands::{
    BackgroundImageState, MENU_DEFINITIONS, MenuAction, MenuContext, MenuEntry, SourceMenu,
};
use sh3d_command::{ActionId, ActionStates};

pub fn entries(context: &MenuContext, states: &ActionStates, has_hits: bool) -> Vec<MenuEntry> {
    use ActionId as A;
    let action = |id| {
        MenuEntry::Action(MenuAction {
            id,
            presentation: if matches!(
                id,
                A::SELECT
                    | A::PAN
                    | A::CREATE_WALLS
                    | A::CREATE_ROOMS
                    | A::CREATE_POLYLINES
                    | A::CREATE_DIMENSION_LINES
                    | A::CREATE_LABELS
            ) {
                "radio"
            } else if matches!(id, A::TOGGLE_BOLD_STYLE | A::TOGGLE_ITALIC_STYLE) {
                "check"
            } else {
                "action"
            },
        })
    };
    let submenu = |id, ids: &[ActionId]| {
        MenuEntry::Submenu(SourceMenu {
            definition: MENU_DEFINITIONS
                .iter()
                .find(|definition| definition.id == id)
                .unwrap(),
            enabled: true,
            entries: ids.iter().copied().map(action).collect(),
        })
    };
    let mut result = Vec::new();
    let mut group = |ids: &[ActionId]| {
        result.extend(ids.iter().copied().map(action));
        result.push(MenuEntry::Separator);
    };
    group(&[A::UNDO, A::REDO]);
    group(&[A::CUT, A::COPY, A::PASTE, A::PASTE_STYLE]);
    result.push(action(A::DELETE));
    if has_hits {
        result.push(submenu("SELECT_OBJECT_MENU", &[]));
    }
    result.extend([A::SELECT_ALL, A::SELECT_ALL_AT_ALL_LEVELS].map(action));
    result.push(MenuEntry::Separator);
    result.extend(
        [
            A::SELECT,
            A::PAN,
            A::CREATE_WALLS,
            A::CREATE_ROOMS,
            A::CREATE_POLYLINES,
            A::CREATE_DIMENSION_LINES,
            A::CREATE_LABELS,
        ]
        .map(action),
    );
    result.push(MenuEntry::Separator);
    result.push(action(if context.base_plan_locked {
        A::UNLOCK_BASE_PLAN
    } else {
        A::LOCK_BASE_PLAN
    }));
    result.extend(
        [
            A::FLIP_HORIZONTALLY,
            A::FLIP_VERTICALLY,
            A::MODIFY_FURNITURE,
            A::GROUP_FURNITURE,
            A::UNGROUP_FURNITURE,
        ]
        .map(action),
    );
    result.push(submenu(
        "ALIGN_OR_DISTRIBUTE_MENU",
        &[
            A::ALIGN_FURNITURE_ON_TOP,
            A::ALIGN_FURNITURE_ON_BOTTOM,
            A::ALIGN_FURNITURE_ON_LEFT,
            A::ALIGN_FURNITURE_ON_RIGHT,
            A::ALIGN_FURNITURE_ON_FRONT_SIDE,
            A::ALIGN_FURNITURE_ON_BACK_SIDE,
            A::ALIGN_FURNITURE_ON_LEFT_SIDE,
            A::ALIGN_FURNITURE_ON_RIGHT_SIDE,
            A::ALIGN_FURNITURE_SIDE_BY_SIDE,
            A::DISTRIBUTE_FURNITURE_HORIZONTALLY,
            A::DISTRIBUTE_FURNITURE_VERTICALLY,
        ],
    ));
    result.extend(
        [
            A::RESET_FURNITURE_ELEVATION,
            A::MODIFY_COMPASS,
            A::MODIFY_WALL,
            A::JOIN_WALLS,
            A::REVERSE_WALL_DIRECTION,
            A::SPLIT_WALL,
            A::MODIFY_ROOM,
            A::ADD_ROOM_POINT,
            A::DELETE_ROOM_POINT,
            A::RECOMPUTE_ROOM_POINTS,
            A::MODIFY_POLYLINE,
            A::MODIFY_DIMENSION_LINE,
            A::MODIFY_LABEL,
        ]
        .map(action),
    );
    let mut text = submenu(
        "MODIFY_TEXT_STYLE",
        &[
            A::INCREASE_TEXT_SIZE,
            A::DECREASE_TEXT_SIZE,
            A::TOGGLE_BOLD_STYLE,
            A::TOGGLE_ITALIC_STYLE,
        ],
    );
    if let MenuEntry::Submenu(menu) = &mut text {
        menu.entries.insert(2, MenuEntry::Separator);
    }
    result.push(text);
    result.push(MenuEntry::Separator);
    result.push(action(
        if context.background_image == BackgroundImageState::Missing {
            A::IMPORT_BACKGROUND_IMAGE
        } else {
            A::MODIFY_BACKGROUND_IMAGE
        },
    ));
    match context.background_image {
        BackgroundImageState::Visible => result.push(action(A::HIDE_BACKGROUND_IMAGE)),
        BackgroundImageState::Hidden => result.push(action(A::SHOW_BACKGROUND_IMAGE)),
        BackgroundImageState::Missing => {}
    }
    result.push(action(A::DELETE_BACKGROUND_IMAGE));
    result.push(MenuEntry::Separator);
    result.extend([A::ADD_LEVEL, A::ADD_LEVEL_AT_SAME_ELEVATION].map(action));
    if let Some(viewable) = context.selected_level_viewable {
        result.push(action(if viewable {
            A::MAKE_LEVEL_UNVIEWABLE
        } else {
            A::MAKE_LEVEL_VIEWABLE
        }));
    }
    result.extend(
        [
            A::MAKE_LEVEL_ONLY_VIEWABLE_ONE,
            A::MAKE_ALL_LEVELS_VIEWABLE,
            A::MODIFY_LEVEL,
            A::DELETE_LEVEL,
        ]
        .map(action),
    );
    result.push(MenuEntry::Separator);
    result.extend([A::ZOOM_OUT, A::ZOOM_IN].map(action));
    result.push(MenuEntry::Separator);
    result.push(action(A::EXPORT_TO_SVG));
    hide_disabled(result, states)
}

/// SwingTools.hideDisabledMenuItems also removes empty submenus and redundant
/// separators. Select object is filled from the hit list captured at opening.
fn hide_disabled(entries: Vec<MenuEntry>, states: &ActionStates) -> Vec<MenuEntry> {
    let mut result = Vec::new();
    for mut entry in entries {
        match &mut entry {
            MenuEntry::Action(action) if !states[action.id].enabled => continue,
            MenuEntry::Submenu(menu) if menu.definition.id != "SELECT_OBJECT_MENU" => {
                menu.entries = hide_disabled(std::mem::take(&mut menu.entries), states);
                if menu.entries.is_empty() {
                    continue;
                }
            }
            MenuEntry::Separator
                if result.is_empty() || matches!(result.last(), Some(MenuEntry::Separator)) =>
            {
                continue;
            }
            _ => {}
        }
        result.push(entry);
    }
    if matches!(result.last(), Some(MenuEntry::Separator)) {
        result.pop();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    const JAVA: &str = include_str!(
        "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/HomePane.java"
    );

    fn ids(entries: &[MenuEntry]) -> Vec<ActionId> {
        entries
            .iter()
            .flat_map(|entry| match entry {
                MenuEntry::Action(action) => vec![action.id],
                MenuEntry::Submenu(menu) => ids(&menu.entries),
                MenuEntry::Separator => vec![],
            })
            .collect()
    }

    fn all_enabled() -> ActionStates {
        let mut states = ActionStates::new();
        for id in ActionId::ALL {
            states.set_enabled(id, true);
        }
        states
    }

    #[test]
    fn every_java_plan_popup_action_is_present_in_source_order() {
        let java = JAVA
            .split("// Create plan view popup menu")
            .nth(1)
            .unwrap()
            .split("SwingTools.hideDisabledMenuItems(planViewPopup)")
            .next()
            .unwrap();
        let expected: Vec<_> = java
            .lines()
            .filter_map(|line| {
                let (_, after) = line.split_once("ActionType.")?;
                if !line.contains("planViewPopup") || line.contains("MenuActionType.") {
                    return None;
                }
                Some(
                    after
                        .split(',')
                        .next()
                        .unwrap()
                        .parse::<ActionId>()
                        .unwrap(),
                )
            })
            .collect();
        let menu = entries(&MenuContext::default(), &all_enabled(), true);
        let actual: Vec<_> = ids(&menu)
            .into_iter()
            .filter(|id| expected.contains(id))
            .collect();
        assert_eq!(actual, expected);
        for (java_method, menu_id) in [
            (
                "private JMenu createAlignOrDistributeMenu",
                "ALIGN_OR_DISTRIBUTE_MENU",
            ),
            ("private JMenu createTextStyleMenu", "MODIFY_TEXT_STYLE"),
        ] {
            let source = JAVA
                .split(java_method)
                .nth(1)
                .unwrap()
                .split("return ")
                .next()
                .unwrap();
            let expected: Vec<_> = source
                .lines()
                .filter_map(|line| {
                    let (_, after) = line.split_once("ActionType.")?;
                    if line.contains("MenuActionType.") {
                        return None;
                    }
                    Some(
                        after
                            .split(',')
                            .next()
                            .unwrap()
                            .parse::<ActionId>()
                            .unwrap(),
                    )
                })
                .collect();
            let actual = menu
                .iter()
                .find_map(|entry| match entry {
                    MenuEntry::Submenu(menu) if menu.definition.id == menu_id => {
                        Some(ids(&menu.entries))
                    }
                    _ => None,
                })
                .unwrap();
            assert_eq!(actual, expected, "{menu_id}");
        }
    }

    #[test]
    fn alternatives_follow_lock_background_and_level_state() {
        for locked in [false, true] {
            for background in [
                BackgroundImageState::Missing,
                BackgroundImageState::Hidden,
                BackgroundImageState::Visible,
            ] {
                for level in [None, Some(false), Some(true)] {
                    let context = MenuContext {
                        base_plan_locked: locked,
                        background_image: background,
                        selected_level_viewable: level,
                        ..Default::default()
                    };
                    let actual = ids(&entries(&context, &all_enabled(), false));
                    for (id, expected) in [
                        (ActionId::LOCK_BASE_PLAN, !locked),
                        (ActionId::UNLOCK_BASE_PLAN, locked),
                        (
                            ActionId::IMPORT_BACKGROUND_IMAGE,
                            background == BackgroundImageState::Missing,
                        ),
                        (
                            ActionId::MODIFY_BACKGROUND_IMAGE,
                            background != BackgroundImageState::Missing,
                        ),
                        (
                            ActionId::SHOW_BACKGROUND_IMAGE,
                            background == BackgroundImageState::Hidden,
                        ),
                        (
                            ActionId::HIDE_BACKGROUND_IMAGE,
                            background == BackgroundImageState::Visible,
                        ),
                        (ActionId::MAKE_LEVEL_VIEWABLE, level == Some(false)),
                        (ActionId::MAKE_LEVEL_UNVIEWABLE, level == Some(true)),
                    ] {
                        assert_eq!(actual.contains(&id), expected, "{id} with {context:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn disabled_actions_and_empty_submenus_leave_no_orphan_separators() {
        let mut states = ActionStates::new();
        assert!(entries(&MenuContext::default(), &states, false).is_empty());
        for id in [
            ActionId::COPY,
            ActionId::TOGGLE_BOLD_STYLE,
            ActionId::EXPORT_TO_SVG,
        ] {
            states.set_enabled(id, true);
        }
        let menu = entries(&MenuContext::default(), &states, false);
        assert_eq!(
            ids(&menu),
            [
                ActionId::COPY,
                ActionId::TOGGLE_BOLD_STYLE,
                ActionId::EXPORT_TO_SVG
            ]
        );
        assert!(!matches!(menu.first(), Some(MenuEntry::Separator)));
        assert!(!matches!(menu.last(), Some(MenuEntry::Separator)));
        assert!(
            !menu
                .windows(2)
                .any(|pair| matches!(pair, [MenuEntry::Separator, MenuEntry::Separator]))
        );
    }
}
