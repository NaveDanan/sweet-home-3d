use sh3d_core::{Home, ObjectId};
use sh3d_io::{read_home_xml, write_home_xml};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;

const PROTOCOL_VERSION: u32 = 2;
const START: u8 = 1;
const INVOKE: u8 = 2;
const UNDO: u8 = 3;
const REDO: u8 = 4;
const POLL: u8 = 5;
const MUTATE: u8 = 6;
const SHUTDOWN: u8 = 7;
const SHOW_HELP: u8 = 8;
const HIDE_HELP: u8 = 9;

const HOME_PROPERTY: u8 = 1;
const OBJECT_PROPERTY: u8 = 2;
const HOME_NAME: u8 = 3;
const HOME_MODIFIED: u8 = 4;
const PREFERENCE: u8 = 5;
const DEFAULT_MAX_ARCHIVE_BYTES: usize = 512 * 1024 * 1024;
const DEFAULT_MAX_NATIVE_BYTES: usize = 256 * 1024 * 1024;

const HOST_CLASS: &str = "com.eteks.sweethome3d.plugin.RustPluginHost";
const HOST_SOURCE: &str =
    include_str!("../java-host/com/eteks/sweethome3d/plugin/RustPluginHost.java");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JavaBridgeLimits {
    pub max_archive_bytes: usize,
    pub max_native_bytes: usize,
    pub max_frame_bytes: usize,
    pub max_icon_bytes: usize,
    pub max_string_bytes: usize,
    pub max_plugins: usize,
    pub max_actions_per_plugin: usize,
    pub max_stderr_bytes: usize,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub desktop_request_timeout: Duration,
    pub shutdown_timeout: Duration,
}

impl Default for JavaBridgeLimits {
    fn default() -> Self {
        Self {
            max_archive_bytes: DEFAULT_MAX_ARCHIVE_BYTES,
            max_native_bytes: DEFAULT_MAX_NATIVE_BYTES,
            max_frame_bytes: 64 * 1024 * 1024,
            max_icon_bytes: 4 * 1024 * 1024,
            max_string_bytes: 16 * 1024 * 1024,
            max_plugins: 1_024,
            max_actions_per_plugin: 4_096,
            max_stderr_bytes: 64 * 1024,
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
            desktop_request_timeout: Duration::from_secs(15 * 60),
            shutdown_timeout: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone)]
pub struct JavaPluginHostConfig {
    pub java: PathBuf,
    pub javac: PathBuf,
    pub sweet_home_jar: PathBuf,
    pub cache_dir: PathBuf,
    pub limits: JavaBridgeLimits,
}

impl JavaPluginHostConfig {
    pub fn bundled(workspace_root: impl AsRef<Path>) -> Self {
        let root = workspace_root.as_ref();
        Self {
            java: root.join(".tools/jdk8u502-b07/bin/java.exe"),
            javac: root.join(".tools/jdk8u502-b07/bin/javac.exe"),
            sweet_home_jar: root
                .join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar"),
            cache_dir: root.join("rust/target/sh3d-java-plugin-host"),
            limits: JavaBridgeLimits::default(),
        }
    }
}

/// Explicit approval token for executing an archive in the isolated Java host.
///
/// Construction validates only that the path is a regular canonical file.
/// Trust remains a caller decision; discovery alone never creates this token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlledJavaPlugin {
    path: PathBuf,
    archive_sha256: [u8; 32],
    capabilities: JavaPluginCapabilities,
}

impl ControlledJavaPlugin {
    pub fn approve(path: impl AsRef<Path>) -> Result<Self, JavaExecutionError> {
        Self::approve_with_capabilities(path, JavaPluginCapabilities::default())
    }

    pub fn approve_with_capabilities(
        path: impl AsRef<Path>,
        capabilities: JavaPluginCapabilities,
    ) -> Result<Self, JavaExecutionError> {
        let path = path.as_ref();
        let metadata = fs::symlink_metadata(path).map_err(|source| JavaExecutionError::Io {
            operation: "inspect controlled plug-in",
            path: path.to_owned(),
            source,
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(JavaExecutionError::UncontrolledArchive(path.to_owned()));
        }
        let size = usize::try_from(metadata.len()).unwrap_or(usize::MAX);
        if size > DEFAULT_MAX_ARCHIVE_BYTES {
            return Err(JavaExecutionError::ArchiveLimit {
                size,
                limit: DEFAULT_MAX_ARCHIVE_BYTES,
            });
        }
        let path = path
            .canonicalize()
            .map_err(|source| JavaExecutionError::Io {
                operation: "canonicalize controlled plug-in",
                path: path.to_owned(),
                source,
            })?;
        validate_capabilities(&capabilities)?;
        let archive = fs::read(&path).map_err(|source| JavaExecutionError::Io {
            operation: "read controlled plug-in",
            path: path.clone(),
            source,
        })?;
        verify_native_approvals(
            &archive,
            &capabilities.native_libraries,
            DEFAULT_MAX_NATIVE_BYTES,
        )?;
        Ok(Self {
            path,
            archive_sha256: sha256(&archive),
            capabilities,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn archive_sha256(&self) -> String {
        encode_sha256(&self.archive_sha256)
    }

    pub fn capabilities(&self) -> &JavaPluginCapabilities {
        &self.capabilities
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JavaPluginCapabilities {
    pub desktop_ui: bool,
    pub owner_title: Option<String>,
    pub native_libraries: Vec<JavaNativeLibraryApproval>,
}

impl JavaPluginCapabilities {
    pub fn trusted_desktop(owner_title: impl Into<String>) -> Self {
        Self {
            desktop_ui: true,
            owner_title: Some(owner_title.into()),
            native_libraries: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaNativeLibraryApproval {
    pub archive_entry: String,
    sha256: [u8; 32],
}

impl JavaNativeLibraryApproval {
    pub fn new(
        archive_entry: impl Into<String>,
        expected_sha256: &str,
    ) -> Result<Self, JavaExecutionError> {
        Ok(Self {
            archive_entry: archive_entry.into(),
            sha256: decode_sha256(expected_sha256)?,
        })
    }

    pub fn sha256(&self) -> String {
        encode_sha256(&self.sha256)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaPreferences {
    pub values: BTreeMap<String, String>,
}

impl Default for JavaPreferences {
    fn default() -> Self {
        Self {
            values: BTreeMap::from([
                ("language".to_owned(), "en".to_owned()),
                ("unit".to_owned(), "CENTIMETER".to_owned()),
                ("magnetismEnabled".to_owned(), "true".to_owned()),
                ("rulersVisible".to_owned(), "true".to_owned()),
                ("gridVisible".to_owned(), "true".to_owned()),
                ("newWallHeight".to_owned(), "250".to_owned()),
            ]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JavaActionHandle {
    pub plugin_index: usize,
    pub action_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaPluginAction {
    pub handle: JavaActionHandle,
    pub name: Option<String>,
    pub short_description: Option<String>,
    pub menu: Option<String>,
    pub mnemonic: Option<char>,
    pub toolbar: bool,
    pub enabled: bool,
    pub icon: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaPluginInfo {
    pub name: String,
    pub description: String,
    pub version: String,
    pub license: String,
    pub provider: String,
    pub class_name: String,
    pub diagnostic: Option<String>,
    pub actions: Vec<JavaPluginAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JavaUndoState {
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_name: Option<String>,
    pub redo_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JavaDesktopState {
    pub enabled: bool,
    pub command_ran_on_edt: bool,
    pub locale: Option<String>,
    pub look_and_feel: Option<String>,
    pub owner_title: Option<String>,
    pub visible_windows: usize,
    pub displayable_windows: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaRemoteError {
    pub class_name: Option<String>,
    pub message: Option<String>,
    pub stack_trace: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JavaBridgeEventKind {
    HomeField {
        name: &'static str,
        old_value: Option<String>,
        new_value: Option<String>,
    },
    HomeProperty {
        name: String,
        old_value: Option<String>,
        new_value: Option<String>,
    },
    ObjectAdded {
        collection: &'static str,
        object_id: String,
    },
    ObjectRemoved {
        collection: &'static str,
        object_id: String,
    },
    SelectionChanged {
        object_ids: Vec<String>,
    },
    ActionRegistrationChanged,
    UndoStateChanged,
    DesktopStateChanged,
    ModelSynchronized,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaBridgeEvent {
    pub revision: u64,
    pub kind: JavaBridgeEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaBridgeCall {
    pub revision: u64,
    pub plugins: Vec<JavaPluginInfo>,
    pub undo: JavaUndoState,
    pub desktop: JavaDesktopState,
    pub events: Vec<JavaBridgeEvent>,
    pub remote_error: Option<JavaRemoteError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JavaHomeMutation {
    HomeProperty {
        name: String,
        value: Option<String>,
    },
    ObjectProperty {
        object_id: String,
        name: String,
        value: Option<String>,
    },
    HomeName(Option<String>),
    HomeModified(bool),
    Preference {
        name: String,
        value: Option<String>,
    },
}

#[derive(Debug, Error)]
pub enum JavaExecutionError {
    #[error("controlled Java plug-in must be a regular non-symbolic-link file: {0}")]
    UncontrolledArchive(PathBuf),
    #[error("controlled Java plug-in changed after approval: {0}")]
    ArchiveChanged(PathBuf),
    #[error("controlled Java plug-in archive exceeds the {limit}-byte deployment limit: {size}")]
    ArchiveLimit { size: usize, limit: usize },
    #[error("invalid SHA-256 digest: {0}")]
    InvalidDigest(String),
    #[error("unsafe native library archive entry: {0}")]
    UnsafeNativeEntry(String),
    #[error("native library entry is missing from the controlled archive: {0}")]
    MissingNativeEntry(String),
    #[error("native library digest mismatch for {entry}: expected {expected}, found {actual}")]
    NativeDigestMismatch {
        entry: String,
        expected: String,
        actual: String,
    },
    #[error("approved native deployment has {size} bytes, limit is {limit}")]
    NativeLibraryLimit { size: usize, limit: usize },
    #[error("duplicate native library deployment path: {0}")]
    DuplicateNativeEntry(String),
    #[error("controlled Java plug-in archive is invalid: {0}")]
    InvalidArchive(String),
    #[error("required Java bridge path doesn't exist: {0}")]
    MissingPath(PathBuf),
    #[error("Java bridge I/O failed during {operation} for {path}: {source}")]
    Io {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("trusted Java host compilation failed: {0}")]
    Compilation(String),
    #[error("trusted Java host exited unexpectedly: {0}")]
    HostExited(String),
    #[error("trusted Java host didn't connect over loopback")]
    ConnectTimeout,
    #[error("trusted Java host presented an invalid capability token")]
    InvalidCapability,
    #[error("Java bridge protocol error: {0}")]
    Protocol(String),
    #[error("Java bridge frame has {size} bytes, limit is {limit}")]
    FrameLimit { size: usize, limit: usize },
    #[error("Java bridge response contains no live Home state")]
    MissingState,
    #[error("Java bridge Home XML couldn't be decoded: {0}")]
    HomeDecode(String),
    #[error("Java bridge Home XML couldn't be encoded: {0}")]
    HomeEncode(String),
    #[error("Java bridge process is already closed")]
    Closed,
}

struct HostResponse {
    remote_error: Option<JavaRemoteError>,
    state: Option<HostState>,
}

struct HostState {
    revision: u64,
    plugins: Vec<JavaPluginInfo>,
    home: Home,
    selection: Vec<ObjectId>,
    undo: JavaUndoState,
    desktop: JavaDesktopState,
}

struct JavaDeployment {
    root: PathBuf,
    archive: PathBuf,
    native_search_paths: Vec<PathBuf>,
}

impl Drop for JavaDeployment {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub struct JavaPluginSession {
    child: Child,
    stream: TcpStream,
    stdout: Arc<Mutex<Vec<u8>>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    stdout_worker: Option<JoinHandle<()>>,
    stderr_worker: Option<JoinHandle<()>>,
    limits: JavaBridgeLimits,
    deployment: JavaDeployment,
    plugins: Vec<JavaPluginInfo>,
    undo: JavaUndoState,
    desktop: JavaDesktopState,
    snapshot: Home,
    selection: Vec<ObjectId>,
    revision: u64,
    closed: bool,
}

impl JavaPluginSession {
    pub fn launch_builtin_help(
        config: &JavaPluginHostConfig,
        locale: &str,
        preferences: &JavaPreferences,
        home: &mut Home,
    ) -> Result<(Self, JavaBridgeCall), JavaExecutionError> {
        let plugin = builtin_help_plugin(config)?;
        Self::launch(config, &plugin, locale, preferences, home)
    }

    pub fn launch(
        config: &JavaPluginHostConfig,
        plugin: &ControlledJavaPlugin,
        locale: &str,
        preferences: &JavaPreferences,
        home: &mut Home,
    ) -> Result<(Self, JavaBridgeCall), JavaExecutionError> {
        validate_config(config)?;
        let classes = ensure_host_compiled(config)?;
        let listener =
            TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).map_err(|source| {
                JavaExecutionError::Io {
                    operation: "bind Java host loopback listener",
                    path: config.cache_dir.clone(),
                    source,
                }
            })?;
        listener
            .set_nonblocking(true)
            .map_err(|source| JavaExecutionError::Io {
                operation: "configure Java host loopback listener",
                path: config.cache_dir.clone(),
                source,
            })?;
        let port = listener
            .local_addr()
            .map_err(|source| JavaExecutionError::Io {
                operation: "read Java host loopback address",
                path: config.cache_dir.clone(),
                source,
            })?
            .port();
        let token = capability_token(port)?;
        let deployment = prepare_deployment(config, plugin, &token)?;
        let classpath = classpath(&config.sweet_home_jar, &classes);
        let desktop_ui = plugin.capabilities.desktop_ui;
        let mut command = Command::new(&config.java);
        command
            .arg(if desktop_ui {
                "-Djava.awt.headless=false"
            } else {
                "-Djava.awt.headless=true"
            })
            .arg(format!(
                "-XX:ErrorFile={}",
                deployment.root.join("hs_err_pid%p.log").display()
            ));
        if !deployment.native_search_paths.is_empty() {
            let native_path = std::env::join_paths(&deployment.native_search_paths)
                .map_err(|error| JavaExecutionError::Protocol(error.to_string()))?;
            command.arg(format!(
                "-Djava.library.path={}",
                native_path.to_string_lossy()
            ));
            let mut process_path = deployment.native_search_paths.clone();
            if let Some(current) = std::env::var_os("PATH") {
                process_path.extend(std::env::split_paths(&current));
            }
            command.env(
                "PATH",
                std::env::join_paths(process_path)
                    .map_err(|error| JavaExecutionError::Protocol(error.to_string()))?,
            );
        }
        let mut child = command
            .arg("-cp")
            .arg(classpath)
            .arg(HOST_CLASS)
            .arg(&deployment.archive)
            .arg(locale)
            .arg(config.limits.max_frame_bytes.to_string())
            .arg(config.limits.max_icon_bytes.to_string())
            .arg(port.to_string())
            .arg(&token)
            .arg(if desktop_ui { "true" } else { "false" })
            .arg(
                plugin
                    .capabilities
                    .owner_title
                    .as_deref()
                    .unwrap_or("Sweet Home 3D Plug-in"),
            )
            .current_dir(&deployment.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| JavaExecutionError::Io {
                operation: "start Java plug-in host",
                path: config.java.clone(),
                source,
            })?;
        let stdout = child.stdout.take().expect("piped Java stdout");
        let stderr_pipe = child.stderr.take().expect("piped Java stderr");
        let stdout_buffer = Arc::new(Mutex::new(Vec::new()));
        let stderr_buffer = Arc::new(Mutex::new(Vec::new()));
        let stdout_worker = drain_output(
            stdout,
            Arc::clone(&stdout_buffer),
            config.limits.max_stderr_bytes,
            "sh3d-java-plugin-stdout",
        )?;
        let stderr_worker = drain_output(
            stderr_pipe,
            Arc::clone(&stderr_buffer),
            config.limits.max_stderr_bytes,
            "sh3d-java-plugin-stderr",
        )?;
        let deadline = Instant::now() + config.limits.connect_timeout;
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, address)) if address.ip().is_loopback() => break stream,
                Ok(_) => continue,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if let Some(status) =
                        child.try_wait().map_err(|source| JavaExecutionError::Io {
                            operation: "inspect Java plug-in host",
                            path: config.java.clone(),
                            source,
                        })?
                    {
                        let _ = stdout_worker.join();
                        let _ = stderr_worker.join();
                        let output = combined_process_output(&stdout_buffer, &stderr_buffer);
                        return Err(JavaExecutionError::HostExited(format!(
                            "{status}: {output}"
                        )));
                    }
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = stdout_worker.join();
                        let _ = stderr_worker.join();
                        return Err(JavaExecutionError::ConnectTimeout);
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(source) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_worker.join();
                    let _ = stderr_worker.join();
                    return Err(JavaExecutionError::Io {
                        operation: "accept Java host loopback connection",
                        path: config.cache_dir.clone(),
                        source,
                    });
                }
            }
        };
        stream
            .set_nonblocking(false)
            .map_err(|source| JavaExecutionError::Io {
                operation: "make Java host loopback stream blocking",
                path: config.cache_dir.clone(),
                source,
            })?;
        stream
            .set_read_timeout(Some(if desktop_ui {
                config.limits.desktop_request_timeout
            } else {
                config.limits.request_timeout
            }))
            .and_then(|()| stream.set_write_timeout(Some(config.limits.request_timeout)))
            .map_err(|source| JavaExecutionError::Io {
                operation: "configure Java host loopback stream",
                path: config.cache_dir.clone(),
                source,
            })?;
        let presented = read_string(&mut stream, config.limits)?;
        if presented != token {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_worker.join();
            let _ = stderr_worker.join();
            return Err(JavaExecutionError::InvalidCapability);
        }

        let initial_home = home.clone();
        let initial_selection = home.selected_item_ids().to_vec();
        let mut session = Self {
            child,
            stream,
            stdout: stdout_buffer,
            stderr: stderr_buffer,
            stdout_worker: Some(stdout_worker),
            stderr_worker: Some(stderr_worker),
            limits: config.limits,
            deployment,
            plugins: Vec::new(),
            undo: JavaUndoState::default(),
            desktop: JavaDesktopState::default(),
            snapshot: initial_home,
            selection: initial_selection,
            revision: 0,
            closed: false,
        };
        let xml = write_home_xml(home)
            .map_err(|error| JavaExecutionError::HomeEncode(error.to_string()))?;
        let mut request = Vec::new();
        request.push(START);
        write_u32(&mut request, PROTOCOL_VERSION);
        write_string(&mut request, locale)?;
        write_count(&mut request, preferences.values.len())?;
        for (name, value) in &preferences.values {
            write_string(&mut request, name)?;
            write_optional_string(&mut request, Some(value))?;
        }
        write_bytes(&mut request, &xml)?;
        let response = session.request(&request)?;
        let call = session.apply_response(response, home)?;
        Ok((session, call))
    }

    pub fn plugins(&self) -> &[JavaPluginInfo] {
        &self.plugins
    }

    pub fn undo_state(&self) -> &JavaUndoState {
        &self.undo
    }

    pub fn desktop_state(&self) -> &JavaDesktopState {
        &self.desktop
    }

    pub fn invoke(
        &mut self,
        handle: JavaActionHandle,
        home: &mut Home,
    ) -> Result<JavaBridgeCall, JavaExecutionError> {
        let mut request = vec![INVOKE];
        write_index(&mut request, handle.plugin_index)?;
        write_index(&mut request, handle.action_index)?;
        let response = self.request(&request)?;
        self.apply_response(response, home)
    }

    pub fn undo(&mut self, home: &mut Home) -> Result<JavaBridgeCall, JavaExecutionError> {
        let response = self.request(&[UNDO])?;
        self.apply_response(response, home)
    }

    pub fn redo(&mut self, home: &mut Home) -> Result<JavaBridgeCall, JavaExecutionError> {
        let response = self.request(&[REDO])?;
        self.apply_response(response, home)
    }

    pub fn poll(&mut self, home: &mut Home) -> Result<JavaBridgeCall, JavaExecutionError> {
        let response = self.request(&[POLL])?;
        self.apply_response(response, home)
    }

    pub fn show_help(&mut self, home: &mut Home) -> Result<JavaBridgeCall, JavaExecutionError> {
        let response = self.request(&[SHOW_HELP])?;
        self.apply_response(response, home)
    }

    pub fn hide_help(&mut self, home: &mut Home) -> Result<JavaBridgeCall, JavaExecutionError> {
        let response = self.request(&[HIDE_HELP])?;
        self.apply_response(response, home)
    }

    pub fn mutate(
        &mut self,
        mutation: &JavaHomeMutation,
        home: &mut Home,
    ) -> Result<JavaBridgeCall, JavaExecutionError> {
        let mut request = vec![MUTATE];
        match mutation {
            JavaHomeMutation::HomeProperty { name, value } => {
                request.push(HOME_PROPERTY);
                write_string(&mut request, name)?;
                write_optional_string(&mut request, value.as_deref())?;
            }
            JavaHomeMutation::ObjectProperty {
                object_id,
                name,
                value,
            } => {
                request.push(OBJECT_PROPERTY);
                write_string(&mut request, object_id)?;
                write_string(&mut request, name)?;
                write_optional_string(&mut request, value.as_deref())?;
            }
            JavaHomeMutation::HomeName(name) => {
                request.push(HOME_NAME);
                write_optional_string(&mut request, name.as_deref())?;
            }
            JavaHomeMutation::HomeModified(modified) => {
                request.push(HOME_MODIFIED);
                request.push(u8::from(*modified));
            }
            JavaHomeMutation::Preference { name, value } => {
                request.push(PREFERENCE);
                write_string(&mut request, name)?;
                write_optional_string(&mut request, value.as_deref())?;
            }
        }
        let response = self.request(&request)?;
        self.apply_response(response, home)
    }

    pub fn close(mut self, home: &mut Home) -> Result<JavaBridgeCall, JavaExecutionError> {
        let response = self.request(&[SHUTDOWN])?;
        let call = self.apply_response(response, home)?;
        self.finish_process();
        Ok(call)
    }

    pub fn captured_stderr(&self) -> String {
        String::from_utf8_lossy(&self.stderr.lock().expect("Java stderr mutex poisoned"))
            .into_owned()
    }

    pub fn captured_stdout(&self) -> String {
        String::from_utf8_lossy(&self.stdout.lock().expect("Java stdout mutex poisoned"))
            .into_owned()
    }

    fn request(&mut self, payload: &[u8]) -> Result<HostResponse, JavaExecutionError> {
        if self.closed {
            return Err(JavaExecutionError::Closed);
        }
        write_frame(&mut self.stream, payload, self.limits)?;
        let bytes = match read_frame(&mut self.stream, self.limits) {
            Ok(bytes) => bytes,
            Err(error) => {
                if let Some(status) = self.wait_for_unexpected_exit()? {
                    self.join_output_workers();
                    self.closed = true;
                    return Err(JavaExecutionError::HostExited(format!(
                        "{status}: {}",
                        self.process_diagnostics()
                    )));
                }
                return Err(error);
            }
        };
        parse_response(&bytes, self.limits)
    }

    fn wait_for_unexpected_exit(
        &mut self,
    ) -> Result<Option<std::process::ExitStatus>, JavaExecutionError> {
        for _ in 0..20 {
            if let Some(status) =
                self.child
                    .try_wait()
                    .map_err(|source| JavaExecutionError::Io {
                        operation: "inspect failed Java plug-in host",
                        path: self.deployment.root.clone(),
                        source,
                    })?
            {
                return Ok(Some(status));
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(None)
    }

    fn apply_response(
        &mut self,
        response: HostResponse,
        home: &mut Home,
    ) -> Result<JavaBridgeCall, JavaExecutionError> {
        let Some(mut state) = response.state else {
            return Err(response
                .remote_error
                .map_or(JavaExecutionError::MissingState, |error| {
                    JavaExecutionError::Protocol(format!(
                        "{}: {}\n{}",
                        error.class_name.unwrap_or_default(),
                        error.message.unwrap_or_default(),
                        error.stack_trace.unwrap_or_default()
                    ))
                }));
        };
        state.home.set_selected_items(state.selection.clone());
        let events = diff_state(
            self.revision,
            &self.snapshot,
            &self.selection,
            &self.plugins,
            &self.undo,
            &self.desktop,
            &state,
        );
        *home = state.home.clone();
        self.snapshot = state.home;
        self.selection = state.selection;
        self.plugins = state.plugins.clone();
        self.undo = state.undo.clone();
        self.desktop = state.desktop.clone();
        self.revision = state.revision;
        Ok(JavaBridgeCall {
            revision: state.revision,
            plugins: state.plugins,
            undo: state.undo,
            desktop: state.desktop,
            events,
            remote_error: response.remote_error,
        })
    }

    fn finish_process(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        let deadline = Instant::now() + self.limits.shutdown_timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }
        self.join_output_workers();
    }

    fn join_output_workers(&mut self) {
        if let Some(worker) = self.stderr_worker.take() {
            let _ = worker.join();
        }
        if let Some(worker) = self.stdout_worker.take() {
            let _ = worker.join();
        }
    }

    fn process_diagnostics(&self) -> String {
        let mut diagnostics = combined_process_output(&self.stdout, &self.stderr);
        if let Ok(entries) = fs::read_dir(&self.deployment.root) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with("hs_err_pid")
                    && entry.path().is_file()
                    && let Ok(mut bytes) = fs::read(entry.path())
                {
                    bytes.truncate(self.limits.max_stderr_bytes);
                    diagnostics.push_str("\nJVM fatal-error log ");
                    diagnostics.push_str(&entry.path().display().to_string());
                    diagnostics.push_str(":\n");
                    diagnostics.push_str(&String::from_utf8_lossy(&bytes));
                }
            }
        }
        diagnostics
    }
}

impl Drop for JavaPluginSession {
    fn drop(&mut self) {
        if !self.closed {
            let _ = write_frame(&mut self.stream, &[SHUTDOWN], self.limits);
            self.finish_process();
        }
    }
}

fn builtin_help_plugin(
    config: &JavaPluginHostConfig,
) -> Result<ControlledJavaPlugin, JavaExecutionError> {
    validate_config(config)?;
    fs::create_dir_all(&config.cache_dir).map_err(|source| JavaExecutionError::Io {
        operation: "create built-in Help bridge cache",
        path: config.cache_dir.clone(),
        source,
    })?;
    let archive = config.cache_dir.join("sh3d-builtin-help.sh3p");
    if !archive.is_file() {
        let file = fs::File::create(&archive).map_err(|source| JavaExecutionError::Io {
            operation: "create built-in Help bridge archive",
            path: archive.clone(),
            source,
        })?;
        zip::ZipWriter::new(file)
            .finish()
            .map_err(|error| JavaExecutionError::Protocol(error.to_string()))?;
    }
    ControlledJavaPlugin::approve_with_capabilities(
        archive,
        JavaPluginCapabilities::trusted_desktop("Sweet Home 3D Help"),
    )
}

fn validate_config(config: &JavaPluginHostConfig) -> Result<(), JavaExecutionError> {
    for path in [&config.java, &config.javac, &config.sweet_home_jar] {
        if !path.is_file() {
            return Err(JavaExecutionError::MissingPath(path.clone()));
        }
    }
    if !config.cache_dir.is_absolute() {
        return Err(JavaExecutionError::Protocol(
            "Java host cache directory must be absolute".to_owned(),
        ));
    }
    Ok(())
}

fn validate_capabilities(capabilities: &JavaPluginCapabilities) -> Result<(), JavaExecutionError> {
    if capabilities
        .owner_title
        .as_ref()
        .is_some_and(|title| title.len() > 1_024 || title.contains('\0'))
    {
        return Err(JavaExecutionError::Protocol(
            "desktop owner title is invalid".to_owned(),
        ));
    }
    let mut paths = BTreeSet::new();
    for library in &capabilities.native_libraries {
        let path = safe_native_path(&library.archive_entry)?;
        let key = path.to_string_lossy().to_lowercase();
        if !paths.insert(key) {
            return Err(JavaExecutionError::DuplicateNativeEntry(
                library.archive_entry.clone(),
            ));
        }
    }
    Ok(())
}

fn prepare_deployment(
    config: &JavaPluginHostConfig,
    plugin: &ControlledJavaPlugin,
    token: &str,
) -> Result<JavaDeployment, JavaExecutionError> {
    let metadata = fs::symlink_metadata(&plugin.path).map_err(|source| JavaExecutionError::Io {
        operation: "reinspect controlled plug-in",
        path: plugin.path.clone(),
        source,
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(JavaExecutionError::UncontrolledArchive(plugin.path.clone()));
    }
    let size = usize::try_from(metadata.len()).unwrap_or(usize::MAX);
    if size > config.limits.max_archive_bytes {
        return Err(JavaExecutionError::ArchiveLimit {
            size,
            limit: config.limits.max_archive_bytes,
        });
    }
    let archive_bytes = fs::read(&plugin.path).map_err(|source| JavaExecutionError::Io {
        operation: "read approved plug-in for deployment",
        path: plugin.path.clone(),
        source,
    })?;
    if sha256(&archive_bytes) != plugin.archive_sha256 {
        return Err(JavaExecutionError::ArchiveChanged(plugin.path.clone()));
    }
    verify_native_approvals(
        &archive_bytes,
        &plugin.capabilities.native_libraries,
        config.limits.max_native_bytes,
    )?;

    let deployments = config.cache_dir.join("deployments");
    fs::create_dir_all(&deployments).map_err(|source| JavaExecutionError::Io {
        operation: "create Java deployment directory",
        path: deployments.clone(),
        source,
    })?;
    let root = deployments.join(token);
    fs::create_dir(&root).map_err(|source| JavaExecutionError::Io {
        operation: "create isolated Java deployment",
        path: root.clone(),
        source,
    })?;
    let archive = root.join("plugin.sh3p");
    let mut deployment = JavaDeployment {
        root,
        archive,
        native_search_paths: Vec::new(),
    };
    write_new_file(&deployment.archive, &archive_bytes)?;

    let mut native_search_paths = BTreeSet::new();
    if !plugin.capabilities.native_libraries.is_empty() {
        let native_root = deployment.root.join("native");
        let mut zip = zip::ZipArchive::new(Cursor::new(&archive_bytes))
            .map_err(|error| JavaExecutionError::InvalidArchive(error.to_string()))?;
        let mut native_bytes = 0_usize;
        for approval in &plugin.capabilities.native_libraries {
            let relative = safe_native_path(&approval.archive_entry)?;
            let destination = native_root.join(&relative);
            let parent = destination.parent().expect("native library parent");
            fs::create_dir_all(parent).map_err(|source| JavaExecutionError::Io {
                operation: "create native library directory",
                path: parent.to_owned(),
                source,
            })?;
            let entry = zip.by_name(&approval.archive_entry).map_err(|_| {
                JavaExecutionError::MissingNativeEntry(approval.archive_entry.clone())
            })?;
            native_bytes =
                native_bytes.saturating_add(usize::try_from(entry.size()).unwrap_or(usize::MAX));
            if native_bytes > config.limits.max_native_bytes {
                return Err(JavaExecutionError::NativeLibraryLimit {
                    size: native_bytes,
                    limit: config.limits.max_native_bytes,
                });
            }
            let mut bytes = Vec::new();
            entry
                .take(
                    u64::try_from(config.limits.max_native_bytes)
                        .unwrap_or(u64::MAX)
                        .saturating_add(1),
                )
                .read_to_end(&mut bytes)
                .map_err(|source| JavaExecutionError::Io {
                    operation: "read approved native library",
                    path: PathBuf::from(&approval.archive_entry),
                    source,
                })?;
            if bytes.len() > config.limits.max_native_bytes {
                return Err(JavaExecutionError::NativeLibraryLimit {
                    size: bytes.len(),
                    limit: config.limits.max_native_bytes,
                });
            }
            let actual = sha256(&bytes);
            if actual != approval.sha256 {
                return Err(JavaExecutionError::NativeDigestMismatch {
                    entry: approval.archive_entry.clone(),
                    expected: encode_sha256(&approval.sha256),
                    actual: encode_sha256(&actual),
                });
            }
            write_new_file(&destination, &bytes)?;
            native_search_paths.insert(parent.to_owned());
        }
    }
    deployment.native_search_paths = native_search_paths.into_iter().collect();
    Ok(deployment)
}

fn write_new_file(path: &Path, bytes: &[u8]) -> Result<(), JavaExecutionError> {
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|source| JavaExecutionError::Io {
            operation: "create verified Java deployment file",
            path: path.to_owned(),
            source,
        })?;
    output
        .write_all(bytes)
        .and_then(|()| output.sync_all())
        .map_err(|source| JavaExecutionError::Io {
            operation: "write verified Java deployment file",
            path: path.to_owned(),
            source,
        })
}

fn verify_native_approvals(
    archive: &[u8],
    approvals: &[JavaNativeLibraryApproval],
    limit: usize,
) -> Result<(), JavaExecutionError> {
    if approvals.is_empty() {
        return Ok(());
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(archive))
        .map_err(|error| JavaExecutionError::InvalidArchive(error.to_string()))?;
    let mut total = 0_usize;
    for approval in approvals {
        safe_native_path(&approval.archive_entry)?;
        let entry = zip
            .by_name(&approval.archive_entry)
            .map_err(|_| JavaExecutionError::MissingNativeEntry(approval.archive_entry.clone()))?;
        if entry.is_dir() {
            return Err(JavaExecutionError::UnsafeNativeEntry(
                approval.archive_entry.clone(),
            ));
        }
        total = total.saturating_add(usize::try_from(entry.size()).unwrap_or(usize::MAX));
        if total > limit {
            return Err(JavaExecutionError::NativeLibraryLimit { size: total, limit });
        }
        let mut digest = Sha256::new();
        let copied = std::io::copy(
            &mut entry.take(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1)),
            &mut digest,
        )
        .map_err(|source| JavaExecutionError::Io {
            operation: "hash approved native library",
            path: PathBuf::from(&approval.archive_entry),
            source,
        })?;
        if copied > u64::try_from(limit).unwrap_or(u64::MAX) {
            return Err(JavaExecutionError::NativeLibraryLimit {
                size: usize::try_from(copied).unwrap_or(usize::MAX),
                limit,
            });
        }
        let actual: [u8; 32] = digest.finalize().into();
        if actual != approval.sha256 {
            return Err(JavaExecutionError::NativeDigestMismatch {
                entry: approval.archive_entry.clone(),
                expected: encode_sha256(&approval.sha256),
                actual: encode_sha256(&actual),
            });
        }
    }
    Ok(())
}

fn safe_native_path(entry: &str) -> Result<PathBuf, JavaExecutionError> {
    if entry.is_empty()
        || entry.starts_with('/')
        || entry.ends_with('/')
        || entry.contains('\\')
        || entry.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || part.chars().any(|character| {
                    character.is_control()
                        || matches!(character, '<' | '>' | ':' | '"' | '|' | '?' | '*')
                })
        })
    {
        return Err(JavaExecutionError::UnsafeNativeEntry(entry.to_owned()));
    }
    Ok(entry.split('/').collect())
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn encode_sha256(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut value = String::with_capacity(64);
    for byte in bytes {
        value.push(char::from(HEX[usize::from(byte >> 4)]));
        value.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    value
}

fn decode_sha256(value: &str) -> Result<[u8; 32], JavaExecutionError> {
    if value.len() != 64 || !value.is_ascii() {
        return Err(JavaExecutionError::InvalidDigest(value.to_owned()));
    }
    let mut digest = [0_u8; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        let offset = index * 2;
        *byte = (hex_nibble(value.as_bytes()[offset])
            .ok_or_else(|| JavaExecutionError::InvalidDigest(value.to_owned()))?
            << 4)
            | hex_nibble(value.as_bytes()[offset + 1])
                .ok_or_else(|| JavaExecutionError::InvalidDigest(value.to_owned()))?;
    }
    Ok(digest)
}

fn hex_nibble(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn ensure_host_compiled(config: &JavaPluginHostConfig) -> Result<PathBuf, JavaExecutionError> {
    let source_digest = encode_sha256(&sha256(HOST_SOURCE.as_bytes()));
    let host_cache = config.cache_dir.join("host").join(&source_digest);
    let source = host_cache.join("src/com/eteks/sweethome3d/plugin/RustPluginHost.java");
    let classes = host_cache.join("classes");
    let class = classes.join("com/eteks/sweethome3d/plugin/RustPluginHost.class");
    let complete = host_cache.join("complete.sha256");
    if class.is_file()
        && fs::read_to_string(&complete).is_ok_and(|current| current == source_digest)
    {
        return Ok(classes);
    }
    let source_parent = source.parent().expect("Java host source parent");
    fs::create_dir_all(source_parent).map_err(|source_error| JavaExecutionError::Io {
        operation: "create Java host source directory",
        path: source_parent.to_owned(),
        source: source_error,
    })?;
    fs::create_dir_all(&classes).map_err(|source_error| JavaExecutionError::Io {
        operation: "create Java host class directory",
        path: classes.clone(),
        source: source_error,
    })?;
    let _ = fs::remove_file(&complete);
    let _ = fs::remove_file(&class);
    fs::write(&source, HOST_SOURCE).map_err(|source_error| JavaExecutionError::Io {
        operation: "write trusted Java host source",
        path: source.clone(),
        source: source_error,
    })?;
    let output = Command::new(&config.javac)
        .arg("-encoding")
        .arg("UTF-8")
        .arg("-cp")
        .arg(&config.sweet_home_jar)
        .arg("-d")
        .arg(&classes)
        .arg(&source)
        .output()
        .map_err(|source_error| JavaExecutionError::Io {
            operation: "compile trusted Java host",
            path: config.javac.clone(),
            source: source_error,
        })?;
    if !output.status.success() {
        return Err(JavaExecutionError::Compilation(format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    if !class.is_file() {
        return Err(JavaExecutionError::Compilation(
            "javac succeeded without producing RustPluginHost.class".to_owned(),
        ));
    }
    fs::write(&complete, &source_digest).map_err(|source_error| JavaExecutionError::Io {
        operation: "mark trusted Java host compilation complete",
        path: complete,
        source: source_error,
    })?;
    Ok(classes)
}

fn classpath(jar: &Path, classes: &Path) -> OsString {
    let separator = if cfg!(windows) { ";" } else { ":" };
    let mut value = OsString::from(jar.as_os_str());
    value.push(separator);
    value.push(classes.as_os_str());
    value
}

fn drain_output(
    mut reader: impl Read + Send + 'static,
    buffer: Arc<Mutex<Vec<u8>>>,
    limit: usize,
    name: &str,
) -> Result<JoinHandle<()>, JavaExecutionError> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(size) = reader.read(&mut chunk) {
                if size == 0 {
                    break;
                }
                let mut output = buffer.lock().expect("Java output mutex poisoned");
                let available = limit.saturating_sub(output.len());
                output.extend_from_slice(&chunk[..size.min(available)]);
            }
        })
        .map_err(|source| JavaExecutionError::Io {
            operation: "start Java output drain",
            path: PathBuf::from(name),
            source,
        })
}

fn combined_process_output(stdout: &Arc<Mutex<Vec<u8>>>, stderr: &Arc<Mutex<Vec<u8>>>) -> String {
    format!(
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&stdout.lock().expect("Java stdout mutex poisoned")),
        String::from_utf8_lossy(&stderr.lock().expect("Java stderr mutex poisoned"))
    )
}

fn capability_token(port: u16) -> Result<String, JavaExecutionError> {
    let mut random = [0_u8; 32];
    getrandom::fill(&mut random)
        .map_err(|error| JavaExecutionError::Protocol(format!("OS randomness failed: {error}")))?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    Ok(format!(
        "{}-{:x}-{nanos:x}-{port:x}",
        encode_sha256(&random),
        std::process::id()
    ))
}

fn parse_response(
    bytes: &[u8],
    limits: JavaBridgeLimits,
) -> Result<HostResponse, JavaExecutionError> {
    let mut reader = ProtocolReader::new(bytes, limits);
    let success = reader.boolean()?;
    let class_name = reader.optional_string()?;
    let message = reader.optional_string()?;
    let stack_trace = reader.optional_string()?;
    let remote_error = (!success).then_some(JavaRemoteError {
        class_name,
        message,
        stack_trace,
    });
    let state = if reader.boolean()? {
        let revision = reader.u64()?;
        let plugin_count = reader.count(limits.max_plugins, "plug-in")?;
        let mut plugins = Vec::with_capacity(plugin_count);
        for plugin_index in 0..plugin_count {
            let name = reader.string()?;
            let description = reader.string()?;
            let version = reader.string()?;
            let license = reader.string()?;
            let provider = reader.string()?;
            let class_name = reader.string()?;
            let diagnostic = reader.optional_string()?;
            let action_count = reader.count(limits.max_actions_per_plugin, "plug-in action")?;
            let mut actions = Vec::with_capacity(action_count);
            for action_index in 0..action_count {
                let name = reader.optional_string()?;
                let short_description = reader.optional_string()?;
                let menu = reader.optional_string()?;
                let mnemonic = reader
                    .optional_string()?
                    .and_then(|value| value.chars().next());
                let toolbar = reader.boolean()?;
                let enabled = reader.boolean()?;
                let icon = reader.optional_bytes(limits.max_icon_bytes)?;
                actions.push(JavaPluginAction {
                    handle: JavaActionHandle {
                        plugin_index,
                        action_index,
                    },
                    name,
                    short_description,
                    menu,
                    mnemonic,
                    toolbar,
                    enabled,
                    icon,
                });
            }
            plugins.push(JavaPluginInfo {
                name,
                description,
                version,
                license,
                provider,
                class_name,
                diagnostic,
                actions,
            });
        }
        let xml = reader.bytes(limits.max_frame_bytes)?;
        let mut home = read_home_xml(Cursor::new(xml))
            .map_err(|error| JavaExecutionError::HomeDecode(error.to_string()))?
            .home;
        let selection_count = reader.count(1_000_000, "selection")?;
        let mut selection = Vec::with_capacity(selection_count);
        for _ in 0..selection_count {
            selection.push(ObjectId::explicit(reader.string()?));
        }
        home.set_selected_items(selection.clone());
        let undo = JavaUndoState {
            can_undo: reader.boolean()?,
            can_redo: reader.boolean()?,
            undo_name: reader.optional_string()?,
            redo_name: reader.optional_string()?,
        };
        let desktop = JavaDesktopState {
            enabled: reader.boolean()?,
            command_ran_on_edt: reader.boolean()?,
            locale: reader.optional_string()?,
            look_and_feel: reader.optional_string()?,
            owner_title: reader.optional_string()?,
            visible_windows: reader.count(1_024, "visible desktop window")?,
            displayable_windows: reader.count(1_024, "displayable desktop window")?,
        };
        Some(HostState {
            revision,
            plugins,
            home,
            selection,
            undo,
            desktop,
        })
    } else {
        None
    };
    reader.finish()?;
    Ok(HostResponse {
        remote_error,
        state,
    })
}

fn diff_state(
    old_revision: u64,
    old_home: &Home,
    old_selection: &[ObjectId],
    old_plugins: &[JavaPluginInfo],
    old_undo: &JavaUndoState,
    old_desktop: &JavaDesktopState,
    new: &HostState,
) -> Vec<JavaBridgeEvent> {
    let mut events = Vec::new();
    let revision = new.revision;
    if old_home.name != new.home.name {
        events.push(JavaBridgeEvent {
            revision,
            kind: JavaBridgeEventKind::HomeField {
                name: "name",
                old_value: old_home.name.clone(),
                new_value: new.home.name.clone(),
            },
        });
    }
    if old_home.modified != new.home.modified {
        events.push(JavaBridgeEvent {
            revision,
            kind: JavaBridgeEventKind::HomeField {
                name: "modified",
                old_value: Some(old_home.modified.to_string()),
                new_value: Some(new.home.modified.to_string()),
            },
        });
    }
    let property_names = old_home
        .properties
        .keys()
        .chain(new.home.properties.keys())
        .collect::<BTreeSet<_>>();
    for name in property_names {
        let old_value = old_home.properties.get(name);
        let new_value = new.home.properties.get(name);
        if old_value != new_value {
            events.push(JavaBridgeEvent {
                revision,
                kind: JavaBridgeEventKind::HomeProperty {
                    name: name.clone(),
                    old_value: old_value.cloned(),
                    new_value: new_value.cloned(),
                },
            });
        }
    }
    let old_collections = object_ids(old_home);
    let new_collections = object_ids(&new.home);
    for (collection, old_ids) in &old_collections {
        let new_ids = &new_collections[collection];
        for id in new_ids.difference(old_ids) {
            events.push(JavaBridgeEvent {
                revision,
                kind: JavaBridgeEventKind::ObjectAdded {
                    collection,
                    object_id: id.clone(),
                },
            });
        }
        for id in old_ids.difference(new_ids) {
            events.push(JavaBridgeEvent {
                revision,
                kind: JavaBridgeEventKind::ObjectRemoved {
                    collection,
                    object_id: id.clone(),
                },
            });
        }
    }
    if old_selection != new.selection {
        events.push(JavaBridgeEvent {
            revision,
            kind: JavaBridgeEventKind::SelectionChanged {
                object_ids: new.selection.iter().map(ToString::to_string).collect(),
            },
        });
    }
    if old_plugins != new.plugins {
        events.push(JavaBridgeEvent {
            revision,
            kind: JavaBridgeEventKind::ActionRegistrationChanged,
        });
    }
    if old_undo != &new.undo {
        events.push(JavaBridgeEvent {
            revision,
            kind: JavaBridgeEventKind::UndoStateChanged,
        });
    }
    if old_desktop != &new.desktop {
        events.push(JavaBridgeEvent {
            revision,
            kind: JavaBridgeEventKind::DesktopStateChanged,
        });
    }
    if old_home != &new.home || old_revision == 0 {
        events.push(JavaBridgeEvent {
            revision,
            kind: JavaBridgeEventKind::ModelSynchronized,
        });
    }
    events
}

fn object_ids(home: &Home) -> BTreeMap<&'static str, BTreeSet<String>> {
    BTreeMap::from([
        (
            "levels",
            home.levels
                .iter()
                .map(|value| value.id.to_string())
                .collect(),
        ),
        (
            "furniture",
            furniture_ids(&home.furniture).into_iter().collect(),
        ),
        (
            "walls",
            home.walls
                .iter()
                .map(|value| value.id.to_string())
                .collect(),
        ),
        (
            "rooms",
            home.rooms
                .iter()
                .map(|value| value.id.to_string())
                .collect(),
        ),
        (
            "polylines",
            home.polylines
                .iter()
                .map(|value| value.id.to_string())
                .collect(),
        ),
        (
            "dimensionLines",
            home.dimension_lines
                .iter()
                .map(|value| value.id.to_string())
                .collect(),
        ),
        (
            "labels",
            home.labels
                .iter()
                .map(|value| value.id.to_string())
                .collect(),
        ),
    ])
}

fn furniture_ids(furniture: &[sh3d_core::HomePieceOfFurniture]) -> Vec<String> {
    let mut ids = Vec::new();
    for piece in furniture {
        ids.push(piece.id.to_string());
        ids.extend(furniture_ids(&piece.children));
    }
    ids
}

fn write_frame(
    stream: &mut TcpStream,
    payload: &[u8],
    limits: JavaBridgeLimits,
) -> Result<(), JavaExecutionError> {
    if payload.len() > limits.max_frame_bytes {
        return Err(JavaExecutionError::FrameLimit {
            size: payload.len(),
            limit: limits.max_frame_bytes,
        });
    }
    let length = u32::try_from(payload.len())
        .map_err(|_| JavaExecutionError::Protocol("frame length doesn't fit u32".to_owned()))?;
    stream
        .write_all(&length.to_be_bytes())
        .and_then(|()| stream.write_all(payload))
        .and_then(|()| stream.flush())
        .map_err(|source| JavaExecutionError::Io {
            operation: "write Java bridge request",
            path: PathBuf::from("loopback"),
            source,
        })
}

fn read_frame(
    stream: &mut TcpStream,
    limits: JavaBridgeLimits,
) -> Result<Vec<u8>, JavaExecutionError> {
    let mut length = [0u8; 4];
    stream
        .read_exact(&mut length)
        .map_err(|source| JavaExecutionError::Io {
            operation: "read Java bridge response length",
            path: PathBuf::from("loopback"),
            source,
        })?;
    let size = usize::try_from(u32::from_be_bytes(length))
        .map_err(|_| JavaExecutionError::Protocol("frame length doesn't fit usize".to_owned()))?;
    if size > limits.max_frame_bytes {
        return Err(JavaExecutionError::FrameLimit {
            size,
            limit: limits.max_frame_bytes,
        });
    }
    let mut bytes = vec![0; size];
    stream
        .read_exact(&mut bytes)
        .map_err(|source| JavaExecutionError::Io {
            operation: "read Java bridge response",
            path: PathBuf::from("loopback"),
            source,
        })?;
    Ok(bytes)
}

fn read_string(
    stream: &mut TcpStream,
    limits: JavaBridgeLimits,
) -> Result<String, JavaExecutionError> {
    let mut length = [0u8; 4];
    stream
        .read_exact(&mut length)
        .map_err(|source| JavaExecutionError::Io {
            operation: "read Java capability length",
            path: PathBuf::from("loopback"),
            source,
        })?;
    let size = usize::try_from(u32::from_be_bytes(length))
        .map_err(|_| JavaExecutionError::Protocol("string length doesn't fit usize".to_owned()))?;
    if size > limits.max_string_bytes {
        return Err(JavaExecutionError::FrameLimit {
            size,
            limit: limits.max_string_bytes,
        });
    }
    let mut bytes = vec![0; size];
    stream
        .read_exact(&mut bytes)
        .map_err(|source| JavaExecutionError::Io {
            operation: "read Java capability",
            path: PathBuf::from("loopback"),
            source,
        })?;
    String::from_utf8(bytes)
        .map_err(|error| JavaExecutionError::Protocol(format!("invalid UTF-8: {error}")))
}

fn write_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_be_bytes());
}

fn write_count(output: &mut Vec<u8>, value: usize) -> Result<(), JavaExecutionError> {
    let value = u32::try_from(value)
        .map_err(|_| JavaExecutionError::Protocol("count doesn't fit u32".to_owned()))?;
    write_u32(output, value);
    Ok(())
}

fn write_index(output: &mut Vec<u8>, value: usize) -> Result<(), JavaExecutionError> {
    let value = u32::try_from(value)
        .map_err(|_| JavaExecutionError::Protocol("index doesn't fit u32".to_owned()))?;
    write_u32(output, value);
    Ok(())
}

fn write_string(output: &mut Vec<u8>, value: &str) -> Result<(), JavaExecutionError> {
    write_bytes(output, value.as_bytes())
}

fn write_optional_string(
    output: &mut Vec<u8>,
    value: Option<&str>,
) -> Result<(), JavaExecutionError> {
    output.push(u8::from(value.is_some()));
    if let Some(value) = value {
        write_string(output, value)?;
    }
    Ok(())
}

fn write_bytes(output: &mut Vec<u8>, value: &[u8]) -> Result<(), JavaExecutionError> {
    write_count(output, value.len())?;
    output.extend_from_slice(value);
    Ok(())
}

struct ProtocolReader<'a> {
    bytes: &'a [u8],
    offset: usize,
    limits: JavaBridgeLimits,
}

impl<'a> ProtocolReader<'a> {
    fn new(bytes: &'a [u8], limits: JavaBridgeLimits) -> Self {
        Self {
            bytes,
            offset: 0,
            limits,
        }
    }

    fn finish(&self) -> Result<(), JavaExecutionError> {
        if self.offset == self.bytes.len() {
            Ok(())
        } else {
            Err(JavaExecutionError::Protocol(
                "trailing bytes in Java response".to_owned(),
            ))
        }
    }

    fn take(&mut self, size: usize) -> Result<&'a [u8], JavaExecutionError> {
        let end = self
            .offset
            .checked_add(size)
            .ok_or_else(|| JavaExecutionError::Protocol("response offset overflow".to_owned()))?;
        let value = self
            .bytes
            .get(self.offset..end)
            .ok_or_else(|| JavaExecutionError::Protocol("truncated Java response".to_owned()))?;
        self.offset = end;
        Ok(value)
    }

    fn boolean(&mut self) -> Result<bool, JavaExecutionError> {
        match self.take(1)?[0] {
            0 => Ok(false),
            1 => Ok(true),
            value => Err(JavaExecutionError::Protocol(format!(
                "invalid protocol boolean {value}"
            ))),
        }
    }

    fn u32(&mut self) -> Result<u32, JavaExecutionError> {
        Ok(u32::from_be_bytes(
            self.take(4)?
                .try_into()
                .expect("four-byte protocol integer"),
        ))
    }

    fn u64(&mut self) -> Result<u64, JavaExecutionError> {
        Ok(u64::from_be_bytes(
            self.take(8)?
                .try_into()
                .expect("eight-byte protocol integer"),
        ))
    }

    fn count(&mut self, limit: usize, description: &str) -> Result<usize, JavaExecutionError> {
        let count = usize::try_from(self.u32()?).map_err(|_| {
            JavaExecutionError::Protocol(format!("{description} count doesn't fit usize"))
        })?;
        if count > limit {
            return Err(JavaExecutionError::Protocol(format!(
                "{description} count {count} exceeds {limit}"
            )));
        }
        Ok(count)
    }

    fn bytes(&mut self, limit: usize) -> Result<Vec<u8>, JavaExecutionError> {
        let size = self.count(limit, "byte")?;
        Ok(self.take(size)?.to_vec())
    }

    fn optional_bytes(&mut self, limit: usize) -> Result<Option<Vec<u8>>, JavaExecutionError> {
        self.boolean()?.then(|| self.bytes(limit)).transpose()
    }

    fn string(&mut self) -> Result<String, JavaExecutionError> {
        let bytes = self.bytes(self.limits.max_string_bytes)?;
        String::from_utf8(bytes)
            .map_err(|error| JavaExecutionError::Protocol(format!("invalid UTF-8: {error}")))
    }

    fn optional_string(&mut self) -> Result<Option<String>, JavaExecutionError> {
        self.boolean()?.then(|| self.string()).transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginLimits, inspect_plugin_archive};
    use sh3d_core::{HomeObject, HomePieceOfFurniture};
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn java_tools_available(config: &JavaPluginHostConfig) -> bool {
        config.java.is_file() && config.javac.is_file() && config.sweet_home_jar.is_file()
    }

    fn compile_live_plugin(config: &JavaPluginHostConfig, folder: &Path) -> PathBuf {
        let source = folder.join("src/demo/LiveHomePlugin.java");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            r#"package demo;

import com.eteks.sweethome3d.model.Home;
import com.eteks.sweethome3d.model.HomeObject;
import com.eteks.sweethome3d.plugin.Plugin;
import com.eteks.sweethome3d.plugin.PluginAction;
import javax.swing.undo.AbstractUndoableEdit;

public final class LiveHomePlugin extends Plugin {
  public LiveHomePlugin() {
  }

  @Override
  public void init() {
    getHome().setProperty("bridge.lifecycle", "initialized");
  }

  @Override
  public void destroy() {
    getHome().setProperty("bridge.lifecycle", "destroyed");
  }

  @Override
  public PluginAction[] getActions() {
    return new PluginAction[] {
      new PluginAction("demo.LiveHomeActions", "MUTATE", getPluginClassLoader(), true) {
        @Override
        public void execute() {
          System.out.println("controlled plug-in stdout");
          final Home home = getHome();
          final String oldValue = home.getProperty("bridge.observed");
          final String objectId = ((HomeObject)home.getFurniture().get(0)).getId();
          final String objectFlag =
              ((HomeObject)home.getFurniture().get(0)).getProperty("bridge.flag");
          final String newValue =
              objectId + "|" + objectFlag + "|" + getUserPreferences().getLengthUnit().name()
              + "|" + (getHomeController() != null)
              + "|" + (getHomeController().getPlanController() != null);
          home.setProperty("bridge.observed", newValue);
          getUndoableEditSupport().postEdit(new AbstractUndoableEdit() {
            @Override
            public void undo() {
              super.undo();
              home.setProperty("bridge.observed", oldValue);
            }

            @Override
            public void redo() {
              super.redo();
              home.setProperty("bridge.observed", newValue);
            }

            @Override
            public String getPresentationName() {
              return "Live plug-in mutation";
            }
          });
        }
      },
      new PluginAction() {
        {
          putPropertyValue(Property.NAME, "Fail safely");
          setEnabled(true);
        }

        @Override
        public void execute() {
          throw new IllegalStateException("controlled fixture failure");
        }
      },
      new PluginAction() {
        {
          putPropertyValue(Property.NAME, "Terminate fixture host");
          setEnabled(true);
        }

        @Override
        public void execute() {
          System.err.println("controlled fixture requested abrupt JVM termination");
          System.err.flush();
          Runtime.getRuntime().halt(23);
        }
      }
    };
  }
}
"#,
        )
        .unwrap();
        let classes = folder.join("classes");
        fs::create_dir_all(&classes).unwrap();
        let output = Command::new(&config.javac)
            .arg("-encoding")
            .arg("UTF-8")
            .arg("-cp")
            .arg(&config.sweet_home_jar)
            .arg("-d")
            .arg(&classes)
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "fixture javac failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let archive = folder.join("LiveHomePlugin-1.0.sh3p");
        let file = fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        writer
            .start_file("demo/ApplicationPlugin.properties", options)
            .unwrap();
        writer
            .write_all(b"name=Live home plug-in\nclass=demo.LiveHomePlugin\ndescription=Controlled bridge fixture\nversion=1.0\nlicense=GPL\nprovider=Test\napplicationMinimumVersion=7.4\njavaMinimumVersion=1.8\n")
            .unwrap();
        writer
            .start_file("demo/ApplicationPlugin_fr.properties", options)
            .unwrap();
        writer.write_all(b"name=Module maison actif\n").unwrap();
        writer
            .start_file("demo/LiveHomeActions.properties", options)
            .unwrap();
        writer
            .write_all(b"MUTATE.NAME=Mutate live home\nMUTATE.SHORT_DESCRIPTION=Observe and mutate the live model\nMUTATE.MENU=Tools\nMUTATE.MNEMONIC=M\nMUTATE.TOOL_BAR=true\n")
            .unwrap();
        writer
            .start_file("demo/LiveHomeActions_fr.properties", options)
            .unwrap();
        writer
            .write_all(b"MUTATE.NAME=Modifier la maison\n")
            .unwrap();
        for entry in fs::read_dir(classes.join("demo")).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("LiveHomePlugin") && name.ends_with(".class") {
                writer.start_file(format!("demo/{name}"), options).unwrap();
                writer.write_all(&fs::read(entry.path()).unwrap()).unwrap();
            }
        }
        writer.finish().unwrap();
        archive
    }

    fn add_compiled_classes(writer: &mut zip::ZipWriter<fs::File>, classes: &Path, prefix: &str) {
        let options = SimpleFileOptions::default();
        for entry in fs::read_dir(classes.join(prefix)).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".class") {
                writer
                    .start_file(format!("{prefix}/{name}"), options)
                    .unwrap();
                writer.write_all(&fs::read(entry.path()).unwrap()).unwrap();
            }
        }
    }

    fn compile_swing_plugin(config: &JavaPluginHostConfig, folder: &Path) -> PathBuf {
        let source = folder.join("src/demo/SwingDialogPlugin.java");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            r#"package demo;

import com.eteks.sweethome3d.model.Home;
import com.eteks.sweethome3d.plugin.Plugin;
import com.eteks.sweethome3d.plugin.PluginAction;
import java.awt.Dialog;
import java.awt.EventQueue;
import java.awt.Frame;
import java.awt.Window;
import java.util.Locale;
import javax.swing.JDialog;
import javax.swing.JLabel;
import javax.swing.JOptionPane;
import javax.swing.SwingConstants;
import javax.swing.Timer;
import javax.swing.UIManager;
import javax.swing.undo.AbstractUndoableEdit;

public final class SwingDialogPlugin extends Plugin {
  public SwingDialogPlugin() {
  }

  @Override
  public void init() {
    getHome().setProperty("ui.init.edt", Boolean.toString(EventQueue.isDispatchThread()));
  }

  @Override
  public void destroy() {
    getHome().setProperty("ui.destroy.edt", Boolean.toString(EventQueue.isDispatchThread()));
  }

  @Override
  public PluginAction[] getActions() {
    return new PluginAction[] {
      new PluginAction("demo.SwingDialogActions", "CONFIGURE", getPluginClassLoader(), true) {
        @Override
        public void execute() {
          final Home home = getHome();
          final String oldValue = home.getProperty("ui.value");
          final Window owner = JOptionPane.getRootFrame();
          final JDialog dialog = new JDialog(
              owner instanceof Frame ? (Frame)owner : null,
              "Configuration du module",
              Dialog.ModalityType.APPLICATION_MODAL);
          dialog.setDefaultCloseOperation(JDialog.DISPOSE_ON_CLOSE);
          dialog.add(new JLabel("Configuration française", SwingConstants.CENTER));
          dialog.setSize(320, 120);
          dialog.setLocationRelativeTo(owner);
          Timer closeTimer = new Timer(250, event -> {
            final String newValue = "configured";
            home.setProperty("ui.value", newValue);
            home.setProperty("ui.action.edt", Boolean.toString(EventQueue.isDispatchThread()));
            home.setProperty("ui.owner", owner instanceof Frame
                ? ((Frame)owner).getTitle() : "none");
            home.setProperty("ui.modal", dialog.getModalityType().name());
            home.setProperty("ui.locale", Locale.getDefault().toString());
            home.setProperty("ui.lookAndFeel", UIManager.getLookAndFeel().getClass().getName());
            home.setProperty("ui.visible", Boolean.toString(dialog.isVisible()));
            getUndoableEditSupport().postEdit(new AbstractUndoableEdit() {
              @Override
              public void undo() {
                super.undo();
                home.setProperty("ui.value", oldValue);
              }

              @Override
              public void redo() {
                super.redo();
                home.setProperty("ui.value", newValue);
              }

              @Override
              public String getPresentationName() {
                return "Swing configuration";
              }
            });
            dialog.dispose();
            JDialog status = new JDialog(
                owner instanceof Frame ? (Frame)owner : null,
                "État du module",
                Dialog.ModalityType.MODELESS);
            status.add(new JLabel("Module configuré", SwingConstants.CENTER));
            status.setSize(240, 90);
            status.setLocationRelativeTo(owner);
            status.setVisible(true);
            home.setProperty("ui.lingering.visible", Boolean.toString(status.isVisible()));
          });
          closeTimer.setRepeats(false);
          closeTimer.start();
          dialog.setVisible(true);
        }
      }
    };
  }
}
"#,
        )
        .unwrap();
        let classes = folder.join("classes");
        fs::create_dir_all(&classes).unwrap();
        let output = Command::new(&config.javac)
            .arg("-encoding")
            .arg("UTF-8")
            .arg("-cp")
            .arg(&config.sweet_home_jar)
            .arg("-d")
            .arg(&classes)
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "Swing fixture javac failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let archive = folder.join("SwingDialogPlugin-1.0.sh3p");
        let file = fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        writer
            .start_file("demo/ApplicationPlugin.properties", options)
            .unwrap();
        writer
            .write_all(b"name=Swing dialog plug-in\nclass=demo.SwingDialogPlugin\ndescription=Controlled modal UI fixture\nversion=1.0\nlicense=GPL\nprovider=Test\napplicationMinimumVersion=7.4\njavaMinimumVersion=1.8\n")
            .unwrap();
        writer
            .start_file("demo/ApplicationPlugin_fr.properties", options)
            .unwrap();
        writer.write_all(b"name=Module dialogue Swing\n").unwrap();
        writer
            .start_file("demo/SwingDialogActions.properties", options)
            .unwrap();
        writer
            .write_all(b"CONFIGURE.NAME=Configure plug-in\nCONFIGURE.MENU=Tools\n")
            .unwrap();
        writer
            .start_file("demo/SwingDialogActions_fr.properties", options)
            .unwrap();
        writer
            .write_all(b"CONFIGURE.NAME=Configurer le module\n")
            .unwrap();
        add_compiled_classes(&mut writer, &classes, "demo");
        writer.finish().unwrap();
        archive
    }

    fn vcvars64() -> Option<PathBuf> {
        let program_files = std::env::var_os("ProgramFiles(x86)")?;
        [
            "2022\\BuildTools",
            "2022\\Community",
            "2022\\Professional",
            "2022\\Enterprise",
            "2019\\BuildTools",
        ]
        .into_iter()
        .map(|version| {
            PathBuf::from(&program_files)
                .join("Microsoft Visual Studio")
                .join(version)
                .join("VC/Auxiliary/Build/vcvars64.bat")
        })
        .find(|path| path.is_file())
    }

    fn compile_jni_plugin(
        config: &JavaPluginHostConfig,
        folder: &Path,
        vcvars: &Path,
    ) -> (PathBuf, String, Vec<u8>) {
        let java_source = folder.join("src/demo/NativeHomePlugin.java");
        fs::create_dir_all(java_source.parent().unwrap()).unwrap();
        fs::write(
            &java_source,
            r#"package demo;

import com.eteks.sweethome3d.model.Home;
import com.eteks.sweethome3d.plugin.Plugin;
import com.eteks.sweethome3d.plugin.PluginAction;
import javax.swing.undo.AbstractUndoableEdit;

public final class NativeHomePlugin extends Plugin {
  static {
    System.loadLibrary("sh3d_test_jni");
  }

  private static native String nativeValue();

  public NativeHomePlugin() {
  }

  @Override
  public void init() {
    getHome().setProperty("jni.lifecycle", "initialized:" + nativeValue());
  }

  @Override
  public void destroy() {
    getHome().setProperty("jni.lifecycle", "destroyed");
  }

  @Override
  public PluginAction[] getActions() {
    return new PluginAction[] {
      new PluginAction() {
        {
          putPropertyValue(Property.NAME, "Invoke verified JNI");
          setEnabled(true);
        }

        @Override
        public void execute() {
          final Home home = getHome();
          final String oldValue = home.getProperty("jni.value");
          final String newValue = nativeValue();
          home.setProperty("jni.value", newValue);
          getUndoableEditSupport().postEdit(new AbstractUndoableEdit() {
            @Override
            public void undo() {
              super.undo();
              home.setProperty("jni.value", oldValue);
            }

            @Override
            public void redo() {
              super.redo();
              home.setProperty("jni.value", newValue);
            }

            @Override
            public String getPresentationName() {
              return "Verified JNI mutation";
            }
          });
        }
      }
    };
  }
}
"#,
        )
        .unwrap();
        let classes = folder.join("classes");
        fs::create_dir_all(&classes).unwrap();
        let javac = Command::new(&config.javac)
            .arg("-encoding")
            .arg("UTF-8")
            .arg("-cp")
            .arg(&config.sweet_home_jar)
            .arg("-d")
            .arg(&classes)
            .arg(&java_source)
            .output()
            .unwrap();
        assert!(
            javac.status.success(),
            "JNI fixture javac failed: {}",
            String::from_utf8_lossy(&javac.stderr)
        );

        let c_source = folder.join("sh3d_test_jni.c");
        fs::write(
            &c_source,
            r#"#include <jni.h>

JNIEXPORT jstring JNICALL Java_demo_NativeHomePlugin_nativeValue(
    JNIEnv *environment, jclass plugin_class) {
  (void)plugin_class;
  return (*environment)->NewStringUTF(environment, "jni-ok");
}
"#,
        )
        .unwrap();
        let dll = folder.join("sh3d_test_jni.dll");
        let jdk = config
            .javac
            .parent()
            .and_then(Path::parent)
            .expect("JDK home");
        let compile_script = folder.join("compile-jni.cmd");
        fs::write(
            &compile_script,
            format!(
            "@echo off\r\ncall \"{}\" >nul\r\nif errorlevel 1 exit /b %errorlevel%\r\ncl.exe /nologo /LD /I\"{}\" /I\"{}\" /Fo:\"{}\" \"{}\" /link /OUT:\"{}\"\r\n",
            vcvars.display(),
            jdk.join("include").display(),
            jdk.join("include/win32").display(),
            folder.join("sh3d_test_jni.obj").display(),
            c_source.display(),
            dll.display()
            ),
        )
        .unwrap();
        let compiler =
            Command::new(std::env::var_os("ComSpec").unwrap_or_else(|| OsString::from("cmd.exe")))
                .arg("/d")
                .arg("/c")
                .arg(&compile_script)
                .current_dir(folder)
                .output()
                .unwrap();
        assert!(
            compiler.status.success(),
            "JNI fixture C compilation failed:\n{}\n{}",
            String::from_utf8_lossy(&compiler.stdout),
            String::from_utf8_lossy(&compiler.stderr)
        );
        let dll_bytes = fs::read(&dll).unwrap();
        let native_entry = "native/windows-x86_64/sh3d_test_jni.dll".to_owned();
        let archive = folder.join("NativeHomePlugin-1.0.sh3p");
        let file = fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        writer
            .start_file("demo/ApplicationPlugin.properties", options)
            .unwrap();
        writer
            .write_all(b"name=Native home plug-in\nclass=demo.NativeHomePlugin\ndescription=Controlled JNI fixture\nversion=1.0\nlicense=GPL\nprovider=Test\napplicationMinimumVersion=7.4\njavaMinimumVersion=1.8\n")
            .unwrap();
        add_compiled_classes(&mut writer, &classes, "demo");
        writer.start_file(&native_entry, options).unwrap();
        writer.write_all(&dll_bytes).unwrap();
        writer.finish().unwrap();
        (archive, native_entry, dll_bytes)
    }

    #[test]
    fn native_library_approval_rejects_traversal_and_digest_mismatch() {
        let root = workspace_root()
            .join("rust/target/sh3d-java-plugin-native-approval-tests")
            .join(format!("{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let archive = root.join("fixture.sh3p");
        let file = fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file("native/example.dll", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"controlled bytes").unwrap();
        writer.finish().unwrap();

        let traversal = JavaPluginCapabilities {
            native_libraries: vec![
                JavaNativeLibraryApproval::new("../example.dll", &"00".repeat(32)).unwrap(),
            ],
            ..JavaPluginCapabilities::default()
        };
        assert!(matches!(
            ControlledJavaPlugin::approve_with_capabilities(&archive, traversal),
            Err(JavaExecutionError::UnsafeNativeEntry(_))
        ));
        let mismatch = JavaPluginCapabilities {
            native_libraries: vec![
                JavaNativeLibraryApproval::new("native/example.dll", &"00".repeat(32)).unwrap(),
            ],
            ..JavaPluginCapabilities::default()
        };
        assert!(matches!(
            ControlledJavaPlugin::approve_with_capabilities(&archive, mismatch),
            Err(JavaExecutionError::NativeDigestMismatch { .. })
        ));
        let pinned = JavaPluginCapabilities {
            native_libraries: vec![
                JavaNativeLibraryApproval::new(
                    "native/example.dll",
                    &encode_sha256(&sha256(b"controlled bytes")),
                )
                .unwrap(),
            ],
            ..JavaPluginCapabilities::default()
        };
        let controlled = ControlledJavaPlugin::approve_with_capabilities(&archive, pinned).unwrap();
        let limits = JavaBridgeLimits {
            max_native_bytes: 4,
            ..JavaBridgeLimits::default()
        };
        let config = JavaPluginHostConfig {
            java: PathBuf::new(),
            javac: PathBuf::new(),
            sweet_home_jar: PathBuf::new(),
            cache_dir: root.join("cache"),
            limits,
        };
        assert!(matches!(
            prepare_deployment(&config, &controlled, "native-size-limit"),
            Err(JavaExecutionError::NativeLibraryLimit { .. })
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn controlled_archive_digest_is_rechecked_before_deployment() {
        let root = workspace_root()
            .join("rust/target/sh3d-java-plugin-archive-pin-tests")
            .join(format!("{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let archive = root.join("fixture.sh3p");
        let file = fs::File::create(&archive).unwrap();
        zip::ZipWriter::new(file).finish().unwrap();
        let controlled = ControlledJavaPlugin::approve(&archive).unwrap();
        OpenOptions::new()
            .append(true)
            .open(&archive)
            .unwrap()
            .write_all(b"changed after approval")
            .unwrap();
        let config = JavaPluginHostConfig {
            java: PathBuf::new(),
            javac: PathBuf::new(),
            sweet_home_jar: PathBuf::new(),
            cache_dir: root.join("cache"),
            limits: JavaBridgeLimits::default(),
        };
        assert!(matches!(
            prepare_deployment(&config, &controlled, "digest-recheck"),
            Err(JavaExecutionError::ArchiveChanged(_))
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trusted_digest_pinned_jni_plugin_loads_and_mutates_with_undo() {
        let root = workspace_root();
        let mut config = JavaPluginHostConfig::bundled(&root);
        let Some(vcvars) = vcvars64() else {
            return;
        };
        if !java_tools_available(&config) {
            return;
        }
        let test_root = root
            .join("rust/target/sh3d-java-plugin-jni-tests")
            .join(format!("{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_root);
        fs::create_dir_all(&test_root).unwrap();
        config.cache_dir = test_root.join("host-cache");
        let (archive, native_entry, dll) =
            compile_jni_plugin(&config, &test_root.join("fixture"), &vcvars);
        let approval =
            JavaNativeLibraryApproval::new(native_entry, &encode_sha256(&sha256(&dll))).unwrap();
        let controlled = ControlledJavaPlugin::approve_with_capabilities(
            &archive,
            JavaPluginCapabilities {
                native_libraries: vec![approval],
                ..JavaPluginCapabilities::default()
            },
        )
        .unwrap();
        let mut home = Home::default();
        let (mut session, started) = JavaPluginSession::launch(
            &config,
            &controlled,
            "en_US",
            &JavaPreferences::default(),
            &mut home,
        )
        .unwrap();
        assert!(started.remote_error.is_none(), "{:?}", started.remote_error);
        assert_eq!(
            home.properties.get("jni.lifecycle").map(String::as_str),
            Some("initialized:jni-ok")
        );
        let extracted = session
            .deployment
            .root
            .join("native/native/windows-x86_64/sh3d_test_jni.dll");
        assert!(extracted.is_file());
        assert_eq!(sha256(&fs::read(&extracted).unwrap()), sha256(&dll));

        let invoked = session
            .invoke(started.plugins[0].actions[0].handle, &mut home)
            .unwrap();
        assert!(invoked.remote_error.is_none(), "{:?}", invoked.remote_error);
        assert_eq!(
            home.properties.get("jni.value").map(String::as_str),
            Some("jni-ok")
        );
        assert!(invoked.undo.can_undo);
        let undone = session.undo(&mut home).unwrap();
        assert!(undone.remote_error.is_none());
        assert!(!home.properties.contains_key("jni.value"));

        let deployment_root = session.deployment.root.clone();
        let closed = session.close(&mut home).unwrap();
        assert!(closed.remote_error.is_none());
        assert_eq!(
            home.properties.get("jni.lifecycle").map(String::as_str),
            Some("destroyed")
        );
        assert!(!deployment_root.exists());
        let _ = fs::remove_dir_all(&test_root);
    }

    #[test]
    fn trusted_swing_plugin_runs_modal_action_on_edt_and_closes_windows() {
        let root = workspace_root();
        let mut config = JavaPluginHostConfig::bundled(&root);
        if !java_tools_available(&config) {
            return;
        }
        let test_root = root
            .join("rust/target/sh3d-java-plugin-ui-tests")
            .join(format!("{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_root);
        fs::create_dir_all(&test_root).unwrap();
        config.cache_dir = test_root.join("host-cache");
        let archive = compile_swing_plugin(&config, &test_root.join("fixture"));
        let controlled = ControlledJavaPlugin::approve_with_capabilities(
            &archive,
            JavaPluginCapabilities::trusted_desktop("Rust Sweet Home 3D"),
        )
        .unwrap();
        let mut home = Home::default();
        let mut preferences = JavaPreferences::default();
        preferences
            .values
            .insert("language".to_owned(), "fr".to_owned());
        let (mut session, started) =
            JavaPluginSession::launch(&config, &controlled, "fr_FR", &preferences, &mut home)
                .unwrap();
        assert!(started.remote_error.is_none(), "{:?}", started.remote_error);
        assert!(started.desktop.enabled);
        assert!(started.desktop.command_ran_on_edt);
        assert_eq!(started.desktop.locale.as_deref(), Some("fr_FR"));
        assert_eq!(
            started.desktop.owner_title.as_deref(),
            Some("Rust Sweet Home 3D")
        );
        assert!(
            started
                .desktop
                .look_and_feel
                .as_deref()
                .is_some_and(|name| name.contains("WindowsLookAndFeel"))
        );
        assert!(started.desktop.displayable_windows >= 1);
        assert_eq!(
            home.properties.get("ui.init.edt").map(String::as_str),
            Some("true")
        );
        assert_eq!(started.plugins[0].name, "Module dialogue Swing");
        assert_eq!(
            started.plugins[0].actions[0].name.as_deref(),
            Some("Configurer le module")
        );

        let invoked = session
            .invoke(started.plugins[0].actions[0].handle, &mut home)
            .unwrap();
        assert!(invoked.remote_error.is_none(), "{:?}", invoked.remote_error);
        assert!(invoked.desktop.command_ran_on_edt);
        assert!(invoked.desktop.visible_windows >= 1);
        assert!(
            invoked
                .events
                .iter()
                .any(|event| matches!(&event.kind, JavaBridgeEventKind::DesktopStateChanged))
        );
        assert_eq!(
            home.properties.get("ui.value").map(String::as_str),
            Some("configured")
        );
        assert_eq!(
            home.properties.get("ui.action.edt").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            home.properties.get("ui.owner").map(String::as_str),
            Some("Rust Sweet Home 3D")
        );
        assert_eq!(
            home.properties.get("ui.modal").map(String::as_str),
            Some("APPLICATION_MODAL")
        );
        assert_eq!(
            home.properties.get("ui.locale").map(String::as_str),
            Some("fr_FR")
        );
        assert!(
            home.properties
                .get("ui.lookAndFeel")
                .is_some_and(|name| name.contains("WindowsLookAndFeel"))
        );
        assert_eq!(
            home.properties.get("ui.visible").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            home.properties
                .get("ui.lingering.visible")
                .map(String::as_str),
            Some("true")
        );
        assert!(invoked.undo.can_undo);
        let undone = session.undo(&mut home).unwrap();
        assert!(undone.remote_error.is_none());
        assert!(!home.properties.contains_key("ui.value"));

        let deployment_root = session.deployment.root.clone();
        let closed = session.close(&mut home).unwrap();
        assert!(closed.remote_error.is_none(), "{:?}", closed.remote_error);
        assert!(closed.desktop.command_ran_on_edt);
        assert_eq!(closed.desktop.visible_windows, 0);
        assert_eq!(closed.desktop.displayable_windows, 0);
        assert_eq!(
            home.properties.get("ui.destroy.edt").map(String::as_str),
            Some("true")
        );
        assert!(!deployment_root.exists());
        let _ = fs::remove_dir_all(&test_root);
    }

    #[test]
    fn builtin_help_reuses_and_hides_the_native_swing_frame() {
        let root = workspace_root();
        let mut config = JavaPluginHostConfig::bundled(&root);
        if !java_tools_available(&config) {
            return;
        }
        let test_root = root
            .join("rust/target/sh3d-java-help-ui-tests")
            .join(format!("{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_root);
        fs::create_dir_all(&test_root).unwrap();
        config.cache_dir = test_root.join("host-cache");
        let mut home = Home::default();
        let mut preferences = JavaPreferences::default();
        preferences
            .values
            .insert("language".to_owned(), "en".to_owned());
        let (mut session, started) =
            JavaPluginSession::launch_builtin_help(&config, "en_US", &preferences, &mut home)
                .unwrap();
        assert!(started.remote_error.is_none(), "{:?}", started.remote_error);
        assert!(started.desktop.enabled);
        assert!(started.plugins.is_empty());

        let shown = session.show_help(&mut home).unwrap();
        assert!(shown.remote_error.is_none(), "{:?}", shown.remote_error);
        assert!(shown.desktop.command_ran_on_edt);
        assert!(shown.desktop.visible_windows >= 1);
        let displayable_windows = shown.desktop.displayable_windows;

        let hidden = session.hide_help(&mut home).unwrap();
        assert!(hidden.remote_error.is_none(), "{:?}", hidden.remote_error);
        assert_eq!(hidden.desktop.visible_windows, 0);
        assert_eq!(hidden.desktop.displayable_windows, displayable_windows);

        let shown_again = session.show_help(&mut home).unwrap();
        assert!(
            shown_again.remote_error.is_none(),
            "{:?}",
            shown_again.remote_error
        );
        assert!(shown_again.desktop.visible_windows >= 1);
        assert_eq!(shown_again.desktop.displayable_windows, displayable_windows);

        let closed = session.close(&mut home).unwrap();
        assert!(closed.remote_error.is_none(), "{:?}", closed.remote_error);
        assert_eq!(closed.desktop.visible_windows, 0);
        assert_eq!(closed.desktop.displayable_windows, 0);
        let _ = fs::remove_dir_all(&test_root);
    }

    #[test]
    fn controlled_language_archive_supplies_native_help_html_css_and_image() {
        let root = workspace_root();
        let mut config = JavaPluginHostConfig::bundled(&root);
        if !java_tools_available(&config) {
            return;
        }
        let test_root = root
            .join("rust/target/sh3d-java-help-resource-tests")
            .join(format!("{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_root);
        fs::create_dir_all(&test_root).unwrap();
        config.cache_dir = test_root.join("host-cache");
        let archive = test_root.join("controlled-language.sh3l");
        let file = fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        for (path, bytes) in [
            (
                "com/eteks/sweethome3d/viewcontroller/package_fr.properties",
                b"HelpController.helpIndex=resources/help/fr-plugin/index.html\n".as_slice(),
            ),
            (
                "com/eteks/sweethome3d/viewcontroller/resources/help/fr-plugin/index.html",
                b"<meta charset='UTF-8'><title>Aide controlee</title>\
                  <link rel='stylesheet' href='help.css'>\
                  <img src='pixel.gif' width='1' height='1'>"
                    .as_slice(),
            ),
            (
                "com/eteks/sweethome3d/viewcontroller/resources/help/fr-plugin/help.css",
                b"body { color: #123456; }".as_slice(),
            ),
            (
                "com/eteks/sweethome3d/viewcontroller/resources/help/fr-plugin/pixel.gif",
                b"GIF89a".as_slice(),
            ),
        ] {
            writer.start_file(path, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        let controlled = ControlledJavaPlugin::approve_with_capabilities(
            &archive,
            JavaPluginCapabilities::trusted_desktop("Rust Sweet Home 3D"),
        )
        .unwrap();
        let mut home = Home::default();
        let mut preferences = JavaPreferences::default();
        preferences
            .values
            .insert("language".to_owned(), "fr".to_owned());
        let (mut session, started) =
            JavaPluginSession::launch(&config, &controlled, "fr_FR", &preferences, &mut home)
                .unwrap();
        assert!(started.remote_error.is_none(), "{:?}", started.remote_error);
        let shown = session.show_help(&mut home).unwrap();
        assert!(shown.remote_error.is_none(), "{:?}", shown.remote_error);
        assert!(shown.desktop.visible_windows >= 1);
        let closed = session.close(&mut home).unwrap();
        assert!(closed.remote_error.is_none(), "{:?}", closed.remote_error);
        assert_eq!(closed.desktop.visible_windows, 0);
        let _ = fs::remove_dir_all(&test_root);
    }

    #[test]
    fn original_bytecode_plugin_runs_against_live_home_and_java_undo() {
        let root = workspace_root();
        let mut config = JavaPluginHostConfig::bundled(&root);
        if !java_tools_available(&config) {
            return;
        }
        let test_root = root
            .join("rust/target/sh3d-java-plugin-host-tests")
            .join(format!("{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_root);
        fs::create_dir_all(&test_root).unwrap();
        config.cache_dir = test_root.join("host-cache");
        let archive = compile_live_plugin(&config, &test_root.join("fixture"));
        let inspection =
            inspect_plugin_archive(&archive, "fr_FR", PluginLimits::default()).unwrap();
        assert!(inspection.plugins[0].java_reference_loadable());
        let controlled = ControlledJavaPlugin::approve(&archive).unwrap();

        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("rust-chair", "Chair", 40.0, 40.0, 80.0);
        piece.set_custom_property("bridge.flag", Some("from-rust".into()));
        home.furniture.push(piece);
        home.set_selected_items(vec![ObjectId::explicit("rust-chair")]);
        let preferences = JavaPreferences {
            values: BTreeMap::from([
                ("language".to_owned(), "fr".to_owned()),
                ("unit".to_owned(), "CENTIMETER".to_owned()),
                ("magnetismEnabled".to_owned(), "true".to_owned()),
                ("rulersVisible".to_owned(), "true".to_owned()),
                ("gridVisible".to_owned(), "true".to_owned()),
                ("newWallHeight".to_owned(), "250".to_owned()),
            ]),
        };
        let (mut session, started) =
            JavaPluginSession::launch(&config, &controlled, "fr_FR", &preferences, &mut home)
                .unwrap();
        assert!(started.remote_error.is_none(), "{:?}", started.remote_error);
        assert_eq!(
            home.properties.get("bridge.lifecycle").map(String::as_str),
            Some("initialized")
        );
        assert_eq!(started.plugins.len(), 1);
        assert_eq!(started.plugins[0].name, "Module maison actif");
        assert_eq!(
            started.plugins[0].actions[0].name.as_deref(),
            Some("Modifier la maison")
        );
        assert!(started.plugins[0].actions[0].toolbar);
        assert!(started.plugins[0].diagnostic.is_none());
        let action = started.plugins[0].actions[0].handle;

        let invoked = session.invoke(action, &mut home).unwrap();
        assert!(invoked.remote_error.is_none(), "{:?}", invoked.remote_error);
        assert_eq!(
            home.properties.get("bridge.observed").map(String::as_str),
            Some("rust-chair|from-rust|CENTIMETER|true|true")
        );
        assert!(invoked.undo.can_undo);
        for _ in 0..50 {
            if session
                .captured_stdout()
                .contains("controlled plug-in stdout")
            {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            session
                .captured_stdout()
                .contains("controlled plug-in stdout")
        );
        assert!(invoked.events.iter().any(|event| matches!(
            &event.kind,
            JavaBridgeEventKind::HomeProperty { name, new_value, .. }
            if name == "bridge.observed" && new_value.is_some()
        )));

        let undone = session.undo(&mut home).unwrap();
        assert!(undone.remote_error.is_none());
        assert!(!home.properties.contains_key("bridge.observed"));
        assert!(undone.undo.can_redo);
        let redone = session.redo(&mut home).unwrap();
        assert!(redone.remote_error.is_none());
        assert_eq!(
            home.properties.get("bridge.observed").map(String::as_str),
            Some("rust-chair|from-rust|CENTIMETER|true|true")
        );

        let mutation = session
            .mutate(
                &JavaHomeMutation::ObjectProperty {
                    object_id: "rust-chair".to_owned(),
                    name: "bridge.flag".to_owned(),
                    value: Some("updated-from-rust".to_owned()),
                },
                &mut home,
            )
            .unwrap();
        assert!(mutation.remote_error.is_none());
        let invoked_again = session.invoke(action, &mut home).unwrap();
        assert!(invoked_again.remote_error.is_none());
        assert_eq!(
            home.properties.get("bridge.observed").map(String::as_str),
            Some("rust-chair|updated-from-rust|CENTIMETER|true|true")
        );

        let failure = session
            .invoke(started.plugins[0].actions[1].handle, &mut home)
            .unwrap();
        assert!(matches!(
            failure.remote_error,
            Some(JavaRemoteError {
                class_name: Some(ref class_name),
                message: Some(ref message),
                ..
            }) if class_name == "java.lang.IllegalStateException"
                && message == "controlled fixture failure"
        ));
        assert!(session.poll(&mut home).unwrap().remote_error.is_none());

        let closed = session.close(&mut home).unwrap();
        assert!(closed.remote_error.is_none());
        assert_eq!(
            home.properties.get("bridge.lifecycle").map(String::as_str),
            Some("destroyed")
        );
        assert_eq!(
            home.furniture[0].id,
            ObjectId::explicit("rust-chair"),
            "stable object identity must survive Java round trips"
        );
        let _ = fs::remove_dir_all(&test_root);
    }

    #[test]
    fn abrupt_trusted_jvm_exit_reports_bounded_process_diagnostics() {
        let root = workspace_root();
        let mut config = JavaPluginHostConfig::bundled(&root);
        if !java_tools_available(&config) {
            return;
        }
        let test_root = root
            .join("rust/target/sh3d-java-plugin-crash-tests")
            .join(format!("{}", std::process::id()));
        let _ = fs::remove_dir_all(&test_root);
        fs::create_dir_all(&test_root).unwrap();
        config.cache_dir = test_root.join("host-cache");
        let archive = compile_live_plugin(&config, &test_root.join("fixture"));
        let controlled = ControlledJavaPlugin::approve(&archive).unwrap();
        let mut home = Home::default();
        home.furniture.push(HomePieceOfFurniture::new(
            "rust-chair",
            "Chair",
            40.0,
            40.0,
            80.0,
        ));
        let (mut session, started) = JavaPluginSession::launch(
            &config,
            &controlled,
            "en_US",
            &JavaPreferences::default(),
            &mut home,
        )
        .unwrap();
        let deployment_root = session.deployment.root.clone();
        let error = session
            .invoke(started.plugins[0].actions[2].handle, &mut home)
            .unwrap_err();
        assert!(matches!(
            error,
            JavaExecutionError::HostExited(ref diagnostics)
                if diagnostics.contains("exit code: 23")
                    && diagnostics.contains("controlled fixture requested abrupt JVM termination")
                    && diagnostics.contains("stderr:")
        ));
        drop(session);
        assert!(!deployment_root.exists());
        let _ = fs::remove_dir_all(&test_root);
    }
}
