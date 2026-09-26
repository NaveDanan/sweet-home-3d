//! Shared, once-only installed font discovery for plan and 3D text.
use fontdb::Database;
use std::collections::BTreeSet;
use std::sync::OnceLock;

pub fn installed_font_database() -> &'static Database {
    static DATABASE: OnceLock<Database> = OnceLock::new();
    DATABASE.get_or_init(|| {
        let mut database = Database::new();
        database.load_system_fonts();
        #[cfg(windows)]
        load_registered_windows_fonts(&mut database);
        // AWT lists legacy family names, including e.g. Arial Narrow and
        // Segoe UI Semibold. Keep them even when a font has a broader ID 16.
        let aliases = database
            .faces()
            .cloned()
            .filter_map(|mut info| {
                let legacy = database
                    .with_face_data(info.id, |data, index| {
                        let face = ttf_parser::Face::parse(data, index).ok()?;
                        face.names()
                            .into_iter()
                            .find(|name| {
                                name.name_id == ttf_parser::name_id::FAMILY
                                    && name.language_id == 0x409
                            })
                            .and_then(|name| name.to_string())
                    })
                    .flatten()?;
                if info.families.iter().any(|(name, _)| name == &legacy) {
                    return None;
                }
                info.families = vec![(legacy, fontdb::Language::English_UnitedStates)];
                Some(info)
            })
            .collect::<Vec<_>>();
        for alias in aliases {
            database.push_face_info(alias);
        }

        database
    })
}

/// Windows also allows installing a font by registering a file outside the
/// standard font directories. AWT includes these per-user and machine fonts.
#[cfg(windows)]
fn load_registered_windows_fonts(database: &mut Database) {
    use windows_sys::Win32::System::Registry::*;
    let subkey = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts\0"
        .encode_utf16()
        .collect::<Vec<_>>();
    let mut loaded = database
        .faces()
        .filter_map(|face| match &face.source {
            fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => Some(path.clone()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut key = std::ptr::null_mut();
        // SAFETY: The key and all buffers are valid for the duration of the
        // calls. This opens read-only and closes the returned handle below.
        unsafe {
            if RegOpenKeyExW(root, subkey.as_ptr(), 0, KEY_READ, &mut key) != 0 {
                continue;
            }
            for index in 0.. {
                let mut name = [0_u16; 16_384];
                let mut name_length = name.len() as u32;
                let mut data = [0_u16; 32_768];
                let mut data_length = (data.len() * 2) as u32;
                let mut kind = 0;
                let result = RegEnumValueW(
                    key,
                    index,
                    name.as_mut_ptr(),
                    &mut name_length,
                    std::ptr::null_mut(),
                    &mut kind,
                    data.as_mut_ptr().cast(),
                    &mut data_length,
                );
                if result == 259 {
                    break;
                } // ERROR_NO_MORE_ITEMS
                if result != 0 || !matches!(kind, REG_SZ | REG_EXPAND_SZ) {
                    continue;
                }
                let mut value =
                    String::from_utf16_lossy(&data[..(data_length as usize / 2).min(data.len())]);
                value.truncate(value.trim_end_matches('\0').len());
                for (name, replacement) in std::env::vars() {
                    value = value.replace(&format!("%{name}%"), &replacement);
                }
                let mut path = std::path::PathBuf::from(value);
                if path.is_relative() {
                    path = std::path::PathBuf::from(
                        std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()),
                    )
                    .join("Fonts")
                    .join(path);
                }
                if loaded.insert(path.clone()) {
                    let _ = database.load_font_file(path);
                }
            }
            RegCloseKey(key);
        }
    }
}
