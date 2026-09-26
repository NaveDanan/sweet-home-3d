//! A small, bounded HTTP/1.1 client for local inference servers.
//!
//! Image-to-3D servers have no shared API standard, but they are all plain
//! HTTP services that a desktop app runs on loopback. Rather than pull in an
//! async runtime, this module speaks just enough HTTP/1.1 to drive them, in the
//! same blocking `std::net` style the single-instance and plug-in bridges use.
//!
//! Scope is deliberate: cleartext HTTP only. Model generation moves hundreds of
//! megabytes and is expected to target a server on this machine, so TLS is out
//! of scope and a non-`http` scheme is rejected rather than silently downgraded.

use std::io::{BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;
use thiserror::Error;

/// Bounded limits applied to every exchange.
#[derive(Clone, Copy, Debug)]
pub struct HttpLimits {
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub max_response_bytes: usize,
    pub max_header_bytes: usize,
    pub max_headers: usize,
}

impl Default for HttpLimits {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            // Generation stages can be slow, so the socket must outlive them.
            read_timeout: Duration::from_secs(300),
            max_response_bytes: 512 * 1024 * 1024,
            max_header_bytes: 64 * 1024,
            max_headers: 128,
        }
    }
}

/// A parsed `http://host:port` base address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerUrl {
    pub host: String,
    pub port: u16,
    /// Path prefix, normalized without a trailing slash.
    pub base_path: String,
}

impl ServerUrl {
    /// Parses a base URL, defaulting to port 80 when none is given.
    pub fn parse(url: &str) -> Result<Self, HttpError> {
        let trimmed = url.trim();
        let rest = trimmed
            .strip_prefix("http://")
            .ok_or_else(|| HttpError::UnsupportedScheme(trimmed.to_owned()))?;
        let (authority, path) = rest
            .split_once('/')
            .map_or((rest, ""), |(authority, path)| (authority, path));
        if authority.is_empty() {
            return Err(HttpError::InvalidUrl(trimmed.to_owned()));
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (
                host,
                port.parse::<u16>()
                    .map_err(|_| HttpError::InvalidUrl(trimmed.to_owned()))?,
            ),
            None => (authority, 80),
        };
        if host.is_empty() {
            return Err(HttpError::InvalidUrl(trimmed.to_owned()));
        }
        let base_path = path.trim_end_matches('/');
        Ok(Self {
            host: host.to_owned(),
            port,
            base_path: if base_path.is_empty() {
                String::new()
            } else {
                format!("/{base_path}")
            },
        })
    }

    #[must_use]
    pub fn authority(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// Joins a request path onto the base path.
    #[must_use]
    pub fn join(&self, path: &str) -> String {
        let path = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        format!("{}{path}", self.base_path)
    }
}

/// A response from a local server.
#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Returns the body as text, for error reporting.
    #[must_use]
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body)
            .chars()
            .take(512)
            .collect()
    }
}

/// A transport failure.
#[derive(Debug, Error)]
pub enum HttpError {
    #[error("only cleartext http:// URLs are supported, got {0:?}")]
    UnsupportedScheme(String),
    #[error("invalid server URL {0:?}")]
    InvalidUrl(String),
    #[error("can't reach {authority}: {source}")]
    Connect {
        authority: String,
        #[source]
        source: std::io::Error,
    },
    #[error("network error while talking to {authority}: {source}")]
    Io {
        authority: String,
        #[source]
        source: std::io::Error,
    },
    #[error("malformed HTTP response: {0}")]
    Malformed(&'static str),
    #[error("response exceeds the bounded {0}")]
    Limit(&'static str),
}

/// A blocking HTTP/1.1 client.
#[derive(Clone, Debug)]
pub struct HttpClient {
    url: ServerUrl,
    limits: HttpLimits,
}

impl HttpClient {
    #[must_use]
    pub fn new(url: ServerUrl, limits: HttpLimits) -> Self {
        Self { url, limits }
    }

    #[must_use]
    pub fn url(&self) -> &ServerUrl {
        &self.url
    }

    pub fn get(&self, path: &str) -> Result<HttpResponse, HttpError> {
        self.request("GET", path, &[], Vec::new())
    }

    pub fn post_json(&self, path: &str, json: &str) -> Result<HttpResponse, HttpError> {
        self.request(
            "POST",
            path,
            &[("Content-Type", "application/json")],
            json.as_bytes().to_vec(),
        )
    }

    pub fn post_multipart(
        &self,
        path: &str,
        form: MultipartForm,
    ) -> Result<HttpResponse, HttpError> {
        let content_type = form.content_type();
        self.request(
            "POST",
            path,
            &[("Content-Type", &content_type)],
            form.finish(),
        )
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Result<HttpResponse, HttpError> {
        let authority = self.url.authority();
        let address = authority
            .to_socket_addrs()
            .map_err(|source| HttpError::Connect {
                authority: authority.clone(),
                source,
            })?
            .next()
            .ok_or_else(|| HttpError::InvalidUrl(authority.clone()))?;
        let mut stream = TcpStream::connect_timeout(&address, self.limits.connect_timeout)
            .map_err(|source| HttpError::Connect {
                authority: authority.clone(),
                source,
            })?;
        stream
            .set_read_timeout(Some(self.limits.read_timeout))
            .and_then(|()| stream.set_write_timeout(Some(self.limits.read_timeout)))
            .map_err(|source| HttpError::Io {
                authority: authority.clone(),
                source,
            })?;

        let mut request = Vec::new();
        let target = self.url.join(path);
        // HTTP/1.1 requires Host; Connection: close lets the body end at EOF.
        request.extend_from_slice(format!("{method} {target} HTTP/1.1\r\n").as_bytes());
        request.extend_from_slice(format!("Host: {authority}\r\n").as_bytes());
        request.extend_from_slice(b"Connection: close\r\n");
        request.extend_from_slice(b"Accept: */*\r\n");
        for (name, value) in headers {
            request.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
        }
        request.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
        request.extend_from_slice(&body);

        stream
            .write_all(&request)
            .and_then(|()| stream.flush())
            .map_err(|source| HttpError::Io {
                authority: authority.clone(),
                source,
            })?;
        self.read_response(BufReader::new(stream), &authority)
    }

    fn read_response(
        &self,
        mut reader: BufReader<TcpStream>,
        authority: &str,
    ) -> Result<HttpResponse, HttpError> {
        let mut status_line = String::new();
        read_line(
            &mut reader,
            &mut status_line,
            self.limits.max_header_bytes,
            authority,
        )?;
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or(HttpError::Malformed("status line"))?;

        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            read_line(
                &mut reader,
                &mut line,
                self.limits.max_header_bytes,
                authority,
            )?;
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                break;
            }
            if headers.len() >= self.limits.max_headers {
                return Err(HttpError::Limit("header count"));
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_owned(), value.trim().to_owned()));
            }
        }

        let chunked = headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
        });
        let declared_length = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok());
        if declared_length.is_some_and(|length| length > self.limits.max_response_bytes) {
            return Err(HttpError::Limit("response bytes"));
        }

        let body = if chunked {
            self.read_chunked(&mut reader, authority)?
        } else {
            let mut body = Vec::new();
            let limit = declared_length.unwrap_or(self.limits.max_response_bytes);
            reader
                .take(limit.min(self.limits.max_response_bytes) as u64)
                .read_to_end(&mut body)
                .map_err(|source| HttpError::Io {
                    authority: authority.to_owned(),
                    source,
                })?;
            body
        };
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }

    fn read_chunked(
        &self,
        reader: &mut BufReader<TcpStream>,
        authority: &str,
    ) -> Result<Vec<u8>, HttpError> {
        let mut body = Vec::new();
        loop {
            let mut line = String::new();
            read_line(reader, &mut line, self.limits.max_header_bytes, authority)?;
            let size = usize::from_str_radix(
                line.trim_end_matches(['\r', '\n'])
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim(),
                16,
            )
            .map_err(|_| HttpError::Malformed("chunk size"))?;
            if size == 0 {
                break;
            }
            if body.len().saturating_add(size) > self.limits.max_response_bytes {
                return Err(HttpError::Limit("response bytes"));
            }
            let mut chunk = vec![0; size];
            reader
                .read_exact(&mut chunk)
                .map_err(|source| HttpError::Io {
                    authority: authority.to_owned(),
                    source,
                })?;
            body.extend_from_slice(&chunk);
            // Each chunk is followed by its own CRLF terminator.
            let mut terminator = [0; 2];
            reader
                .read_exact(&mut terminator)
                .map_err(|source| HttpError::Io {
                    authority: authority.to_owned(),
                    source,
                })?;
        }
        Ok(body)
    }
}

fn read_line(
    reader: &mut BufReader<TcpStream>,
    line: &mut String,
    limit: usize,
    authority: &str,
) -> Result<(), HttpError> {
    let mut bytes = Vec::new();
    loop {
        let mut byte = [0; 1];
        match reader.read_exact(&mut byte) {
            Ok(()) => {}
            Err(source) if source.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Err(HttpError::Malformed("truncated response"));
            }
            Err(source) => {
                return Err(HttpError::Io {
                    authority: authority.to_owned(),
                    source,
                });
            }
        }
        bytes.push(byte[0]);
        if byte[0] == b'\n' {
            break;
        }
        if bytes.len() > limit {
            return Err(HttpError::Limit("header bytes"));
        }
    }
    line.push_str(&String::from_utf8_lossy(&bytes));
    Ok(())
}

/// Builds a `multipart/form-data` body.
#[derive(Clone, Debug)]
pub struct MultipartForm {
    boundary: String,
    body: Vec<u8>,
}

impl MultipartForm {
    /// Creates a form with a caller-supplied boundary, keeping bodies testable.
    #[must_use]
    pub fn with_boundary(boundary: impl Into<String>) -> Self {
        Self {
            boundary: boundary.into(),
            body: Vec::new(),
        }
    }

    /// Creates a form with a boundary derived from the process and a counter.
    #[must_use]
    pub fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let ticket = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.subsec_nanos());
        Self::with_boundary(format!("----sh3dworkshop{nanos:08x}{ticket:08x}"))
    }

    pub fn text(&mut self, name: &str, value: &str) -> &mut Self {
        self.body
            .extend_from_slice(format!("--{}\r\n", self.boundary).as_bytes());
        self.body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        self.body.extend_from_slice(value.as_bytes());
        self.body.extend_from_slice(b"\r\n");
        self
    }

    pub fn file(
        &mut self,
        name: &str,
        file_name: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> &mut Self {
        self.body
            .extend_from_slice(format!("--{}\r\n", self.boundary).as_bytes());
        self.body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{name}\"; filename=\"{}\"\r\n",
                escape_quotes(file_name)
            )
            .as_bytes(),
        );
        self.body
            .extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
        self.body.extend_from_slice(bytes);
        self.body.extend_from_slice(b"\r\n");
        self
    }

    #[must_use]
    pub fn content_type(&self) -> String {
        format!("multipart/form-data; boundary={}", self.boundary)
    }

    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        let mut body = self.body;
        body.extend_from_slice(format!("--{}--\r\n", self.boundary).as_bytes());
        body
    }
}

impl Default for MultipartForm {
    fn default() -> Self {
        Self::new()
    }
}

fn escape_quotes(value: &str) -> String {
    value.replace(['"', '\r', '\n'], "_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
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

    /// Serves one canned response and returns the bytes the client sent.
    fn serve_once(response: &'static [u8]) -> (ServerUrl, thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let read = stream.read(&mut buffer).expect("read");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request_is_complete(&request) {
                    break;
                }
            }
            stream.write_all(response).expect("write");
            stream.flush().expect("flush");
            request
        });
        (
            ServerUrl::parse(&format!("http://127.0.0.1:{port}")).expect("url"),
            handle,
        )
    }

    #[test]
    fn parses_urls_with_ports_paths_and_defaults() {
        let plain = ServerUrl::parse("http://127.0.0.1:8742").expect("url");
        assert_eq!(plain.host, "127.0.0.1");
        assert_eq!(plain.port, 8742);
        assert_eq!(plain.base_path, "");
        assert_eq!(plain.join("api/job/7"), "/api/job/7");

        let prefixed = ServerUrl::parse("http://localhost/trellis/").expect("url");
        assert_eq!(prefixed.port, 80);
        assert_eq!(prefixed.join("/api/info"), "/trellis/api/info");
    }

    #[test]
    fn rejects_non_http_and_malformed_urls() {
        assert!(matches!(
            ServerUrl::parse("https://example.com"),
            Err(HttpError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            ServerUrl::parse("http://"),
            Err(HttpError::InvalidUrl(_))
        ));
        assert!(matches!(
            ServerUrl::parse("http://host:not-a-port"),
            Err(HttpError::InvalidUrl(_))
        ));
    }

    #[test]
    fn reads_a_content_length_response() {
        let (url, server) = serve_once(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 13\r\n\r\n{\"state\":\"ok\"}",
        );
        let client = HttpClient::new(url, HttpLimits::default());
        let response = client.get("/api/info").expect("response");

        assert_eq!(response.status, 200);
        assert!(response.is_success());
        assert_eq!(response.header("content-type"), Some("application/json"));
        assert_eq!(response.body.len(), 13);
        let request = String::from_utf8(server.join().expect("join")).expect("utf-8");
        assert!(request.starts_with("GET /api/info HTTP/1.1\r\n"));
        assert!(request.contains("Host: 127.0.0.1:"));
    }

    #[test]
    fn decodes_a_chunked_response_body() {
        let (url, server) = serve_once(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n",
        );
        let client = HttpClient::new(url, HttpLimits::default());
        let response = client.get("/api/mesh/1").expect("response");

        assert_eq!(response.body, b"hello world");
        server.join().expect("join");
    }

    #[test]
    fn surfaces_error_status_codes_with_their_body() {
        let (url, server) = serve_once(
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 18\r\n\r\nmissing image field",
        );
        let client = HttpClient::new(url, HttpLimits::default());
        let response = client.get("/api/generate").expect("response");

        assert_eq!(response.status, 400);
        assert!(!response.is_success());
        assert!(response.body_text().contains("missing image"));
        server.join().expect("join");
    }

    #[test]
    fn posts_a_multipart_body_the_server_can_parse() {
        let (url, server) = serve_once(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        let client = HttpClient::new(url, HttpLimits::default());
        let mut form = MultipartForm::with_boundary("BOUNDARY");
        form.text("quality", "1024")
            .file("image", "photo.png", "image/png", &[1, 2, 3]);
        client.post_multipart("/api/generate", form).expect("post");

        let request = server.join().expect("join");
        let text = String::from_utf8_lossy(&request);
        assert!(text.contains("Content-Type: multipart/form-data; boundary=BOUNDARY"));
        assert!(text.contains("Content-Disposition: form-data; name=\"quality\""));
        assert!(
            text.contains("Content-Disposition: form-data; name=\"image\"; filename=\"photo.png\"")
        );
        assert!(text.contains("--BOUNDARY--"));
    }

    #[test]
    fn posts_json_with_the_expected_content_type() {
        let (url, server) = serve_once(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        let client = HttpClient::new(url, HttpLimits::default());
        client
            .post_json("/send", "{\"image\":\"abc\"}")
            .expect("post");

        let text = String::from_utf8(server.join().expect("join")).expect("utf-8");
        assert!(text.contains("Content-Type: application/json"));
        assert!(text.ends_with("{\"image\":\"abc\"}"));
    }

    #[test]
    fn enforces_the_response_byte_limit() {
        let (url, server) = serve_once(b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\n\r\npayload");
        let client = HttpClient::new(
            url,
            HttpLimits {
                max_response_bytes: 16,
                ..HttpLimits::default()
            },
        );
        assert!(matches!(
            client.get("/api/glb/1"),
            Err(HttpError::Limit("response bytes"))
        ));
        let _ = server.join();
    }

    #[test]
    fn reports_an_unreachable_server_without_panicking() {
        // Port 1 on loopback is reserved and never accepts a connection.
        let client = HttpClient::new(
            ServerUrl::parse("http://127.0.0.1:1").expect("url"),
            HttpLimits {
                connect_timeout: Duration::from_millis(250),
                ..HttpLimits::default()
            },
        );
        assert!(matches!(
            client.get("/api/info"),
            Err(HttpError::Connect { .. })
        ));
    }

    #[test]
    fn multipart_filenames_cannot_break_out_of_their_header() {
        let mut form = MultipartForm::with_boundary("B");
        form.file("image", "evil\"\r\nX-Injected: 1", "image/png", &[]);
        let body = String::from_utf8(form.finish()).expect("utf-8");
        assert!(!body.contains("X-Injected: 1\r\n\r\n"));
        assert!(body.contains("filename=\"evil___X-Injected: 1\""));
    }
}
