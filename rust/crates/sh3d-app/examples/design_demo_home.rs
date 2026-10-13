//! Build the separate, portable reference Home Model using real reusable meshes.
//! cargo run -p sh3d-app --example design_demo_home -- <fresh output directory> [--landscape-plan <json>]
use sh3d_core::{ContentProperty, HomePieceOfFurniture, FurnitureKind, LightData, LightSource};
use sh3d_core::finishes::{self, Finish, Surface, SurfaceTarget, TileJointGrout, TileJoints};
use sh3d_viewport_fixture::design_demo::{self, DesignDemoOptions, DiningOption};
use std::{collections::BTreeMap, fs, io::Write, path::{Path, PathBuf}};

fn bundle_models(models: &Path, destination: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() { collect(&entry.path(), files)?; }
            else if entry.file_type()?.is_file() { files.push(entry.path()); }
        }
        Ok(())
    }
    let mut files = Vec::new();
    collect(models, &mut files)?;
    files.sort();
    let asset_root = models.parent().ok_or("model directory has no parent")?;
    let mut archive = zip::ZipWriter::new(fs::File::create(destination)?);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for path in files {
        let name = path.strip_prefix(asset_root)?.to_string_lossy().replace('\\', "/");
        archive.start_file(name, options)?;
        archive.write_all(&fs::read(path)?)?;
    }
    archive.finish()?;
    Ok(())
}

fn model_for_role(role: &str) -> Option<&'static str> {
    Some(match role {
        "marble-waterfall-island" => "marble_island",
        "round-marble-dining-table" => "round_dining_table",
        "cream-sculptural-dining-chair" => "dining_chair",
        "tan-leather-island-stool" => "counter_stool",
        "loop-chain-chandelier" => "necklace_chandelier",
        "round-crystal-chandelier" => "crystal_chandelier",
        "oak-marble-display-wall" => "dining_storage",
        "bronze-glass-wine-display" => "wine_partition",
        "oak-dining-wall-panelling" | "oak-wall-panelling" => "wall_panelling",
        "oak-upper-wall-panelling" => "wall_panelling_upper",
        "louvered-oak-wall-sconce" | "louver-wall-sconce" => "louver_sconce",
        "full-height-pleated-curtain" | "pleated-curtain" | "sheer-pleated-curtain" => "curtain",
        "framed-opening" => "framed_opening",
        "curved-cream-sectional-sofa" | "cream-chaise-longue" => "curved_modular_sofa",
        "cream-lounge-chair" | "cream-study-lounge-chair" => "dining_chair",
        "low-marble-coffee-table" => "sculptural_coffee_table",
        "oval-cream-ottoman" => "round_ottoman",
        "marble-media-wall-fireplace" | "illuminated-display-cabinet" => "media_bookshelf",
        "bronze-oak-marble-bookcase" => "study_back_wall",
        "cream-upholstered-king-bed" => "upholstered_bed",
        "tufted-bed-bench" => "bedroom_bench",
        "oak-bedside-cabinet" => "bedside_cabinet",
        "opal-bedside-table-lamp" => "bedside_table_lamp",
        "bedside-flower-arrangement" => "bedside_flower_arrangement",
        "padded-bedside-wing" => "bedside_upholstered_wing",
        "pivoting-bedside-reading-sconce" => "bedside_reading_sconce",
        "slim-bedside-pendant-pair" => "bedroom_pendant",
        "linen-bedroom-wall-and-beam" => "bedroom_linen_wall",
        "linen-flush-sliding-door" => "bedroom_linen_sliding_door",
        "oak-bedroom-return-north" => "bedroom_oak_return_north",
        "oak-bedroom-return-south" => "bedroom_oak_return_south",
        "tan-pleated-curtain" => "curtain_tan_opaque",
        "bedroom-white-sheer-curtain" => "curtain_white_sheer",
        "rounded-marble-office-desk" => "writing_desk",
        "cream-office-chair" => "office_chair",
        "rounded-ivory-wardrobe-island" => "closet_island",
        "bronze-glass-wardrobe" => "glass_wardrobe",
        "freestanding-oval-bathtub" => "freestanding_bath",
        "floating-double-marble-vanity" => "bathroom_vanity",
        "pool-chaise-longue" => "pool_chaise",
        "cantilever-pool-umbrella" => "courtyard_umbrella",
        "ivory-closet-dressing-table" | "oak-foyer-console" => "dressing_console",
        "pool-water-surface" => "pool_water_surface",
        "ivory-black-pattern-rug" => "ivory_black_rug",
        "warm-ivory-bedroom-rug" => "ivory_rug",
        "gray-woven-study-rug" => "gray_rug",
        "black-arc-crystal-chandelier" => "black_arc_chandelier",
        "games-table" => "games_table",
        "veined-marble-wall-panel" => "marble_wall_panel",
        "kitchen-base-cabinets" => "kitchen_base_cabinets",
        "white-marble-barbecue-island" => "bbq_island",
        "stainless-barbecue-grill" => "bbq_grill",
        "slatted-timber-canopy" => "reference_courtyard_canopy",
        "courtyard-north-wall" => "courtyard_north_wall",
        "cream-woven-headboard-panels" => "woven_headboard",
        "bedroom-marble-media-wall" => "bedroom_media_wall",
        "ivory-textured-wardrobe" => "ivory_wardrobe",
        "lit-bronze-framed-vanity-mirror" => "vanity_mirror",
        "wall-mounted-toilet" => "wall_toilet",
        "clear-glass-shower-screen" => "glass_shower_screen",
        "reference_terrace_guard_south" => "reference_terrace_guard_south",
        "reference_terrace_guard_west" => "reference_terrace_guard_west",
        "reference_terrace_guard_east" => "reference_terrace_guard_east",
        "reference_study_terrace_planter" => "reference_study_terrace_planter",
        _ => return None,
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 1 && (args.len() != 3 || args[1] != "--landscape-plan") {
        return Err("usage: design_demo_home <fresh output directory> [--landscape-plan <json>]".into());
    }
    let output = PathBuf::from(&args[0]);
    let landscape = if args.len() == 3 { Some(fs::read_to_string(&args[2])?) } else { None };
    fs::create_dir(&output)?;
    let models = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/design-demo/models").canonicalize()?;
    // File multipart scope deliberately contains direct siblings, like Java's
    // ResourceURLContent. ZIP home-directory scope also preserves texture
    // subdirectories required by portable OBJ/MTL resources.
    let model_bundle = output.join("reference-models.zip");
    bundle_models(&models, &model_bundle)?;
    let mut dimensions = serde_json::from_slice::<serde_json::Value>(&fs::read(models.parent().unwrap().join("asset-stats.json"))?)?;
    let other_dimensions = serde_json::from_slice::<serde_json::Value>(&fs::read(models.parent().unwrap().join("other-asset-stats.json"))?)?;
    dimensions.as_object_mut().unwrap().extend(other_dimensions.as_object().unwrap().clone());
    let detail_dimensions = serde_json::from_slice::<serde_json::Value>(&fs::read(models.parent().unwrap().join("detail-asset-stats.json"))?)?;
    dimensions.as_object_mut().unwrap().extend(detail_dimensions.as_object().unwrap().clone());
    fs::write(output.join("reference-camera-map.json"), design_demo::camera_reference_map_json())?;
    for dining_option in [DiningOption::ExistingVoid,DiningOption::EnlargedVoid] {
        let mut home = design_demo::reference_home(DesignDemoOptions { dining_option });
        if let Some(source) = &landscape {
            design_demo::apply_landscape_plan_json(&mut home, source)?;
        }
        home.furniture.retain(|p| p.id != "design-demo-dining-sink");
        let mut sources = BTreeMap::new();
        let mut missing_roles = Vec::new();
        let mut surroundings = home.environment.surroundings_model_instances()?;
        for instance in &mut surroundings {
            let relative = instance.model.0.strip_prefix("models/").ok_or("invalid reference Surroundings model path")?;
            let path = models.join(relative);
            if !path.exists() { return Err(format!("Build missing Surroundings model {}", path.display()).into()); }
            let locator = path.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
            sources.insert(locator.clone(), sh3d_content::ContentRef::home_entry(&model_bundle, format!("models/{relative}")));
            instance.model = ContentProperty(locator);
        }
        home.environment.set_surroundings_model_instances(&surroundings)?;
        for piece in &mut home.furniture {
            let role = piece.properties.get("design-demo.asset-role").and_then(|value| {
                match value { sh3d_core::PropertyValue::String(text) => Some(text.as_str()), _ => None }
            }).unwrap_or_default();
            if let Some(name) = model_for_role(role) {
                let path = models.join(format!("{name}.obj"));
                if !path.exists() { return Err(format!("Build missing reference model {}",path.display()).into()); }
                let locator = path.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
                sources.insert(locator.clone(),sh3d_content::ContentRef::home_entry(&model_bundle,format!("models/{name}.obj")));
                piece.model = Some(ContentProperty(locator));
                piece.color = None;
                piece.shininess = None;
                if ["curtain_white_sheer", "curtain_tan_opaque"].contains(&name) {
                    // The authored sheet faces into the room after placement.
                    // Back-face display reverses culling rather than making
                    // the fabric two-sided.
                    piece.back_face_shown = false;
                }
                // Accessory bounds belong to the model. Normalizing the whole
                // island to counter height would also shrink its counter below
                // the plan's height, because the bounding box includes a tap.
                if ["marble_island", "round_dining_table", "curved_modular_sofa", "sculptural_coffee_table", "writing_desk", "upholstered_bed", "bathroom_vanity", "wall_toilet", "bbq_island", "vanity_mirror"].contains(&name) {
                    if let Some(height) = dimensions[name]["dimensions_cm"][2].as_f64() {
                        piece.height = height as f32;
                    }
                }
                piece.description = Some(format!("Original procedural {name} geometry, built from the PDF reference. Shape and material matching remains under visual review."));
            } else {
                missing_roles.push(role.to_owned());
            }
        }
        // The island model includes its inset sink, avoiding a solid placeholder on top.
        let stone_maps = ["base","normal","roughness"].into_iter().map(|role| {
            let path = models.join(format!("textures/ivory-stone-{role}.png"));
            let locator = path.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
            sources.insert(locator.clone(),sh3d_content::ContentRef::file(&path));
            (role.to_owned(),ContentProperty(locator))
        }).collect::<BTreeMap<_,_>>();
        let stone = Finish { id:"design-demo-ivory-stone".into(),name:"Polished ivory stone reference iteration".into(),
            category:"Stone".into(),source:"Original project asset".into(),
            size_cm:[120.0;2],glossiness:0.75,quality:"generated".into(),..Default::default() };
        let floor_targets = home.rooms.iter().filter(|r| r.floor_visible &&
            !["garden","pool","deck","barbecue","car-porch"].iter().any(|s| r.id.as_str().contains(s)))
            .map(|r| SurfaceTarget{id:r.id.clone(),surface:Surface::Floor}).collect::<Vec<_>>();
        finishes::apply(&mut home,&floor_targets,&stone,&stone_maps)?;
        // The two dining photographs resolve a rectangular floor grid. Its
        // pitch and global phase are inferred from the dimensioned island;
        // keep this candidate scoped until the remaining rooms are calibrated.
        let mut dining_stone_maps = stone_maps.clone();
        // Physical bevels supply the grout slopes. Keep the flat stone normal
        // from stone_maps to avoid applying the former groove normal twice.
        for (role, filename) in [("roughness", "ivory-stone-joints-roughness-v15.png")] {
            let path = models.join("textures").join(filename);
            let locator = path.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
            sources.insert(locator.clone(), sh3d_content::ContentRef::file(&path));
            dining_stone_maps.insert(role.to_owned(), ContentProperty(locator));
        }
        let dining_stone = Finish {
            id: "design-demo-dining-stone-grid-v18".into(),
            name: "Inferred dining stone grid, 100 x 200 cm".into(),
            size_cm: [100.0, 200.0],
            offset_cm: [30.0, -70.0],
            glossiness: 0.92,
            mesh_depth_cm: 0.0,
            tile_joints: Some(TileJoints {
                width_cm: 0.25, depth_cm: 0.02, bevel_cm: 0.05,
                pitch_cm: None,
                grout: Some(TileJointGrout { color_linear: [0.25, 0.23, 0.20], roughness: 0.65 }),
            }),
            license: "GPL-2.0-or-later".into(),
            ..stone.clone()
        };
        let dining_stone_targets = home.rooms.iter().filter(|room| room.floor_visible &&
            ["design-demo-dining", "design-demo-kitchen"].contains(&room.id.as_str()))
            .map(|room| SurfaceTarget { id: room.id.clone(), surface: Surface::Floor })
            .collect::<Vec<_>>();
        finishes::apply(&mut home, &dining_stone_targets, &dining_stone, &dining_stone_maps)?;
        let parquet_maps = ["base","normal","roughness","ao"].into_iter().map(|role| {
            let path = models.join(format!("textures/herringbone-{role}.png"));
            let locator = path.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
            sources.insert(locator.clone(),sh3d_content::ContentRef::file(&path));
            (role.to_owned(),ContentProperty(locator))
        }).collect::<BTreeMap<_,_>>();
        let parquet = Finish { id:"polyhaven-herringbone-parquet".into(),name:"Herringbone parquet".into(),
            category:"Wood".into(),source:"Poly Haven".into(),source_url:"https://polyhaven.com/a/herringbone_parquet".into(),
            size_cm:[340.0;2],glossiness:0.35,quality:"2k".into(),..Default::default() };
        let parquet_targets = home.rooms.iter().filter(|r| r.floor_visible &&
            r.level_id.as_ref().map(|id| id.as_str()) == Some(design_demo::THIRD_LEVEL) &&
            ["primary-bedroom","study","his-closet","her-closet","third-hall"].iter().any(|s|r.id.as_str().contains(s)))
            .map(|r| SurfaceTarget{id:r.id.clone(),surface:Surface::Floor}).collect::<Vec<_>>();
        finishes::apply(&mut home,&parquet_targets,&parquet,&parquet_maps)?;
        // The shared front terrace stays one measured Room. Its finish owns
        // the timber surface, preserving normal floor editing and picking.
        let terrace_plan: serde_json::Value = serde_json::from_slice(&fs::read(
            models.parent().unwrap().join("terrace-plan-source17.json"))?)?;
        let terrace_finish: Finish = serde_json::from_value(terrace_plan["preferred_floor_finish"].clone())?;
        terrace_finish.validate()?;
        let terrace_maps = terrace_plan["preferred_floor_finish"]["maps"].as_object()
            .ok_or("missing terrace finish maps")?.iter().map(|(role, value)| {
                let relative = value.as_str().ok_or("invalid terrace texture path")?;
                let path = models.join(relative);
                let locator = path.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
                sources.insert(locator.clone(), sh3d_content::ContentRef::file(&path));
                Ok((role.clone(), ContentProperty(locator)))
            }).collect::<Result<BTreeMap<_,_>, Box<dyn std::error::Error>>>()?;
        finishes::apply(&mut home, &[SurfaceTarget {
            id: "design-demo-third-front-terrace".into(), surface: Surface::Floor,
        }], &terrace_finish, &terrace_maps)?;
        for (id,x,y,z,power) in [
            ("dining-island-light",545.0,1285.0,350.0,0.4),
            ("dining-table-light",185.0,1285.0,275.0,0.3),
            ("dining-storage-light",486.9,1460.0,210.0,0.15),
        ] {
            let mut light=HomePieceOfFurniture::new(format!("design-demo-{id}"),"Reference warm illumination",2.0,2.0,2.0);
            light.x=x;light.y=y;light.elevation=z;
            light.level_id=Some(design_demo::FIRST_LEVEL.into());
            light.kind=FurnitureKind::Light(LightData { power,light_sources:vec![LightSource {
                x:0.5,y:0.5,z:0.5,color:0xFF_E4_C4,diameter:Some(2.0),
            }],..Default::default() });
            home.furniture.push(light);
        }
        let path=output.join(format!("design-demo-option-{}.sh3d",dining_option.number()));
        sh3d_io::save_sh3d(&path,&home,&sh3d_io::Sh3dWriteOptions {
            content:sh3d_io::Sh3dContentMode::IncludeAllContent(sources),..Default::default()
        })?;
        let reopened=sh3d_io::read_home(fs::File::open(&path)?)?.home;
        let resolver=sh3d_scene::Sh3dArchiveModelResolver::new(&path);
        let furniture=sh3d_scene::project_furniture_models(&reopened,&resolver,&Default::default());
        if !furniture.issues.is_empty() { return Err(format!("Reference models failed to reopen: {:?}",furniture.issues).into()); }
        let report=serde_json::json!({"home":path,"option":dining_option.number(),"rooms":home.rooms.len(),
            "walls":home.walls.len(),"furniture":home.furniture.len(),"modeled_instances":furniture.instances.len(),
            "unmodeled_roles":missing_roles,"cameras":home.stored_cameras.len(),"image_parity":false,
            "remaining":"Camera calibration, inferred geometry, material match and per-view visual verification"});
        fs::write(output.join(format!("option-{}-report.json",dining_option.number())),serde_json::to_vec_pretty(&report)?)?;
        println!("{}",serde_json::to_string_pretty(&report)?);
    }
    Ok(())
}
