//! Bounded, UI-neutral Sweet Home 3D localization backend.
//!
//! Bundle selection and class/package fallback follow r9047
//! `UserPreferences`. Action metadata follows r9047 `ResourceAction`. The
//! backend deliberately keeps widgets and platform key binding installation
//! outside this crate.

mod action;
mod format;
mod jdk;
mod locale;
mod source;

pub use action::*;
pub use format::*;
pub use jdk::*;
pub use locale::*;
pub use source::*;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use java_properties::PropertiesIter;
use thiserror::Error;

const SUPPORTED_LANGUAGES_PATH: &str = "com/eteks/sweethome3d/model/SupportedLanguages.properties";

/// Languages bundled by Sweet Home 3D r9047, in Java preference order.
pub const R9047_SUPPORTED_LANGUAGES: &[&str] = &[
    "bg", "cs", "de", "el", "en", "es", "fr", "it", "ja", "hu", "nl", "pl", "pt", "pt_BR", "ru",
    "sv", "vi", "zh_CN", "zh_TW",
];

/// Explicit differences from the original JVM implementation.
pub const I18N_BACKEND_GAPS: &[&str] = &[];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct I18nLimits {
    pub max_resource_bytes: usize,
    pub max_resource_entries: usize,
    pub max_bundle_keys: usize,
    pub max_cached_families: usize,
    pub max_format_chars: usize,
    pub max_format_args: usize,
}

impl Default for I18nLimits {
    fn default() -> Self {
        Self {
            max_resource_bytes: 4 * 1024 * 1024,
            max_resource_entries: 16_384,
            max_bundle_keys: 16_384,
            max_cached_families: 512,
            max_format_chars: 1024 * 1024,
            max_format_args: 128,
        }
    }
}

#[derive(Debug, Error)]
pub enum I18nError {
    #[error("localization I/O failed for {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid localization resource path: {0}")]
    InvalidPath(String),
    #[error("localization archive is invalid: {0}")]
    Archive(String),
    #[error("localization limit exceeded: {0}")]
    Limit(&'static str),
    #[error("at least one localization source is required")]
    NoSources,
    #[error("invalid locale: {0}")]
    InvalidLocale(String),
    #[error("invalid Java resource family or class: {0}")]
    InvalidFamily(String),
    #[error("Java resource bundle is missing: {0}")]
    MissingBundle(String),
    #[error("localized key {key} is missing from {family}")]
    MissingKey { family: String, key: String },
    #[error("invalid Java properties bundle {path}: {message}")]
    Bundle { path: String, message: String },
    #[error("invalid supportedLanguages resource: {0}")]
    SupportedLanguages(String),
    #[error("localization cache lock is poisoned")]
    CachePoisoned,
    #[error("locale collation initialization failed: {0}")]
    Collation(String),
    #[error("JDK locale service failed: {0}")]
    Jvm(String),
    #[error(transparent)]
    Format(#[from] FormatError),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocaleId {
    pub language: String,
    pub country: Option<String>,
}

impl LocaleId {
    pub fn parse(input: &str) -> Result<Self, I18nError> {
        let stripped = input.split(['.', '@']).next().unwrap_or(input);
        let mut parts = stripped.split(['-', '_']).filter(|part| !part.is_empty());
        let language = parts.next().unwrap_or("en");
        if !(2..=8).contains(&language.len())
            || !language
                .chars()
                .all(|character| character.is_ascii_alphabetic())
        {
            return Err(I18nError::InvalidLocale(input.to_owned()));
        }
        let country = parts.next().map(|country| {
            if !(2..=3).contains(&country.len())
                || !country
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric())
            {
                Err(I18nError::InvalidLocale(input.to_owned()))
            } else {
                Ok(country.to_ascii_uppercase())
            }
        });
        if parts.next().is_some() {
            return Err(I18nError::InvalidLocale(input.to_owned()));
        }
        Ok(Self {
            language: language.to_ascii_lowercase(),
            country: country.transpose()?,
        })
    }

    #[must_use]
    pub fn code(&self) -> String {
        self.country.as_ref().map_or_else(
            || self.language.clone(),
            |country| format!("{}_{country}", self.language),
        )
    }
}

#[derive(Debug, Clone)]
struct LoadedBundle {
    values: Arc<BTreeMap<String, String>>,
    loaded_paths: Arc<[String]>,
}

/// Localized resource catalog. A catalog may switch locale; doing so clears
/// its bounded bundle cache, matching `UserPreferences.setLanguage`.
pub struct I18nCatalog {
    source: Arc<dyn I18nSource>,
    limits: I18nLimits,
    supported_languages: Vec<String>,
    requested_locale: LocaleId,
    selected_language: String,
    effective_locale: LocaleId,
    cache: Mutex<BTreeMap<String, LoadedBundle>>,
    jdk_oracle: Option<JdkLocaleOracle>,
}

impl std::fmt::Debug for I18nCatalog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("I18nCatalog")
            .field("supported_languages", &self.supported_languages)
            .field("requested_locale", &self.requested_locale)
            .field("selected_language", &self.selected_language)
            .field("effective_locale", &self.effective_locale)
            .field("jdk_oracle", &self.jdk_oracle.is_some())
            .finish_non_exhaustive()
    }
}

impl I18nCatalog {
    pub fn new(
        source: Arc<dyn I18nSource>,
        requested_locale: &str,
        default_country: Option<&str>,
        limits: I18nLimits,
    ) -> Result<Self, I18nError> {
        let supported_languages = load_supported_languages(source.as_ref(), limits)?;
        let requested_locale = LocaleId::parse(requested_locale)?;
        let selected_language = select_supported_language(&requested_locale, &supported_languages);
        let effective_locale = effective_locale(
            &selected_language,
            default_country.or(requested_locale.country.as_deref()),
        )?;
        Ok(Self {
            source,
            limits,
            supported_languages,
            requested_locale,
            selected_language,
            effective_locale,
            cache: Mutex::new(BTreeMap::new()),
            jdk_oracle: None,
        })
    }

    #[must_use]
    pub fn with_jdk_oracle(mut self, oracle: JdkLocaleOracle) -> Self {
        self.jdk_oracle = Some(oracle);
        self
    }

    pub fn from_directory(
        root: impl AsRef<Path>,
        requested_locale: &str,
        default_country: Option<&str>,
        limits: I18nLimits,
    ) -> Result<Self, I18nError> {
        Self::new(
            Arc::new(DirectoryI18nSource::new(root)?),
            requested_locale,
            default_country,
            limits,
        )
    }

    pub fn set_locale(
        &mut self,
        requested_locale: &str,
        default_country: Option<&str>,
    ) -> Result<(), I18nError> {
        let requested_locale = LocaleId::parse(requested_locale)?;
        let selected_language =
            select_supported_language(&requested_locale, &self.supported_languages);
        let effective_locale = effective_locale(
            &selected_language,
            default_country.or(requested_locale.country.as_deref()),
        )?;
        self.requested_locale = requested_locale;
        self.selected_language = selected_language;
        self.effective_locale = effective_locale;
        self.cache
            .lock()
            .map_err(|_| I18nError::CachePoisoned)?
            .clear();
        Ok(())
    }

    #[must_use]
    pub fn supported_languages(&self) -> &[String] {
        &self.supported_languages
    }

    #[must_use]
    pub fn requested_locale(&self) -> &LocaleId {
        &self.requested_locale
    }

    #[must_use]
    pub fn selected_language(&self) -> &str {
        &self.selected_language
    }

    #[must_use]
    pub fn effective_locale(&self) -> &LocaleId {
        &self.effective_locale
    }

    pub fn lookup_family(&self, family: &str, key: &str) -> Result<String, I18nError> {
        let normalized = normalize_family(family)?;
        let bundle = self.bundle(&normalized)?;
        bundle
            .values
            .get(key)
            .cloned()
            .ok_or_else(|| I18nError::MissingKey {
                family: family.to_owned(),
                key: key.to_owned(),
            })
    }

    /// Looks up a class bundle first. Only when no class bundle exists does it
    /// fall back to the package bundle with `SimpleClassName.` prepended,
    /// exactly as r9047 `UserPreferences` does.
    pub fn lookup_class(&self, class_name: &str, key: &str) -> Result<String, I18nError> {
        let normalized = normalize_family(class_name)?;
        match self.bundle(&normalized) {
            Ok(bundle) => bundle
                .values
                .get(key)
                .cloned()
                .ok_or_else(|| I18nError::MissingKey {
                    family: class_name.to_owned(),
                    key: key.to_owned(),
                }),
            Err(I18nError::MissingBundle(_)) => {
                let (package, simple_name) = class_name
                    .rsplit_once('.')
                    .ok_or_else(|| I18nError::InvalidFamily(class_name.to_owned()))?;
                self.lookup_family(
                    &format!("{package}.package"),
                    &format!("{simple_name}.{key}"),
                )
            }
            Err(error) => Err(error),
        }
    }

    pub fn format_family(
        &self,
        family: &str,
        key: &str,
        arguments: &[FormatArg<'_>],
    ) -> Result<String, I18nError> {
        let pattern = self.lookup_family(family, key)?;
        Ok(format_printf_locale(
            &pattern,
            arguments,
            self.format_limits(),
            &self.locale_formats(),
        )?)
    }

    pub fn format_class(
        &self,
        class_name: &str,
        key: &str,
        arguments: &[FormatArg<'_>],
    ) -> Result<String, I18nError> {
        let pattern = self.lookup_class(class_name, key)?;
        Ok(format_printf_locale(
            &pattern,
            arguments,
            self.format_limits(),
            &self.locale_formats(),
        )?)
    }

    pub fn keys_family(&self, family: &str) -> Result<Vec<String>, I18nError> {
        let normalized = normalize_family(family)?;
        Ok(self.bundle(&normalized)?.values.keys().cloned().collect())
    }

    pub fn loaded_paths(&self, family: &str) -> Result<Vec<String>, I18nError> {
        let normalized = normalize_family(family)?;
        Ok(self.bundle(&normalized)?.loaded_paths.to_vec())
    }

    pub fn semantic_hash_family(&self, family: &str) -> Result<u64, I18nError> {
        let normalized = normalize_family(family)?;
        let bundle = self.bundle(&normalized)?;
        let mut hash = SemanticHash::new();
        hash.string(&self.selected_language);
        for (key, value) in bundle.values.iter() {
            hash.string(key);
            hash.string(value);
        }
        Ok(hash.finish())
    }

    #[must_use]
    pub fn locale_formats(&self) -> LocaleFormats {
        LocaleFormats::new(self.effective_locale.clone())
    }

    pub fn primary_collator(&self) -> Result<PrimaryCollator, I18nError> {
        self.jdk_oracle.as_ref().map_or_else(
            || PrimaryCollator::new(&self.effective_locale),
            |oracle| PrimaryCollator::new_with_jdk(&self.effective_locale, oracle.clone()),
        )
    }

    pub fn exact_primary_collator(
        &self,
        oracle: JdkLocaleOracle,
    ) -> Result<ExactPrimaryCollator, I18nError> {
        ExactPrimaryCollator::new(self.effective_locale.clone(), oracle)
    }

    #[must_use]
    pub fn format_limits(&self) -> FormatLimits {
        FormatLimits {
            max_output_chars: self.limits.max_format_chars,
            max_arguments: self.limits.max_format_args,
        }
    }

    fn bundle(&self, family: &str) -> Result<LoadedBundle, I18nError> {
        if let Some(bundle) = self
            .cache
            .lock()
            .map_err(|_| I18nError::CachePoisoned)?
            .get(family)
            .cloned()
        {
            return Ok(bundle);
        }
        let loaded = load_bundle(
            self.source.as_ref(),
            family,
            &self.effective_locale,
            self.limits,
        )?;
        let mut cache = self.cache.lock().map_err(|_| I18nError::CachePoisoned)?;
        if cache.len() >= self.limits.max_cached_families && !cache.contains_key(family) {
            return Err(I18nError::Limit("cached bundle families"));
        }
        cache.insert(family.to_owned(), loaded.clone());
        Ok(loaded)
    }
}

pub fn load_supported_languages(
    source: &dyn I18nSource,
    limits: I18nLimits,
) -> Result<Vec<String>, I18nError> {
    let bytes = source
        .read(SUPPORTED_LANGUAGES_PATH, limits.max_resource_bytes)?
        .ok_or_else(|| I18nError::MissingBundle(SUPPORTED_LANGUAGES_PATH.to_owned()))?;
    let values = parse_properties(&bytes, SUPPORTED_LANGUAGES_PATH, limits.max_bundle_keys)?;
    let value = values.get("supportedLanguages").ok_or_else(|| {
        I18nError::SupportedLanguages("supportedLanguages key is missing".to_owned())
    })?;
    let languages = value
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if languages.is_empty() {
        return Err(I18nError::SupportedLanguages(
            "language list is empty".to_owned(),
        ));
    }
    for language in &languages {
        let normalized = LocaleId::parse(language)?.code();
        if normalized != *language {
            return Err(I18nError::SupportedLanguages(format!(
                "language {language} isn't normalized"
            )));
        }
    }
    Ok(languages)
}

#[must_use]
pub fn select_supported_language(requested: &LocaleId, supported: &[String]) -> String {
    let exact = requested.code();
    if supported.iter().any(|language| language == &exact) {
        return exact;
    }
    supported
        .iter()
        .find(|candidate| candidate.starts_with(&requested.language))
        .cloned()
        .or_else(|| supported.iter().find(|language| *language == "en").cloned())
        .unwrap_or_else(|| "en".to_owned())
}

fn effective_locale(
    selected_language: &str,
    default_country: Option<&str>,
) -> Result<LocaleId, I18nError> {
    let mut locale = LocaleId::parse(selected_language)?;
    if locale.country.is_none() {
        locale.country = default_country
            .filter(|country| !country.is_empty())
            .map(|country| LocaleId::parse(&format!("en_{country}")))
            .transpose()?
            .and_then(|locale| locale.country);
    }
    Ok(locale)
}

fn load_bundle(
    source: &dyn I18nSource,
    family: &str,
    locale: &LocaleId,
    limits: I18nLimits,
) -> Result<LoadedBundle, I18nError> {
    let mut values = BTreeMap::new();
    let mut loaded_paths = Vec::new();
    let mut candidates = vec![format!("{family}.properties")];
    candidates.push(format!("{family}_{}.properties", locale.language));
    if let Some(country) = &locale.country {
        candidates.push(format!("{family}_{}_{country}.properties", locale.language));
    }
    for path in candidates {
        let Some(bytes) = source.read(&path, limits.max_resource_bytes)? else {
            continue;
        };
        let parsed = match parse_properties(&bytes, &path, limits.max_bundle_keys) {
            Ok(parsed) => parsed,
            // PropertyResourceBundle rejects malformed layers and
            // UserPreferences continues with the next suffix/class loader.
            Err(I18nError::Bundle { .. }) => continue,
            Err(error) => return Err(error),
        };
        loaded_paths.push(path.clone());
        for (key, value) in parsed {
            values.insert(key, value);
            if values.len() > limits.max_bundle_keys {
                return Err(I18nError::Limit("bundle keys"));
            }
        }
    }
    if loaded_paths.is_empty() {
        return Err(I18nError::MissingBundle(family.to_owned()));
    }
    Ok(LoadedBundle {
        values: Arc::new(values),
        loaded_paths: Arc::from(loaded_paths),
    })
}

fn parse_properties(
    bytes: &[u8],
    path: &str,
    max_keys: usize,
) -> Result<BTreeMap<String, String>, I18nError> {
    let mut values = BTreeMap::new();
    let mut parser = PropertiesIter::new(bytes);
    parser
        .read_into(|key, value| {
            values.insert(key, value);
        })
        .map_err(|error| I18nError::Bundle {
            path: path.to_owned(),
            message: error.to_string(),
        })?;
    if values.len() > max_keys {
        Err(I18nError::Limit("bundle keys"))
    } else {
        Ok(values)
    }
}

fn normalize_family(family: &str) -> Result<String, I18nError> {
    let normalized = family.replace('.', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.ends_with('/')
        || normalized.split('/').any(|component| {
            component.is_empty()
                || !component.chars().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '_' | '$')
                })
        })
    {
        Err(I18nError::InvalidFamily(family.to_owned()))
    } else {
        Ok(normalized)
    }
}

struct SemanticHash(u64);

impl SemanticHash {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn string(&mut self, value: &str) {
        self.bytes(&(value.len() as u64).to_le_bytes());
        self.bytes(value.as_bytes());
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn finish(self) -> u64 {
        self.0
    }
}
