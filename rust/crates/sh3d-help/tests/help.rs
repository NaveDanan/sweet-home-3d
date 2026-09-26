use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use sh3d_help::{
    ArchiveHelpSource, HelpCatalog, HelpError, HelpLimits, HelpLink, HelpLocation, HelpNavigation,
    HelpSession, HelpSource, JdkHelpOracle, JdkHelpOracleConfig, LayeredHelpSource,
    NetworkHelpLimits, NetworkHelpSource, java_file_url, java_trim,
};
use zip::write::SimpleFileOptions;

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

fn java_viewcontroller_root() -> PathBuf {
    repository_root()
        .join("sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller")
}

fn synthetic_source() -> Arc<dyn HelpSource> {
    let entries = BTreeMap::from([
        (
            "package.properties".to_owned(),
            br"HelpController.helpIndex=/com/eteks/sweethome3d/viewcontroller/resources/help/en/index.html
HelpController.helpTitle=Sweet Home 3D Help
HelpController.searchResult=Result search
HelpController.searchNotFound=No <b>%s</b>
HelpController.searchFound=Found <b>%s</b>
"
            .to_vec(),
        ),
        (
            "package_fr.properties".to_owned(),
            br"HelpController.helpIndex=/com/eteks/sweethome3d/viewcontroller/resources/help/fr/index.html
HelpController.helpTitle=Aide Sweet Home 3D
HelpController.searchResult=Resultat
"
            .to_vec(),
        ),
        (
            "resources/help/en/index.html".to_owned(),
            br"<html><head><meta charset='utf-8'><title>English index</title></head><body>
<a href='topic.html'>Topic</a><a href='https://www.sweethome3d.com/'>Web</a>
<a href='mailto:help@example.com'>Mail</a></body></html>"
                .to_vec(),
        ),
        (
            "resources/help/en/topic.html".to_owned(),
            br"<html><head><meta charset='utf-8'><title>Chair topic</title>
<meta name='keywords' content='chair seat'></head><body>A chair and another chair.</body></html>"
                .to_vec(),
        ),
        (
            "resources/help/fr/index.html".to_owned(),
            br"<html><head><meta charset='iso-8859-1'><title>Aide</title></head><body>
<a href='../en/topic.html'>Chaise</a></body></html>"
                .to_vec(),
        ),
        (
            "resources/help/help.css".to_owned(),
            b"body { color: black; }".to_vec(),
        ),
    ]);
    Arc::new(ArchiveHelpSource::from_entries(entries, 32, 64 * 1024).unwrap())
}

#[test]
fn bundled_locales_follow_java_bundle_and_help_index_fallback() {
    let root = java_viewcontroller_root();
    let en = HelpCatalog::from_directory(&root, "en-US", HelpLimits::default()).unwrap();
    assert_eq!(en.requested_locale(), "en_US");
    assert_eq!(en.effective_locale(), "en_US");
    assert_eq!(en.content_locale(), "en");
    assert_eq!(en.resource_locales().len(), 18);
    assert!(en.bundle_locales().contains("vi"));
    assert!(en.bundle_locales().contains("en"));
    let en_page = en.load_page(en.index()).unwrap();
    assert_eq!(en_page.title, "Sweet Home 3D Help");
    assert_eq!(en_page.charset, "iso-8859-1");
    assert_eq!(en_page.semantic_hash64, 15_947_637_293_847_011_376);

    let fr = HelpCatalog::from_directory(&root, "fr_FR", HelpLimits::default()).unwrap();
    assert_eq!(fr.content_locale(), "fr");
    assert_eq!(fr.effective_locale(), "fr_FR");
    assert_eq!(fr.strings().help_title, "Aide Sweet Home 3D");
    let fr_page = fr.load_page(fr.index()).unwrap();
    assert_eq!(fr_page.title, "Aide Sweet Home 3D");
    assert_eq!(fr_page.semantic_hash64, 903_515_593_489_961_968);

    // r9047 ships Vietnamese controller strings but intentionally points its
    // help index to the English document tree.
    let vi = HelpCatalog::from_directory(&root, "vi_VN", HelpLimits::default()).unwrap();
    assert_eq!(vi.requested_locale(), "vi_VN");
    assert_eq!(vi.content_locale(), "en");
    assert!(vi.strings().help_title.contains("Sweet Home 3D"));

    let chinese = HelpCatalog::from_directory(&root, "zh-TW", HelpLimits::default()).unwrap();
    assert_eq!(chinese.selected_locale(), "zh_TW");
    assert_eq!(chinese.content_locale(), "zh_TW");
    assert!(
        chinese
            .load_page(chinese.index())
            .unwrap()
            .title
            .contains("Sweet Home 3D")
    );

    let missing = HelpCatalog::from_directory(&root, "ar-EG", HelpLimits::default()).unwrap();
    assert_eq!(missing.selected_locale(), "en");
    assert_eq!(missing.effective_locale(), "en_EG");
    assert_eq!(missing.content_locale(), "en");
    assert_eq!(missing.strings().help_title, "Sweet Home 3D Help");

    // UserPreferences selects the first supported language-country candidate
    // when the host country isn't bundled.
    let simplified = HelpCatalog::from_directory(&root, "zh-SG", HelpLimits::default()).unwrap();
    assert_eq!(simplified.selected_locale(), "zh_CN");
    assert_eq!(simplified.effective_locale(), "zh_CN");
    assert_eq!(simplified.content_locale(), "zh_CN");
}

#[test]
fn every_java_locale_loads_the_oracle_index_and_title() {
    let root = java_viewcontroller_root();
    let fixture = include_str!("fixtures/java_help_locales.tsv");
    let mut checked = 0_usize;
    for line in fixture.lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        let locale = fields[1];
        let catalog = HelpCatalog::from_directory(&root, locale, HelpLimits::default()).unwrap();
        assert_eq!(catalog.selected_locale(), locale);
        assert_eq!(catalog.strings().help_title, fields[3]);
        let HelpLocation::Resource { path, .. } = catalog.index() else {
            panic!("unexpected help index");
        };
        assert!(fields[2].ends_with(path), "{locale}: {path}");
        assert!(!catalog.load_page(catalog.index()).unwrap().title.is_empty());
        checked += 1;
    }
    assert_eq!(checked, 19);
}

#[test]
fn link_classification_history_branching_search_and_locale_reset_match_controller() {
    let catalog = HelpCatalog::new(synthetic_source(), "en", HelpLimits::default()).unwrap();
    let mut session = HelpSession::new(catalog);
    let page = session.current_page().unwrap();
    assert_eq!(page.links.len(), 3);
    assert!(matches!(page.links[0].target, HelpLink::Internal(_)));
    assert!(matches!(page.links[1].target, HelpLink::External(_)));
    assert!(matches!(
        page.links[2].target,
        HelpLink::Internal(HelpLocation::Url { .. })
    ));

    assert!(matches!(
        session.follow(page.links[1].target.clone()),
        HelpNavigation::External(_)
    ));
    assert_eq!(session.state().history_len, 1);
    assert!(
        session
            .take_external_request()
            .unwrap()
            .starts_with("https://")
    );

    assert!(matches!(
        session.follow(page.links[2].target.clone()),
        HelpNavigation::Changed(HelpLocation::Url { .. })
    ));
    assert!(matches!(
        session.current_page(),
        Err(HelpError::UnsupportedPageUrl(_))
    ));
    assert!(matches!(session.go_back(), HelpNavigation::Changed(_)));

    let internal = page.links[0].target.clone();
    assert!(matches!(
        session.follow(internal),
        HelpNavigation::Changed(_)
    ));
    session.set_highlighted_text(Some("chair".to_owned()));
    assert_eq!(session.highlighted_text().as_deref(), Some("chair"));
    assert!(matches!(session.go_back(), HelpNavigation::Changed(_)));
    assert!(session.state().can_go_forward);
    assert!(matches!(
        session.search("chair"),
        Ok(HelpNavigation::Changed(_))
    ));
    assert!(!session.state().can_go_forward);
    assert_eq!(session.highlighted_text(), None);
    let results = session.current_page().unwrap();
    let results = results.search_results.unwrap();
    assert_eq!(results.hits.len(), 1);
    assert_eq!(results.hits[0].title, "Chair topic");
    assert_eq!(results.hits[0].relevance, 5);
    let history_len = session.state().history_len;
    assert!(matches!(
        session.search("chair"),
        Ok(HelpNavigation::Changed(HelpLocation::Search { .. }))
    ));
    assert_eq!(session.state().history_len, history_len + 1);

    session.set_locale("fr-FR").unwrap();
    assert_eq!(session.catalog().content_locale(), "fr");
    assert_eq!(session.state().history_len, 1);
    assert!(!session.state().can_go_back);
    assert_eq!(session.current_page().unwrap().title, "Aide");
}

#[test]
fn http_help_index_is_dispatched_without_entering_swing_help_history() {
    let entries = BTreeMap::from([(
        "package.properties".to_owned(),
        br"HelpController.helpIndex=https://docs.example/help/en/index.html
HelpController.helpTitle=Remote help
"
        .to_vec(),
    )]);
    let source = Arc::new(ArchiveHelpSource::from_entries(entries, 8, 8 * 1024).unwrap());
    let catalog = HelpCatalog::new(source, "en_US", HelpLimits::default()).unwrap();
    let expected = include_str!("fixtures/java_help_exact.tsv")
        .lines()
        .find(|line| line.starts_with("http_index\t"))
        .unwrap()
        .split('\t')
        .collect::<Vec<_>>();
    assert_eq!(catalog.index().as_url(), expected[1]);

    let mut session = HelpSession::new(catalog);
    let state = session.state();
    assert_eq!(state.history_len.to_string(), expected[2]);
    assert_eq!(
        state
            .history_index
            .map_or_else(|| "-1".to_owned(), |index| index.to_string()),
        expected[3]
    );
    assert_eq!(session.current_page().is_err().to_string(), expected[4]);
    assert_eq!(state.can_go_back.to_string(), expected[5]);
    assert_eq!(state.can_go_forward.to_string(), expected[6]);
    assert_eq!(
        session.take_external_request().as_deref(),
        Some(expected[1])
    );
    assert!(matches!(
        session.current_page(),
        Err(HelpError::UnsupportedPageUrl(_))
    ));
    assert_eq!(session.go_back(), HelpNavigation::Unchanged);

    assert!(matches!(
        session.search("chair").unwrap(),
        HelpNavigation::Changed(HelpLocation::Search { .. })
    ));
    assert_eq!(session.state().history_len, 1);
    let search_page = session.current_page().unwrap();
    assert_eq!(search_page.search_results.unwrap().crawled_pages, 0);
}

#[test]
fn actual_help_search_is_deterministic_relevant_and_bounded() {
    let root = java_viewcontroller_root();
    let catalog = HelpCatalog::from_directory(&root, "en", HelpLimits::default()).unwrap();
    let first = catalog.search("furniture").unwrap();
    let second = catalog.search("furniture").unwrap();
    assert_eq!(first, second);
    assert!(first.crawled_pages >= 25);
    assert!(first.hits.len() >= 10);
    assert!(first.hits[0].relevance >= first.hits.last().unwrap().relevance);
    let page = catalog
        .load_page(&HelpLocation::Search {
            query: "furniture".to_owned(),
            id: "00000000-0000-4000-8000-000000000000".to_owned(),
        })
        .unwrap();
    assert_eq!(page.semantic_hash64, 6_291_642_730_653_757_929);

    let limits = HelpLimits {
        max_search_pages: 2,
        ..HelpLimits::default()
    };
    let bounded = HelpCatalog::from_directory(&root, "en", limits).unwrap();
    assert!(matches!(
        bounded.search("furniture"),
        Err(HelpError::Limit("search pages"))
    ));
}

#[test]
fn actual_help_search_matches_java_controller_oracle() {
    let root = java_viewcontroller_root();
    let catalog = HelpCatalog::from_directory(&root, "en_US", HelpLimits::default()).unwrap();
    let actual = catalog.search("furniture").unwrap();
    let expected = include_str!("fixtures/java_help_search.tsv")
        .lines()
        .map(|line| {
            let fields = line.split('\t').collect::<Vec<_>>();
            (fields[2], fields[3], fields[4].parse::<usize>().unwrap())
        })
        .collect::<Vec<_>>();
    assert_eq!(actual.hits.len(), expected.len());
    assert!(
        actual
            .hits
            .windows(2)
            .all(|hits| hits[0].relevance >= hits[1].relevance)
    );
    let mut actual = actual
        .hits
        .iter()
        .map(|hit| {
            let path = match &hit.location {
                HelpLocation::Resource { path, .. } => path.as_str(),
                HelpLocation::Url { url } => url.as_str(),
                HelpLocation::Search { .. } => panic!("unexpected search location"),
            };
            (
                path.rsplit('/').next().unwrap(),
                hit.title.as_str(),
                hit.relevance,
            )
        })
        .collect::<Vec<_>>();
    let mut expected = expected;
    actual.sort_unstable();
    expected.sort_unstable();
    for ((actual_file, actual_title, actual_relevance), (file, title, relevance)) in
        actual.into_iter().zip(expected)
    {
        assert_eq!(actual_file, file);
        assert_eq!(actual_title, title);
        assert_eq!(actual_relevance, relevance);
    }
}

#[test]
fn bundled_jdk_service_matches_exact_java_hashset_tie_order() {
    let root = repository_root();
    let jar = root.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
    let file_url = java_file_url(&jar).unwrap();
    let base_url = format!("jar:{file_url}!/com/eteks/sweethome3d/viewcontroller/");
    let source = ArchiveHelpSource::from_zip(
        fs::File::open(&jar).unwrap(),
        "com/eteks/sweethome3d/viewcontroller",
        4_096,
        64 * 1024 * 1024,
    )
    .unwrap()
    .with_base_url(&base_url)
    .unwrap();
    let oracle = Arc::new(JdkHelpOracle::launch(&JdkHelpOracleConfig::bundled(&root)).unwrap());
    let catalog = HelpCatalog::new(Arc::new(source), "en_US", HelpLimits::default())
        .unwrap()
        .with_jdk_oracle(oracle);
    let actual = catalog.search("furniture").unwrap();
    let expected = include_str!("fixtures/java_help_search.tsv")
        .lines()
        .map(|line| {
            let fields = line.split('\t').collect::<Vec<_>>();
            (fields[2], fields[3], fields[4].parse::<usize>().unwrap())
        })
        .collect::<Vec<_>>();
    assert_eq!(actual.hits.len(), expected.len());
    for (actual, (path, title, relevance)) in actual.hits.iter().zip(expected) {
        assert!(actual.location.as_url().contains(path));
        assert_eq!(actual.title, title);
        assert_eq!(actual.relevance, relevance);
    }
}

#[test]
fn jdk_url_normalization_and_anchor_history_match_java_oracle() {
    let root = repository_root();
    let jar = root.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
    let file_url = java_file_url(&jar).unwrap();
    let base_url = format!(
        "jar:{file_url}!/com/eteks/sweethome3d/viewcontroller/resources/help/en/index.html"
    );
    let oracle = Arc::new(JdkHelpOracle::launch(&JdkHelpOracleConfig::bundled(&root)).unwrap());
    let fixture = include_str!("fixtures/java_help_exact.tsv");
    for line in fixture.lines().filter(|line| line.starts_with("url\t")) {
        let fields = line.split('\t').collect::<Vec<_>>();
        let normalized = oracle.normalize_url(&base_url, fields[1]).unwrap();
        assert_eq!(normalized.resolved, fields[2]);
        assert_eq!(normalized.without_anchor, fields[3]);
        assert_eq!(normalized.browser_page, fields[4] == "true");
        assert_eq!(normalized.html_document, fields[5] == "true");
    }

    let source = ArchiveHelpSource::from_zip(
        fs::File::open(&jar).unwrap(),
        "com/eteks/sweethome3d/viewcontroller",
        4_096,
        64 * 1024 * 1024,
    )
    .unwrap()
    .with_base_url(&format!(
        "jar:{file_url}!/com/eteks/sweethome3d/viewcontroller/"
    ))
    .unwrap();
    let catalog = HelpCatalog::new(Arc::new(source), "en", HelpLimits::default())
        .unwrap()
        .with_jdk_oracle(oracle);
    for line in fixture.lines().filter(|line| line.starts_with("url\t")) {
        let fields = line.split('\t').collect::<Vec<_>>();
        match catalog.classify_link(catalog.index(), fields[1]) {
            HelpLink::External(url) => {
                assert_eq!(fields[4], "true");
                assert_eq!(url, fields[2]);
            }
            HelpLink::Internal(location) => {
                assert_eq!(fields[4], "false");
                assert_eq!(location.as_url(), fields[2]);
            }
            HelpLink::Unsupported(url) => panic!("unexpected unsupported URL {url}"),
        }
    }
    let mut session = HelpSession::new(catalog);
    assert!(matches!(
        session.follow_href("tips.html#one"),
        HelpNavigation::Changed(_)
    ));
    assert!(matches!(
        session.follow_href("tips.html#two"),
        HelpNavigation::Changed(_)
    ));
    assert_eq!(
        session.follow_href("tips.html#two"),
        HelpNavigation::Unchanged
    );
    assert!(matches!(session.go_back(), HelpNavigation::Changed(_)));
    let expected = fixture
        .lines()
        .find(|line| line.starts_with("anchor_history\t"))
        .unwrap()
        .split('\t')
        .collect::<Vec<_>>();
    let state = session.state();
    assert_eq!(state.history_len.to_string(), expected[1]);
    assert_eq!(state.current.as_url(), expected[3]);
    assert_eq!(state.can_go_back.to_string(), expected[6]);
    assert_eq!(state.can_go_forward.to_string(), expected[7]);
}

#[test]
fn adversarial_local_search_order_matches_original_controller() {
    let root = repository_root();
    let folder = root.join("rust/oracle/java/build/help-adversarial");
    let base_url = format!("{}/", java_file_url(&folder).unwrap().trim_end_matches('/'));
    let languages = include_str!("fixtures/java_help_locales.tsv")
        .lines()
        .map(|line| line.split('\t').nth(1).unwrap())
        .collect::<Vec<_>>();
    let mut entries = vec![
        (
            "package.properties".to_owned(),
            b"HelpController.helpIndex=index.html\n".to_vec(),
        ),
        (
            "index.html".to_owned(),
            b"<meta charset='UTF-8'><title>Index needle</title>\
              <a href='alpha.html#first'>A</a><a href='./beta.html'>B</a>\
              <a href='folder/../gamma.html'>G</a>\
              <a href='alpha.html#second'>duplicate</a>\
              <a href='beta.html?ignored=1'>query</a>\
              <a href='https://example.com/external.html'>external</a>"
                .to_vec(),
        ),
        (
            "alpha.html".to_owned(),
            b"<meta charset='UTF-8'><title>Alpha</title><p>needle</p>".to_vec(),
        ),
        (
            "beta.html".to_owned(),
            b"<meta charset='UTF-8'><title>Beta</title><p>needle</p>".to_vec(),
        ),
        (
            "gamma.html".to_owned(),
            b"<meta charset='UTF-8'><title>Gamma</title><p>needle</p>".to_vec(),
        ),
    ];
    for language in &languages {
        entries.push((
            format!("package_{language}.properties"),
            b"HelpController.helpIndex=index.html\n".to_vec(),
        ));
    }
    let source = ArchiveHelpSource::from_entries(entries, 32, 64 * 1024)
        .unwrap()
        .with_base_url(&base_url)
        .unwrap();
    let oracle = JdkHelpOracle::launch(&JdkHelpOracleConfig::bundled(&root)).unwrap();
    let source = Arc::new(source);
    let oracle = Arc::new(oracle);
    for language in languages {
        let catalog = HelpCatalog::new(source.clone(), language, HelpLimits::default())
            .unwrap()
            .with_jdk_oracle(oracle.clone());
        let actual = catalog.search("needle").unwrap();
        let expected = include_str!("fixtures/java_help_exact.tsv")
            .lines()
            .filter(|line| line.starts_with(&format!("adversarial_search\t{language}\t")))
            .map(|line| line.split('\t').collect::<Vec<_>>())
            .collect::<Vec<_>>();
        assert_eq!(actual.hits.len(), expected.len(), "{language}");
        for (actual, expected) in actual.hits.iter().zip(expected) {
            assert_eq!(actual.location.as_url(), expected[3], "{language}");
            assert_eq!(actual.title, expected[4], "{language}");
            assert_eq!(actual.relevance.to_string(), expected[5], "{language}");
        }
    }
}

#[test]
fn search_reproduces_java_single_whitespace_tokens_and_non_overlapping_scan() {
    let source = Arc::new(
        ArchiveHelpSource::from_entries(
            [
                (
                    "package.properties".to_owned(),
                    b"HelpController.helpIndex=resources/help/en/index.html\n".to_vec(),
                ),
                (
                    "resources/help/en/index.html".to_owned(),
                    b"<title>wallwall</title><a href='topic.html'>topic</a>".to_vec(),
                ),
                (
                    "resources/help/en/topic.html".to_owned(),
                    b"<title>topic</title><p>a b</p>".to_vec(),
                ),
            ],
            8,
            4_096,
        )
        .unwrap(),
    );
    let catalog = HelpCatalog::new(source, "en", HelpLimits::default()).unwrap();
    let adjacent = catalog.search("wall").unwrap();
    assert_eq!(adjacent.hits[0].relevance, 2);

    // Java String.split("\\s") retains the empty token between two spaces.
    // HelpReader then counts that empty token once per UTF-16 code unit.
    let repeated_space = catalog.search("a  b").unwrap();
    assert!(repeated_space.hits.iter().all(|hit| hit.relevance > 1));
}

#[test]
fn search_field_trimming_uses_java_string_trim_boundaries() {
    assert_eq!(java_trim(" \tquery\r\n"), "query");
    assert_eq!(java_trim("\u{a0}query\u{a0}"), "\u{a0}query\u{a0}");
}

#[test]
fn zip_bundle_resources_and_limits_are_fail_closed() {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default();
        let prefix = "com/eteks/sweethome3d/viewcontroller/";
        for (path, bytes) in [
            (
                "package.properties",
                b"HelpController.helpIndex=resources/help/en/index.html\n".as_slice(),
            ),
            (
                "resources/help/en/index.html",
                b"<meta charset=utf-8><title>ZIP help</title>".as_slice(),
            ),
        ] {
            writer
                .start_file(format!("{prefix}{path}"), options)
                .unwrap();
            writer.write_all(bytes).unwrap();
        }

        writer.finish().unwrap();
    }
    let source = ArchiveHelpSource::from_zip(
        Cursor::new(cursor.into_inner()),
        "com/eteks/sweethome3d/viewcontroller",
        8,
        8 * 1024,
    )
    .unwrap();
    let catalog = HelpCatalog::new(Arc::new(source), "en", HelpLimits::default()).unwrap();
    assert_eq!(
        catalog.load_page(catalog.index()).unwrap().title,
        "ZIP help"
    );

    let oversized = ArchiveHelpSource::from_entries([("large.bin".to_owned(), vec![0; 32])], 1, 16);
    assert!(matches!(oversized, Err(HelpError::Limit("archive bytes"))));
    assert!(matches!(
        ArchiveHelpSource::from_entries([("../escape".to_owned(), Vec::new())], 1, 1),
        Err(HelpError::InvalidPath(_))
    ));

    let link_limited = HelpLimits {
        max_links_per_page: 2,
        ..HelpLimits::default()
    };
    let catalog = HelpCatalog::new(synthetic_source(), "en", link_limited).unwrap();
    assert!(matches!(
        catalog.load_page(catalog.index()),
        Err(HelpError::Limit("page links"))
    ));
}

#[test]
fn plugin_layers_pin_relative_pages_to_the_winning_classloader() {
    let bundled = ArchiveHelpSource::from_entries(
        [
            (
                "package.properties".to_owned(),
                b"HelpController.helpIndex=resources/help/en/index.html\n\
                  HelpController.helpTitle=Bundled\n"
                    .to_vec(),
            ),
            (
                "resources/help/en/index.html".to_owned(),
                b"<title>Bundled index</title>".to_vec(),
            ),
            (
                "resources/help/fr/topic.html".to_owned(),
                b"<title>Bundled topic must not leak</title>".to_vec(),
            ),
        ],
        8,
        8 * 1024,
    )
    .unwrap()
    .with_base_url("jar:file:/bundled.jar!/com/eteks/sweethome3d/viewcontroller/")
    .unwrap();
    let plugin = ArchiveHelpSource::from_entries(
        [
            (
                "package_fr.properties".to_owned(),
                b"HelpController.helpIndex=jar:file:/language-plugin.sh3l!/com/eteks/sweethome3d/viewcontroller/resources/help/fr/index.html\n\
                  HelpController.helpTitle=Aide greffon\n".to_vec(),
            ),
            (
                "resources/help/fr/index.html".to_owned(),
                b"<title>Plugin index</title><a href='topic.html'>Missing plugin topic</a>"
                    .to_vec(),
            ),
        ],
        8,
        8 * 1024,
    )
    .unwrap()
    .with_base_url("jar:file:/language-plugin.sh3l!/com/eteks/sweethome3d/viewcontroller/")
    .unwrap();
    let source = LayeredHelpSource::new(vec![Arc::new(plugin), Arc::new(bundled)]).unwrap();
    let catalog = HelpCatalog::new(Arc::new(source), "fr", HelpLimits::default()).unwrap();
    assert_eq!(catalog.strings().help_title, "Aide greffon");
    let page = catalog.load_page(catalog.index()).unwrap();
    assert_eq!(page.title, "Plugin index");
    let HelpLink::Internal(HelpLocation::Url { url }) = &page.links[0].target else {
        panic!("plugin-relative URL wasn't preserved");
    };
    assert!(url.starts_with("jar:file:/language-plugin.sh3l!/"));
    assert!(matches!(
        catalog.load_page(&HelpLocation::Url { url: url.clone() }),
        Err(HelpError::UnsupportedPageUrl(_))
    ));
}

#[test]
fn bounded_allowlisted_network_css_and_images_are_loaded() {
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let server_stop = Arc::clone(&stop);
    let server = thread::spawn(move || {
        while !server_stop.load(Ordering::Relaxed) {
            let (mut stream, _) = match listener.accept() {
                Ok(connection) => connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(error) => panic!("network fixture failed: {error}"),
            };
            let mut request = [0_u8; 1024];
            let size = std::io::Read::read(&mut stream, &mut request).unwrap();
            let request = String::from_utf8_lossy(&request[..size]);
            let (content_type, body) = if request.contains("GET /help.css ") {
                ("text/css", b"body { color: #123456; }".as_slice())
            } else {
                ("image/gif", b"GIF89a".as_slice())
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(body).unwrap();
        }
    });
    let origin = format!("http://{address}");
    let network = NetworkHelpSource::new(
        &format!("{origin}/"),
        [origin.clone()],
        NetworkHelpLimits {
            allow_private_hosts: true,
            ..NetworkHelpLimits::default()
        },
    )
    .unwrap();
    let archive = ArchiveHelpSource::from_entries(
        [
            (
                "package.properties".to_owned(),
                b"HelpController.helpIndex=resources/help/en/index.html\n".to_vec(),
            ),
            (
                "resources/help/en/index.html".to_owned(),
                format!(
                    "<title>Network assets</title><link rel='stylesheet' href='{origin}/help.css'>\
                     <img src='{origin}/image.gif' alt='Remote image'>"
                )
                .into_bytes(),
            ),
        ],
        4,
        8 * 1024,
    )
    .unwrap()
    .with_base_url("file:/controlled-help/")
    .unwrap();
    let source = LayeredHelpSource::new(vec![Arc::new(archive), Arc::new(network)]).unwrap();
    let catalog = HelpCatalog::new(Arc::new(source), "en", HelpLimits::default()).unwrap();
    let page = catalog.load_page(catalog.index()).unwrap();
    assert_eq!(page.assets.len(), 2);
    assert_eq!(page.assets[0].bytes, b"body { color: #123456; }");
    assert_eq!(page.assets[1].bytes, b"GIF89a");
    stop.store(true, Ordering::Relaxed);
    server.join().unwrap();
}

#[test]
fn network_help_rejects_private_dns_answers_before_connecting() {
    let network = NetworkHelpSource::new(
        "http://localhost:9/",
        [],
        NetworkHelpLimits {
            connect_timeout: Duration::from_millis(100),
            read_timeout: Duration::from_millis(100),
            allow_private_hosts: false,
        },
    )
    .unwrap();
    let error = network.read("index.html", 1024).unwrap_err();
    assert!(
        matches!(error, HelpError::Network { ref message, .. } if message.contains("private help network address rejected")),
        "{error}"
    );
}

#[test]
fn r9047_controller_and_pane_sources_are_pinned() {
    let root = java_viewcontroller_root();
    let controller = fs::read(root.join("HelpController.java")).unwrap();
    assert!(contains(
        &controller,
        b"private static final String SEARCH_RESULT_PROTOCOL = \"search\""
    ));
    assert!(contains(
        &controller,
        b"protocol.equals(\"http\") || protocol.equals(\"https\")"
    ));
    assert!(contains(
        &controller,
        b"setHelpPage(this.history.get(--this.historyIndex))"
    ));
    assert!(contains(
        &controller,
        b"document2.getRelevance() - document1.getRelevance()"
    ));
    assert!(contains(&controller, b"if (this.inTitle)"));
    assert!(contains(&controller, b"relevance++"));
    assert!(contains(&controller, b"resources/help/en/index.html"));

    let pane = fs::read(root.join("../swing/HelpPane.java")).unwrap();
    assert!(contains(&pane, b"controller.showPage(ev.getURL())"));
    assert!(contains(
        &pane,
        b"controller.setHighlightedText(searchTextField.getText())"
    ));
    assert!(contains(
        &pane,
        b"SwingTools.showDocumentInBrowser(controller.getBrowserPage())"
    ));
    let view = fs::read(root.join("HelpView.java")).unwrap();
    assert!(contains(&view, b"public abstract void displayView()"));
}

fn contains(source: &[u8], needle: &[u8]) -> bool {
    source.windows(needle.len()).any(|window| window == needle)
}
