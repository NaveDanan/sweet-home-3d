use std::fs;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use thiserror::Error;

const SERVICE_CLASS: &str = "sh3d.video.ExactJpegService";
const SERVICE_SOURCE: &str = include_str!("../java/sh3d/video/ExactJpegService.java");
const ENCODE: i32 = 1;
const SHUTDOWN: i32 = -1;
const PROTOCOL_VERSION: i32 = 1;
const TOKEN_BYTES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JdkImageIoConfig {
    pub java: PathBuf,
    pub javac: PathBuf,
    pub cache_dir: PathBuf,
    pub required_java_version: Option<String>,
    pub required_writer_class: Option<String>,
    pub required_writer_vendor: Option<String>,
    pub required_writer_version: Option<String>,
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: usize,
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
    pub max_heap_mib: u32,
    pub request_timeout_millis: u64,
}

impl JdkImageIoConfig {
    #[must_use]
    pub fn bundled(workspace_root: impl AsRef<Path>) -> Self {
        let root = portable_windows_path(workspace_root.as_ref());
        Self {
            java: root.join(".tools/jdk8u502-b07/bin/java.exe"),
            javac: root.join(".tools/jdk8u502-b07/bin/javac.exe"),
            cache_dir: root.join("rust/target/sh3d-video-jdk-jpeg-service"),
            required_java_version: Some("1.8.0_502".into()),
            required_writer_class: Some("com.sun.imageio.plugins.jpeg.JPEGImageWriter".into()),
            required_writer_vendor: Some("Oracle Corporation".into()),
            required_writer_version: Some("0.5".into()),
            max_width: 8_192,
            max_height: 8_192,
            max_pixels: 33_554_432,
            max_input_bytes: 128 * 1024 * 1024,
            max_output_bytes: 128 * 1024 * 1024,
            max_heap_mib: 512,
            request_timeout_millis: 30_000,
        }
    }
}

fn portable_windows_path(path: &Path) -> PathBuf {
    let value = path.to_string_lossy();
    value
        .strip_prefix(r"\\?\")
        .map_or_else(|| path.to_owned(), PathBuf::from)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum JavaJpegSubsampling {
    #[default]
    ProviderDefault,
    Yuv444,
    Yuv422,
    Yuv420,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum JavaJpegMetadata {
    #[default]
    ProviderDefault,
    Comment(String),
    JfifDensity {
        unit: JavaJfifDensityUnit,
        x_density: u16,
        y_density: u16,
    },
    StripJfif,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum JavaJfifDensityUnit {
    #[default]
    AspectRatio,
    DotsPerInch,
    DotsPerCentimeter,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JavaJpegWriteOptions {
    /// `None` preserves `ImageIO.write(..., "JPEG", ...)` provider defaults.
    pub quality: Option<u8>,
    /// `None` preserves the provider default progressive mode.
    pub progressive: Option<bool>,
    pub subsampling: JavaJpegSubsampling,
    pub metadata: JavaJpegMetadata,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JdkImageIoProvider {
    pub java_version: String,
    pub writer_class: String,
    pub vendor: String,
    pub version: String,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum JdkImageIoError {
    #[error("JDK ImageIO configuration is invalid: {0}")]
    InvalidConfig(String),
    #[error("JDK ImageIO request is invalid: {0}")]
    InvalidRequest(&'static str),
    #[error("JDK ImageIO limit exceeded: {0}")]
    Limit(&'static str),
    #[error("JDK ImageIO helper failed: {0}")]
    Helper(String),
    #[error("JDK ImageIO helper protocol failed: {0}")]
    Protocol(String),
    #[error("JDK ImageIO helper timed out after {0} ms")]
    Timeout(u64),
}

#[derive(Clone)]
pub struct JdkImageIoEncoder {
    process: Arc<ImageIoProcess>,
}

impl std::fmt::Debug for JdkImageIoEncoder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JdkImageIoEncoder")
            .field("provider", &self.process.provider)
            .finish_non_exhaustive()
    }
}

impl JdkImageIoEncoder {
    pub fn launch(config: &JdkImageIoConfig) -> Result<Self, JdkImageIoError> {
        validate_config(config)?;
        let classes = ensure_compiled(config)?;
        let mut token = [0_u8; TOKEN_BYTES];
        getrandom::fill(&mut token).map_err(|error| {
            JdkImageIoError::Helper(format!("OS capability randomness failed: {error}"))
        })?;
        let token_hex = hex(&token);
        let mut child = Command::new(&config.java)
            .arg("-Djava.awt.headless=true")
            .arg("-Xms16m")
            .arg(format!("-Xmx{}m", config.max_heap_mib))
            .arg("-cp")
            .arg(classes)
            .arg(SERVICE_CLASS)
            .arg(PROTOCOL_VERSION.to_string())
            .arg(config.max_input_bytes.to_string())
            .arg(config.max_output_bytes.to_string())
            .env("SH3D_JPEG_CAPABILITY", token_hex)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                JdkImageIoError::Helper(format!("start bundled JDK JPEG helper: {error}"))
            })?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| JdkImageIoError::Helper("JDK JPEG helper has no stdin".into()))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| JdkImageIoError::Helper("JDK JPEG helper has no stdout".into()))?;
        let timeout = Duration::from_millis(config.request_timeout_millis);
        let (startup, output) =
            read_startup_with_timeout(&mut child, output, config.max_output_bytes, timeout)?;
        let provider = parse_startup(&startup, &token)?;
        let io = ProcessIo {
            input: BufWriter::new(input),
            output,
        };
        if config
            .required_java_version
            .as_ref()
            .is_some_and(|required| &provider.java_version != required)
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(JdkImageIoError::InvalidConfig(format!(
                "expected Java {}, got {}",
                config.required_java_version.as_deref().unwrap_or_default(),
                provider.java_version
            )));
        }
        if config
            .required_writer_class
            .as_ref()
            .is_some_and(|required| &provider.writer_class != required)
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(JdkImageIoError::InvalidConfig(format!(
                "expected JPEG writer {}, got {}",
                config.required_writer_class.as_deref().unwrap_or_default(),
                provider.writer_class
            )));
        }
        if config
            .required_writer_vendor
            .as_ref()
            .is_some_and(|required| &provider.vendor != required)
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(JdkImageIoError::InvalidConfig(format!(
                "expected JPEG writer vendor {}, got {}",
                config.required_writer_vendor.as_deref().unwrap_or_default(),
                provider.vendor
            )));
        }
        if config
            .required_writer_version
            .as_ref()
            .is_some_and(|required| &provider.version != required)
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(JdkImageIoError::InvalidConfig(format!(
                "expected JPEG writer version {}, got {}",
                config
                    .required_writer_version
                    .as_deref()
                    .unwrap_or_default(),
                provider.version
            )));
        }
        Ok(Self {
            process: Arc::new(ImageIoProcess {
                child: Mutex::new(child),
                io: Mutex::new(io),
                token,
                provider,
                max_width: config.max_width,
                max_height: config.max_height,
                max_pixels: config.max_pixels,
                max_input_bytes: config.max_input_bytes,
                max_output_bytes: config.max_output_bytes,
                request_timeout_millis: config.request_timeout_millis,
                failed: AtomicBool::new(false),
            }),
        })
    }

    #[must_use]
    pub fn provider(&self) -> &JdkImageIoProvider {
        &self.process.provider
    }

    pub fn encode_rgb(
        &self,
        width: u32,
        height: u32,
        rgb8: &[u8],
        options: &JavaJpegWriteOptions,
    ) -> Result<Vec<u8>, JdkImageIoError> {
        self.process
            .validate_request(width, height, rgb8, options)?;
        if self.process.failed.load(Ordering::Acquire) {
            return Err(JdkImageIoError::Helper(
                "JDK JPEG helper is no longer usable".into(),
            ));
        }
        let timeout = Duration::from_millis(self.process.request_timeout_millis);
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let result = self.process.encode_inner(width, height, rgb8, options);
                let _ = sender.send(result);
            });
            match receiver.recv_timeout(timeout) {
                Ok(result) => result,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.process.failed.store(true, Ordering::Release);
                    self.process.kill();
                    let _ = receiver.recv();
                    Err(JdkImageIoError::Timeout(
                        self.process.request_timeout_millis,
                    ))
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.process.failed.store(true, Ordering::Release);
                    Err(JdkImageIoError::Helper(
                        "JDK JPEG helper worker disconnected".into(),
                    ))
                }
            }
        })
    }

    pub fn encode_rgba(
        &self,
        width: u32,
        height: u32,
        rgba8: &[u8],
        options: &JavaJpegWriteOptions,
    ) -> Result<Vec<u8>, JdkImageIoError> {
        let pixels = usize::try_from(width)
            .ok()
            .and_then(|width| {
                usize::try_from(height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .ok_or(JdkImageIoError::Limit("pixels"))?;
        if rgba8.len()
            != pixels
                .checked_mul(4)
                .ok_or(JdkImageIoError::Limit("input bytes"))?
        {
            return Err(JdkImageIoError::InvalidRequest("RGBA byte count"));
        }
        let mut rgb = Vec::with_capacity(
            pixels
                .checked_mul(3)
                .ok_or(JdkImageIoError::Limit("input bytes"))?,
        );
        for pixel in rgba8.chunks_exact(4) {
            let alpha = u16::from(pixel[3]);
            rgb.push(((u16::from(pixel[0]) * alpha + 127) / 255) as u8);
            rgb.push(((u16::from(pixel[1]) * alpha + 127) / 255) as u8);
            rgb.push(((u16::from(pixel[2]) * alpha + 127) / 255) as u8);
        }
        self.encode_rgb(width, height, &rgb, options)
    }
}

struct ImageIoProcess {
    child: Mutex<Child>,
    io: Mutex<ProcessIo>,
    token: [u8; TOKEN_BYTES],
    provider: JdkImageIoProvider,
    max_width: u32,
    max_height: u32,
    max_pixels: usize,
    max_input_bytes: usize,
    max_output_bytes: usize,
    request_timeout_millis: u64,
    failed: AtomicBool,
}

struct ProcessIo {
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl ImageIoProcess {
    fn validate_request(
        &self,
        width: u32,
        height: u32,
        rgb8: &[u8],
        options: &JavaJpegWriteOptions,
    ) -> Result<(), JdkImageIoError> {
        if width == 0 || height == 0 {
            return Err(JdkImageIoError::InvalidRequest("dimensions"));
        }
        if width > self.max_width || height > self.max_height {
            return Err(JdkImageIoError::Limit("dimensions"));
        }
        let pixels = usize::try_from(width)
            .ok()
            .and_then(|width| {
                usize::try_from(height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .ok_or(JdkImageIoError::Limit("pixels"))?;
        if pixels > self.max_pixels {
            return Err(JdkImageIoError::Limit("pixels"));
        }
        let expected = pixels
            .checked_mul(3)
            .ok_or(JdkImageIoError::Limit("input bytes"))?;
        if rgb8.len() != expected {
            return Err(JdkImageIoError::InvalidRequest("RGB byte count"));
        }
        if expected > self.max_input_bytes {
            return Err(JdkImageIoError::Limit("input bytes"));
        }
        if options
            .quality
            .is_some_and(|quality| quality == 0 || quality > 100)
        {
            return Err(JdkImageIoError::InvalidRequest("quality"));
        }
        if let JavaJpegMetadata::Comment(comment) = &options.metadata
            && (comment.len() > 65_000 || !comment.is_ascii())
        {
            return Err(JdkImageIoError::InvalidRequest(
                "JPEG comments must be at most 65000 ASCII bytes",
            ));
        }
        if let JavaJpegMetadata::JfifDensity {
            x_density,
            y_density,
            ..
        } = &options.metadata
            && (*x_density == 0 || *y_density == 0)
        {
            return Err(JdkImageIoError::InvalidRequest("JFIF density"));
        }
        Ok(())
    }

    fn encode_inner(
        &self,
        width: u32,
        height: u32,
        rgb8: &[u8],
        options: &JavaJpegWriteOptions,
    ) -> Result<Vec<u8>, JdkImageIoError> {
        let mut io = self
            .io
            .lock()
            .map_err(|_| JdkImageIoError::Helper("JDK JPEG I/O mutex poisoned".into()))?;
        let request_length = request_length(rgb8.len(), options)?;
        write_u32(&mut io.input, request_length)?;
        write_i32(&mut io.input, ENCODE)?;
        io.input.write_all(&self.token).map_err(protocol_io)?;
        write_u32(&mut io.input, width)?;
        write_u32(&mut io.input, height)?;
        write_i32(&mut io.input, options.quality.map_or(-1, i32::from))?;
        write_i32(&mut io.input, options.progressive.map_or(-1, i32::from))?;
        write_i32(&mut io.input, subsampling_code(options.subsampling))?;
        let (metadata_code, metadata) = metadata_parts(&options.metadata);
        write_i32(&mut io.input, metadata_code)?;
        write_bytes(&mut io.input, &metadata)?;
        write_bytes(&mut io.input, rgb8)?;
        io.input.flush().map_err(protocol_io)?;
        let response = read_frame(&mut io.output, self.max_output_bytes)?;
        parse_encode_response(&response)
    }

    fn kill(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
        }
    }
}

impl Drop for ImageIoProcess {
    fn drop(&mut self) {
        if !self.failed.load(Ordering::Acquire)
            && let Ok(io) = self.io.get_mut()
        {
            let request_length = 4 + TOKEN_BYTES;
            let _ = write_u32(&mut io.input, request_length as u32);
            let _ = write_i32(&mut io.input, SHUTDOWN);
            let _ = io.input.write_all(&self.token);
            let _ = io.input.flush();
        }
        if let Ok(child) = self.child.get_mut() {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                    Err(_) => break,
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn validate_config(config: &JdkImageIoConfig) -> Result<(), JdkImageIoError> {
    if !config.java.is_file() || !config.javac.is_file() {
        return Err(JdkImageIoError::InvalidConfig(
            "bundled JDK java/javac executables are missing".into(),
        ));
    }
    if config.max_width == 0
        || config.max_height == 0
        || config.max_pixels == 0
        || config.max_input_bytes == 0
        || config.max_output_bytes == 0
        || config.max_heap_mib < 32
        || config.request_timeout_millis == 0
    {
        return Err(JdkImageIoError::InvalidConfig(
            "limits must be nonzero and heap must be at least 32 MiB".into(),
        ));
    }
    Ok(())
}

fn ensure_compiled(config: &JdkImageIoConfig) -> Result<PathBuf, JdkImageIoError> {
    let source = config
        .cache_dir
        .join("src/sh3d/video/ExactJpegService.java");
    let classes = config.cache_dir.join("classes");
    let class = classes.join("sh3d/video/ExactJpegService.class");
    if compiled_service_is_current(&source, &class) {
        return Ok(classes);
    }
    fs::create_dir_all(&config.cache_dir).map_err(|error| {
        JdkImageIoError::Helper(format!("create JDK JPEG cache directory: {error}"))
    })?;
    let _lock = CompileLock::acquire(
        config.cache_dir.join("compile.lock"),
        Duration::from_millis(config.request_timeout_millis),
    )?;
    if compiled_service_is_current(&source, &class) {
        return Ok(classes);
    }
    if let Some(parent) = source.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            JdkImageIoError::Helper(format!("create JDK JPEG source directory: {error}"))
        })?;
    }
    fs::create_dir_all(&classes).map_err(|error| {
        JdkImageIoError::Helper(format!("create JDK JPEG classes directory: {error}"))
    })?;
    fs::write(&source, SERVICE_SOURCE).map_err(|error| {
        JdkImageIoError::Helper(format!("write JDK JPEG helper source: {error}"))
    })?;
    let output = Command::new(&config.javac)
        .arg("-encoding")
        .arg("UTF-8")
        .arg("-source")
        .arg("1.8")
        .arg("-target")
        .arg("1.8")
        .arg("-d")
        .arg(&classes)
        .arg(&source)
        .output()
        .map_err(|error| JdkImageIoError::Helper(format!("compile JDK JPEG helper: {error}")))?;
    if !output.status.success() {
        return Err(JdkImageIoError::Helper(format!(
            "compile JDK JPEG helper failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(classes)
}

fn compiled_service_is_current(source: &Path, class: &Path) -> bool {
    class.is_file()
        && fs::read(source)
            .ok()
            .is_some_and(|bytes| bytes == SERVICE_SOURCE.as_bytes())
}

struct CompileLock(PathBuf);

impl CompileLock {
    fn acquire(path: PathBuf, timeout: Duration) -> Result<Self, JdkImageIoError> {
        let deadline = Instant::now() + timeout;
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if Instant::now() >= deadline {
                        return Err(JdkImageIoError::Timeout(
                            u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => {
                    return Err(JdkImageIoError::Helper(format!(
                        "lock JDK JPEG helper compilation: {error}"
                    )));
                }
            }
        }
    }
}

impl Drop for CompileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn request_length(
    rgb_length: usize,
    options: &JavaJpegWriteOptions,
) -> Result<u32, JdkImageIoError> {
    let (_, metadata) = metadata_parts(&options.metadata);
    let fixed = 4 + TOKEN_BYTES + 4 * 6;
    fixed
        .checked_add(4 + metadata.len())
        .and_then(|length| length.checked_add(4 + rgb_length))
        .and_then(|length| u32::try_from(length).ok())
        .ok_or(JdkImageIoError::Limit("request bytes"))
}

fn metadata_parts(metadata: &JavaJpegMetadata) -> (i32, Vec<u8>) {
    match metadata {
        JavaJpegMetadata::ProviderDefault => (0, Vec::new()),
        JavaJpegMetadata::Comment(comment) => (1, comment.as_bytes().to_vec()),
        JavaJpegMetadata::StripJfif => (2, Vec::new()),
        JavaJpegMetadata::JfifDensity {
            unit,
            x_density,
            y_density,
        } => {
            let unit = match unit {
                JavaJfifDensityUnit::AspectRatio => 0,
                JavaJfifDensityUnit::DotsPerInch => 1,
                JavaJfifDensityUnit::DotsPerCentimeter => 2,
            };
            let mut bytes = Vec::with_capacity(5);
            bytes.push(unit);
            bytes.extend_from_slice(&x_density.to_be_bytes());
            bytes.extend_from_slice(&y_density.to_be_bytes());
            (3, bytes)
        }
    }
}

fn read_startup_with_timeout(
    child: &mut Child,
    output: ChildStdout,
    max_output_bytes: usize,
    timeout: Duration,
) -> Result<(Vec<u8>, BufReader<ChildStdout>), JdkImageIoError> {
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut output = BufReader::new(output);
        let frame = read_frame(&mut output, max_output_bytes);
        let _ = sender.send((frame, output));
    });
    match receiver.recv_timeout(timeout) {
        Ok((frame, output)) => Ok((frame?, output)),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let _ = child.kill();
            let _ = receiver.recv();
            let _ = child.wait();
            Err(JdkImageIoError::Timeout(
                u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
            ))
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(JdkImageIoError::Helper(
            "JDK JPEG startup worker disconnected".into(),
        )),
    }
}

fn subsampling_code(subsampling: JavaJpegSubsampling) -> i32 {
    match subsampling {
        JavaJpegSubsampling::ProviderDefault => 0,
        JavaJpegSubsampling::Yuv444 => 1,
        JavaJpegSubsampling::Yuv422 => 2,
        JavaJpegSubsampling::Yuv420 => 3,
    }
}

fn parse_startup(
    response: &[u8],
    token: &[u8; TOKEN_BYTES],
) -> Result<JdkImageIoProvider, JdkImageIoError> {
    let mut cursor = Cursor::new(response);
    if cursor.u8()? != 1 {
        return Err(JdkImageIoError::Protocol(
            "JDK JPEG helper startup failed".into(),
        ));
    }
    if cursor.bytes(TOKEN_BYTES)? != token {
        return Err(JdkImageIoError::Protocol(
            "JDK JPEG helper capability handshake mismatch".into(),
        ));
    }
    let provider = JdkImageIoProvider {
        java_version: cursor.string()?,
        writer_class: cursor.string()?,
        vendor: cursor.string()?,
        version: cursor.string()?,
    };
    cursor.finish()?;
    Ok(provider)
}

fn parse_encode_response(response: &[u8]) -> Result<Vec<u8>, JdkImageIoError> {
    let mut cursor = Cursor::new(response);
    match cursor.u8()? {
        1 => {
            let bytes = cursor.length_prefixed_bytes()?.to_vec();
            cursor.finish()?;
            Ok(bytes)
        }
        0 => {
            let message = cursor.string()?;
            cursor.finish()?;
            Err(JdkImageIoError::Helper(message))
        }
        value => Err(JdkImageIoError::Protocol(format!(
            "invalid JDK JPEG response status {value}"
        ))),
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn u8(&mut self) -> Result<u8, JdkImageIoError> {
        let value = *self
            .bytes
            .get(self.offset)
            .ok_or_else(|| JdkImageIoError::Protocol("truncated response".into()))?;
        self.offset += 1;
        Ok(value)
    }

    fn u32(&mut self) -> Result<u32, JdkImageIoError> {
        let bytes = self.bytes(4)?;
        Ok(u32::from_be_bytes(bytes.try_into().map_err(|_| {
            JdkImageIoError::Protocol("truncated integer".into())
        })?))
    }

    fn bytes(&mut self, length: usize) -> Result<&'a [u8], JdkImageIoError> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or_else(|| JdkImageIoError::Protocol("response length overflow".into()))?;
        let bytes = self
            .bytes
            .get(self.offset..end)
            .ok_or_else(|| JdkImageIoError::Protocol("truncated response".into()))?;
        self.offset = end;
        Ok(bytes)
    }

    fn length_prefixed_bytes(&mut self) -> Result<&'a [u8], JdkImageIoError> {
        let length = usize::try_from(self.u32()?)
            .map_err(|_| JdkImageIoError::Protocol("response length overflow".into()))?;
        self.bytes(length)
    }

    fn string(&mut self) -> Result<String, JdkImageIoError> {
        String::from_utf8(self.length_prefixed_bytes()?.to_vec())
            .map_err(|error| JdkImageIoError::Protocol(error.to_string()))
    }

    fn finish(&self) -> Result<(), JdkImageIoError> {
        if self.offset == self.bytes.len() {
            Ok(())
        } else {
            Err(JdkImageIoError::Protocol(
                "trailing JDK JPEG response bytes".into(),
            ))
        }
    }
}

fn write_i32(output: &mut impl Write, value: i32) -> Result<(), JdkImageIoError> {
    output.write_all(&value.to_be_bytes()).map_err(protocol_io)
}

fn write_u32(output: &mut impl Write, value: u32) -> Result<(), JdkImageIoError> {
    output.write_all(&value.to_be_bytes()).map_err(protocol_io)
}

fn write_bytes(output: &mut impl Write, bytes: &[u8]) -> Result<(), JdkImageIoError> {
    let length = u32::try_from(bytes.len()).map_err(|_| JdkImageIoError::Limit("request bytes"))?;
    write_u32(output, length)?;
    output.write_all(bytes).map_err(protocol_io)
}

fn read_frame(input: &mut impl Read, max_length: usize) -> Result<Vec<u8>, JdkImageIoError> {
    let mut length = [0_u8; 4];
    input.read_exact(&mut length).map_err(protocol_io)?;
    let length = usize::try_from(u32::from_be_bytes(length))
        .map_err(|_| JdkImageIoError::Protocol("response length overflow".into()))?;
    if length > max_length {
        return Err(JdkImageIoError::Limit("output bytes"));
    }
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes).map_err(protocol_io)?;
    Ok(bytes)
}

fn protocol_io(error: std::io::Error) -> JdkImageIoError {
    JdkImageIoError::Protocol(error.to_string())
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut value = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        value.push(DIGITS[(byte >> 4) as usize] as char);
        value.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    value
}
