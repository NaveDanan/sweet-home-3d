//! Material catalogue, bounded background transfers and persistent offline cache.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sh3d_core::ContentProperty;
use sh3d_core::finishes::{Finish, FinishMaps};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};
pub const CREDIT: &str = "Powered by Poly Haven";
pub const CATEGORIES: &[&str] = &[
    "Brick", "Wood", "Stone", "Concrete", "Tile", "Plaster", "Metal", "Fabric",
];
pub const STARTERS: &[(&str, &str)] = &[
    ("brick_wall_001", "Brick"),
    ("wood_floor", "Wood"),
    ("rock_wall_02", "Stone"),
    ("concrete_floor_02", "Concrete"),
    ("floor_tiles_06", "Tile"),
    ("plastered_wall", "Plaster"),
    ("rusty_metal_02", "Metal"),
    ("fabric_pattern_07", "Fabric"),
];
const LIMIT: usize = 64 * 1024 * 1024;
pub(crate) fn material_image(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let (width, height) = reader.into_dimensions().map_err(|e| e.to_string())?;
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err("Use a 1K, 2K or 4K material pack".into());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|e| e.to_string())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MaterialRecord {
    pub id: String,
    pub name: String,
    pub category: String,
    pub source: String,
    pub source_url: String,
    pub license: String,
    pub thumbnail_url: String,
    pub dimensions_cm: Option<[f32; 2]>,
    pub tags: Vec<String>,
    pub starter: bool,
}
impl MaterialRecord {
    pub fn finish(&self, quality: &str) -> Finish {
        Finish {
            id: self.id.clone(),
            name: self.name.clone(),
            category: self.category.clone(),
            source: self.source.clone(),
            source_url: self.source_url.clone(),
            license: self.license.clone(),
            dimensions_cm: self.dimensions_cm,
            size_cm: self.dimensions_cm.unwrap_or([100.0; 2]),
            quality: quality.into(),
            metallic: if self.category == "Metal" { 1.0 } else { 0.0 },
            mesh_depth_cm: match self.category.as_str() {
                "Brick" => 1.5,
                "Stone" => 2.0,
                "Wood" | "Tile" => 0.2,
                _ => 0.1,
            },
            ..Default::default()
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CachedMaterial {
    pub record: MaterialRecord,
    pub quality: String,
    pub maps: BTreeMap<String, String>,
    pub hashes: BTreeMap<String, String>,
}
impl CachedMaterial {
    pub fn content_maps(&self) -> FinishMaps {
        self.maps
            .iter()
            .map(|(k, v)| (k.clone(), ContentProperty(v.clone())))
            .collect()
    }
    pub fn valid(&self) -> bool {
        self.maps.contains_key("base")
            && self.maps.iter().all(|(key, path)| {
                fs::read(path)
                    .ok()
                    .is_some_and(|bytes| self.hashes.get(key) == Some(&digest(&bytes)))
            })
    }
}
fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
fn safe_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 160
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Err("Invalid material identifier".into())
    } else {
        Ok(())
    }
}
pub fn cache_dir() -> PathBuf {
    std::env::var_os("SH3D_MATERIAL_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("SweetHome3D-Rust/materials")
        })
}
fn atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing parent directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    tmp.write_all(bytes).map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
fn json_write(path: &Path, value: &impl Serialize) -> Result<(), String> {
    atomic(
        path,
        &serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?,
    )
}
fn category(text: &str) -> String {
    let t = text.to_lowercase();
    CATEGORIES
        .iter()
        .find(|c| {
            t.contains(&c.to_lowercase())
                || (**c == "Fabric" && t.contains("cloth"))
                || (**c == "Tile" && t.contains("ceramic"))
        })
        .unwrap_or(&"Stone")
        .to_string()
}
pub fn parse_catalog(value: &Value) -> Vec<MaterialRecord> {
    let Some(assets) = value.as_object() else {
        return vec![];
    };
    let mut records = assets
        .iter()
        .filter_map(|(id, asset)| {
            safe_id(id).ok()?;
            let tags = asset["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tag| tag.as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            let starter = STARTERS.iter().find(|(slug, _)| slug == id);
            // Poly Haven reports its texture footprint in millimetres; Home uses cm.
            let dimensions = asset["dimensions"]
                .as_array()
                .and_then(|d| {
                    Some([
                        d.first()?.as_f64()? as f32 / 10.0,
                        d.get(1)?.as_f64()? as f32 / 10.0,
                    ])
                })
                .filter(|d| d.iter().all(|v| v.is_finite() && *v > 0.0));
            let material_category = starter.map_or_else(
                || {
                    category(&format!(
                        "{} {} {}",
                        asset["category"],
                        asset["categories"],
                        tags.join(" ")
                    ))
                },
                |(_, category)| category.to_string(),
            );
            Some(MaterialRecord {
                id: id.clone(),
                name: asset["name"].as_str().unwrap_or(id).into(),
                category: material_category,
                source: "Poly Haven".into(),
                source_url: format!("https://polyhaven.com/a/{id}"),
                license: "CC0-1.0".into(),
                thumbnail_url: asset["thumbnail_url"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        format!("https://cdn.polyhaven.com/asset_img/thumbs/{id}.png?width=256&height=256")
                    }),
                dimensions_cm: dimensions,
                tags,
                starter: starter.is_some(),
            })
        })
        .collect::<Vec<_>>();
    records.sort_by_key(|r| (!r.starter, r.name.clone()));
    records
}
#[derive(Clone, Debug)]
pub struct MapDownload {
    pub map: String,
    pub url: String,
    pub size: u64,
    pub md5: Option<String>,
}
pub fn parse_files(value: &Value, quality: &str) -> Result<Vec<MapDownload>, String> {
    let aliases: [(&str, &[&str]); 6] = [
        ("base", &["Diffuse", "diff", "diffuse", "Color", "color"]),
        ("normal", &["nor_gl", "Normal", "normal"]),
        ("roughness", &["Rough", "rough", "Roughness"]),
        ("metallic", &["Metal", "metal", "Metallic"]),
        ("ao", &["AO", "ao"]),
        ("height", &["Displacement", "disp", "Height"]),
    ];
    let mut files = Vec::new();
    for (map, names) in aliases {
        let Some(res) = names
            .iter()
            .find_map(|n| value.get(*n).and_then(|m| m.get(quality)))
        else {
            continue;
        };
        let selected = ["png", "jpg"].iter().find_map(|ext| res.get(*ext));
        if let Some(f) = selected {
            if let Some(url) = f["url"].as_str() {
                let size = f["size"].as_u64().unwrap_or(0);
                if size > LIMIT as u64 {
                    return Err(
                        "Map exceeds the 64 MB download limit; choose a lower quality".into(),
                    );
                }
                files.push(MapDownload {
                    map: map.into(),
                    url: url.into(),
                    size,
                    md5: f["md5"].as_str().map(str::to_owned),
                });
            }
        }
    }
    if !files.iter().any(|f| f.map == "base") {
        return Err(format!(
            "No supported base color map at {quality}; choose a different quality"
        ));
    }
    Ok(files)
}
#[derive(Clone)]
enum Job {
    Catalog,
    Thumbnail(MaterialRecord),
    Download(MaterialRecord, String),
    Import(PathBuf),
}
pub enum Event {
    Catalog(Result<Vec<MaterialRecord>, String>),
    Thumbnail(String, Result<Vec<u8>, String>),
    Progress(String, u64, u64, String),
    Ready(String, Result<CachedMaterial, String>),
}
pub struct MaterialLibrary {
    pub records: Vec<MaterialRecord>,
    pub favorites: BTreeSet<String>,
    pub ready: BTreeMap<String, CachedMaterial>,
    pub failures: BTreeMap<String, String>,
    pub progress: Option<(String, u64, u64, String)>,
    pub catalog_error: Option<String>,
    pub catalog_loading: bool,
    pub root: PathBuf,
    jobs: Sender<Job>,
    events: Receiver<Event>,
    pub thumbnails: BTreeMap<String, Vec<u8>>,
    requested: BTreeSet<String>,
    pending: BTreeSet<String>,
}
impl Default for MaterialLibrary {
    fn default() -> Self {
        Self::new(cache_dir())
    }
}
impl MaterialLibrary {
    pub fn new(root: PathBuf) -> Self {
        let mut records: Vec<MaterialRecord> = fs::read(root.join("catalog.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let favorites = fs::read(root.join("favorites.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut ready = BTreeMap::new();
        if let Ok(entries) = fs::read_dir(&root) {
            for e in entries.flatten() {
                if e.path().extension().is_some_and(|x| x == "json")
                    && e.file_name().to_string_lossy().starts_with("material-")
                {
                    if let Ok(b) = fs::read(e.path()) {
                        if let Ok(c) = serde_json::from_slice::<CachedMaterial>(&b) {
                            if c.valid() {
                                ready.insert(format!("{}:{}", c.record.id, c.quality), c);
                            }
                        }
                    }
                }
            }
        }
        let (tx, rx) = mpsc::channel();
        let (etx, erx) = mpsc::channel();
        let worker_root = root.clone();
        std::thread::Builder::new()
            .name("sh3d-material-library".into())
            .spawn(move || {
                let agent = ureq::AgentBuilder::new()
                    .timeout_connect(Duration::from_secs(10))
                    .timeout_read(Duration::from_secs(30))
                    .user_agent("SweetHome3D-Rust-Materials/1.5 (https://www.sweethome3d.com/)")
                    .build();
                for job in rx {
                    match job {
                        Job::Catalog => {
                            let result =
                                get_json(&agent, "https://api.polyhaven.com/assets?t=textures")
                                    .map(|v| parse_catalog(&v))
                                    .and_then(|records| {
                                        json_write(&worker_root.join("catalog.json"), &records)?;
                                        Ok(records)
                                    });
                            let _ = etx.send(Event::Catalog(result));
                        }
                        Job::Thumbnail(r) => {
                            let path = worker_root.join(format!("thumb-{}.img", r.id));
                            let result = fs::read(&path)
                                .ok()
                                .filter(|b| material_image(b).is_ok())
                                .map(Ok)
                                .unwrap_or_else(|| {
                                    fetch(&agent, &r.thumbnail_url, 4 * 1024 * 1024, |_, _| {})
                                        .and_then(|bytes| {
                                            material_image(&bytes).map_err(|e| e.to_string())?;
                                            atomic(&path, &bytes)?;
                                            Ok(bytes)
                                        })
                                });
                            let _ = etx.send(Event::Thumbnail(r.id, result));
                        }
                        Job::Download(r, q) => {
                            let key = format!("{}:{q}", r.id);
                            let result =
                                download(&agent, &worker_root, &r, &q, |done, total, map| {
                                    let _ = etx.send(Event::Progress(
                                        key.clone(),
                                        done,
                                        total,
                                        map.into(),
                                    ));
                                });
                            let _ = etx.send(Event::Ready(key, result));
                        }
                        Job::Import(path) => {
                            let result = import_ambient(&worker_root, &path);
                            let key = result
                                .as_ref()
                                .map(|c| format!("{}:{}", c.record.id, c.quality))
                                .unwrap_or_else(|_| "import".into());
                            let _ = etx.send(Event::Ready(key, result));
                        }
                    }
                }
            })
            .expect("material worker");
        for c in ready.values() {
            if !records.iter().any(|r| r.id == c.record.id) {
                records.push(c.record.clone());
            }
        }
        Self {
            records,
            favorites,
            ready,
            failures: BTreeMap::new(),
            progress: None,
            catalog_error: None,
            catalog_loading: false,
            root,
            jobs: tx,
            events: erx,
            thumbnails: BTreeMap::new(),
            requested: BTreeSet::new(),
            pending: BTreeSet::new(),
        }
    }
    pub fn refresh(&mut self) {
        if !self.catalog_loading {
            self.catalog_loading = true;
            let _ = self.jobs.send(Job::Catalog);
        }
    }
    pub fn request_thumbnail(&mut self, r: &MaterialRecord) {
        if self.requested.insert(r.id.clone()) {
            // Cached cards must not wait behind an unreachable catalogue request.
            let path = self.root.join(format!("thumb-{}.img", r.id));
            if fs::metadata(&path).is_ok_and(|m| m.len() <= 4 * 1024 * 1024) {
                if let Ok(bytes) = fs::read(path) {
                    if material_image(&bytes).is_ok() {
                        self.thumbnails.insert(r.id.clone(), bytes);
                        return;
                    }
                }
            }
            let _ = self.jobs.send(Job::Thumbnail(r.clone()));
        }
    }
    pub fn retry_thumbnail(&mut self, id: &str) {
        self.requested.remove(id);
        self.failures.remove(&format!("thumb:{id}"));
    }
    pub fn request(&mut self, r: &MaterialRecord, quality: &str) {
        let key = format!("{}:{quality}", r.id);
        if self.ready.contains_key(&key) || !self.pending.insert(key.clone()) {
            return;
        }
        self.failures.remove(&key);
        let _ = self.jobs.send(Job::Download(r.clone(), quality.into()));
    }
    pub fn import(&mut self, path: PathBuf) {
        let _ = self.jobs.send(Job::Import(path));
    }
    pub fn favorite(&mut self, id: &str) {
        if !self.favorites.remove(id) {
            self.favorites.insert(id.into());
        }
        if let Err(e) = json_write(&self.root.join("favorites.json"), &self.favorites) {
            self.catalog_error = Some(e);
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.events.try_recv() {
            changed = true;
            match event {
                Event::Catalog(result) => {
                    self.catalog_loading = false;
                    match result {
                        Ok(mut rows) => {
                            rows.extend(
                                self.records
                                    .iter()
                                    .filter(|r| r.source == "ambientCG")
                                    .cloned(),
                            );
                            self.records = rows;
                            self.catalog_error = None;
                        }
                        Err(e) => {
                            self.catalog_error = Some(format!(
                                "Catalogue unavailable: {e}. Cached materials remain usable."
                            ))
                        }
                    }
                }
                Event::Thumbnail(id, result) => match result {
                    Ok(b) => {
                        self.thumbnails.insert(id, b);
                    }
                    Err(e) => {
                        self.failures.insert(format!("thumb:{id}"), e);
                    }
                },
                Event::Progress(id, done, total, map) => {
                    self.progress = Some((id, done, total, map))
                }
                Event::Ready(key, result) => {
                    self.pending.remove(&key);
                    self.progress = None;
                    match result {
                        Ok(c) => {
                            if !self.records.iter().any(|r| r.id == c.record.id) {
                                self.records.push(c.record.clone());
                                let _ = json_write(&self.root.join("catalog.json"), &self.records);
                            }
                            self.failures.remove(&key);
                            self.ready.insert(key, c);
                        }
                        Err(e) => {
                            self.failures.insert(key, e);
                        }
                    }
                }
            }
        }
        changed
    }
    pub fn busy(&self) -> bool {
        self.catalog_loading || !self.pending.is_empty()
    }
}
fn fetch(
    agent: &ureq::Agent,
    url: &str,
    limit: usize,
    mut progress: impl FnMut(u64, u64),
) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") {
        return Err("Material URLs must use HTTPS".into());
    }
    let response = agent.get(url).call().map_err(|e| e.to_string())?;
    let total = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    if total > limit as u64 {
        return Err("Download exceeds size limit".into());
    }
    let mut reader = response.into_reader();
    let mut bytes = Vec::new();
    let mut block = [0u8; 32768];
    loop {
        let n = reader.read(&mut block).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if bytes.len() + n > limit {
            return Err("Download exceeds size limit".into());
        }
        bytes.extend_from_slice(&block[..n]);
        progress(bytes.len() as u64, total);
    }
    Ok(bytes)
}
fn get_json(agent: &ureq::Agent, url: &str) -> Result<Value, String> {
    serde_json::from_slice(&fetch(agent, url, 8 * 1024 * 1024, |_, _| {})?)
        .map_err(|e| e.to_string())
}
fn download(
    agent: &ureq::Agent,
    root: &Path,
    r: &MaterialRecord,
    q: &str,
    mut progress: impl FnMut(u64, u64, &str),
) -> Result<CachedMaterial, String> {
    safe_id(&r.id)?;
    if !["1k", "2k", "4k"].contains(&q) {
        return Err("Unsupported quality".into());
    }
    let files = parse_files(
        &get_json(agent, &format!("https://api.polyhaven.com/files/{}", r.id))?,
        q,
    )?;
    let total = files.iter().map(|f| f.size).sum();
    let mut completed = 0;
    let mut maps = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    for f in files {
        let ext = if f.url.contains(".png") { "png" } else { "jpg" };
        let path = root.join(format!("{}-{q}-{}.{ext}", r.id, f.map));
        let valid = |b: &[u8]| {
            (f.size == 0 || b.len() as u64 == f.size)
                && f.md5
                    .as_ref()
                    .is_none_or(|hash| format!("{:x}", md5::compute(b)) == *hash)
                && material_image(b).is_ok()
        };
        let bytes = fs::read(&path)
            .ok()
            .filter(|b| valid(b))
            .map(Ok)
            .unwrap_or_else(|| {
                fetch(agent, &f.url, LIMIT, |done, _| {
                    progress(completed + done, total, &f.map)
                })
                .and_then(|b| {
                    if !valid(&b) {
                        return Err(format!(
                            "{} map failed integrity or image validation",
                            f.map
                        ));
                    }
                    atomic(&path, &b)?;
                    Ok(b)
                })
            })?;
        completed += bytes.len() as u64;
        hashes.insert(f.map.clone(), digest(&bytes));
        maps.insert(f.map, path.to_string_lossy().into_owned());
        progress(completed, total, "Ready");
    }
    let cached = CachedMaterial {
        record: r.clone(),
        quality: q.into(),
        maps,
        hashes,
    };
    json_write(&root.join(format!("material-{}-{q}.json", r.id)), &cached)?;
    Ok(cached)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_thumbnail_is_available_while_catalogue_is_offline() {
        let root = tempfile::tempdir().unwrap();
        let record = record();
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(16, 16, image::Rgba([160, 80, 50, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        atomic(
            &root.path().join("thumb-brick_wall_001.img"),
            &bytes.into_inner(),
        )
        .unwrap();
        let mut library = MaterialLibrary::new(root.path().into());
        let (jobs, queued) = mpsc::channel();
        library.jobs = jobs;
        library.catalog_loading = true;
        library.request_thumbnail(&record);
        assert!(library.thumbnails.contains_key(&record.id));
        assert!(queued.try_recv().is_err());
    }
    fn record() -> MaterialRecord {
        parse_catalog(&serde_json::json!({
        "brick_wall_001":{
        "name":"Brick","dimensions":[2000,1000]}
        }
        ))
        .remove(0)
    }
    #[test]
    fn failed_transfer_has_no_partial_cache_and_can_be_retried() {
        let root = tempfile::tempdir().unwrap();
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(100))
            .build();
        assert!(
            fetch(&agent, "http://localhost/no-tls", LIMIT, |_, _| {})
                .unwrap_err()
                .contains("HTTPS")
        );
        assert!(fetch(&agent, "https://127.0.0.1:1/map.png", LIMIT, |_, _| {}).is_err());
        assert!(fs::read_dir(root.path()).unwrap().next().is_none());
        // Drive the same event transitions used by the asynchronous worker.
        let mut library = MaterialLibrary::new(root.path().into());
        let (events, receiver) = mpsc::channel();
        let (jobs, queued) = mpsc::channel();
        library.events = receiver;
        library.jobs = jobs;
        let record = record();
        let key = "brick_wall_001:1k".to_owned();
        library.request(&record, "1k");
        assert!(matches!(queued.recv().unwrap(), Job::Download(_, _)));
        events
            .send(Event::Progress(key.clone(), 50, 100, "normal".into()))
            .unwrap();
        library.poll();
        assert_eq!(library.progress.as_ref().unwrap().1, 50);
        events
            .send(Event::Ready(key.clone(), Err("Connection failed".into())))
            .unwrap();
        library.poll();
        assert!(library.failures.contains_key(&key));
        assert!(!library.busy());
        assert!(library.progress.is_none());
        library.request(&record, "1k");
        assert!(!library.failures.contains_key(&key));
        assert!(library.busy());
        assert!(matches!(queued.recv().unwrap(), Job::Download(_, _)));
    }
    #[test]
    fn favorites_survive_restart_and_catalog_failure_keeps_offline_rows() {
        let root = tempfile::tempdir().unwrap();
        json_write(&root.path().join("catalog.json"), &vec![record()]).unwrap();
        let mut library = MaterialLibrary::new(root.path().into());
        library.favorite("brick_wall_001");
        let mut reopened = MaterialLibrary::new(root.path().into());
        assert!(reopened.favorites.contains("brick_wall_001"));
        let (events, receiver) = mpsc::channel();
        reopened.events = receiver;
        events.send(Event::Catalog(Err("Offline".into()))).unwrap();
        reopened.poll();
        assert_eq!(reopened.records[0].id, "brick_wall_001");
        assert!(
            reopened
                .catalog_error
                .unwrap()
                .contains("Cached materials remain usable")
        );
    }
}
pub fn import_ambient(root: &Path, path: &Path) -> Result<CachedMaterial, String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    if zip.len() > 200 {
        return Err("Material pack has too many files".into());
    }
    let mut maps = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    let mut id = String::new();
    let mut normal_opengl = true;
    let mut total = 0u64;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().rsplit('/').next().unwrap_or("").to_string();
        let lower = name.to_lowercase();
        if ![".png", ".jpg", ".jpeg"].iter().any(|e| lower.ends_with(e)) {
            continue;
        }
        let map = if lower.contains("_color.") {
            "base"
        } else if lower.contains("_normalgl.") {
            "normal"
        } else if lower.contains("_normaldx.") {
            if maps.contains_key("normal") {
                continue;
            }
            normal_opengl = false;
            "normal"
        } else if lower.contains("_roughness.") {
            "roughness"
        } else if lower.contains("_metalness.") {
            "metallic"
        } else if lower.contains("_ambientocclusion.") {
            "ao"
        } else if lower.contains("_displacement.") {
            "height"
        } else {
            continue;
        };
        if map == "normal" && lower.contains("_normalgl.") {
            normal_opengl = true;
        }
        if entry.size() > LIMIT as u64 {
            return Err("Imported map exceeds 64 MB".into());
        }
        total += entry.size();
        if total > 384 * 1024 * 1024 {
            return Err("Material pack exceeds 384 MB".into());
        }
        let mut bytes = Vec::new();
        entry
            .by_ref()
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > LIMIT {
            return Err("Imported map exceeds size limit".into());
        }
        material_image(&bytes)?;
        if id.is_empty() {
            id = name.split('_').next().unwrap_or("Material").into();
            safe_id(&id)?;
        }
        let ext = if lower.ends_with(".png") {
            "png"
        } else {
            "jpg"
        };
        let target = root.join(format!("ambient-{id}-{map}.{ext}"));
        atomic(&target, &bytes)?;
        maps.insert(map.to_string(), target.to_string_lossy().into_owned());
        hashes.insert(map.to_string(), digest(&bytes));
    }
    if !maps.contains_key("base") {
        return Err("No ambientCG _Color map found in this ZIP".into());
    }
    let r = MaterialRecord {
        id: format!("ambient-{id}"),
        name: id.clone(),
        category: category(&id),
        source: "ambientCG".into(),
        source_url: format!("https://ambientcg.com/a/{id}"),
        license: "CC0-1.0".into(),
        thumbnail_url: String::new(),
        dimensions_cm: None,
        tags: vec![],
        starter: false,
    };
    // Convert DirectX imports once so the stored convention stays unambiguous.
    if !normal_opengl {
        if let Some(path) = maps.get("normal") {
            let mut image = image::open(path).map_err(|e| e.to_string())?.into_rgba8();
            for p in image.pixels_mut() {
                p[1] = 255 - p[1];
            }
            let target = root.join(format!("ambient-{id}-normal-gl.png"));
            let mut bytes = std::io::Cursor::new(Vec::new());
            image
                .write_to(&mut bytes, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            atomic(&target, &bytes.into_inner())?;
            hashes.insert(
                "normal".into(),
                digest(&fs::read(&target).map_err(|e| e.to_string())?),
            );
            maps.insert("normal".into(), target.to_string_lossy().into_owned());
        }
    }
    let thumb = image::open(maps.get("base").unwrap())
        .map_err(|e| e.to_string())?
        .thumbnail(128, 128);
    let mut bytes = std::io::Cursor::new(Vec::new());
    thumb
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    atomic(
        &root.join(format!("thumb-{}.img", r.id)),
        &bytes.into_inner(),
    )?;
    let cached = CachedMaterial {
        record: r,
        quality: "import".into(),
        maps,
        hashes,
    };
    json_write(
        &root.join(format!("material-{}-import.json", cached.record.id)),
        &cached,
    )?;
    Ok(cached)
}
