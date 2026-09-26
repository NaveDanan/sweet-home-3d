use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sh3d_i18n::{
    ActionStrings, ArchiveI18nSource, DateStyle, DirectoryI18nSource, FormatArg, I18nCatalog,
    I18nError, I18nLimits, I18nSource, JdkLocaleOracle, JdkLocaleOracleConfig, KeyModifier,
    LabelPlatform, LayeredI18nSource, LocalDateTime, LocaleId, R9047_SUPPORTED_LANGUAGES,
    format_message, format_printf_locale,
};

const HOME_PANE: &str = "com.eteks.sweethome3d.swing.HomePane";
const HOME_CONTROLLER: &str = "com.eteks.sweethome3d.viewcontroller.HomeController";
const LENGTH_UNIT: &str = "com.eteks.sweethome3d.model.LengthUnit";

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap()
        .to_owned()
}

fn source_root() -> PathBuf {
    repository_root()
        .join("sweethome3d-code-r9047-trunk")
        .join("SweetHome3D")
        .join("src")
}

fn catalog(locale: &str) -> I18nCatalog {
    I18nCatalog::from_directory(source_root(), locale, None, I18nLimits::default()).unwrap()
}

#[test]
fn discovers_all_19_languages_in_java_preference_order() {
    let catalog = catalog("en_US");
    assert_eq!(
        catalog.supported_languages(),
        R9047_SUPPORTED_LANGUAGES
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    );
    assert_eq!(catalog.selected_language(), "en");
    assert_eq!(catalog.effective_locale().code(), "en_US");
}

#[test]
fn every_supported_locale_loads_ui_action_and_controller_strings() {
    for locale in R9047_SUPPORTED_LANGUAGES {
        let catalog = catalog(locale);
        let action_name = catalog.lookup_class(HOME_PANE, "NEW_HOME.Name").unwrap();
        let controller_message = catalog
            .lookup_class(HOME_CONTROLLER, "openMessage")
            .unwrap();
        assert!(
            !action_name.is_empty(),
            "missing HomePane action for {locale}"
        );
        assert!(
            controller_message.ends_with("..."),
            "unexpected HomeController message for {locale}: {controller_message}"
        );
        assert_eq!(catalog.selected_language(), *locale);
    }
}

#[test]
fn locale_selection_and_java_default_country_semantics_are_exact() {
    assert_eq!(catalog("zh_SG").selected_language(), "zh_CN");
    assert_eq!(catalog("ar_EG").selected_language(), "en");
    assert_eq!(catalog("pt-BR.UTF-8").selected_language(), "pt_BR");

    let with_original_country =
        I18nCatalog::from_directory(source_root(), "fr_CA", Some("CA"), I18nLimits::default())
            .unwrap();
    assert_eq!(with_original_country.selected_language(), "fr");
    assert_eq!(with_original_country.effective_locale().code(), "fr_CA");
    assert_eq!(
        with_original_country
            .loaded_paths("com.eteks.sweethome3d.swing.package")
            .unwrap(),
        vec![
            "com/eteks/sweethome3d/swing/package.properties",
            "com/eteks/sweethome3d/swing/package_fr.properties",
        ]
    );
}

#[test]
fn class_bundle_precedes_package_and_package_fallback_is_prefixed() {
    let catalog = catalog("ru");
    assert_eq!(catalog.lookup_class(LENGTH_UNIT, "meterUnit").unwrap(), "м");
    assert_eq!(
        catalog.lookup_class(HOME_PANE, "NEW_HOME.Name").unwrap(),
        "Новый"
    );

    let source = synthetic_source([
        ("x/package.properties", "Clazz.onlyPackage=fallback\n"),
        ("x/Clazz.properties", "classOnly=value\n"),
    ]);
    let catalog = I18nCatalog::new(source, "en", None, I18nLimits::default()).unwrap();
    assert_eq!(
        catalog.lookup_class("x.Clazz", "classOnly").unwrap(),
        "value"
    );
    assert!(matches!(
        catalog.lookup_class("x.Clazz", "onlyPackage"),
        Err(I18nError::MissingKey { .. })
    ));
}

#[test]
fn resource_action_uses_exact_os_override_and_mac_label_rewrite() {
    let english = catalog("en");
    let ActionStrings {
        name,
        small_icon,
        accelerator_raw,
        accelerator,
        mnemonic_raw,
        ..
    } = english
        .action_strings(HOME_PANE, "NEW_HOME", "Mac OS X", LabelPlatform::MacOs)
        .unwrap();
    assert_eq!(name.as_deref(), Some("New"));
    assert_eq!(
        small_icon.as_deref(),
        Some("resources/actions/document-new.png")
    );
    assert_eq!(accelerator_raw.as_deref(), Some("meta N"));
    assert_eq!(accelerator.unwrap().modifiers, vec![KeyModifier::Meta]);
    assert_eq!(mnemonic_raw.as_deref(), Some("N"));

    let japanese = catalog("ja");
    assert_eq!(
        japanese
            .action_strings(HOME_PANE, "NEW_HOME", "Mac OS X", LabelPlatform::MacOs)
            .unwrap()
            .name
            .as_deref(),
        Some("新規")
    );
}

#[test]
fn source_printf_and_message_patterns_are_formatted() {
    let english = catalog("en");
    assert_eq!(
        english
            .format_class(
                HOME_CONTROLLER,
                "alreadyOpen",
                &[FormatArg::String("Demo.sh3d")],
            )
            .unwrap(),
        "Home \"Demo.sh3d\" is already open"
    );
    let length_pattern = english.lookup_class(LENGTH_UNIT, "footInchFormat").unwrap();
    assert_eq!(
        format_message(
            &length_pattern,
            &[FormatArg::Integer(6), FormatArg::Float(3.5)],
            english.format_limits(),
        )
        .unwrap(),
        "6'3.5\""
    );

    // This source file contains raw Windows-1252 bytes, as accepted by Java
    // properties streams, in addition to the escaped CJK/Cyrillic bundles.
    let italian = catalog("it");
    assert_eq!(
        italian
            .format_class(
                HOME_CONTROLLER,
                "alreadyOpen",
                &[FormatArg::String("Casa.sh3d")],
            )
            .unwrap(),
        "La casa \"Casa.sh3d\" è già aperta"
    );
}

#[test]
fn ordered_language_library_source_wins_per_bundle_suffix() {
    let overlay = ArchiveI18nSource::from_entries(
        [(
            "x/package_fr.properties".to_owned(),
            b"Pane.Name=Extension\n".to_vec(),
        )],
        8,
        1024,
    )
    .unwrap();
    let base = synthetic_archive([
        (
            "x/package.properties",
            "Pane.Name=Base\nPane.Other=Inherited\n",
        ),
        ("x/package_fr.properties", "Pane.Name=Base French\n"),
    ]);
    let layered = LayeredI18nSource::new(vec![Arc::new(overlay), Arc::new(base)]).unwrap();
    let catalog = I18nCatalog::new(Arc::new(layered), "fr", None, I18nLimits::default()).unwrap();
    assert_eq!(catalog.lookup_class("x.Pane", "Name").unwrap(), "Extension");
    assert_eq!(
        catalog.lookup_class("x.Pane", "Other").unwrap(),
        "Inherited"
    );
}

#[test]
fn resource_and_cache_limits_and_paths_are_bounded() {
    assert!(matches!(
        ArchiveI18nSource::from_entries([("../escape".to_owned(), vec![])], 1, 1),
        Err(I18nError::InvalidPath(_))
    ));
    assert!(matches!(
        ArchiveI18nSource::from_entries(
            [("a".to_owned(), vec![1]), ("b".to_owned(), vec![2])],
            1,
            8,
        ),
        Err(I18nError::Limit("archive entries"))
    ));
    let limits = I18nLimits {
        max_bundle_keys: 1,
        ..I18nLimits::default()
    };
    let source = synthetic_source([("x/package.properties", "A.one=1\nA.two=2\n")]);
    let catalog = I18nCatalog::new(source, "en", None, limits).unwrap();
    assert!(matches!(
        catalog.lookup_class("x.A", "one"),
        Err(I18nError::Limit("bundle keys"))
    ));

    let directory = DirectoryI18nSource::new(source_root()).unwrap();
    assert!(matches!(
        directory.read("../../outside", 16),
        Err(I18nError::InvalidPath(_))
    ));
}

#[test]
fn semantic_hashes_pin_english_and_french_package_projection() {
    assert_eq!(
        catalog("en")
            .semantic_hash_family("com.eteks.sweethome3d.swing.package")
            .unwrap(),
        15_102_108_049_676_248_990
    );
    assert_eq!(
        catalog("fr")
            .semantic_hash_family("com.eteks.sweethome3d.swing.package")
            .unwrap(),
        16_737_815_167_195_990_206
    );
}

#[test]
fn implementation_is_pinned_to_r9047_java_sources() {
    let model = source_root().join("com/eteks/sweethome3d/model");
    let swing = source_root().join("com/eteks/sweethome3d/swing");
    let user_preferences = fs::read_to_string(model.join("UserPreferences.java")).unwrap();
    assert!(user_preferences.contains("SupportedLanguages.properties"));
    assert!(user_preferences.contains("getResourceBundle(resourceClass.getName())"));
    assert!(user_preferences.contains("className.substring(0, lastIndex) + \".package\""));
    assert!(user_preferences.contains("localizedString = String.format(localizedString"));
    assert!(user_preferences.contains("\"_\" + language + \"_\" + country + \".properties\""));

    let resource_action = fs::read_to_string(swing.join("ResourceAction.java")).unwrap();
    assert!(resource_action.contains("propertyKey + \".\" + System.getProperty(\"os.name\")"));
    assert!(resource_action.contains("propertyPrefix + ACCELERATOR_KEY"));
    let swing_tools = fs::read_to_string(swing.join("SwingTools.java")).unwrap();
    assert!(swing_tools.contains("openingBracketIndex == closingBracketIndex - 2"));
}

fn synthetic_source<const N: usize>(entries: [(&str, &str); N]) -> Arc<dyn I18nSource> {
    Arc::new(synthetic_archive(entries))
}

fn synthetic_archive<const N: usize>(entries: [(&str, &str); N]) -> ArchiveI18nSource {
    let mut all_entries = vec![(
        "com/eteks/sweethome3d/model/SupportedLanguages.properties".to_owned(),
        b"supportedLanguages=en fr\n".to_vec(),
    )];
    all_entries.extend(
        entries
            .into_iter()
            .map(|(path, contents)| (path.to_owned(), contents.as_bytes().to_vec())),
    );
    ArchiveI18nSource::from_entries(all_entries, 64, 64 * 1024).unwrap()
}

#[test]
fn locale_parser_normalizes_platform_spellings() {
    assert_eq!(
        LocaleId::parse("PT-br.UTF-8@variant").unwrap().code(),
        "pt_BR"
    );
    assert!(LocaleId::parse("en_US_EXTRA").is_err());
}

#[test]
fn java_oracle_matches_all_localized_help_and_locale_profiles() {
    let sample = LocalDateTime {
        year: 2024,
        month: 2,
        day: 29,
        weekday: 4,
        hour: 13,
        minute: 5,
        second: 7,
    };
    let fixture = include_str!("fixtures/java_help_i18n.tsv");
    let mut checked = 0_usize;
    for line in fixture.lines().filter(|line| line.starts_with("locale\t")) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 34, "unexpected oracle schema for {line}");
        let language = fields[1];
        let catalog =
            I18nCatalog::from_directory(source_root(), language, Some("US"), I18nLimits::default())
                .unwrap();
        assert_eq!(catalog.effective_locale().code(), fields[2], "{language}");
        for (key, expected) in [
            ("SHOW_PREVIOUS.ShortDescription", fields[5]),
            ("SHOW_NEXT.ShortDescription", fields[6]),
            ("SEARCH.ShortDescription", fields[7]),
            ("searchLabel.text", fields[8]),
            ("searchLabel.mnemonic", fields[9]),
            ("SHOW_PREVIOUS.AcceleratorKey", fields[10]),
            ("SHOW_PREVIOUS.AcceleratorKey.Mac OS X", fields[11]),
            ("SHOW_NEXT.AcceleratorKey", fields[12]),
            ("SHOW_NEXT.AcceleratorKey.Mac OS X", fields[13]),
            ("SEARCH.AcceleratorKey", fields[14]),
            ("SEARCH.AcceleratorKey.Mac OS X", fields[15]),
            ("CLOSE.AcceleratorKey", fields[16]),
            ("CLOSE.AcceleratorKey.Mac OS X", fields[17]),
            ("helpEditorPane.textOrientation", fields[18]),
        ] {
            assert_eq!(
                catalog
                    .lookup_class("com.eteks.sweethome3d.swing.HelpPane", key)
                    .unwrap(),
                expected,
                "{language} {key}"
            );
        }
        assert_eq!(
            catalog
                .lookup_class(
                    "com.eteks.sweethome3d.viewcontroller.HelpController",
                    "helpIndex"
                )
                .unwrap(),
            fields[3]
        );
        assert_eq!(
            catalog
                .lookup_class(
                    "com.eteks.sweethome3d.viewcontroller.HelpController",
                    "helpTitle"
                )
                .unwrap(),
            fields[4]
        );

        let formats = catalog.locale_formats();
        assert_eq!(
            formats.format_number(1_234_567.89),
            fields[19],
            "{language}"
        );
        assert_eq!(formats.format_integer(1_234_567), fields[20], "{language}");
        assert_eq!(formats.format_percent(0.125), fields[21], "{language}");
        assert_eq!(
            formats.format_date(sample, DateStyle::Short),
            fields[22],
            "{language}"
        );
        assert_eq!(
            formats.format_date(sample, DateStyle::Medium),
            fields[23],
            "{language}"
        );
        assert_eq!(
            formats.format_date(sample, DateStyle::Long),
            fields[24],
            "{language}"
        );
        assert_eq!(
            formats.format_datetime_short_medium(sample),
            fields[25],
            "{language}"
        );
        assert_eq!(
            format_printf_locale(
                "%,.2f|%,d|%tc",
                &[
                    FormatArg::Float(1_234_567.89),
                    FormatArg::Integer(1_234_567),
                    FormatArg::DateTime(sample, "UTC"),
                ],
                catalog.format_limits(),
                &formats,
            )
            .unwrap(),
            fields[26],
            "{language}"
        );
        assert_eq!("ΟΣ ΣΟΣ".to_lowercase(), fields[27]);

        let collator = catalog.primary_collator().unwrap();
        for ((left, right), expected) in [
            (("resume", "résumé"), fields[28]),
            (("straße", "strasse"), fields[29]),
            (("č", "c"), fields[30]),
            (("å", "a"), fields[31]),
            (("ё", "е"), fields[32]),
            (("ά", "α"), fields[33]),
        ] {
            assert_eq!(
                ordering_sign(collator.compare(left, right)),
                expected,
                "{language}: {left} / {right}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, R9047_SUPPORTED_LANGUAGES.len());
}

#[test]
fn bundled_jdk_collation_fallback_is_exact_across_all_java_locales() {
    let root = repository_root();
    let oracle = JdkLocaleOracle::launch(&JdkLocaleOracleConfig::bundled(&root)).unwrap();
    let source = Arc::new(DirectoryI18nSource::new(source_root()).unwrap());
    let ascii_pairs = [
        ("alpha", "ALPHA"),
        ("cafe", "case"),
        ("chalet", "cielo"),
        ("llama", "loma"),
        ("resume", "result"),
        ("file10", "file2"),
        ("zulu", "alpha"),
    ];
    let adversarial_pairs = [
        ("resume", "résumé"),
        ("straße", "strasse"),
        ("č", "c"),
        ("å", "a"),
        ("ё", "е"),
        ("ά", "α"),
        ("Œuvre", "oeuvre"),
        ("İ", "i"),
        ("æ", "ae"),
        ("中", "文"),
    ];
    for language in R9047_SUPPORTED_LANGUAGES {
        let catalog =
            I18nCatalog::new(source.clone(), language, None, I18nLimits::default()).unwrap();
        let locale = catalog.effective_locale().clone();
        let fast = catalog.primary_collator().unwrap();
        for (left, right) in ascii_pairs {
            assert_eq!(
                fast.compare(left, right),
                oracle.compare(&locale, left, right).unwrap(),
                "ASCII fast path differs for {language}: {left} / {right}"
            );
        }
        let exact = catalog
            .with_jdk_oracle(oracle.clone())
            .primary_collator()
            .unwrap();
        for (left, right) in adversarial_pairs {
            assert_eq!(
                exact.try_compare(left, right).unwrap(),
                oracle.compare(&locale, left, right).unwrap(),
                "JDK fallback differs for {language}: {left} / {right}"
            );
        }
    }
}

#[test]
fn malformed_property_layer_is_skipped_like_user_preferences() {
    let source = synthetic_source([
        ("x/package.properties", "Pane.Name=Base\n"),
        ("x/package_fr.properties", "Pane.Name=\\uXYZ1\n"),
    ]);
    let catalog = I18nCatalog::new(source, "fr", None, I18nLimits::default()).unwrap();
    assert_eq!(catalog.lookup_class("x.Pane", "Name").unwrap(), "Base");
    assert_eq!(
        catalog.loaded_paths("x.package").unwrap(),
        vec!["x/package.properties"]
    );
}

fn ordering_sign(ordering: std::cmp::Ordering) -> &'static str {
    match ordering {
        std::cmp::Ordering::Less => "-1",
        std::cmp::Ordering::Equal => "0",
        std::cmp::Ordering::Greater => "1",
    }
}
