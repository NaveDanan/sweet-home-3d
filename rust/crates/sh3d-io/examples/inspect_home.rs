use sh3d_io::read_home;
use std::fs::File;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("usage: cargo run -p sh3d-io --example inspect_home -- <home.sh3d>")?;
    let result = read_home(File::open(&path)?)?;
    println!("path={}", path.display());
    println!("source={:?}", result.source);
    println!("version={}", result.home.version);
    println!("levels={}", result.home.levels.len());
    println!("furniture={}", result.home.furniture.len());
    println!("walls={}", result.home.walls.len());
    println!("rooms={}", result.home.rooms.len());
    println!("polylines={}", result.home.polylines.len());
    println!("dimensionLines={}", result.home.dimension_lines.len());
    println!("labels={}", result.home.labels.len());
    println!("storedCameras={}", result.home.stored_cameras.len());
    println!("cameraPath={}", result.home.environment.camera_path.len());
    println!("compatibilityIssues={}", result.compatibility.issues.len());
    for issue in result.compatibility.issues {
        println!("issue={issue:?}");
    }
    Ok(())
}
