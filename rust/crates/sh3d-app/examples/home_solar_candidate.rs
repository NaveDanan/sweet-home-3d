//! Save a separate portable lighting candidate using real Compass/Camera solar data.
//! Usage: home_solar_candidate <source.sh3d> <fresh.sh3d> <north-degrees> <wall-clock-epoch-ms>
use sh3d_io::{Sh3dContentMode, Sh3dWriteOptions};
use sh3d_unreal::live_ipc::Sha256Digest;
use std::{fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 4 {
        return Err("usage: home_solar_candidate <source.sh3d> <fresh.sh3d> <north-degrees> <wall-clock-epoch-ms>".into());
    }
    let source = PathBuf::from(&args[0]).canonicalize()?;
    let destination = PathBuf::from(&args[1]);
    let report_path = destination.with_extension("solar-candidate.json");
    if destination.exists() || report_path.exists() {
        return Err("candidate Home and report must both be fresh paths".into());
    }
    let north_degrees: f32 = args[2].parse()?;
    let time: i64 = args[3].parse()?;
    if !north_degrees.is_finite() || !(-360.0..=360.0).contains(&north_degrees) {
        return Err("north direction must be finite and within -360..360 degrees".into());
    }
    let source_bytes = fs::read(&source)?;
    let source_sha = Sha256Digest::of(&source_bytes);
    let read = sh3d_io::read_home(std::io::Cursor::new(&source_bytes))?;
    let mut home = read.home;
    let mut contents = sh3d_io::content_sources_from_archive(&home, &source)?;
    if let Some(manifest) = &read.asset_licence_manifest {
        contents.extend(sh3d_io::asset_manifest_sources_from_archive(manifest, &source));
    }
    let original_cameras = home.stored_cameras.clone();
    let original_observer = home.observer_camera.clone();
    home.compass.north_direction = north_degrees.to_radians();
    home.compass.properties.insert("design-demo.solar-source".into(),
        format!("Inferred physical lighting candidate: north{north_degrees}deg, camera wall-clock{time}; PDF supplies no compass/date evidence").into());
    home.properties.insert("design-demo.lighting-candidate".into(),
        "Explicit derivative; real solar model; source archive unchanged; visual parity unverified".into());
    for camera in &mut home.stored_cameras { camera.time = time; }
    home.observer_camera.time = time;
    home.top_camera.time = time;
    let solar = sh3d_photo::PhotoSunSky::from_home_camera(&home, &home.observer_camera)?;
    if !solar.daylight { return Err("this diagnostic requires a daylight solar state".into()); }
    let options = Sh3dWriteOptions { content: Sh3dContentMode::IncludeAllContent(contents), ..Default::default() };
    if let Some(manifest) = &read.asset_licence_manifest {
        sh3d_io::save_sh3d_with_asset_licence_manifest(&destination, &home, &options, manifest)?;
    } else {
        sh3d_io::save_sh3d(&destination, &home, &options)?;
    }
    let reopened = sh3d_io::read_home(fs::File::open(&destination)?)?.home;
    if reopened.stored_cameras != home.stored_cameras || reopened.observer_camera != home.observer_camera
        || reopened.compass.north_direction != home.compass.north_direction {
        return Err("candidate solar data did not survive the portable Home roundtrip".into());
    }
    for (before, after) in original_cameras.iter().zip(&reopened.stored_cameras) {
        let mut expected = before.clone(); expected.time = time;
        if &expected != after { return Err("a saved camera changed beyond its solar time".into()); }
    }
    let mut expected_observer = original_observer; expected_observer.time = time;
    if expected_observer != reopened.observer_camera { return Err("observer pose changed".into()); }
    if Sha256Digest::of(&fs::read(&source)?) != source_sha { return Err("source archive changed".into()); }
    let actual_solar = sh3d_photo::PhotoSunSky::from_home_camera(&reopened, &reopened.observer_camera)?;
    let report = serde_json::json!({
        "status":"Inferred physical solar candidate; image parity unverified",
        "source":source, "source_sha256":source_sha.to_string(), "candidate":destination,
        "candidate_sha256":Sha256Digest::of(&fs::read(&destination)?).to_string(),
        "north_degrees":north_degrees, "time_epoch_millis":time,
        "latitude_radians":reopened.compass.latitude, "longitude_radians":reopened.compass.longitude,
        "time_zone":reopened.compass.time_zone,
        "sun_direction_native":[actual_solar.sun_direction_world.x, actual_solar.sun_direction_world.z, actual_solar.sun_direction_world.y],
        "sun_color_linear":actual_solar.sun_color_rgb.to_array(),
        "saved_camera_count":reopened.stored_cameras.len(), "camera_poses_preserved":true,
        "source_unchanged":true, "image_parity_accepted":false
    });
    fs::write(&report_path, serde_json::to_vec_pretty(&report)?)?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
