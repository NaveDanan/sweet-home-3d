use sh3d_app::{
    materials::{self, MaterialLibrary},
    materials_ui::MaterialsPanel,
};
use sh3d_core::{
    ContentProperty,
    finishes::{self, Finish, FinishMaps, Surface, SurfaceTarget},
};
use sh3d_scene::{
    SceneGraph, Sh3dArchiveModelResolver, SurfaceTextureOptions, project_surface_textures,
};
use std::io::{Cursor, Read, Write};

fn maps(dir: &std::path::Path) -> FinishMaps {
    let mut maps = FinishMaps::new();
    for (name, color) in [
        ("base", [150, 90, 50, 255]),
        ("normal", [128, 180, 240, 255]),
        ("roughness", [170, 170, 170, 255]),
        ("metallic", [0, 0, 0, 255]),
        ("ao", [230, 230, 230, 255]),
        ("height", [128, 128, 128, 255]),
    ] {
        let p = dir.join(format!("{name}.png"));
        image::RgbaImage::from_pixel(4, 4, image::Rgba(color))
            .save(&p)
            .unwrap();
        maps.insert(
            name.into(),
            ContentProperty(p.to_string_lossy().into_owned()),
        );
    }
    maps
}
fn targets() -> Vec<SurfaceTarget> {
    vec![
        SurfaceTarget {
            id: "wall-north".into(),
            surface: Surface::WallLeft,
        },
        SurfaceTarget {
            id: "room-west".into(),
            surface: Surface::Floor,
        },
    ]
}
fn finish() -> Finish {
    Finish {
        id: "test-brick".into(),
        name: "Brick".into(),
        size_cm: [120.0, 80.0],
        rotation_degrees: 30.0,
        offset_cm: [12.0, 8.0],
        tint: [0.8, 0.9, 1.0],
        glossiness: 0.3,
        relief: 1.5,
        mesh_depth_cm: 1.5,
        ..Default::default()
    }
}
#[test]
fn surface_preview_cancel_and_one_step_undo_redo() {
    let dir = tempfile::tempdir().unwrap();
    let maps = maps(dir.path());
    let mut home = sh3d_viewport_fixture::representative_home();
    let original = home.clone();
    let mut panel = MaterialsPanel::default();
    let mut history = sh3d_undo::ContextUndoHistory::new();
    panel
        .preview_on(&mut home, targets(), &finish(), &maps)
        .unwrap();
    assert!(home.walls[0].left_side_texture.is_some());
    assert_eq!(
        home.walls[0].right_side_texture,
        original.walls[0].right_side_texture
    );
    home.walls[0].x_start += 3.0;
    assert!(panel.cancel(&mut home));
    assert_eq!(home.walls[0].x_start, 3.0);
    assert_eq!(
        home.walls[0].left_side_texture,
        original.walls[0].left_side_texture
    );
    panel
        .preview_on(&mut home, targets(), &finish(), &maps)
        .unwrap();
    assert!(panel.commit(&home, &mut history));
    assert_eq!(history.past_len(), 1);
    let applied = home.clone();
    history.undo(&mut home).unwrap();
    assert!(home.walls[0].left_side_texture.is_none());
    assert_eq!(home.walls[0].x_start, 3.0);
    history.redo(&mut home).unwrap();
    assert_eq!(home.walls[0], applied.walls[0]);
    assert_eq!(home.rooms[0], applied.rooms[0]);
}

#[test]
fn portable_archive_embeds_pbr_and_java_fallback_then_renders_offline() {
    let dir = tempfile::tempdir().unwrap();
    let maps = maps(dir.path());
    let mut home = sh3d_viewport_fixture::representative_home();
    home.furniture
        .retain(|p| matches!(p.kind, sh3d_core::FurnitureKind::Piece));
    finishes::apply(&mut home, &targets(), &finish(), &maps).unwrap();
    let sources = maps
        .values()
        .map(|p| (p.0.clone(), sh3d_content::ContentRef::file(&p.0)))
        .collect();
    let options = sh3d_io::Sh3dWriteOptions {
        content: sh3d_io::Sh3dContentMode::IncludeAllContent(sources),
        ..Default::default()
    };
    let bytes = sh3d_io::write_sh3d(Cursor::new(Vec::new()), &home, &options)
        .unwrap()
        .into_inner();
    let path = dir.path().join("home.sh3d");
    std::fs::write(&path, &bytes).unwrap();
    let loaded = sh3d_io::read_home(Cursor::new(&bytes)).unwrap().home;
    assert_eq!(loaded.version, home.version);
    assert_eq!(
        finishes::read(&loaded.walls[0], Surface::WallLeft)
            .unwrap()
            .0,
        finish()
    );
    assert_eq!(
        loaded.walls[0].left_side_texture.as_ref().unwrap().width,
        120.0
    );
    // Force the Java Object Serialization entry through the current reader.
    let mut input = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut binary = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..input.len() {
        let mut e = input.by_index(i).unwrap();
        if e.name() == "Home.xml" {
            continue;
        }
        let mut b = vec![];
        e.read_to_end(&mut b).unwrap();
        binary
            .start_file(e.name(), zip::write::SimpleFileOptions::default())
            .unwrap();
        binary.write_all(&b).unwrap();
    }
    let binary_home = sh3d_io::read_home(Cursor::new(binary.finish().unwrap().into_inner()))
        .unwrap()
        .home;
    assert_eq!(
        finishes::read(&binary_home.walls[0], Surface::WallLeft)
            .unwrap()
            .0,
        finish()
    );
    assert!(binary_home.walls[0].left_side_texture.is_some());
    let graph = SceneGraph::from_home(&home);
    let before = project_surface_textures(
        &home,
        &graph,
        &Sh3dArchiveModelResolver::external(),
        &SurfaceTextureOptions::default(),
    );
    for p in maps.values() {
        std::fs::remove_file(&p.0).unwrap();
    }
    let after = project_surface_textures(
        &loaded,
        &SceneGraph::from_home(&loaded),
        &Sh3dArchiveModelResolver::new(&path),
        &SurfaceTextureOptions::default(),
    );
    assert!(after.issues.is_empty(), "{:?}", after.issues);
    assert_eq!(
        before.textures.iter().map(|t| &t.rgba).collect::<Vec<_>>(),
        after.textures.iter().map(|t| &t.rgba).collect::<Vec<_>>()
    );
    assert_eq!(before.bindings, after.bindings);
    let raster = sh3d_render::RasterScene::from_scene_with_surface_textures(
        &SceneGraph::from_home(&loaded),
        &Default::default(),
        &after,
    );
    let before_raster = sh3d_render::RasterScene::from_scene_with_surface_textures(
        &graph,
        &Default::default(),
        &before,
    );
    assert_eq!(raster.triangles, before_raster.triangles);
    let plain = sh3d_render::RasterScene::from_scene(&graph, &Default::default());
    assert!(raster.triangles.len() > plain.triangles.len() + 100);
    assert!(
        raster
            .material_bindings
            .iter()
            .any(|m| m.normal_texture_index.is_some() && m.roughness_texture_index.is_some())
    );
}
#[test]
fn absent_maps_use_defaults_and_invalid_batch_does_not_mutate() {
    let dir = tempfile::tempdir().unwrap();
    let mut maps = maps(dir.path());
    maps.retain(|k, _| k == "base");
    let mut home = sh3d_viewport_fixture::representative_home();
    let mut f = finish();
    f.relief = 0.0;
    finishes::apply(&mut home, &targets(), &f, &maps).unwrap();
    let graph = SceneGraph::from_home(&home);
    let surfaces = project_surface_textures(
        &home,
        &graph,
        &Sh3dArchiveModelResolver::external(),
        &Default::default(),
    );
    assert!(
        surfaces
            .finishes
            .iter()
            .all(|f| f.normal.is_none() && f.roughness.is_none())
    );
    // Older paint editors preserve unknown custom properties. Replacing their
    // base texture must stop the old PBR maps and tint from overriding the paint.
    let mut repainted = home.clone();
    repainted.walls[0].left_side_texture = None;
    let repainted_surfaces = project_surface_textures(
        &repainted,
        &SceneGraph::from_home(&repainted),
        &Sh3dArchiveModelResolver::external(),
        &Default::default(),
    );
    assert!(
        repainted_surfaces
            .finishes
            .iter()
            .all(|f| f.source_id != repainted.walls[0].id)
    );
    let before = home.clone();
    let mut bad = targets();
    bad.push(SurfaceTarget {
        id: "deleted".into(),
        surface: Surface::Floor,
    });
    assert!(finishes::apply(&mut home, &bad, &f, &maps).is_err());
    assert_eq!(home, before);
    f.size_cm[0] = f32::NAN;
    assert!(finishes::apply(&mut home, &targets(), &f, &maps).is_err());
    assert_eq!(home, before);
}
#[test]
fn ambient_pack_import_maps_convention_cache_and_corruption() {
    let dir = tempfile::tempdir().unwrap();
    let paths = maps(dir.path());
    let pack = dir.path().join("Brick001_1K.zip");
    let mut archive = zip::ZipWriter::new(std::fs::File::create(&pack).unwrap());
    for (key, name) in [
        ("base", "Brick001_1K_Color.png"),
        ("normal", "Brick001_1K_NormalDX.png"),
        ("roughness", "Brick001_1K_Roughness.png"),
    ] {
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        archive
            .write_all(&std::fs::read(&paths[key].0).unwrap())
            .unwrap();
    }
    archive.finish().unwrap();
    let cache = dir.path().join("cache");
    let c = materials::import_ambient(&cache, &pack).unwrap();
    assert!(c.valid());
    assert_eq!(
        image::open(&c.maps["normal"])
            .unwrap()
            .into_rgba8()
            .get_pixel(0, 0)[1],
        75
    );
    let library = MaterialLibrary::new(cache.clone());
    assert!(library.ready.contains_key("ambient-Brick001:import"));
    drop(library);
    std::fs::write(&c.maps["normal"], b"truncated").unwrap();
    assert!(!c.valid());
    let library = MaterialLibrary::new(cache);
    assert!(library.ready.is_empty());
}
#[test]
fn polyhaven_schema_current_and_legacy_and_missing_base() {
    let current = serde_json::json!({"wood_floor":{"name":"Wood floor","category":"Wood/Flooring","dimensions":[2000,1000],"thumbnail_url":"https://example.com/t.webp"}});
    let rows = materials::parse_catalog(&current);
    assert_eq!(rows[0].dimensions_cm, Some([200.0, 100.0]));
    assert_eq!(rows[0].category, "Wood");
    let files = serde_json::json!({"Diffuse":{"1k":{"png":{"url":"https://example.com/base.png","size":8}}},"nor_gl":{"1k":{"png":{"url":"https://example.com/normal.png"}}},"Rough":{"1k":{"jpg":{"url":"https://example.com/rough.jpg"}}}});
    assert_eq!(materials::parse_files(&files, "1k").unwrap().len(), 3);
    assert!(materials::parse_files(&files, "4k").is_err());
    assert!(materials::parse_files(&serde_json::json!({}), "1k").is_err());
}

#[test]
#[ignore = "uses the live Poly Haven API and downloads real 1K maps"]
fn live_polyhaven_brick_wood_offline_cache() {
    let root = std::env::var_os("SH3D_MATERIAL_VERIFICATION_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| materials::cache_dir().join("verification"));
    let mut library = MaterialLibrary::new(root.clone());
    library.refresh();
    wait(&mut library, |l| !l.catalog_loading);
    assert!(
        library.catalog_error.is_none(),
        "{:?}",
        library.catalog_error
    );
    for id in ["brick_wall_001", "wood_floor"] {
        let record = library.records.iter().find(|r| r.id == id).unwrap().clone();
        library.request_thumbnail(&record);
        wait(&mut library, |l| {
            l.thumbnails.contains_key(id) || l.failures.contains_key(&format!("thumb:{id}"))
        });
        assert!(
            library.thumbnails.contains_key(id),
            "{:?}",
            library.failures
        );
        library.request(&record, "1k");
        wait(&mut library, |l| {
            l.ready.contains_key(&format!("{id}:1k"))
                || l.failures.contains_key(&format!("{id}:1k"))
        });
        assert!(library.failures.is_empty(), "{:?}", library.failures);
        assert!(library.ready[&format!("{id}:1k")].valid());
    }
    drop(library);
    let mut offline = MaterialLibrary::new(root);
    for id in ["brick_wall_001", "wood_floor"] {
        let c = &offline.ready[&format!("{id}:1k")];
        assert!(c.content_maps().contains_key("normal"));
        assert!(c.content_maps().contains_key("roughness"));
        let record = c.record.clone();
        offline.request_thumbnail(&record);
        assert!(offline.thumbnails.contains_key(id));
    }
}
fn wait(library: &mut MaterialLibrary, done: impl Fn(&MaterialLibrary) -> bool) {
    let start = std::time::Instant::now();
    loop {
        library.poll();
        if done(library) {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 120,
            "material transfer timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
