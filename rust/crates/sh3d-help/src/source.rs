//! Help resource sources are implemented separately from the content model so
//! desktop, installed archive, and test bundles share identical semantics.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek};
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;
use url::Url;

#[derive(Debug, Error)]
pub enum HelpError {
    #[error("help I/O failed for {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid help resource path: {0}")]
    InvalidPath(String),
    #[error("help resource is missing: {0}")]
    MissingResource(String),
    #[error("help archive is invalid: {0}")]
    Archive(String),
    #[error("help resource limit exceeded: {0}")]
    Limit(&'static str),
    #[error("help network request failed for {url}: {message}")]
    Network { url: String, message: String },
    #[error("JDK Help service failed: {0}")]
    Jvm(String),
    #[error("invalid help locale: {0}")]
    InvalidLocale(String),
    #[error("no English or localized help index is available")]
    NoHelpIndex,
    #[error("invalid Java help bundle {path}: {message}")]
    Bundle { path: String, message: String },
    #[error("unsupported help document encoding: {0}")]
    UnsupportedEncoding(String),
    #[error("help pane can't load external document URL: {0}")]
    UnsupportedPageUrl(String),
    #[error("invalid help link: {0}")]
    InvalidLink(String),
    #[error("help search query is empty")]
    EmptySearch,
}

/// Read-only logical help bundle. Paths always use `/`, are relative to the
/// Java `viewcontroller` resource package, and cannot traverse above it.
pub trait HelpSource: Send + Sync {
    fn read(&self, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError>;
    fn list(&self, prefix: &str, max_entries: usize) -> Result<Vec<String>, HelpError>;

    fn external_url(&self, _path: &str) -> Result<Option<String>, HelpError> {
        Ok(None)
    }

    fn read_external_url(
        &self,
        _url: &str,
        _max_bytes: usize,
    ) -> Result<Option<Vec<u8>>, HelpError> {
        Ok(None)
    }
}

#[derive(Debug, Clone)]
pub struct DirectoryHelpSource {
    root: PathBuf,
}

impl DirectoryHelpSource {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, HelpError> {
        let input = root.as_ref();
        let root = fs::canonicalize(input).map_err(|source| HelpError::Io {
            path: input.to_owned(),
            source,
        })?;
        if !root.is_dir() {
            return Err(HelpError::InvalidPath(root.display().to_string()));
        }
        Ok(Self { root })
    }

    fn target(&self, path: &str) -> Result<PathBuf, HelpError> {
        Ok(self.root.join(normalize_resource_path(path)?))
    }
}

impl HelpSource for DirectoryHelpSource {
    fn read(&self, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError> {
        let target = self.target(path)?;
        let canonical = match fs::canonicalize(&target) {
            Ok(path) => path,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(HelpError::Io {
                    path: target,
                    source,
                });
            }
        };
        if !canonical.starts_with(&self.root) || !canonical.is_file() {
            return Err(HelpError::InvalidPath(path.to_owned()));
        }
        let length = fs::metadata(&canonical)
            .map_err(|source| HelpError::Io {
                path: canonical.clone(),
                source,
            })?
            .len();
        if length > max_bytes as u64 {
            return Err(HelpError::Limit("resource bytes"));
        }
        let bytes = fs::read(&canonical).map_err(|source| HelpError::Io {
            path: canonical,
            source,
        })?;
        if bytes.len() > max_bytes {
            Err(HelpError::Limit("resource bytes"))
        } else {
            Ok(Some(bytes))
        }
    }

    fn list(&self, prefix: &str, max_entries: usize) -> Result<Vec<String>, HelpError> {
        let target = if prefix.trim_matches(['/', '\\']).is_empty() {
            self.root.clone()
        } else {
            self.target(prefix)?
        };
        if !target.exists() {
            return Ok(Vec::new());
        }
        let canonical = fs::canonicalize(&target).map_err(|source| HelpError::Io {
            path: target,
            source,
        })?;
        if !canonical.starts_with(&self.root) {
            return Err(HelpError::InvalidPath(prefix.to_owned()));
        }
        let mut pending = vec![canonical];
        let mut output = Vec::new();
        let mut visited = 0_usize;
        while let Some(directory) = pending.pop() {
            let entries = fs::read_dir(&directory).map_err(|source| HelpError::Io {
                path: directory.clone(),
                source,
            })?;
            for entry in entries {
                visited = visited
                    .checked_add(1)
                    .ok_or(HelpError::Limit("resource entries"))?;
                if visited > max_entries {
                    return Err(HelpError::Limit("resource entries"));
                }
                let entry = entry.map_err(|source| HelpError::Io {
                    path: directory.clone(),
                    source,
                })?;
                let file_type = entry.file_type().map_err(|source| HelpError::Io {
                    path: entry.path(),
                    source,
                })?;
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    pending.push(entry.path());
                } else if file_type.is_file() {
                    output.push(
                        entry
                            .path()
                            .strip_prefix(&self.root)
                            .map_err(|_| HelpError::InvalidPath(prefix.to_owned()))?
                            .to_string_lossy()
                            .replace('\\', "/"),
                    );
                }
            }
        }
        output.sort();
        Ok(output)
    }

    fn external_url(&self, path: &str) -> Result<Option<String>, HelpError> {
        let target = self.target(path)?;
        let canonical = match fs::canonicalize(&target) {
            Ok(path) if path.starts_with(&self.root) && path.is_file() => path,
            Ok(_) => return Err(HelpError::InvalidPath(path.to_owned())),
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(HelpError::Io {
                    path: target,
                    source,
                });
            }
        };
        java_file_url(canonical).map(Some)
    }

    fn read_external_url(&self, url: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError> {
        let mut url = match Url::parse(url) {
            Ok(url) if url.scheme() == "file" => url,
            Ok(_) | Err(_) => return Ok(None),
        };
        url.set_fragment(None);
        let path = match url.to_file_path() {
            Ok(path) => path,
            Err(()) => return Ok(None),
        };
        let canonical = match fs::canonicalize(&path) {
            Ok(path) => path,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(HelpError::Io {
                    path: path.clone(),
                    source,
                });
            }
        };
        if !canonical.starts_with(&self.root) {
            return Err(HelpError::InvalidPath(url.to_string()));
        }
        let logical = canonical
            .strip_prefix(&self.root)
            .map_err(|_| HelpError::InvalidPath(url.to_string()))?
            .to_string_lossy()
            .replace('\\', "/");
        self.read(&logical, max_bytes)
    }
}

pub fn java_file_url(path: impl AsRef<Path>) -> Result<String, HelpError> {
    let path = path.as_ref();
    let url = Url::from_file_path(path)
        .map_err(|()| HelpError::InvalidPath(path.display().to_string()))?
        .to_string();
    if cfg!(windows)
        && let Some(path) = url.strip_prefix("file:///")
    {
        Ok(format!("file:/{path}"))
    } else {
        Ok(url)
    }
}

/// In-memory source suitable for an installed JAR/ZIP resource archive or a
/// plugin-provided language bundle. ZIP entries are decompressed only during
/// construction under declared entry and total-byte limits.
#[derive(Debug, Clone, Default)]
pub struct ArchiveHelpSource {
    entries: BTreeMap<String, Arc<[u8]>>,
    base_url: Option<String>,
}

impl ArchiveHelpSource {
    pub fn from_entries(
        entries: impl IntoIterator<Item = (String, Vec<u8>)>,
        max_entries: usize,
        max_total_bytes: usize,
    ) -> Result<Self, HelpError> {
        let mut output = BTreeMap::new();
        let mut total = 0_usize;
        let mut count = 0_usize;
        for (path, bytes) in entries {
            count = count
                .checked_add(1)
                .ok_or(HelpError::Limit("archive entries"))?;
            if count > max_entries {
                return Err(HelpError::Limit("archive entries"));
            }
            let path = normalize_resource_path(&path)?;
            total = total
                .checked_add(bytes.len())
                .ok_or(HelpError::Limit("archive bytes"))?;
            if total > max_total_bytes {
                return Err(HelpError::Limit("archive bytes"));
            }
            output.insert(path, Arc::from(bytes));
        }
        Ok(Self {
            entries: output,
            base_url: None,
        })
    }

    pub fn from_zip<R: Read + Seek>(
        reader: R,
        root_prefix: &str,
        max_entries: usize,
        max_total_bytes: usize,
    ) -> Result<Self, HelpError> {
        let prefix = normalize_optional_prefix(root_prefix)?;
        let mut archive =
            zip::ZipArchive::new(reader).map_err(|error| HelpError::Archive(error.to_string()))?;
        let mut entries = Vec::new();
        let mut total = 0_usize;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|error| HelpError::Archive(error.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            let enclosed = entry
                .enclosed_name()
                .ok_or_else(|| HelpError::InvalidPath(entry.name().to_owned()))?;
            let archive_path = enclosed.to_string_lossy().replace('\\', "/");
            let Some(logical) = archive_path.strip_prefix(&prefix) else {
                continue;
            };
            let logical = logical.trim_start_matches('/');
            if logical.is_empty() {
                continue;
            }
            if entries.len() >= max_entries {
                return Err(HelpError::Limit("archive entries"));
            }
            let declared_u64 = entry.size();
            let declared =
                usize::try_from(declared_u64).map_err(|_| HelpError::Limit("archive bytes"))?;
            total = total
                .checked_add(declared)
                .ok_or(HelpError::Limit("archive bytes"))?;
            if total > max_total_bytes {
                return Err(HelpError::Limit("archive bytes"));
            }
            let mut bytes = Vec::with_capacity(declared);
            entry
                .by_ref()
                .take(declared_u64.saturating_add(1))
                .read_to_end(&mut bytes)
                .map_err(|error| HelpError::Archive(error.to_string()))?;
            if bytes.len() != declared {
                return Err(HelpError::Archive(format!(
                    "entry {archive_path} size changed while decoding"
                )));
            }
            entries.push((logical.to_owned(), bytes));
        }
        Self::from_entries(entries, max_entries, max_total_bytes)
    }

    pub fn with_base_url(mut self, base_url: &str) -> Result<Self, HelpError> {
        Url::parse(base_url).map_err(|_| HelpError::InvalidLink(base_url.to_owned()))?;
        let mut base_url = base_url
            .split(['?', '#'])
            .next()
            .unwrap_or(base_url)
            .to_owned();
        if !base_url.ends_with('/') {
            base_url.push('/');
        }
        self.base_url = Some(base_url);
        Ok(self)
    }
}

impl HelpSource for ArchiveHelpSource {
    fn read(&self, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError> {
        let path = normalize_resource_path(path)?;
        self.entries.get(&path).map_or(Ok(None), |bytes| {
            if bytes.len() > max_bytes {
                Err(HelpError::Limit("resource bytes"))
            } else {
                Ok(Some(bytes.to_vec()))
            }
        })
    }

    fn list(&self, prefix: &str, max_entries: usize) -> Result<Vec<String>, HelpError> {
        let prefix = normalize_optional_prefix(prefix)?;
        let output = self
            .entries
            .keys()
            .filter(|path| path.starts_with(&prefix))
            .take(max_entries.saturating_add(1))
            .cloned()
            .collect::<Vec<_>>();
        if output.len() > max_entries {
            Err(HelpError::Limit("resource entries"))
        } else {
            Ok(output)
        }
    }

    fn external_url(&self, path: &str) -> Result<Option<String>, HelpError> {
        let Some(base_url) = &self.base_url else {
            return Ok(None);
        };
        let path = normalize_resource_path(path)?;
        if !self.entries.contains_key(&path) {
            return Ok(None);
        }
        if base_url.starts_with("jar:") || base_url.starts_with("file:") {
            Ok(Some(format!("{base_url}{path}")))
        } else {
            Url::parse(base_url)
                .and_then(|base_url| base_url.join(&path))
                .map(|url| Some(url.to_string()))
                .map_err(|_| HelpError::InvalidPath(path))
        }
    }

    fn read_external_url(&self, url: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError> {
        let Some(base_url) = &self.base_url else {
            return Ok(None);
        };
        let url = url.split('#').next().unwrap_or(url);
        let Some(relative) = url.strip_prefix(base_url) else {
            return Ok(None);
        };
        if relative.starts_with("../") || relative.contains('?') {
            return Ok(None);
        }
        self.read(relative, max_bytes)
    }
}

#[derive(Clone, Default)]
pub struct LayeredHelpSource {
    sources: Vec<Arc<dyn HelpSource>>,
}

impl std::fmt::Debug for LayeredHelpSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LayeredHelpSource")
            .field("source_count", &self.sources.len())
            .finish()
    }
}

impl LayeredHelpSource {
    pub fn new(sources: Vec<Arc<dyn HelpSource>>) -> Result<Self, HelpError> {
        if sources.is_empty() {
            return Err(HelpError::NoHelpIndex);
        }
        Ok(Self { sources })
    }

    pub fn push_front(&mut self, source: Arc<dyn HelpSource>) {
        self.sources.insert(0, source);
    }
}

impl HelpSource for LayeredHelpSource {
    fn read(&self, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError> {
        for source in &self.sources {
            if let Some(bytes) = source.read(path, max_bytes)? {
                return Ok(Some(bytes));
            }
        }
        Ok(None)
    }

    fn list(&self, prefix: &str, max_entries: usize) -> Result<Vec<String>, HelpError> {
        let mut entries = std::collections::BTreeSet::new();
        for source in &self.sources {
            for entry in source.list(prefix, max_entries)? {
                entries.insert(entry);
                if entries.len() > max_entries {
                    return Err(HelpError::Limit("resource entries"));
                }
            }
        }
        Ok(entries.into_iter().collect())
    }

    fn external_url(&self, path: &str) -> Result<Option<String>, HelpError> {
        for source in &self.sources {
            if let Some(url) = source.external_url(path)? {
                return Ok(Some(url));
            }
        }
        Ok(None)
    }

    fn read_external_url(&self, url: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError> {
        for source in &self.sources {
            if let Some(bytes) = source.read_external_url(url, max_bytes)? {
                return Ok(Some(bytes));
            }
        }
        Ok(None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkHelpLimits {
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub allow_private_hosts: bool,
}

impl Default for NetworkHelpLimits {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            read_timeout: Duration::from_secs(10),
            allow_private_hosts: false,
        }
    }
}

#[derive(Clone)]
pub struct NetworkHelpSource {
    base_url: Url,
    allowed_origins: std::collections::BTreeSet<String>,
    limits: NetworkHelpLimits,
    agent: ureq::Agent,
}

impl std::fmt::Debug for NetworkHelpSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NetworkHelpSource")
            .field("base_url", &self.base_url)
            .field("allowed_origins", &self.allowed_origins)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl NetworkHelpSource {
    pub fn new(
        base_url: &str,
        allowed_origins: impl IntoIterator<Item = String>,
        limits: NetworkHelpLimits,
    ) -> Result<Self, HelpError> {
        let base_url = validate_network_url(base_url, limits.allow_private_hosts)?;
        let mut origins = allowed_origins
            .into_iter()
            .map(|origin| {
                validate_network_url(&origin, limits.allow_private_hosts)
                    .map(|url| network_origin(&url))
            })
            .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
        origins.insert(network_origin(&base_url));
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(limits.connect_timeout)
            .timeout_read(limits.read_timeout)
            .resolver(move |netloc: &str| {
                let addresses = netloc.to_socket_addrs()?.collect::<Vec<_>>();
                if !limits.allow_private_hosts
                    && addresses
                        .iter()
                        .any(|address| is_private_address(address.ip()))
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "private help network address rejected",
                    ));
                }
                Ok(addresses)
            })
            .build();
        Ok(Self {
            base_url,
            allowed_origins: origins,
            limits,
            agent,
        })
    }

    fn fetch(&self, url: &Url, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError> {
        if !self.allowed_origins.contains(&network_origin(url)) {
            return Ok(None);
        }
        let response = match self.agent.get(url.as_str()).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(404, _)) => return Ok(None),
            Err(error) => {
                return Err(HelpError::Network {
                    url: url.to_string(),
                    message: error.to_string(),
                });
            }
        };
        if response
            .header("Content-Length")
            .and_then(|length| length.parse::<usize>().ok())
            .is_some_and(|length| length > max_bytes)
        {
            return Err(HelpError::Limit("network resource bytes"));
        }
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(
                u64::try_from(max_bytes)
                    .unwrap_or(u64::MAX)
                    .saturating_add(1),
            )
            .read_to_end(&mut bytes)
            .map_err(|error| HelpError::Network {
                url: url.to_string(),
                message: error.to_string(),
            })?;
        if bytes.len() > max_bytes {
            Err(HelpError::Limit("network resource bytes"))
        } else {
            Ok(Some(bytes))
        }
    }
}

impl HelpSource for NetworkHelpSource {
    fn read(&self, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError> {
        let path = normalize_resource_path(path)?;
        let url = self
            .base_url
            .join(&path)
            .map_err(|_| HelpError::InvalidPath(path))?;
        self.fetch(&url, max_bytes)
    }

    fn list(&self, _prefix: &str, _max_entries: usize) -> Result<Vec<String>, HelpError> {
        Ok(Vec::new())
    }

    fn external_url(&self, path: &str) -> Result<Option<String>, HelpError> {
        let path = normalize_resource_path(path)?;
        self.base_url
            .join(&path)
            .map(|url| Some(url.to_string()))
            .map_err(|_| HelpError::InvalidPath(path))
    }

    fn read_external_url(&self, url: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, HelpError> {
        let url = match validate_network_url(url, self.limits.allow_private_hosts) {
            Ok(url) => url,
            Err(HelpError::InvalidLink(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        self.fetch(&url, max_bytes)
    }
}

fn validate_network_url(url: &str, allow_private_hosts: bool) -> Result<Url, HelpError> {
    let mut url = Url::parse(url).map_err(|_| HelpError::InvalidLink(url.to_owned()))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none()
    {
        return Err(HelpError::InvalidLink(url.to_string()));
    }
    if !allow_private_hosts
        && url
            .host_str()
            .and_then(|host| host.parse::<IpAddr>().ok())
            .is_some_and(is_private_address)
    {
        return Err(HelpError::InvalidLink(url.to_string()));
    }
    url.set_fragment(None);
    Ok(url)
}

fn network_origin(url: &Url) -> String {
    let port = url.port_or_known_default().unwrap_or_default();
    format!(
        "{}://{}:{port}",
        url.scheme(),
        url.host_str().unwrap_or_default().to_ascii_lowercase()
    )
}

fn is_private_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_broadcast()
                || address.is_unspecified()
        }
        IpAddr::V6(address) => {
            address.is_loopback() || address.is_unspecified() || address.is_unique_local()
        }
    }
}

pub(crate) fn normalize_resource_path(path: &str) -> Result<String, HelpError> {
    let path = path.trim_start_matches('/').replace('\\', "/");
    if path.is_empty() || path.contains('\0') {
        return Err(HelpError::InvalidPath(path));
    }
    let mut normalized = Vec::new();
    for component in Path::new(&path).components() {
        match component {
            Component::Normal(value) => normalized.push(value.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir => {
                if normalized.pop().is_none() {
                    return Err(HelpError::InvalidPath(path));
                }
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(HelpError::InvalidPath(path));
            }
        }
    }
    if normalized.is_empty() {
        Err(HelpError::InvalidPath(path))
    } else {
        Ok(normalized.join("/"))
    }
}

fn normalize_optional_prefix(prefix: &str) -> Result<String, HelpError> {
    if prefix.trim_matches(['/', '\\']).is_empty() {
        Ok(String::new())
    } else {
        normalize_resource_path(prefix).map(|prefix| format!("{prefix}/"))
    }
}
