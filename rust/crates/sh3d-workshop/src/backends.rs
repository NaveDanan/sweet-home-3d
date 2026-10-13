//! Adapters for the local image-to-3D servers the workshop can drive.
//!
//! Native TRELLIS.2 owns one process per job. Legacy HTTP adapters remain for
//! existing installations. Those APIs accept one image and reject extra views
//! instead of silently discarding them.

use crate::asset::WorkshopAsset;
use crate::generator::{
    AssetGenerator, GeneratedAsset, GenerationError, GenerationProgress, GenerationQuality,
    GenerationRequest, GenerationStage,
};
use crate::gltf::{GltfLimits, decode_gltf};
use crate::http::{HttpClient, HttpLimits, HttpResponse, MultipartForm, ServerUrl};
use base64::Engine;
use serde_json::Value;
use std::time::{Duration, Instant};

/// The backends the workshop knows how to talk to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackendKind {
    /// Stage-loaded full TRELLIS.2 4B, for one reference photograph.
    #[default]
    NativeTrellis2,
    /// Trained multiview geometry and full RGB texture synthesis.
    NativeHunyuan3d,
    /// TRELLIS.2 through the MIT-licensed `trellis2cpp` server.
    Trellis2,
    /// The original bundled Hunyuan3D 2mini Turbo geometry server.
    Hunyuan3d,
}

impl BackendKind {
    pub const ALL: [Self; 4] = [
        Self::NativeTrellis2,
        Self::NativeHunyuan3d,
        Self::Trellis2,
        Self::Hunyuan3d,
    ];

    pub const fn is_native(self) -> bool {
        matches!(self, Self::NativeTrellis2 | Self::NativeHunyuan3d)
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NativeTrellis2 => "TRELLIS.2 4B",
            Self::NativeHunyuan3d => "Hunyuan3D 2mv + Paint 2.0",
            Self::Trellis2 => "TRELLIS.2 (trellis2cpp)",
            Self::Hunyuan3d => "Hunyuan3D 2mini Turbo (legacy)",
        }
    }

    /// The port each server listens on by default.
    #[must_use]
    pub const fn default_url(self) -> &'static str {
        match self {
            Self::NativeTrellis2 => "http://127.0.0.1:8743",
            Self::NativeHunyuan3d => "http://127.0.0.1:8744",
            Self::Trellis2 => "http://127.0.0.1:8742",
            Self::Hunyuan3d => "http://127.0.0.1:8081",
        }
    }

    /// A short note about the backend's licence, shown before it is enabled.
    #[must_use]
    pub const fn license_note(self) -> &'static str {
        match self {
            Self::NativeTrellis2 => {
                "TRELLIS.2 weights and runtime: MIT. DINOv3 image encoder: Meta DINOv3 licence."
            }
            Self::Trellis2 => {
                "TRELLIS.2 weights and server: MIT. Image encoder and other dependencies have separate licences."
            }
            Self::NativeHunyuan3d | Self::Hunyuan3d => {
                "Tencent Community Licence: not licensed for use in the EU, UK or South Korea, \
                 and requires a separate licence above 1 million monthly active users."
            }
        }
    }

    /// Builds a generator for this backend.
    pub fn generator(self, config: BackendConfig) -> Box<dyn AssetGenerator> {
        match self {
            Self::NativeTrellis2 => Box::new(crate::native::NativeTrellis2::new(
                crate::native::NativeRuntime::discover(),
            )),
            Self::NativeHunyuan3d => Box::new(crate::hunyuan::FullHunyuan3d::new(
                crate::hunyuan::HunyuanRuntime::discover(),
            )),
            Self::Trellis2 => Box::new(Trellis2Backend::new(config)),
            Self::Hunyuan3d => Box::new(Hunyuan3dBackend::new(config)),
        }
    }
}

/// Connection and polling settings shared by the backends.
#[derive(Clone, Debug)]
pub struct BackendConfig {
    pub url: ServerUrl,
    pub http: HttpLimits,
    pub poll_interval: Duration,
    /// Upper bound on a single generation, including queueing.
    pub total_timeout: Duration,
    pub gltf: GltfLimits,
}

impl BackendConfig {
    /// Builds a configuration from a base URL string.
    pub fn from_url(url: &str) -> Result<Self, GenerationError> {
        Ok(Self {
            url: ServerUrl::parse(url)?,
            ..Self::default()
        })
    }
}

impl Default for BackendConfig {
    fn default() -> Self {
        Self {
            url: ServerUrl::parse(BackendKind::Trellis2.default_url())
                .expect("the default backend URL parses"),
            http: HttpLimits::default(),
            poll_interval: Duration::from_millis(750),
            // A 1024-resolution generation takes minutes on a consumer GPU.
            total_timeout: Duration::from_secs(45 * 60),
            gltf: GltfLimits::default(),
        }
    }
}

/// The outcome of one poll of a server-side job.
enum Poll {
    Pending(GenerationProgress),
    Ready,
}

/// Polls a job until it finishes, reporting progress and honoring cancellation.
fn wait_for_job(
    config: &BackendConfig,
    progress: &mut dyn FnMut(GenerationProgress),
    cancelled: &dyn Fn() -> bool,
    mut poll: impl FnMut() -> Result<Poll, GenerationError>,
) -> Result<(), GenerationError> {
    let deadline = Instant::now() + config.total_timeout;
    loop {
        if cancelled() {
            return Err(GenerationError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(GenerationError::TimedOut(config.total_timeout));
        }
        match poll()? {
            Poll::Ready => return Ok(()),
            Poll::Pending(update) => progress(update),
        }
        // Sleep in slices so cancelling stays responsive between polls.
        let wake = Instant::now() + config.poll_interval;
        while Instant::now() < wake {
            if cancelled() {
                return Err(GenerationError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(50).min(config.poll_interval));
        }
    }
}

fn decode_json(response: &HttpResponse) -> Result<Value, GenerationError> {
    serde_json::from_slice(&response.body).map_err(|error| {
        GenerationError::Protocol(format!(
            "expected JSON but got {error} (body: {})",
            response.body_text()
        ))
    })
}

fn require_success(response: &HttpResponse, what: &str) -> Result<(), GenerationError> {
    if response.is_success() {
        return Ok(());
    }
    Err(GenerationError::Server(format!(
        "{what} failed with HTTP {}: {}",
        response.status,
        response.body_text()
    )))
}

/// Extracts a job identifier from the several shapes servers return.
fn job_id(value: &Value) -> Option<String> {
    fn scalar(value: &Value) -> Option<String> {
        match value {
            Value::String(text) if !text.is_empty() => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        }
    }
    for key in ["id", "uid", "job_id", "jobId", "task_id"] {
        if let Some(found) = value.get(key).and_then(scalar) {
            return Some(found);
        }
    }
    // Some builds nest the job object under a `job` key.
    value.get("job").and_then(|job| {
        ["id", "uid", "job_id"]
            .iter()
            .find_map(|key| job.get(*key).and_then(scalar))
    })
}

fn decode_generated(
    bytes: &[u8],
    config: &BackendConfig,
    backend: &str,
    started: Instant,
    progress: &mut dyn FnMut(GenerationProgress),
) -> Result<GeneratedAsset, GenerationError> {
    progress(GenerationProgress::stage(GenerationStage::Decoding));
    let decoded = decode_gltf(bytes, &config.gltf)?;
    let mut asset: WorkshopAsset = decoded.asset;
    // Generated assets arrive centered on their own origin at an arbitrary
    // scale; the catalog expects a model that rests on the ground plane.
    asset.center_on_ground();
    Ok(GeneratedAsset {
        glb: bytes.to_vec(),
        asset,
        diagnostics: decoded.diagnostics,
        backend: backend.to_owned(),
        generator: decoded.generator,
        elapsed: started.elapsed(),
        source_bytes: bytes.len(),
    })
}

/// Drives the `trellis2cpp` TRELLIS.2 server.
#[derive(Clone, Debug)]
pub struct Trellis2Backend {
    config: BackendConfig,
}

impl Trellis2Backend {
    #[must_use]
    pub fn new(config: BackendConfig) -> Self {
        Self { config }
    }

    fn client(&self) -> HttpClient {
        HttpClient::new(self.config.url.clone(), self.config.http)
    }

    /// Maps the workshop's quality tiers onto the server's resolution names.
    const fn quality(quality: GenerationQuality) -> &'static str {
        match quality {
            GenerationQuality::Coarse => "coarse",
            GenerationQuality::Standard => "512",
            GenerationQuality::High => "1024",
        }
    }
}

impl AssetGenerator for Trellis2Backend {
    fn name(&self) -> String {
        format!(
            "{} at {}",
            BackendKind::Trellis2.label(),
            self.config.url.authority()
        )
    }

    fn probe(&self) -> Result<String, GenerationError> {
        let response = self.client().get("/api/info")?;
        require_success(&response, "reading server info")?;
        let info = decode_json(&response)?;
        Ok(info.get("backend").and_then(Value::as_str).map_or_else(
            || "ready".to_owned(),
            |backend| format!("ready ({backend})"),
        ))
    }

    fn generate(
        &self,
        request: &GenerationRequest,
        progress: &mut dyn FnMut(GenerationProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<GeneratedAsset, GenerationError> {
        request.validate()?;
        if request.images.len() != 1 {
            return Err(GenerationError::InvalidRequest("This legacy server accepts one photo. Select the local workshop backend for multiple views.".to_owned()));
        }
        let started = Instant::now();
        let client = self.client();
        let image = request.primary_image().ok_or(GenerationError::NoImages)?;

        progress(GenerationProgress::stage(GenerationStage::Submitting));
        let mut form = MultipartForm::new();
        form.file("image", &image.name, "image/png", &image.inference_png()?)
            .text("quality", Self::quality(request.quality))
            .text("steps", &request.geometry_steps.to_string())
            .text("texture_steps", &request.texture_steps.to_string())
            .text("guidance", &format!("{:.3}", request.guidance))
            .text(
                "background",
                if request.remove_background {
                    "auto"
                } else {
                    "keep"
                },
            );
        if let Some(seed) = request.seed {
            form.text("seed", &seed.to_string());
        }
        let response = client.post_multipart("/api/generate", form)?;
        require_success(&response, "submitting the photo")?;
        let submitted = decode_json(&response)?;
        let id = job_id(&submitted).ok_or_else(|| {
            GenerationError::Protocol(format!(
                "the server didn't return a job id (body: {})",
                response.body_text()
            ))
        })?;

        progress(GenerationProgress::stage(GenerationStage::Queued));
        wait_for_job(&self.config, progress, cancelled, || {
            let response = client.get(&format!("/api/job/{id}"))?;
            require_success(&response, "reading job status")?;
            let job = decode_json(&response)?;
            let state = job.get("state").and_then(Value::as_str).unwrap_or_default();
            match state {
                "done" | "completed" | "success" => Ok(Poll::Ready),
                "error" | "failed" => Err(GenerationError::Server(
                    job.get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("the job failed without a message")
                        .to_owned(),
                )),
                _ => {
                    let stage = job.get("stage").and_then(Value::as_str).unwrap_or_default();
                    Ok(Poll::Pending(GenerationProgress {
                        stage: if state == "queued" {
                            GenerationStage::Queued
                        } else {
                            GenerationStage::from_server_stage(stage)
                        },
                        step: job
                            .get("step")
                            .and_then(Value::as_u64)
                            .map(|step| step as u32),
                        total: job
                            .get("total")
                            .and_then(Value::as_u64)
                            .map(|total| total as u32),
                        detail: (!stage.is_empty()).then(|| stage.to_owned()),
                    }))
                }
            }
        })?;

        progress(GenerationProgress::stage(GenerationStage::Downloading));
        // `components=largest` drops the stray floating shells that voxel
        // reconstruction can leave around a piece of furniture.
        let texture = request.texture_size.clamp(256, 4096);
        let response = client.get(&format!("/api/glb/{id}?tex={texture}&components=largest"))?;
        if let Some(error) = response.header("X-Trellis-Error") {
            return Err(GenerationError::Server(error.to_owned()));
        }
        require_success(&response, "downloading the model")?;
        decode_generated(
            &response.body,
            &self.config,
            BackendKind::Trellis2.label(),
            started,
            progress,
        )
    }
}

/// Drives the bundled Hunyuan3D 2mini Turbo geometry server.
#[derive(Clone, Debug)]
pub struct Hunyuan3dBackend {
    config: BackendConfig,
}

impl Hunyuan3dBackend {
    #[must_use]
    pub fn new(config: BackendConfig) -> Self {
        Self { config }
    }

    fn client(&self) -> HttpClient {
        HttpClient::new(self.config.url.clone(), self.config.http)
    }

    /// Maps quality onto the server's octree resolution, within its 64..512 range.
    const fn octree_resolution(quality: GenerationQuality) -> u32 {
        match quality {
            GenerationQuality::Coarse => 128,
            GenerationQuality::Standard | GenerationQuality::High => 256,
        }
    }
}

impl AssetGenerator for Hunyuan3dBackend {
    fn name(&self) -> String {
        format!(
            "{} at {}",
            BackendKind::Hunyuan3d.label(),
            self.config.url.authority()
        )
    }

    fn probe(&self) -> Result<String, GenerationError> {
        let client = self.client();
        let response = client.get("/health")?;
        if response.is_success() {
            let health = decode_json(&response)?;
            return Ok(health
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("ready")
                .to_owned());
        }
        // Hunyuan3D 2.0's official server predates the health endpoint. Its
        // OpenAPI document is still a strong readiness check because it is
        // published only after the model worker finished constructing.
        if response.status == 404 {
            let response = client.get("/openapi.json")?;
            require_success(&response, "reading the server API")?;
            let document = decode_json(&response)?;
            let paths = document.get("paths").and_then(Value::as_object);
            if paths.is_some_and(|paths| {
                paths.contains_key("/send") && paths.contains_key("/status/{uid}")
            }) {
                return Ok("ready (local Hunyuan3D)".to_owned());
            }
        }
        require_success(&response, "reading server health")?;
        unreachable!()
    }

    fn generate(
        &self,
        request: &GenerationRequest,
        progress: &mut dyn FnMut(GenerationProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<GeneratedAsset, GenerationError> {
        request.validate()?;
        if request.images.len() != 1 {
            return Err(GenerationError::InvalidRequest(
                "The legacy mini Turbo server accepts one photo.".to_owned(),
            ));
        }
        let started = Instant::now();
        let client = self.client();
        let image = request.primary_image().ok_or(GenerationError::NoImages)?;

        progress(GenerationProgress::stage(GenerationStage::Submitting));
        // This server takes the image as base64 inside a JSON body, and each
        // numeric field has a documented range that it validates strictly.
        let body = serde_json::json!({
            "image": base64::engine::general_purpose::STANDARD.encode(image.inference_png()?),
            "remove_background": request.remove_background,
            // The bundled low-VRAM server produces geometry. The desktop app
            // projects the primary source photo onto untextured results, which
            // avoids requiring a CUDA compiler and a second multi-gigabyte
            // paint model on every user's machine.
            "texture": false,
            "seed": request.seed.unwrap_or(1234) % u64::from(u32::MAX),
            "octree_resolution": Self::octree_resolution(request.quality),
            "num_inference_steps": request.geometry_steps.clamp(1, 5),
            "guidance_scale": request.guidance.clamp(0.1, 20.0),
            "face_count": request.face_budget.clamp(1_000, 100_000),
        });
        let response = client.post_json("/send", &body.to_string())?;
        require_success(&response, "submitting the photo")?;
        let submitted = decode_json(&response)?;
        let uid = job_id(&submitted).ok_or_else(|| {
            GenerationError::Protocol(format!(
                "the server didn't return a uid (body: {})",
                response.body_text()
            ))
        })?;

        progress(GenerationProgress::stage(GenerationStage::Queued));
        let mut encoded_model = None;
        wait_for_job(&self.config, progress, cancelled, || {
            let response = client.get(&format!("/status/{uid}"))?;
            require_success(&response, "reading job status")?;
            let status = decode_json(&response)?;
            match status
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default()
            {
                "completed" => {
                    encoded_model = status
                        .get("model_base64")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    Ok(Poll::Ready)
                }
                "error" => Err(GenerationError::Server(
                    status
                        .get("message")
                        .or_else(|| status.get("error"))
                        .and_then(Value::as_str)
                        .unwrap_or("the job failed without a message")
                        .to_owned(),
                )),
                // This server reports only a coarse phase, with no step counts.
                stage => Ok(Poll::Pending(GenerationProgress::stage(
                    GenerationStage::from_server_stage(stage),
                ))),
            }
        })?;

        progress(GenerationProgress::stage(GenerationStage::Downloading));
        let encoded = encoded_model.ok_or_else(|| {
            GenerationError::Protocol(
                "the server reported completion without returning a model".to_owned(),
            )
        })?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|error| {
                GenerationError::Protocol(format!("the returned model isn't valid base64: {error}"))
            })?;
        decode_generated(
            &bytes,
            &self.config,
            BackendKind::Hunyuan3d.label(),
            started,
            progress,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::SourceImage;
    use crate::testing::{TriangleGlb, solid_png};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;

    /// Reports whether a full HTTP request, including its declared body, has
    /// arrived. Works on raw bytes so binary bodies are counted exactly.
    fn request_is_complete(request: &[u8]) -> bool {
        let Some(header_end) = request
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map(|position| position + 4)
        else {
            return false;
        };
        let declared = String::from_utf8_lossy(&request[..header_end])
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        request.len() >= header_end + declared
    }

    /// A loopback server that answers requests by path prefix.
    struct ScriptedServer {
        url: ServerUrl,
        requests: Arc<Mutex<Vec<String>>>,
        shutdown: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    /// One route: a path prefix and the responses it serves in order.
    type Route = (&'static str, Vec<(u16, &'static str, Vec<u8>)>);

    impl ScriptedServer {
        fn start(routes: Vec<Route>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            listener.set_nonblocking(true).expect("nonblocking");
            let port = listener.local_addr().expect("addr").port();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let shutdown = Arc::new(AtomicBool::new(false));
            let thread_requests = Arc::clone(&requests);
            let thread_shutdown = Arc::clone(&shutdown);

            let handle = thread::spawn(move || {
                // Each route serves its responses in order, repeating the last.
                let mut served = vec![0usize; routes.len()];
                while !thread_shutdown.load(Ordering::Relaxed) {
                    let Ok((mut stream, _)) = listener.accept() else {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    // An accepted socket can inherit the listener's
                    // non-blocking mode, which would make the first read
                    // return WouldBlock and drop the request on the floor.
                    stream.set_nonblocking(false).expect("blocking");
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .expect("timeout");
                    let mut request = Vec::new();
                    let mut buffer = [0; 8192];
                    // Count raw bytes: the multipart body is binary, so a
                    // lossy string view would over-count and let the server
                    // reply while the client is still writing.
                    while let Ok(read) = stream.read(&mut buffer) {
                        if read == 0 {
                            break;
                        }
                        request.extend_from_slice(&buffer[..read]);
                        if request_is_complete(&request) {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&request).to_string();
                    let line = text.lines().next().unwrap_or_default().to_owned();
                    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    thread_requests.lock().expect("lock").push(line);

                    let matched = routes
                        .iter()
                        .position(|(prefix, _)| path.starts_with(prefix));
                    let (status, content_type, body) = match matched {
                        Some(index) => {
                            let responses = &routes[index].1;
                            let at = served[index].min(responses.len() - 1);
                            served[index] += 1;
                            responses[at].clone()
                        }
                        None => (404, "text/plain", b"no route".to_vec()),
                    };
                    let header = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body);
                    let _ = stream.flush();
                }
            });

            Self {
                url: ServerUrl::parse(&format!("http://127.0.0.1:{port}")).expect("url"),
                requests,
                shutdown,
                handle: Some(handle),
            }
        }

        fn config(&self) -> BackendConfig {
            BackendConfig {
                url: self.url.clone(),
                poll_interval: Duration::from_millis(10),
                total_timeout: Duration::from_secs(10),
                ..BackendConfig::default()
            }
        }

        fn requests(&self) -> Vec<String> {
            self.requests.lock().expect("lock").clone()
        }
    }

    impl Drop for ScriptedServer {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Relaxed);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn json(body: &'static str) -> (u16, &'static str, Vec<u8>) {
        (200, "application/json", body.as_bytes().to_vec())
    }

    fn photo_request() -> GenerationRequest {
        GenerationRequest {
            images: vec![SourceImage::new(
                "chair.png",
                solid_png(8, 8, [180, 90, 40]),
            )],
            seed: Some(7),
            ..GenerationRequest::default()
        }
    }

    fn never_cancelled() -> impl Fn() -> bool {
        || false
    }

    #[test]
    fn trellis2_submits_polls_and_decodes_the_downloaded_model() {
        let server = ScriptedServer::start(vec![
            (
                "/api/generate",
                vec![json(r#"{"id":"job-1","state":"queued"}"#)],
            ),
            (
                "/api/job/",
                vec![
                    json(r#"{"state":"running","stage":"sparse_structure","step":2,"total":12}"#),
                    json(r#"{"state":"running","stage":"texture_flow","step":6,"total":12}"#),
                    json(r#"{"state":"done"}"#),
                ],
            ),
            (
                "/api/glb/",
                vec![(200, "model/gltf-binary", TriangleGlb::default().build())],
            ),
        ]);

        let backend = Trellis2Backend::new(server.config());
        let mut updates = Vec::new();
        let generated = backend
            .generate(
                &photo_request(),
                &mut |progress| updates.push(progress),
                &never_cancelled(),
            )
            .expect("generation succeeds");

        assert_eq!(generated.asset.triangle_count(), 1);
        assert_eq!(generated.backend, "TRELLIS.2 (trellis2cpp)");
        assert!(generated.source_bytes > 0);
        // The reported stages must reach both work phases and then decoding.
        assert!(
            updates
                .iter()
                .any(|update| update.stage == GenerationStage::Geometry)
        );
        assert!(
            updates
                .iter()
                .any(|update| update.stage == GenerationStage::Texture)
        );
        assert!(
            updates
                .iter()
                .any(|update| update.stage == GenerationStage::Decoding)
        );

        let requests = server.requests();
        assert!(requests[0].starts_with("POST /api/generate"));
        assert!(
            requests
                .iter()
                .any(|line| line.contains("GET /api/job/job-1"))
        );
        // The download must request the atlas size and drop stray shells.
        assert!(
            requests
                .iter()
                .any(|line| line.contains("/api/glb/job-1?tex=4096&components=largest"))
        );
    }

    #[test]
    fn trellis2_reports_a_server_side_job_failure() {
        let server = ScriptedServer::start(vec![
            ("/api/generate", vec![json(r#"{"id":"job-2"}"#)]),
            (
                "/api/job/",
                vec![json(r#"{"state":"error","error":"out of VRAM"}"#)],
            ),
        ]);

        let backend = Trellis2Backend::new(server.config());
        let error = backend
            .generate(&photo_request(), &mut |_| {}, &never_cancelled())
            .expect_err("the job failed");

        assert!(matches!(&error, GenerationError::Server(message) if message == "out of VRAM"));
    }

    #[test]
    fn trellis2_surfaces_an_export_error_header_from_the_download() {
        let server = ScriptedServer::start(vec![
            ("/api/generate", vec![json(r#"{"id":"job-3"}"#)]),
            ("/api/job/", vec![json(r#"{"state":"done"}"#)]),
            ("/api/glb/", vec![(500, "text/plain", b"boom".to_vec())]),
        ]);

        let backend = Trellis2Backend::new(server.config());
        let error = backend
            .generate(&photo_request(), &mut |_| {}, &never_cancelled())
            .expect_err("the export failed");
        assert!(matches!(error, GenerationError::Server(_)));
    }

    #[test]
    fn cancelling_stops_polling_promptly() {
        let server = ScriptedServer::start(vec![
            ("/api/generate", vec![json(r#"{"id":"job-4"}"#)]),
            ("/api/job/", vec![json(r#"{"state":"running"}"#)]),
        ]);

        let backend = Trellis2Backend::new(server.config());
        let cancel = Arc::new(AtomicBool::new(false));
        let probe = Arc::clone(&cancel);
        let started = Instant::now();
        let error = backend
            .generate(
                &photo_request(),
                &mut |_| probe.store(true, Ordering::Relaxed),
                &|| cancel.load(Ordering::Relaxed),
            )
            .expect_err("cancelled");

        assert!(matches!(error, GenerationError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_generation_that_never_finishes_times_out() {
        let server = ScriptedServer::start(vec![
            ("/api/generate", vec![json(r#"{"id":"job-5"}"#)]),
            ("/api/job/", vec![json(r#"{"state":"running"}"#)]),
        ]);

        let backend = Trellis2Backend::new(BackendConfig {
            total_timeout: Duration::from_millis(200),
            ..server.config()
        });
        let error = backend
            .generate(&photo_request(), &mut |_| {}, &never_cancelled())
            .expect_err("timed out");
        assert!(matches!(error, GenerationError::TimedOut(_)));
    }

    #[test]
    fn hunyuan3d_posts_base64_json_and_decodes_the_returned_model() {
        let encoded =
            base64::engine::general_purpose::STANDARD.encode(TriangleGlb::default().build());
        let completed: &'static str = Box::leak(
            format!(r#"{{"status":"completed","model_base64":"{encoded}"}}"#).into_boxed_str(),
        );
        let server = ScriptedServer::start(vec![
            ("/send", vec![json(r#"{"uid":"abc-123"}"#)]),
            (
                "/status/",
                vec![json(r#"{"status":"texturing"}"#), json(completed)],
            ),
        ]);

        let backend = Hunyuan3dBackend::new(server.config());
        let mut updates = Vec::new();
        let generated = backend
            .generate(
                &photo_request(),
                &mut |progress| updates.push(progress),
                &never_cancelled(),
            )
            .expect("generation succeeds");

        assert_eq!(generated.asset.triangle_count(), 1);
        assert_eq!(generated.backend, "Hunyuan3D 2mini Turbo (legacy)");
        assert!(
            updates
                .iter()
                .any(|update| update.stage == GenerationStage::Texture)
        );

        let requests = server.requests();
        assert!(requests[0].starts_with("POST /send"));
        assert!(
            requests
                .iter()
                .any(|line| line.contains("GET /status/abc-123"))
        );
    }

    #[test]
    fn hunyuan3d_probe_accepts_the_official_v2_openapi_fallback() {
        let server = ScriptedServer::start(vec![
            (
                "/health",
                vec![(
                    404,
                    "application/json",
                    br#"{"detail":"Not Found"}"#.to_vec(),
                )],
            ),
            (
                "/openapi.json",
                vec![json(r#"{"paths":{"/send":{},"/status/{uid}":{}}}"#)],
            ),
        ]);
        let backend = Hunyuan3dBackend::new(server.config());
        assert_eq!(
            backend.probe().expect("official API is ready"),
            "ready (local Hunyuan3D)"
        );
    }

    #[test]
    fn a_missing_job_id_is_reported_as_a_protocol_error() {
        let server = ScriptedServer::start(vec![(
            "/api/generate",
            vec![json(r#"{"unexpected":true}"#)],
        )]);

        let backend = Trellis2Backend::new(server.config());
        let error = backend
            .generate(&photo_request(), &mut |_| {}, &never_cancelled())
            .expect_err("no job id");
        assert!(
            matches!(error, GenerationError::Protocol(_)),
            "expected a protocol error, got {error:?}"
        );
    }

    #[test]
    fn job_ids_are_read_from_every_shape_a_server_might_return() {
        assert_eq!(
            job_id(&serde_json::json!({ "id": "a" })).as_deref(),
            Some("a")
        );
        assert_eq!(
            job_id(&serde_json::json!({ "uid": "b" })).as_deref(),
            Some("b")
        );
        assert_eq!(
            job_id(&serde_json::json!({ "job": { "id": "c" } })).as_deref(),
            Some("c")
        );
        assert_eq!(
            job_id(&serde_json::json!({ "id": 42 })).as_deref(),
            Some("42")
        );
        assert_eq!(job_id(&serde_json::json!({ "state": "queued" })), None);
    }

    #[test]
    fn probing_reports_a_reachable_server_and_a_missing_one() {
        let server =
            ScriptedServer::start(vec![("/api/info", vec![json(r#"{"backend":"CUDA"}"#)])]);
        let backend = Trellis2Backend::new(server.config());
        assert_eq!(backend.probe().expect("probe"), "ready (CUDA)");

        let missing = Trellis2Backend::new(BackendConfig {
            url: ServerUrl::parse("http://127.0.0.1:1").expect("url"),
            http: HttpLimits {
                connect_timeout: Duration::from_millis(250),
                ..HttpLimits::default()
            },
            ..BackendConfig::default()
        });
        assert!(missing.probe().is_err());
    }

    #[test]
    fn generated_assets_are_grounded_for_the_catalog() {
        let server = ScriptedServer::start(vec![
            ("/api/generate", vec![json(r#"{"id":"job-6"}"#)]),
            ("/api/job/", vec![json(r#"{"state":"done"}"#)]),
            (
                "/api/glb/",
                vec![(
                    200,
                    "model/gltf-binary",
                    TriangleGlb::default()
                        .with_translation([5.0, 9.0, -3.0])
                        .build(),
                )],
            ),
        ]);

        let backend = Trellis2Backend::new(server.config());
        let generated = backend
            .generate(&photo_request(), &mut |_| {}, &never_cancelled())
            .expect("generation succeeds");

        // Whatever origin the server used, the piece must rest on Y = 0 and be
        // centered in its footprint before it reaches the catalog.
        let bounds = generated.asset.bounds().expect("bounds");
        assert!(bounds.minimum.y.abs() < 1.0e-5);
        assert!(bounds.center().x.abs() < 1.0e-5);
        assert!(bounds.center().z.abs() < 1.0e-5);
    }

    #[test]
    fn the_restricted_backend_is_never_the_default_and_states_its_licence() {
        assert_eq!(BackendKind::default(), BackendKind::NativeTrellis2);
        assert!(BackendKind::Trellis2.license_note().contains("MIT"));
        assert!(
            BackendKind::Hunyuan3d
                .license_note()
                .contains("EU, UK or South Korea")
        );
    }
}
