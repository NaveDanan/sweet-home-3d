//! Pure helpers shared by the Drawing Set desktop UI and its tests.

use std::path::PathBuf;

pub fn scale_preset_label(scale: f64) -> Option<&'static str> {
    match scale.round() as i64 {
        50 if (scale - 50.0).abs() < 1.0e-6 => Some("1:50"),
        100 if (scale - 100.0).abs() < 1.0e-6 => Some("1:100"),
        200 if (scale - 200.0).abs() < 1.0e-6 => Some("1:200"),
        500 if (scale - 500.0).abs() < 1.0e-6 => Some("1:500"),
        _ => None,
    }
}

pub fn sheet_reorder_target(index: usize, length: usize, direction: i32) -> Option<usize> {
    if index >= length {
        return None;
    }
    let target = index as i64 + i64::from(direction);
    (0..length as i64)
        .contains(&target)
        .then_some(target as usize)
}

pub fn safe_file_stem(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned()
}

pub fn ensure_extension(path: &mut PathBuf, extension: &str) {
    if path
        .extension()
        .and_then(|value| value.to_str())
        .is_none_or(|value| !value.eq_ignore_ascii_case(extension))
    {
        path.set_extension(extension);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_presets_accept_only_exact_supported_denominators() {
        assert_eq!(scale_preset_label(50.0), Some("1:50"));
        assert_eq!(scale_preset_label(100.0), Some("1:100"));
        assert_eq!(scale_preset_label(200.0), Some("1:200"));
        assert_eq!(scale_preset_label(500.0), Some("1:500"));
        assert_eq!(scale_preset_label(125.0), None);
        assert_eq!(scale_preset_label(f64::NAN), None);
    }

    #[test]
    fn sheet_reorder_never_leaves_the_set() {
        assert_eq!(sheet_reorder_target(0, 3, -1), None);
        assert_eq!(sheet_reorder_target(0, 3, 1), Some(1));
        assert_eq!(sheet_reorder_target(2, 3, -1), Some(1));
        assert_eq!(sheet_reorder_target(2, 3, 1), None);
        assert_eq!(sheet_reorder_target(4, 3, -1), None);
    }

    #[test]
    fn export_file_names_are_portable_and_extensions_are_replaced() {
        assert_eq!(safe_file_stem("A-101 / Site plan"), "A-101---Site-plan");
        let mut path = PathBuf::from("drawing.txt");
        ensure_extension(&mut path, "pdf");
        assert_eq!(path, PathBuf::from("drawing.pdf"));
    }
}
