use sh3d_content::{
    ContentDigestEntry, ContentDigestManifest, ContentReadLimits, ContentRef, ContentScope,
    DigestValidationStatus, HomeContentContext, LookupStatus, Sha1Digest, content_equal,
    deduplicate,
};
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_INDEX: AtomicU64 = AtomicU64::new(0);

fn repository_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn fixture(name: &str) -> PathBuf {
    repository_root().join(format!(
        "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/{name}"
    ))
}

fn temp_directory() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "sh3d-content-{}-{}",
        std::process::id(),
        TEMP_INDEX.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn single_file_open_size_sha1_and_source_identity_are_exact() {
    let directory = temp_directory();
    let path = directory.join("three bytes.bin");
    fs::write(&path, b"abc").unwrap();

    let content = ContentRef::file(&path);
    assert_eq!(content.read_bytes().unwrap(), b"abc");
    assert_eq!(content.size().unwrap(), 3);
    assert_eq!(
        content.sha1().unwrap().to_base64(),
        "qZk+NkcGgWq6PiVxeFDCbJzQ2J0="
    );

    let file_url = url::Url::from_file_path(&path).unwrap();
    let url_content = ContentRef::url(file_url);
    assert_eq!(url_content.read_bytes().unwrap(), b"abc");
    assert_ne!(content.source_identity(), url_content.source_identity());
    assert!(content_equal(&content, &url_content));

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn multipart_file_hash_omits_license_but_size_includes_it() {
    let directory = temp_directory();
    let model = directory.join("model.obj");
    fs::write(&model, b"model-bytes").unwrap();
    fs::write(directory.join("LICENSE.TXT"), b"license-is-not-hashed").unwrap();

    let content = ContentRef::multipart_file(&model);
    assert_eq!(content.size().unwrap(), 11 + 21);
    assert_eq!(
        content.sha1().unwrap(),
        Sha1Digest::of_reader(Cursor::new(b"model-bytes")).unwrap()
    );

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn holes_and_home1_match_the_official_java_multipart_oracle() {
    let holes = fixture("holes.sh3d");
    let simple = ContentRef::simple_zip_entry(&holes, "1/box_invisible.obj");
    assert_eq!(simple.size().unwrap(), 898);
    assert_eq!(
        simple.sha1().unwrap().to_base64(),
        "hnzuzNX2dJT+Y3crHaWvcRGQ2Q4="
    );

    let whole_archive = ContentRef::archive_entry(&holes, "1/box_invisible.obj");
    assert_eq!(whole_archive.size().unwrap(), 11397);
    assert_eq!(
        whole_archive.sha1().unwrap().to_base64(),
        "/H3cBOZJkCEh3Et1xpuf6tvdyD0="
    );

    let first = ContentRef::home_entry(&holes, "1/box_invisible.obj");
    let duplicate = ContentRef::home_entry(&holes, "3/box_invisible.obj");
    assert_eq!(first.size().unwrap(), 1102);
    assert_eq!(
        first.sha1().unwrap().to_base64(),
        "RhHLzx9+1u/LgayCpe0XaV9nPQE="
    );
    assert!(content_equal(&first, &duplicate));

    let resource = ContentRef::multipart_zip_entry(&holes, "1/box_invisible.obj");
    assert_eq!(resource.size().unwrap(), 1102);
    assert_eq!(resource.sha1().unwrap(), first.sha1().unwrap());

    let home1 = ContentRef::home_entry(fixture("home1.sh3d"), "9/texturableBox.obj");
    assert_eq!(home1.size().unwrap(), 1661);
    assert_eq!(
        home1.sha1().unwrap().to_base64(),
        "YjBK0uVc0/b1Owj6QazWSevQ3NQ="
    );
}

#[test]
fn source_scope_and_digest_deduplication_are_explicit_and_deterministic() {
    let holes = fixture("holes.sh3d");
    let single = ContentRef::simple_zip_entry(&holes, "1/box_invisible.obj");
    let multipart = ContentRef::home_entry(&holes, "1/box_invisible.obj");
    assert!(single.same_source(&multipart));
    assert_ne!(single, multipart);
    assert_eq!(single.scope(), ContentScope::Single);

    let groups = deduplicate([
        ContentRef::home_entry(&holes, "1/box_invisible.obj"),
        ContentRef::home_entry(&holes, "3/box_invisible.obj"),
        ContentRef::simple_zip_entry(&holes, "0"),
    ])
    .unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(
        groups[0].canonical,
        ContentRef::home_entry(&holes, "1/box_invisible.obj")
    );
    assert_eq!(groups[0].duplicates.len(), 1);
}

#[test]
fn content_digests_v1_parser_validates_shape() {
    let manifest = ContentDigestManifest::parse(Cursor::new(
        b"ContentDigests-Version: 1.0\n\nName: item\nSHA-1-Digest: qZk+NkcGgWq6PiVxeFDCbJzQ2J0=\n",
    ))
    .unwrap();
    assert_eq!(manifest.version, "1.0");
    assert_eq!(manifest.entries.len(), 1);
    assert_eq!(
        manifest.digest_for("item").unwrap().to_base64(),
        "qZk+NkcGgWq6PiVxeFDCbJzQ2J0="
    );

    assert!(ContentDigestManifest::parse(Cursor::new(b"ContentDigests-Version: 2\n")).is_err());
    assert!(
        ContentDigestManifest::parse(Cursor::new(
            b"ContentDigests-Version: 1\nSHA-1-Digest: qZk+NkcGgWq6PiVxeFDCbJzQ2J0=\n"
        ))
        .is_err()
    );
    assert!(
        ContentDigestManifest::parse(Cursor::new(
            b"ContentDigests-Version: 1\nName: x\nSHA-1-Digest: YQ==\n"
        ))
        .is_err()
    );
}

#[test]
fn manifest_validation_distinguishes_mismatch_and_missing_content() {
    let archive = fixture("holes.sh3d");
    let zero = Sha1Digest::from_bytes([0; 20]);
    let manifest = ContentDigestManifest {
        version: "1.0".to_owned(),
        entries: vec![
            ContentDigestEntry {
                name: "0".to_owned(),
                digest: zero,
            },
            ContentDigestEntry {
                name: "missing".to_owned(),
                digest: zero,
            },
        ],
    };
    let validation = manifest.validate_archive(archive);
    assert!(matches!(
        validation.entries[0].status,
        DigestValidationStatus::Mismatch { .. }
    ));
    assert_eq!(
        validation.entries[1].status,
        DigestValidationStatus::Missing
    );
}

#[test]
fn home_content_context_deduplicates_first_valid_home_source() {
    let holes = fixture("holes.sh3d");
    let mut context = HomeContentContext::open(&holes).unwrap();
    assert!(context.manifest().is_none());
    let first = context.lookup_content("1/box_invisible.obj");
    let second = context.lookup_content("3/box_invisible.obj");
    assert_eq!(first.status, LookupStatus::Valid);
    assert_eq!(second.status, LookupStatus::Deduplicated);
    assert_eq!(second.resolved, first.requested);
    assert!(!context.contains_checked_contents());
    assert!(!context.contains_invalid_contents());
}

#[test]
fn real_home_content_digests_validate_when_fixture_is_available() {
    let archive = PathBuf::from(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !archive.exists() {
        return;
    }
    let manifest = ContentDigestManifest::from_archive(&archive)
        .unwrap()
        .expect("real home should contain ContentDigests");
    // The fixture is a user-edited home: validate its digests instead of
    // pinning the entry count or a particular digest.
    assert!(!manifest.entries.is_empty());
    let validation = manifest.validate_archive(&archive);
    assert!(
        validation.is_valid(),
        "invalid entries: {:?}",
        validation.invalid_entries().collect::<Vec<_>>()
    );
}

#[test]
fn jar_file_url_decodes_entry_name_for_zip_lookup() {
    let archive = fixture("holes.sh3d");
    let archive_url = url::Url::from_file_path(&archive).unwrap();
    let parsed = ContentRef::parse_url(&format!(
        "jar:{}!/1/box_invisible.obj",
        archive_url.as_str()
    ))
    .unwrap();
    assert_eq!(parsed.read_bytes().unwrap()[..2], [b'#', b' ']);
    assert_eq!(parsed.scope(), ContentScope::Single);
}

#[test]
fn selected_and_multipart_reads_fail_before_configured_limits() {
    let archive = fixture("holes.sh3d");
    let selected = ContentRef::simple_zip_entry(&archive, "1/box_invisible.obj");
    assert!(selected.read_bytes_bounded(1).is_err());

    let multipart = ContentRef::home_entry(&archive, "1/box_invisible.obj");
    assert!(
        multipart
            .embedded_content_bounded(ContentReadLimits {
                max_entries: 1,
                max_entry_bytes: 1,
                max_total_bytes: 1,
            })
            .is_err()
    );
}

#[test]
fn jar_entry_url_round_trips_canonical_paths_and_awkward_names() {
    let directory = temp_directory();
    // `fs::canonicalize` yields a Windows verbatim `\\?\` prefix, which a
    // hand-built `file:///{path}` string turns into an unparseable URL.
    let archive_path = directory.join("bed library #1.sh3f");
    let mut archive = zip::ZipWriter::new(fs::File::create(&archive_path).unwrap());
    let options: zip::write::FileOptions<'_, ()> =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
    archive
        .start_file("1/beige bed #2/bed.obj", options)
        .unwrap();
    std::io::Write::write_all(&mut archive, b"# bed").unwrap();
    archive
        .start_file("1/beige bed #2/bed.mtl", options)
        .unwrap();
    std::io::Write::write_all(&mut archive, b"newmtl bed").unwrap();
    archive.finish().unwrap();
    let canonical = fs::canonicalize(&archive_path).unwrap();

    let locator = sh3d_content::jar_entry_url(&canonical, "1/beige bed #2/bed.obj").unwrap();
    assert!(!locator.contains('#'), "{locator} must not open a fragment");
    let parsed = ContentRef::parse_url(&locator).unwrap();
    assert_eq!(parsed.read_bytes().unwrap(), b"# bed");
    match parsed.locator() {
        sh3d_content::ContentLocator::ZipEntry { entry, .. } => {
            assert_eq!(entry, "1/beige bed #2/bed.obj");
        }
        other => panic!("unexpected locator {other:?}"),
    }

    fs::remove_dir_all(directory).unwrap();
}
