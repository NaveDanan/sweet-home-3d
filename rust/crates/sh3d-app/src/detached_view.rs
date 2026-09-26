//! Exact r9047 `HomeComponent3D` detached-view string properties.

use sh3d_core::Home;
use sh3d_platform::WindowRect;

pub(crate) const DETACHED_PROPERTY: &str =
    "com.eteks.sweethome3d.swing.HomeComponent3D.detachedView";
pub(crate) const DIVIDER_PROPERTY: &str =
    "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewDividerLocation";
pub(crate) const X_PROPERTY: &str = "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewX";
pub(crate) const Y_PROPERTY: &str = "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewY";
pub(crate) const WIDTH_PROPERTY: &str =
    "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewWidth";
pub(crate) const HEIGHT_PROPERTY: &str =
    "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewHeight";

#[cfg(test)]
pub(crate) const JAVA_PROPERTIES: [&str; 6] = [
    DETACHED_PROPERTY,
    DIVIDER_PROPERTY,
    HEIGHT_PROPERTY,
    WIDTH_PROPERTY,
    X_PROPERTY,
    Y_PROPERTY,
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SavedRestore {
    NotRequested,
    InvalidGeometry,
    Pending(WindowRect),
}

pub(crate) fn prepare_saved_restore(home: &mut Home) -> SavedRestore {
    remove_non_java_extensions(home);
    if !detached_requested(home) {
        return SavedRestore::NotRequested;
    }

    fn remove_non_java_extensions(home: &mut Home) {
        for key in [
            "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewMaximized",
            "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewMonitor",
            "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewScaleFactor",
        ] {
            home.properties.remove(key);
        }
    }
    if let Some(bounds) = saved_bounds(home) {
        SavedRestore::Pending(bounds)
    } else {
        home.properties.remove(X_PROPERTY);
        SavedRestore::InvalidGeometry
    }
}

pub(crate) fn detached_requested(home: &Home) -> bool {
    home.properties
        .get(DETACHED_PROPERTY)
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

pub(crate) fn saved_bounds(home: &Home) -> Option<WindowRect> {
    Some(WindowRect::new(
        numeric_property(home, X_PROPERTY)? as f32,
        numeric_property(home, Y_PROPERTY)? as f32,
        numeric_property(home, WIDTH_PROPERTY)? as f32,
        numeric_property(home, HEIGHT_PROPERTY)? as f32,
    ))
}

pub(crate) fn set_detached(home: &mut Home, detached: bool) {
    set(home, DETACHED_PROPERTY, detached.to_string());
}

pub(crate) fn persist_bounds(home: &mut Home, bounds: WindowRect) {
    set(home, X_PROPERTY, java_integer(bounds.x));
    set(home, Y_PROPERTY, java_integer(bounds.y));
    set(home, WIDTH_PROPERTY, java_integer(bounds.width));
    set(home, HEIGHT_PROPERTY, java_integer(bounds.height));
}

pub(crate) fn persist_divider(home: &mut Home, divider_location: f32) {
    if divider_location.is_finite() {
        set(home, DIVIDER_PROPERTY, divider_location.to_string());
    }
}

pub(crate) fn divider_location(home: &Home) -> Option<f32> {
    home.properties
        .get(DIVIDER_PROPERTY)
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite())
}

fn numeric_property(home: &Home, key: &str) -> Option<i32> {
    let value = home.properties.get(key)?;
    value
        .parse::<i64>()
        .map(|value| value as i32)
        .or_else(|_| value.parse::<f64>().map(|value| value as i32))
        .ok()
}

fn java_integer(value: f32) -> String {
    (value.round() as i32).to_string()
}

fn set(home: &mut Home, key: &str, value: impl Into<String>) {
    home.properties.insert(key.to_owned(), value.into());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved_home() -> Home {
        let mut home = Home::default();
        for (key, value) in [
            (DETACHED_PROPERTY, "true"),
            (DIVIDER_PROPERTY, "0.42"),
            (X_PROPERTY, "200.9"),
            (Y_PROPERTY, "-100.9"),
            (WIDTH_PROPERTY, "900.8"),
            (HEIGHT_PROPERTY, "650.2"),
        ] {
            home.properties.insert(key.to_owned(), value.to_owned());
        }
        home
    }

    #[test]
    fn java_uses_only_six_home_string_properties_and_integer_outer_bounds() {
        let mut home = Home::default();
        set_detached(&mut home, true);
        persist_divider(&mut home, 0.42);
        persist_bounds(&mut home, WindowRect::new(200.4, -100.6, 900.5, 650.49));
        assert_eq!(
            home.properties
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            JAVA_PROPERTIES
        );
        assert_eq!(home.properties[X_PROPERTY], "200");
        assert_eq!(home.properties[Y_PROPERTY], "-101");
        assert_eq!(home.properties[WIDTH_PROPERTY], "901");
        assert_eq!(home.properties[HEIGHT_PROPERTY], "650");
        assert!(!home.properties.keys().any(|key| key.contains("Maximized")
            || key.contains("Monitor")
            || key.contains("ScaleFactor")
            || key.starts_with("detached3DView.")));
    }

    #[test]
    fn incomplete_or_unparseable_saved_geometry_clears_only_x_and_stays_requested() {
        for (key, value) in [
            (Y_PROPERTY, "bad"),
            (WIDTH_PROPERTY, ""),
            (HEIGHT_PROPERTY, "not-a-number"),
        ] {
            let mut home = saved_home();
            home.properties.insert(key.to_owned(), value.to_owned());
            let before = home.properties.clone();
            assert_eq!(
                prepare_saved_restore(&mut home),
                SavedRestore::InvalidGeometry
            );
            assert!(!home.properties.contains_key(X_PROPERTY));
            assert_eq!(home.properties[DETACHED_PROPERTY], "true");
            for retained in [Y_PROPERTY, WIDTH_PROPERTY, HEIGHT_PROPERTY] {
                assert_eq!(home.properties.get(retained), before.get(retained));
            }
        }
    }

    #[test]
    fn complete_geometry_uses_java_number_int_value_without_fallback() {
        let mut home = saved_home();
        for key in [
            "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewMaximized",
            "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewMonitor",
            "com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewScaleFactor",
        ] {
            home.properties.insert(key.to_owned(), "legacy".to_owned());
        }
        assert_eq!(
            prepare_saved_restore(&mut home),
            SavedRestore::Pending(WindowRect::new(200.0, -100.0, 900.0, 650.0))
        );
        assert!(!home.properties.keys().any(|key| key.contains("Maximized")
            || key.contains("Monitor")
            || key.contains("ScaleFactor")));
        assert_eq!(divider_location(&home), Some(0.42));
        home.properties.clear();
        assert_eq!(prepare_saved_restore(&mut home), SavedRestore::NotRequested);
    }

    #[test]
    fn java_restore_timer_visibility_and_shortcut_exclusions_are_pinned() {
        let source = std::fs::read_to_string(
            super::super::java_source_root().join("com/eteks/sweethome3d/swing/HomePane.java"),
        )
        .unwrap();
        for fragment in [
            "new Timer(500, new ActionListener()",
            "getActionMap().get(ActionType.DETACH_3D_VIEW).isEnabled()",
            "isRectanglePartiallyVisible(dialogX.intValue(), dialogY.intValue(), dialogWidth.intValue(), dialogHeight.intValue())",
            "controller.setHomeProperty(view3D.getClass().getName() + DETACHED_VIEW_X_VISUAL_PROPERTY, null);",
            "separateWindow.setBounds(x, y, width, height);",
            "separateWindow.setLocationByPlatform(!isRectanglePartiallyVisible(x, y, width, height));",
            "key != ActionType.CLOSE",
            "key != ActionType.DETACH_3D_VIEW",
            "(key != ActionType.EXIT || !OperatingSystem.isMacOSX())",
        ] {
            assert!(source.contains(fragment), "missing Java oracle {fragment}");
        }
    }
}
