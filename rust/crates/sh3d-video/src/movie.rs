//! Minimal deterministic QuickTime MJPEG writer.

use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MjpegFrame {
    pub jpeg: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickTimeMode {
    /// Portable modern ordering with `ftyp`, media first, and explicit sync samples.
    Modern,
    /// Byte-compatible JMF/JPEGImagesToVideo atom layout used by Sweet Home 3D r9047.
    JavaMediaFramework,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickTimeOptions {
    pub max_frames: usize,
    pub max_frame_bytes: usize,
    pub max_movie_bytes: usize,
    pub mode: QuickTimeMode,
}

impl Default for QuickTimeOptions {
    fn default() -> Self {
        Self {
            max_frames: 1_000_000,
            max_frame_bytes: 128 * 1024 * 1024,
            // This writer deliberately uses 32-bit `stco` chunk offsets.
            max_movie_bytes: 4_000_000_000,
            mode: QuickTimeMode::Modern,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickTimeMovie {
    pub bytes: Vec<u8>,
    pub width: u16,
    pub height: u16,
    pub frame_rate: u32,
    pub frame_count: usize,
}

impl QuickTimeMovie {
    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        self.bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum MovieError {
    #[error("movie dimensions, frame rate, and frame list must be nonzero")]
    Invalid,
    #[error("movie limit exceeded: {0}")]
    Limit(&'static str),
    #[error("frame {index} isn't a complete JPEG image")]
    InvalidJpeg { index: usize },
}

pub fn mux_mjpeg_mov(
    width: u16,
    height: u16,
    frame_rate: u32,
    frames: &[MjpegFrame],
    options: &QuickTimeOptions,
) -> Result<QuickTimeMovie, MovieError> {
    if options.mode == QuickTimeMode::JavaMediaFramework {
        return mux_jmf_mjpeg_mov(width, height, frame_rate, frames, options);
    }
    validate_movie(width, height, frame_rate, frames, options)?;
    mux_modern_mjpeg_mov(width, height, frame_rate, frames, options)
}

fn mux_modern_mjpeg_mov(
    width: u16,
    height: u16,
    frame_rate: u32,
    frames: &[MjpegFrame],
    options: &QuickTimeOptions,
) -> Result<QuickTimeMovie, MovieError> {
    let media_bytes = frames.iter().map(|frame| frame.jpeg.len()).sum::<usize>();
    let sample_sizes = frames
        .iter()
        .map(|frame| frame.jpeg.len() as u32)
        .collect::<Vec<_>>();
    if width == 0 || height == 0 || frame_rate == 0 || frames.is_empty() {
        return Err(MovieError::Invalid);
    }

    let ftyp = atom(
        *b"ftyp",
        &[b'q', b't', b' ', b' ', 0, 0, 0, 0, b'q', b't', b' ', b' '],
    )?;
    let mdat_size = media_bytes
        .checked_add(8)
        .ok_or(MovieError::Limit("movie bytes"))?;
    if mdat_size > u32::MAX as usize {
        return Err(MovieError::Limit("32-bit mdat"));
    }
    let mut chunk_offsets = Vec::with_capacity(frames.len());
    let mut chunk_offset = ftyp
        .len()
        .checked_add(8)
        .ok_or(MovieError::Limit("32-bit chunk offset"))?;
    for frame in frames {
        if chunk_offset > u32::MAX as usize {
            return Err(MovieError::Limit("32-bit chunk offset"));
        }
        chunk_offsets.push(chunk_offset as u32);
        chunk_offset = chunk_offset
            .checked_add(frame.jpeg.len())
            .ok_or(MovieError::Limit("movie bytes"))?;
    }
    let moov = movie_atom(
        width,
        height,
        frame_rate,
        frames.len() as u32,
        &sample_sizes,
        &chunk_offsets,
    )?;
    let final_size = ftyp
        .len()
        .checked_add(mdat_size)
        .and_then(|size| size.checked_add(moov.len()))
        .ok_or(MovieError::Limit("movie bytes"))?;
    if final_size > options.max_movie_bytes || final_size > u32::MAX as usize {
        return Err(MovieError::Limit("movie bytes"));
    }
    let mut bytes = Vec::with_capacity(final_size);
    bytes.extend_from_slice(&ftyp);
    put_u32(&mut bytes, mdat_size as u32);
    bytes.extend_from_slice(b"mdat");
    for frame in frames {
        bytes.extend_from_slice(&frame.jpeg);
    }
    debug_assert_eq!(bytes.len() + moov.len(), final_size);
    bytes.extend_from_slice(&moov);
    Ok(QuickTimeMovie {
        bytes,
        width,
        height,
        frame_rate,
        frame_count: frames.len(),
    })
}

fn validate_movie(
    width: u16,
    height: u16,
    frame_rate: u32,
    frames: &[MjpegFrame],
    options: &QuickTimeOptions,
) -> Result<(), MovieError> {
    if width == 0 || height == 0 || frame_rate == 0 || frames.is_empty() {
        return Err(MovieError::Invalid);
    }
    if frames.len() > options.max_frames || frames.len() > u32::MAX as usize {
        return Err(MovieError::Limit("frame count"));
    }
    let mut media_bytes = 0_usize;
    for (index, frame) in frames.iter().enumerate() {
        if frame.jpeg.len() > options.max_frame_bytes || frame.jpeg.len() > u32::MAX as usize {
            return Err(MovieError::Limit("frame bytes"));
        }
        if !frame.jpeg.starts_with(&[0xff, 0xd8]) || !frame.jpeg.ends_with(&[0xff, 0xd9]) {
            return Err(MovieError::InvalidJpeg { index });
        }
        media_bytes = media_bytes
            .checked_add(frame.jpeg.len())
            .ok_or(MovieError::Limit("movie bytes"))?;
    }
    if media_bytes > options.max_movie_bytes {
        return Err(MovieError::Limit("movie bytes"));
    }
    Ok(())
}

fn mux_jmf_mjpeg_mov(
    width: u16,
    height: u16,
    frame_rate: u32,
    frames: &[MjpegFrame],
    options: &QuickTimeOptions,
) -> Result<QuickTimeMovie, MovieError> {
    validate_movie(width, height, frame_rate, frames, options)?;
    const TIMESCALE: u32 = 60_000;
    let sample_duration = TIMESCALE / frame_rate;
    if sample_duration == 0 {
        return Err(MovieError::Invalid);
    }
    let frame_count = frames.len() as u32;
    let duration = sample_duration
        .checked_mul(frame_count)
        .ok_or(MovieError::Limit("movie duration"))?;
    let sample_sizes = frames
        .iter()
        .map(|frame| frame.jpeg.len() as u32)
        .collect::<Vec<_>>();
    let placeholder_offsets = vec![0; frames.len()];
    let provisional = jmf_movie_atom(
        width,
        height,
        duration,
        sample_duration,
        &sample_sizes,
        &placeholder_offsets,
    )?;
    let mut next_offset = provisional
        .len()
        .checked_add(8)
        .ok_or(MovieError::Limit("32-bit chunk offset"))?;
    let mut chunk_offsets = Vec::with_capacity(frames.len());
    for frame in frames {
        if next_offset > u32::MAX as usize {
            return Err(MovieError::Limit("32-bit chunk offset"));
        }
        chunk_offsets.push(next_offset as u32);
        next_offset = next_offset
            .checked_add(frame.jpeg.len())
            .ok_or(MovieError::Limit("movie bytes"))?;
    }
    let moov = jmf_movie_atom(
        width,
        height,
        duration,
        sample_duration,
        &sample_sizes,
        &chunk_offsets,
    )?;
    debug_assert_eq!(moov.len(), provisional.len());
    let media_bytes = sample_sizes
        .iter()
        .map(|size| *size as usize)
        .sum::<usize>();
    let mdat_size = media_bytes
        .checked_add(8)
        .ok_or(MovieError::Limit("movie bytes"))?;
    let final_size = moov
        .len()
        .checked_add(mdat_size)
        .ok_or(MovieError::Limit("movie bytes"))?;
    if mdat_size > u32::MAX as usize
        || final_size > options.max_movie_bytes
        || final_size > u32::MAX as usize
    {
        return Err(MovieError::Limit("movie bytes"));
    }
    let mut bytes = Vec::with_capacity(final_size);
    bytes.extend_from_slice(&moov);
    put_u32(&mut bytes, mdat_size as u32);
    bytes.extend_from_slice(b"mdat");
    for frame in frames {
        bytes.extend_from_slice(&frame.jpeg);
    }
    Ok(QuickTimeMovie {
        bytes,
        width,
        height,
        frame_rate,
        frame_count: frames.len(),
    })
}

fn jmf_movie_atom(
    width: u16,
    height: u16,
    duration: u32,
    sample_duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let mvhd = jmf_movie_header(duration)?;
    let trak = jmf_track_atom(
        width,
        height,
        duration,
        sample_duration,
        sample_sizes,
        chunk_offsets,
    )?;
    atom(*b"moov", &[mvhd, trak].concat())
}

fn jmf_movie_header(duration: u32) -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::with_capacity(100);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 60_000);
    put_u32(&mut payload, duration);
    put_u32(&mut payload, 0x0001_0000);
    put_u16(&mut payload, 0x00ff);
    put_u16(&mut payload, 0);
    payload.extend_from_slice(&[0; 8]);
    identity_matrix(&mut payload);
    payload.extend_from_slice(&[0; 24]);
    put_u32(&mut payload, 3);
    full_atom(*b"mvhd", 0, 0, &payload)
}

fn jmf_track_atom(
    width: u16,
    height: u16,
    duration: u32,
    sample_duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let tkhd = jmf_track_header(width, height, duration)?;
    let mdia = jmf_media_atom(
        width,
        height,
        duration,
        sample_duration,
        sample_sizes,
        chunk_offsets,
    )?;
    atom(*b"trak", &[tkhd, mdia].concat())
}

fn jmf_track_header(width: u16, height: u16, duration: u32) -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::with_capacity(80);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 1);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, duration);
    payload.extend_from_slice(&[0; 8]);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    identity_matrix(&mut payload);
    put_u32(&mut payload, u32::from(width) << 16);
    put_u32(&mut payload, u32::from(height) << 16);
    full_atom(*b"tkhd", 0, 3, &payload)
}

fn jmf_media_atom(
    width: u16,
    height: u16,
    duration: u32,
    sample_duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let mdhd = jmf_media_header(duration)?;
    let hdlr = jmf_handler_atom(*b"mhlr", *b"vide")?;
    let minf = jmf_media_information(width, height, sample_duration, sample_sizes, chunk_offsets)?;
    atom(*b"mdia", &[mdhd, hdlr, minf].concat())
}

fn jmf_media_header(duration: u32) -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::with_capacity(20);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 60_000);
    put_u32(&mut payload, duration);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    full_atom(*b"mdhd", 0, 1, &payload)
}

fn jmf_handler_atom(component_type: [u8; 4], subtype: [u8; 4]) -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::with_capacity(24);
    payload.extend_from_slice(&component_type);
    payload.extend_from_slice(&subtype);
    payload.extend_from_slice(b"    ");
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 0);
    payload.extend_from_slice(b"    ");
    full_atom(*b"hdlr", 0, 0, &payload)
}

fn jmf_media_information(
    width: u16,
    height: u16,
    sample_duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let mut vmhd_payload = Vec::with_capacity(8);
    put_u16(&mut vmhd_payload, 0x0040);
    put_u16(&mut vmhd_payload, 0x8000);
    put_u16(&mut vmhd_payload, 0x8000);
    put_u16(&mut vmhd_payload, 0x8000);
    let vmhd = full_atom(*b"vmhd", 0, 1, &vmhd_payload)?;
    let hdlr = jmf_handler_atom(*b"dhlr", *b"alis")?;
    let dinf = jmf_data_information()?;
    let stbl = jmf_sample_table(width, height, sample_duration, sample_sizes, chunk_offsets)?;
    atom(*b"minf", &[vmhd, hdlr, dinf, stbl].concat())
}

fn jmf_data_information() -> Result<Vec<u8>, MovieError> {
    let alias = full_atom(*b"alis", 0, 1, &[])?;
    let mut payload = Vec::with_capacity(4 + alias.len());
    put_u32(&mut payload, 1);
    payload.extend_from_slice(&alias);
    let dref = full_atom(*b"dref", 0, 0, &payload)?;
    atom(*b"dinf", &dref)
}

fn jmf_sample_table(
    width: u16,
    height: u16,
    sample_duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let entry = jmf_jpeg_sample_entry(width, height)?;
    let mut stsd_payload = Vec::with_capacity(4 + entry.len());
    put_u32(&mut stsd_payload, 1);
    stsd_payload.extend_from_slice(&entry);
    let stsd = full_atom(*b"stsd", 0, 0, &stsd_payload)?;

    let mut stts_payload = Vec::with_capacity(12);
    put_u32(&mut stts_payload, 1);
    put_u32(&mut stts_payload, sample_sizes.len() as u32);
    put_u32(&mut stts_payload, sample_duration);
    let stts = full_atom(*b"stts", 0, 0, &stts_payload)?;

    let mut stsc_payload = Vec::with_capacity(16);
    put_u32(&mut stsc_payload, 1);
    put_u32(&mut stsc_payload, 1);
    put_u32(&mut stsc_payload, 1);
    put_u32(&mut stsc_payload, 1);
    let stsc = full_atom(*b"stsc", 0, 0, &stsc_payload)?;

    let constant_size = sample_sizes
        .first()
        .copied()
        .filter(|first| sample_sizes.iter().all(|size| size == first));
    let mut stsz_payload = Vec::with_capacity(8 + sample_sizes.len() * 4);
    put_u32(&mut stsz_payload, constant_size.unwrap_or(0));
    put_u32(&mut stsz_payload, sample_sizes.len() as u32);
    if constant_size.is_none() {
        for size in sample_sizes {
            put_u32(&mut stsz_payload, *size);
        }
    }
    let stsz = full_atom(*b"stsz", 0, 0, &stsz_payload)?;

    let mut stco_payload = Vec::with_capacity(4 + chunk_offsets.len() * 4);
    put_u32(&mut stco_payload, chunk_offsets.len() as u32);
    for offset in chunk_offsets {
        put_u32(&mut stco_payload, *offset);
    }
    let stco = full_atom(*b"stco", 0, 0, &stco_payload)?;
    atom(*b"stbl", &[stsd, stts, stsc, stsz, stco].concat())
}

fn jmf_jpeg_sample_entry(width: u16, height: u16) -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::with_capacity(78);
    payload.extend_from_slice(&[0; 6]);
    put_u16(&mut payload, 1);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    payload.extend_from_slice(b"appl");
    put_u32(&mut payload, 0x0000_03ff);
    put_u32(&mut payload, 0x0000_03ff);
    put_u16(&mut payload, width);
    put_u16(&mut payload, height);
    put_u32(&mut payload, 72 << 16);
    put_u32(&mut payload, 72 << 16);
    put_u32(&mut payload, 0);
    put_u16(&mut payload, 1);
    let mut compressor = [b' '; 32];
    compressor[..4].copy_from_slice(b"jpeg");
    payload.extend_from_slice(&compressor);
    put_u16(&mut payload, 24);
    put_u16(&mut payload, u16::MAX);
    atom(*b"jpeg", &payload)
}
fn movie_atom(
    width: u16,
    height: u16,
    timescale: u32,
    duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let mvhd = movie_header(timescale, duration)?;
    let trak = track_atom(
        width,
        height,
        timescale,
        duration,
        sample_sizes,
        chunk_offsets,
    )?;
    atom(*b"moov", &[mvhd, trak].concat())
}

fn movie_header(timescale: u32, duration: u32) -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::with_capacity(100);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, timescale);
    put_u32(&mut payload, duration);
    put_u32(&mut payload, 0x0001_0000);
    put_u16(&mut payload, 0x0100);
    put_u16(&mut payload, 0);
    payload.extend_from_slice(&[0; 8]);
    identity_matrix(&mut payload);
    payload.extend_from_slice(&[0; 24]);
    put_u32(&mut payload, 2);
    full_atom(*b"mvhd", 0, 0, &payload)
}

fn track_atom(
    width: u16,
    height: u16,
    timescale: u32,
    duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let tkhd = track_header(width, height, duration)?;
    let mdia = media_atom(
        width,
        height,
        timescale,
        duration,
        sample_sizes,
        chunk_offsets,
    )?;
    atom(*b"trak", &[tkhd, mdia].concat())
}

fn track_header(width: u16, height: u16, duration: u32) -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::with_capacity(80);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 1);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, duration);
    payload.extend_from_slice(&[0; 8]);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    identity_matrix(&mut payload);
    put_u32(&mut payload, u32::from(width) << 16);
    put_u32(&mut payload, u32::from(height) << 16);
    full_atom(*b"tkhd", 0, 0x0000_0007, &payload)
}

fn media_atom(
    width: u16,
    height: u16,
    timescale: u32,
    duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let mdhd = media_header(timescale, duration)?;
    let hdlr = handler_atom()?;
    let minf = media_information(width, height, duration, sample_sizes, chunk_offsets)?;
    atom(*b"mdia", &[mdhd, hdlr, minf].concat())
}

fn media_header(timescale: u32, duration: u32) -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::with_capacity(20);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, timescale);
    put_u32(&mut payload, duration);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    full_atom(*b"mdhd", 0, 0, &payload)
}

fn handler_atom() -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::new();
    put_u32(&mut payload, 0);
    payload.extend_from_slice(b"vide");
    payload.extend_from_slice(&[0; 12]);
    payload.extend_from_slice(b"VideoHandler\0");
    full_atom(*b"hdlr", 0, 0, &payload)
}

fn media_information(
    width: u16,
    height: u16,
    duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let mut vmhd_payload = Vec::new();
    put_u16(&mut vmhd_payload, 0);
    put_u16(&mut vmhd_payload, 0);
    put_u16(&mut vmhd_payload, 0);
    put_u16(&mut vmhd_payload, 0);
    let vmhd = full_atom(*b"vmhd", 0, 1, &vmhd_payload)?;
    let dinf = data_information()?;
    let stbl = sample_table(width, height, duration, sample_sizes, chunk_offsets)?;
    atom(*b"minf", &[vmhd, dinf, stbl].concat())
}

fn data_information() -> Result<Vec<u8>, MovieError> {
    let url = full_atom(*b"url ", 0, 1, &[])?;
    let mut dref_payload = Vec::new();
    put_u32(&mut dref_payload, 1);
    dref_payload.extend_from_slice(&url);
    let dref = full_atom(*b"dref", 0, 0, &dref_payload)?;
    atom(*b"dinf", &dref)
}

fn sample_table(
    width: u16,
    height: u16,
    duration: u32,
    sample_sizes: &[u32],
    chunk_offsets: &[u32],
) -> Result<Vec<u8>, MovieError> {
    let entry = jpeg_sample_entry(width, height)?;
    let mut stsd_payload = Vec::new();
    put_u32(&mut stsd_payload, 1);
    stsd_payload.extend_from_slice(&entry);
    let stsd = full_atom(*b"stsd", 0, 0, &stsd_payload)?;

    let mut stts_payload = Vec::new();
    put_u32(&mut stts_payload, 1);
    put_u32(&mut stts_payload, duration);
    put_u32(&mut stts_payload, 1);
    let stts = full_atom(*b"stts", 0, 0, &stts_payload)?;

    let mut stsc_payload = Vec::new();
    put_u32(&mut stsc_payload, 1);
    put_u32(&mut stsc_payload, 1);
    put_u32(&mut stsc_payload, 1);
    put_u32(&mut stsc_payload, 1);
    let stsc = full_atom(*b"stsc", 0, 0, &stsc_payload)?;

    let mut stsz_payload = Vec::new();
    put_u32(&mut stsz_payload, 0);
    put_u32(&mut stsz_payload, sample_sizes.len() as u32);
    for size in sample_sizes {
        put_u32(&mut stsz_payload, *size);
    }
    let stsz = full_atom(*b"stsz", 0, 0, &stsz_payload)?;

    let mut stco_payload = Vec::new();
    put_u32(&mut stco_payload, chunk_offsets.len() as u32);
    for offset in chunk_offsets {
        put_u32(&mut stco_payload, *offset);
    }
    let stco = full_atom(*b"stco", 0, 0, &stco_payload)?;

    let mut stss_payload = Vec::new();
    put_u32(&mut stss_payload, sample_sizes.len() as u32);
    for sample in 1..=sample_sizes.len() as u32 {
        put_u32(&mut stss_payload, sample);
    }
    let stss = full_atom(*b"stss", 0, 0, &stss_payload)?;
    atom(*b"stbl", &[stsd, stts, stsc, stsz, stco, stss].concat())
}

fn jpeg_sample_entry(width: u16, height: u16) -> Result<Vec<u8>, MovieError> {
    let mut payload = Vec::with_capacity(78);
    payload.extend_from_slice(&[0; 6]);
    put_u16(&mut payload, 1);
    put_u16(&mut payload, 0);
    put_u16(&mut payload, 0);
    payload.extend_from_slice(b"rust");
    put_u32(&mut payload, 0);
    put_u32(&mut payload, 0x0000_0200);
    put_u16(&mut payload, width);
    put_u16(&mut payload, height);
    put_u32(&mut payload, 72 << 16);
    put_u32(&mut payload, 72 << 16);
    put_u32(&mut payload, 0);
    put_u16(&mut payload, 1);
    let mut compressor = [0_u8; 32];
    let name = b"Deterministic MJPEG";
    compressor[0] = name.len() as u8;
    compressor[1..1 + name.len()].copy_from_slice(name);
    payload.extend_from_slice(&compressor);
    put_u16(&mut payload, 24);
    put_u16(&mut payload, u16::MAX);
    atom(*b"jpeg", &payload)
}

fn identity_matrix(output: &mut Vec<u8>) {
    for value in [0x0001_0000_u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
        put_u32(output, value);
    }
}

fn full_atom(
    kind: [u8; 4],
    version: u8,
    flags: u32,
    payload: &[u8],
) -> Result<Vec<u8>, MovieError> {
    let mut content = Vec::with_capacity(payload.len() + 4);
    content.push(version);
    content.extend_from_slice(&flags.to_be_bytes()[1..]);
    content.extend_from_slice(payload);
    atom(kind, &content)
}

fn atom(kind: [u8; 4], payload: &[u8]) -> Result<Vec<u8>, MovieError> {
    let size = payload
        .len()
        .checked_add(8)
        .filter(|size| *size <= u32::MAX as usize)
        .ok_or(MovieError::Limit("atom bytes"))?;
    let mut output = Vec::with_capacity(size);
    put_u32(&mut output, size as u32);
    output.extend_from_slice(&kind);
    output.extend_from_slice(payload);
    Ok(output)
}

fn put_u16(output: &mut Vec<u8>, value: u16) {
    output.extend_from_slice(&value.to_be_bytes());
}

fn put_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_be_bytes());
}
