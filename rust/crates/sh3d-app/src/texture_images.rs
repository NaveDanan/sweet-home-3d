//! Decoded thumbnails for catalog and home textures.
//!
//! Java's `TextureChoiceComponent` paints every list row with the texture's own
//! image and fits that image in the "Chosen texture" preview. The port used a
//! hashed pastel swatch instead, which made the built-in `DefaultTexturesCatalog`
//! entries indistinguishable. This cache resolves a [`ContentProperty`] locator
//! — a plain file path for source-tree textures, a `jar:` URL for SH3T library
//! entries, or a home-relative entry name — and uploads the decoded pixels once.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use eframe::egui;
use eframe::egui::{ColorImage, TextureHandle, TextureOptions};
use sh3d_content::ContentRef;
use sh3d_core::ContentProperty;

/// Resolve the importer's resource name against the same directory scope used
/// when loading the model. Saved homes strip the first archive directory;
/// catalog models strip the entire containing directory.
pub fn model_texture_locator(model: &ContentRef, resource: &str) -> Option<String> {
    use sh3d_content::{ContentLocator, ContentScope};
    match model.locator() {
        ContentLocator::ZipEntry { archive, entry } => {
            let prefix = if model.scope() == ContentScope::HomeTopLevelDirectory {
                entry.split_once('/').map(|(prefix, _)| prefix)
            } else {
                entry.rsplit_once('/').map(|(prefix, _)| prefix)
            };
            let entry = prefix.map_or_else(
                || resource.to_owned(),
                |prefix| format!("{prefix}/{resource}"),
            );
            sh3d_content::jar_entry_url(archive, &entry).ok()
        }
        ContentLocator::File(path)
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("zip")) =>
        {
            sh3d_content::jar_entry_url(path, resource).ok()
        }
        ContentLocator::File(path) => sh3d_content::file_url(path.parent()?.join(resource)).ok(),
        ContentLocator::Url(url) => url.join(resource).ok().map(|url| url.to_string()),
    }
}

/// Preserve detail for the model previews as well as the chooser thumbnails.
const MAX_EDGE: u32 = 2048;

/// Refuse to decode anything larger than this; a corrupt entry must not stall
/// the UI thread.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Lazily decoded texture images keyed by content locator.
#[derive(Default)]
pub struct TextureImageCache {
    entries: HashMap<String, CachedTexture>,
    failed: HashSet<String>,
    home_path: Option<PathBuf>,
    receiver: Option<mpsc::Receiver<DecodeResult>>,
    pending_locator: Option<String>,
    ready: Option<DecodeResult>,
    last_upload_frame: Option<u64>,
}

/// A decoded texture plus the mean colour of its pixels, which stands in for
/// the image wherever the port paints a flat swatch or a shaded model face.
#[derive(Clone)]
struct CachedTexture {
    handle: TextureHandle,
    average: egui::Color32,
    image: Arc<ColorImage>,
    mipmaps: std::sync::OnceLock<Arc<Vec<Arc<ColorImage>>>>,
    material_thumbnail: std::sync::OnceLock<TextureHandle>,
}

struct DecodeResult {
    locator: String,
    image: Option<ColorImage>,
}

impl Clone for TextureImageCache {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            failed: self.failed.clone(),
            home_path: self.home_path.clone(),
            receiver: None,
            pending_locator: None,
            ready: None,
            last_upload_frame: None,
        }
    }
}

impl std::fmt::Debug for TextureImageCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TextureImageCache")
            .field("entries", &self.entries.len())
            .field("failed", &self.failed.len())
            .field("home_path", &self.home_path)
            .field("pending_locator", &self.pending_locator)
            .finish()
    }
}

impl TextureImageCache {
    /// Sets the home archive used to resolve relative content entries. Changing
    /// it invalidates everything, because the same entry name in another home
    /// is a different image.
    pub fn set_home_path(&mut self, path: Option<PathBuf>) {
        if self.home_path != path {
            self.home_path = path;
            self.entries.clear();
            self.failed.clear();
            self.receiver = None;
            self.pending_locator = None;
            self.ready = None;
        }
    }

    /// Returns the decoded texture for `image`, decoding it on first use.
    pub fn texture(
        &mut self,
        context: &egui::Context,
        image: &ContentProperty,
    ) -> Option<&TextureHandle> {
        self.entry(context, image).map(|entry| &entry.handle)
    }

    /// Returns the mean colour of `image`, which the materials list and the
    /// shaded preview paint instead of a hashed placeholder.
    pub fn average_color(
        &mut self,
        context: &egui::Context,
        image: &ContentProperty,
    ) -> Option<egui::Color32> {
        self.entry(context, image).map(|entry| entry.average)
    }

    /// Material list and button icons are only 11-12 pixels across. Filter
    /// before uploading so those icons do not alias the full-size texture.
    pub(crate) fn material_thumbnail(
        &mut self,
        context: &egui::Context,
        image: &ContentProperty,
    ) -> Option<&TextureHandle> {
        self.entry(context, image).map(|entry| {
            entry.material_thumbnail.get_or_init(|| {
                let levels = entry
                    .mipmaps
                    .get_or_init(|| Arc::new(texture_mipmaps(Arc::clone(&entry.image))));
                let thumbnail = levels
                    .iter()
                    .find(|level| level.size[0].max(level.size[1]) <= 16)
                    .unwrap_or(&entry.image);
                context.load_texture(
                    format!("{}#material-thumbnail", image.0),
                    thumbnail.as_ref().clone(),
                    TextureOptions::LINEAR,
                )
            })
        })
    }

    /// Returns decoded pixels for CPU-rendered previews.
    pub fn color_image(
        &mut self,
        context: &egui::Context,
        image: &ContentProperty,
    ) -> Option<Arc<ColorImage>> {
        self.entry(context, image)
            .map(|entry| Arc::clone(&entry.image))
    }

    /// Filtered levels for previews where a screen pixel covers many texels.
    pub(crate) fn mipmaps(
        &mut self,
        context: &egui::Context,
        image: &ContentProperty,
    ) -> Option<Arc<Vec<Arc<ColorImage>>>> {
        self.entry(context, image).map(|entry| {
            Arc::clone(
                entry
                    .mipmaps
                    .get_or_init(|| Arc::new(texture_mipmaps(Arc::clone(&entry.image)))),
            )
        })
    }

    fn entry(
        &mut self,
        context: &egui::Context,
        image: &ContentProperty,
    ) -> Option<&CachedTexture> {
        self.poll_decode(context);
        let locator = image.0.as_str();
        if locator.is_empty() {
            return None;
        }
        if !self.entries.contains_key(locator)
            && !self.failed.contains(locator)
            && self.receiver.is_none()
            && self.ready.is_none()
        {
            self.start_decode(context, locator);
        }
        self.entries.get(locator)
    }

    fn poll_decode(&mut self, context: &egui::Context) {
        if let Some(receiver) = self.receiver.as_ref() {
            match receiver.try_recv() {
                Ok(result) => {
                    self.receiver = None;
                    self.pending_locator = None;
                    self.ready = Some(result);
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    if let Some(locator) = self.pending_locator.take() {
                        self.failed.insert(locator);
                    }
                    self.receiver = None;
                }
            }
        }

        let Some(result) = self.ready.take() else {
            return;
        };
        let Some(image) = result.image else {
            self.failed.insert(result.locator);
            return;
        };
        let frame = context.cumulative_frame_nr();
        if self.last_upload_frame == Some(frame) {
            self.ready = Some(DecodeResult {
                locator: result.locator,
                image: Some(image),
            });
            context.request_repaint_after(Duration::from_millis(16));
            return;
        }
        self.last_upload_frame = Some(frame);
        let image = Arc::new(image);
        self.entries.insert(
            result.locator.clone(),
            CachedTexture {
                average: average_color(&image),
                handle: context.load_texture(
                    format!("sh3d-texture-{}", result.locator),
                    (*image).clone(),
                    TextureOptions::LINEAR,
                ),
                image,
                mipmaps: std::sync::OnceLock::new(),
                material_thumbnail: std::sync::OnceLock::new(),
            },
        );
    }

    fn start_decode(&mut self, context: &egui::Context, locator: &str) {
        let Some(content) = self.content_ref(locator) else {
            self.failed.insert(locator.to_owned());
            return;
        };
        let locator = locator.to_owned();
        let worker_locator = locator.clone();
        let repaint = context.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        match thread::Builder::new()
            .name("sh3d-texture-image".to_owned())
            .spawn(move || {
                let image = decode(&content);
                let _ = sender.send(DecodeResult {
                    locator: worker_locator,
                    image,
                });
                repaint.request_repaint();
            }) {
            Ok(_) => {
                self.pending_locator = Some(locator);
                self.receiver = Some(receiver);
            }
            Err(_) => {
                self.failed.insert(locator);
            }
        }
    }

    pub fn persistent_locator(&self, image: &ContentProperty) -> ContentProperty {
        fn serialize(content: &ContentRef) -> Option<String> {
            match content.locator() {
                sh3d_content::ContentLocator::File(path) => sh3d_content::file_url(path).ok(),
                sh3d_content::ContentLocator::ZipEntry { archive, entry } => {
                    sh3d_content::jar_entry_url(archive, entry).ok()
                }
                sh3d_content::ContentLocator::Url(url) => Some(url.to_string()),
            }
        }
        let locator = self
            .content_ref(&image.0)
            .and_then(|content| serialize(&content));
        // File paths may contain `..`, whereas URL parsing removes those path
        // segments. Normalize before both storage and comparison so reopening
        // the same catalog texture cannot add a duplicate recent entry.
        let locator = locator.map(|value| {
            ContentRef::parse_url(&value)
                .ok()
                .and_then(|content| serialize(&content))
                .unwrap_or(value)
        });
        ContentProperty(locator.unwrap_or_else(|| image.0.clone()))
    }

    fn content_ref(&self, locator: &str) -> Option<ContentRef> {
        let path = Path::new(locator);
        if path.is_absolute() {
            return Some(ContentRef::file(path));
        }
        if has_url_scheme(locator) {
            return ContentRef::parse_url(locator).ok();
        }
        let home = self.home_path.as_deref()?;
        if home
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("sh3d"))
        {
            Some(ContentRef::home_entry(home, locator.to_owned()))
        } else {
            Some(ContentRef::file(
                home.parent().unwrap_or_else(|| Path::new(".")).join(path),
            ))
        }
    }
}

/// Java accepts any absolute URL here, so a bare Windows drive letter must not
/// be mistaken for a scheme; absolute paths are handled before this is called.
fn has_url_scheme(locator: &str) -> bool {
    locator.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    })
}

fn decode(content: &ContentRef) -> Option<ColorImage> {
    let bytes = content.read_bytes_bounded(MAX_BYTES).ok()?;
    let decoded = image::load_from_memory(&bytes).ok()?;
    let decoded = if decoded.width().max(decoded.height()) > MAX_EDGE {
        decoded.thumbnail(MAX_EDGE, MAX_EDGE)
    } else {
        decoded
    };
    let rgba = decoded.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

fn texture_mipmaps(image: Arc<ColorImage>) -> Vec<Arc<ColorImage>> {
    let mut levels = vec![image];
    while levels.last().unwrap().size != [1, 1] {
        let source = levels.last().unwrap();
        let size = source.size.map(|edge| edge.div_ceil(2));
        let mut target = ColorImage::filled(size, egui::Color32::TRANSPARENT);
        for y in 0..size[1] {
            for x in 0..size[0] {
                let mut sum = [0u32; 4];
                let mut count = 0;
                for sy in y * 2..(y * 2 + 2).min(source.size[1]) {
                    for sx in x * 2..(x * 2 + 2).min(source.size[0]) {
                        // Average premultiplied channels to avoid dark fringes
                        // around translucent texture edges.
                        for (channel, value) in source.pixels[sy * source.size[0] + sx]
                            .to_array()
                            .into_iter()
                            .enumerate()
                        {
                            sum[channel] += u32::from(value);
                        }
                        count += 1;
                    }
                }
                let [r, g, b, a] = sum.map(|total| ((total + count / 2) / count) as u8);
                target.pixels[y * size[0] + x] = egui::Color32::from_rgba_premultiplied(r, g, b, a);
            }
        }
        levels.push(Arc::new(target));
    }
    levels
}

/// Mean of every opaque pixel, matching how Java's list renderer reduces a
/// texture to a single colour when it has no room to draw the image.
fn average_color(image: &ColorImage) -> egui::Color32 {
    let mut totals = [0u64; 3];
    let mut counted = 0u64;
    for pixel in &image.pixels {
        if pixel.a() == 0 {
            continue;
        }
        totals[0] += u64::from(pixel.r());
        totals[1] += u64::from(pixel.g());
        totals[2] += u64::from(pixel.b());
        counted += 1;
    }
    if counted == 0 {
        return egui::Color32::GRAY;
    }
    let channel = |total: u64| u8::try_from(total / counted).unwrap_or(u8::MAX);
    egui::Color32::from_rgb(channel(totals[0]), channel(totals[1]), channel(totals[2]))
}

#[cfg(test)]
mod tests {
    #[test]
    fn mipmaps_filter_small_details_without_darkening_transparent_edges() {
        let source = Arc::new(ColorImage::new(
            [2, 2],
            vec![
                egui::Color32::WHITE,
                egui::Color32::BLACK,
                egui::Color32::BLACK,
                egui::Color32::WHITE,
            ],
        ));
        let levels = texture_mipmaps(Arc::clone(&source));
        assert!(Arc::ptr_eq(&levels[0], &source));
        assert_eq!(levels[1].size, [1, 1]);
        assert_eq!(levels[1].pixels[0], egui::Color32::from_gray(128));
        let levels = texture_mipmaps(Arc::new(ColorImage::new(
            [2, 1],
            vec![egui::Color32::WHITE, egui::Color32::TRANSPARENT],
        )));
        assert_eq!(
            levels[1].pixels[0],
            egui::Color32::from_rgba_premultiplied(128, 128, 128, 128)
        );
    }

    #[test]
    fn recent_texture_locator_is_stable_after_preference_round_trip() {
        let cache = super::TextureImageCache::default();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/textures/grass.jpg");
        let direct = sh3d_core::ContentProperty(path.to_string_lossy().into_owned());
        let remembered = cache.persistent_locator(&direct);
        assert!(!remembered.0.contains("/../"));
        assert_eq!(cache.persistent_locator(&remembered), remembered);
        let archive = sh3d_core::ContentProperty(
            sh3d_content::jar_entry_url(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../home.sh3d"),
                "1/texture.png",
            )
            .unwrap(),
        );
        let remembered = cache.persistent_locator(&archive);
        assert_eq!(cache.persistent_locator(&remembered), remembered);
    }

    #[test]
    fn catalog_material_texture_resolves_beside_the_selected_model() {
        let library = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/beds.sh3f");
        let model = sh3d_content::ContentRef::simple_zip_entry(&library, "1/bassinet/bassinet.obj");
        let locator = super::model_texture_locator(&model, "white_fabric_texture.jpg").unwrap();
        let bytes = sh3d_content::ContentRef::parse_url(&locator)
            .unwrap()
            .read_bytes()
            .unwrap();
        assert!(image::load_from_memory(&bytes).is_ok());
        let home_model = sh3d_content::ContentRef::home_entry(&library, "1/bassinet/bassinet.obj");
        assert_eq!(
            super::model_texture_locator(&home_model, "bassinet/white_fabric_texture.jpg"),
            Some(locator)
        );
    }

    use super::*;

    fn java_texture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/textures")
            .join(name)
    }

    #[test]
    fn decodes_a_built_in_java_texture_image() {
        let path = java_texture("woodenFloor.jpg");
        assert!(path.is_file(), "{} must exist", path.display());
        let image = decode(&ContentRef::file(&path)).expect("the JPEG must decode");
        assert!(image.width() > 0 && image.height() > 0);
        assert!(image.width() <= MAX_EDGE as usize && image.height() <= MAX_EDGE as usize);
    }

    #[test]
    fn every_built_in_texture_image_decodes() {
        let catalog = sh3d_catalog::load_builtin_textures_catalog(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .join("sweethome3d-code-r9047-trunk/SweetHome3D/src"),
            &sh3d_catalog::CatalogLocale::en_us(),
        )
        .expect("the textures catalog must load");
        assert_eq!(catalog.textures.len(), 26);
        for texture in &catalog.textures {
            let path = texture.image.source_path.as_ref().unwrap();
            assert!(
                decode(&ContentRef::file(path)).is_some(),
                "{} must decode",
                texture.name
            );
        }
    }

    #[test]
    fn absolute_paths_are_not_mistaken_for_urls() {
        assert!(!has_url_scheme("C:/textures/oak.jpg"));
        assert!(has_url_scheme("jar:file:///library.sh3t!/oak.jpg"));
        assert!(!has_url_scheme("Textures/oak.jpg"));
    }

    #[test]
    fn relative_entries_resolve_against_the_home_archive() {
        let mut cache = TextureImageCache::default();
        cache.set_home_path(Some(PathBuf::from("D:/homes/house.sh3d")));
        let content = cache.content_ref("Texture-1.jpg").expect("resolved entry");
        assert!(matches!(
            content.locator(),
            sh3d_content::ContentLocator::ZipEntry { .. }
        ));
        assert!(
            TextureImageCache::default()
                .content_ref("Texture-1.jpg")
                .is_none(),
            "a relative entry without a home path cannot be resolved"
        );
    }

    #[test]
    fn decoding_is_scheduled_off_the_calling_thread() {
        let path = java_texture("woodenFloor.jpg");
        let locator = path.to_string_lossy().into_owned();
        let context = egui::Context::default();
        let mut cache = TextureImageCache::default();

        cache.start_decode(&context, &locator);

        assert_eq!(cache.pending_locator.as_deref(), Some(locator.as_str()));
        assert!(cache.receiver.is_some());
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn texture_uploads_are_limited_to_one_per_frame() {
        let context = egui::Context::default();
        let image = || ColorImage::filled([1, 1], egui::Color32::WHITE);
        let mut cache = TextureImageCache {
            ready: Some(DecodeResult {
                locator: "first".to_owned(),
                image: Some(image()),
            }),
            ..TextureImageCache::default()
        };

        cache.poll_decode(&context);
        cache.ready = Some(DecodeResult {
            locator: "second".to_owned(),
            image: Some(image()),
        });
        cache.poll_decode(&context);

        assert!(cache.entries.contains_key("first"));
        assert!(!cache.entries.contains_key("second"));
        assert_eq!(
            cache.ready.as_ref().map(|result| result.locator.as_str()),
            Some("second")
        );
    }
}
