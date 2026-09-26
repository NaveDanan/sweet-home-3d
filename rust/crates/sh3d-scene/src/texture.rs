//! Bounded, renderer-neutral texture decoding for resolved model content.

use std::io::Cursor;

use image::{ImageReader, Limits};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureDecodeOptions {
    pub max_source_bytes: usize,
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: usize,
    pub max_decoded_bytes: usize,
}

impl Default for TextureDecodeOptions {
    fn default() -> Self {
        Self {
            max_source_bytes: 64 * 1024 * 1024,
            max_width: 8_192,
            max_height: 8_192,
            max_pixels: 16_777_216,
            max_decoded_bytes: 64 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneModelTexture {
    pub key: String,
    pub source_name: String,
    pub source_hash: u64,
    pub width: u32,
    pub height: u32,
    /// Top-to-bottom row-major straight-alpha RGBA8 pixels.
    pub rgba: Vec<u8>,
    pub has_alpha: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneTextureIssue {
    pub locator: String,
    pub message: String,
}

pub(crate) fn decode_texture(
    source_name: &str,
    bytes: &[u8],
    source_hash: u64,
    options: &TextureDecodeOptions,
) -> Result<SceneModelTexture, String> {
    if bytes.len() > options.max_source_bytes {
        return Err("texture source byte limit exceeded".into());
    }
    let dimensions_reader = reader(bytes, options)?;
    let (width, height) = dimensions_reader
        .into_dimensions()
        .map_err(|error| format!("unsupported or malformed texture: {error}"))?;
    let pixels = usize::try_from(width)
        .ok()
        .and_then(|width| {
            usize::try_from(height)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .ok_or_else(|| "texture pixel count overflow".to_owned())?;
    if pixels > options.max_pixels {
        return Err("texture pixel limit exceeded".into());
    }
    let decoded_bytes = pixels
        .checked_mul(4)
        .ok_or_else(|| "decoded texture byte count overflow".to_owned())?;
    if decoded_bytes > options.max_decoded_bytes {
        return Err("decoded texture byte limit exceeded".into());
    }

    let image = reader(bytes, options)?
        .decode()
        .map_err(|error| format!("unsupported or malformed texture: {error}"))?
        .into_rgba8();
    let rgba = image.into_raw();
    if rgba.len() != decoded_bytes {
        return Err("decoded texture size doesn't match its dimensions".into());
    }
    let has_alpha = rgba.chunks_exact(4).any(|pixel| pixel[3] != u8::MAX);
    Ok(SceneModelTexture {
        key: format!("texture:{source_hash:016x}:{width}x{height}"),
        source_name: source_name.to_owned(),
        source_hash,
        width,
        height,
        rgba,
        has_alpha,
    })
}

pub(crate) fn content_hash64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn reader<'a>(
    bytes: &'a [u8],
    options: &TextureDecodeOptions,
) -> Result<ImageReader<Cursor<&'a [u8]>>, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| format!("texture format detection failed: {error}"))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(options.max_width);
    limits.max_image_height = Some(options.max_height);
    limits.max_alloc = Some(options.max_decoded_bytes as u64);
    reader.limits(limits);
    Ok(reader)
}
