//! ResourceAction-compatible localized action metadata.

use crate::{I18nCatalog, I18nError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelPlatform {
    MacOs,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyModifier {
    Control,
    Meta,
    Alt,
    Shift,
    AltGraph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStrokeKind {
    Pressed,
    Released,
    Typed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyStroke {
    pub modifiers: Vec<KeyModifier>,
    pub kind: KeyStrokeKind,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionStrings {
    pub name: Option<String>,
    pub popup: Option<String>,
    pub short_description: Option<String>,
    pub long_description: Option<String>,
    pub small_icon: Option<String>,
    pub toolbar_icon: Option<String>,
    pub accelerator_raw: Option<String>,
    pub accelerator: Option<KeyStroke>,
    pub mnemonic_raw: Option<String>,
    pub mnemonic: Option<KeyStroke>,
}

impl I18nCatalog {
    /// Loads the r9047 ResourceAction property set. The exact OS-name suffix is
    /// tried first (for example Mac OS X), followed by the generic accelerator.
    pub fn action_strings(
        &self,
        resource_class: &str,
        action_prefix: &str,
        os_name: &str,
        platform: LabelPlatform,
    ) -> Result<ActionStrings, I18nError> {
        let property = |suffix: &str| format!("{action_prefix}.{suffix}");
        let name = optional_lookup(self, resource_class, &property("Name"))?.map(|value| {
            localized_label_text(&value, self.effective_locale().language.as_str(), platform)
        });
        let popup = optional_lookup(self, resource_class, &property("Popup"))?.map(|value| {
            localized_label_text(&value, self.effective_locale().language.as_str(), platform)
        });
        let accelerator_raw = optional_lookup(
            self,
            resource_class,
            &format!("{}.{}", property("AcceleratorKey"), os_name),
        )?
        .or(optional_lookup(
            self,
            resource_class,
            &property("AcceleratorKey"),
        )?);
        let mnemonic_raw = optional_lookup(self, resource_class, &property("MnemonicKey"))?;
        Ok(ActionStrings {
            name,
            popup,
            short_description: optional_lookup(
                self,
                resource_class,
                &property("ShortDescription"),
            )?,
            long_description: optional_lookup(self, resource_class, &property("LongDescription"))?,
            small_icon: optional_lookup(self, resource_class, &property("SmallIcon"))?,
            toolbar_icon: optional_lookup(self, resource_class, &property("ToolBarIcon"))?,
            accelerator: accelerator_raw
                .as_deref()
                .and_then(|value| parse_key_stroke(value).ok()),
            accelerator_raw,
            mnemonic: mnemonic_raw
                .as_deref()
                .and_then(|value| parse_key_stroke(value).ok()),
            mnemonic_raw,
        })
    }
}

fn optional_lookup(
    catalog: &I18nCatalog,
    resource_class: &str,
    key: &str,
) -> Result<Option<String>, I18nError> {
    match catalog.lookup_class(resource_class, key) {
        Ok(value) if value.is_empty() => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(I18nError::MissingKey { .. } | I18nError::MissingBundle(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Applies the sole label rewrite in r9047 SwingTools: on macOS, remove the
/// first exact `(A)` marker from Chinese, Japanese, Korean, or Ukrainian text.
#[must_use]
pub fn localized_label_text(value: &str, language: &str, platform: LabelPlatform) -> String {
    if platform != LabelPlatform::MacOs || !matches!(language, "zh" | "ja" | "ko" | "uk") {
        return value.to_owned();
    }
    let Some(opening) = value.find('(') else {
        return value.to_owned();
    };
    let Some(closing) = value.find(')') else {
        return value.to_owned();
    };
    if closing == opening + 2 {
        let marker = value[opening + 1..closing]
            .chars()
            .next()
            .unwrap_or_default();
        if marker.is_ascii_uppercase() {
            let mut output = String::with_capacity(value.len() - 3);
            output.push_str(&value[..opening]);
            output.push_str(&value[closing + 1..]);
            return output;
        }
    }
    value.to_owned()
}

/// Parses the KeyStroke spellings used in the bundled action resources.
pub fn parse_key_stroke(value: &str) -> Result<KeyStroke, &'static str> {
    let tokens = value.split_whitespace().collect::<Vec<_>>();
    if tokens.is_empty() {
        return Err("empty key stroke");
    }
    let mut modifiers = Vec::new();
    let mut kind = KeyStrokeKind::Pressed;
    let mut key = None;
    for token in tokens {
        match token.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => modifiers.push(KeyModifier::Control),
            "meta" => modifiers.push(KeyModifier::Meta),
            "alt" => modifiers.push(KeyModifier::Alt),
            "shift" => modifiers.push(KeyModifier::Shift),
            "altgraph" | "alt_graph" => modifiers.push(KeyModifier::AltGraph),
            "pressed" => kind = KeyStrokeKind::Pressed,
            "released" => kind = KeyStrokeKind::Released,
            "typed" => kind = KeyStrokeKind::Typed,
            _ if key.is_none() => key = Some(token.to_owned()),
            _ => return Err("multiple key tokens"),
        }
    }
    let key = key.ok_or("missing key token")?;
    if kind == KeyStrokeKind::Typed && key.chars().count() != 1 {
        return Err("typed key must be one character");
    }
    Ok(KeyStroke {
        modifiers,
        kind,
        key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_source_accelerators() {
        assert_eq!(
            parse_key_stroke("control alt typed +").unwrap(),
            KeyStroke {
                modifiers: vec![KeyModifier::Control, KeyModifier::Alt],
                kind: KeyStrokeKind::Typed,
                key: "+".to_owned(),
            }
        );
        assert_eq!(parse_key_stroke("DELETE").unwrap().key, "DELETE");
    }

    #[test]
    fn mac_oriental_mnemonic_marker_matches_swing_tools() {
        assert_eq!(
            localized_label_text("新規(N)", "ja", LabelPlatform::MacOs),
            "新規"
        );
        assert_eq!(
            localized_label_text("新規(N)", "ja", LabelPlatform::Other),
            "新規(N)"
        );
        assert_eq!(
            localized_label_text("Text (no)", "ja", LabelPlatform::MacOs),
            "Text (no)"
        );
    }
}
