//! Starts and supervises a local image-to-3D model server.
//!
//! The Furniture Workshop only accepts real inference, which means the user has
//! to have a model server running. Making them start it by hand in a terminal
//! is a poor experience, so this module launches a user-configured command and
//! watches it until the workshop can actually reach it.
//!
//! Nothing is bundled or downloaded: the command is whatever the user points at
//! (for example a `trellis2-server` binary or a shell script). The process is
//! owned by the app, its output is captured for diagnosis, and it is stopped
//! when the user asks or when the workshop shuts down.

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Lines of server output retained for the log panel.
pub const MAX_LOG_LINES: usize = 200;

/// How long to wait for a launched server to become reachable.
pub const DEFAULT_READY_TIMEOUT: Duration = Duration::from_secs(600);

/// How the launch is configured for one backend.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerLaunchSettings {
    /// Executable or script to run. Empty means "not configured".
    pub program: String,
    /// Arguments, split on whitespace with `"quoted values"` kept together.
    pub arguments: String,
    /// Optional working directory; defaults to the program's own folder.
    pub working_directory: String,
}

impl ServerLaunchSettings {
    #[must_use]
    pub fn is_configured(&self) -> bool {
        !self.program.trim().is_empty()
    }

    /// Splits the argument string, honoring double quotes.
    #[must_use]
    pub fn split_arguments(&self) -> Vec<String> {
        let mut arguments = Vec::new();
        let mut current = String::new();
        let mut quoted = false;
        for character in self.arguments.chars() {
            match character {
                '"' => quoted = !quoted,
                character if character.is_whitespace() && !quoted => {
                    if !current.is_empty() {
                        arguments.push(std::mem::take(&mut current));
                    }
                }
                character => current.push(character),
            }
        }
        if !current.is_empty() {
            arguments.push(current);
        }
        arguments
    }

    /// Resolves the directory the process should start in.
    #[must_use]
    pub fn resolved_working_directory(&self) -> Option<PathBuf> {
        let explicit = self.working_directory.trim();
        if !explicit.is_empty() {
            return Some(PathBuf::from(explicit));
        }
        Path::new(self.program.trim())
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
    }
}

/// What the supervised server is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerState {
    /// The process is running but not answering yet.
    Starting,
    /// The process is running and the workshop reached it.
    Ready(String),
    /// The process could not be started, or never became reachable.
    Failed(String),
    /// The process ended on its own.
    Exited(String),
}

impl ServerState {
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Starting)
    }

    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Starting => "Starting local inference…".to_owned(),
            Self::Ready(detail) => format!("Inference is healthy and ready ({detail})."),
            Self::Failed(reason) => format!("Model server failed: {reason}"),
            Self::Exited(reason) => format!("Model server stopped: {reason}"),
        }
    }
}

/// A launched server process, supervised on a background thread.
pub struct ManagedServer {
    child: Arc<Mutex<Option<Child>>>,
    state: Arc<Mutex<ServerState>>,
    log: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    started: Instant,
}

impl std::fmt::Debug for ManagedServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ManagedServer")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl ManagedServer {
    /// Spawns the configured command and waits for `is_ready` to succeed.
    ///
    /// `is_ready` runs on the supervisor thread and reports the backend's own
    /// readiness description, so "running" always means the workshop could
    /// really talk to it, not merely that a process exists.
    pub fn start(
        settings: &ServerLaunchSettings,
        ready_timeout: Duration,
        is_ready: impl Fn() -> Result<String, String> + Send + 'static,
    ) -> Result<Self, String> {
        Self::start_with_environment(settings, &[], ready_timeout, is_ready)
    }

    /// Spawns the configured command with the app-managed runtime environment.
    pub fn start_with_environment(
        settings: &ServerLaunchSettings,
        environment: &[(OsString, OsString)],
        ready_timeout: Duration,
        is_ready: impl Fn() -> Result<String, String> + Send + 'static,
    ) -> Result<Self, String> {
        if !settings.is_configured() {
            return Err("choose the model server program first".to_owned());
        }
        let program = settings.program.trim().to_owned();
        let mut command = Command::new(&program);
        command
            .args(settings.split_arguments())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.envs(environment.iter().cloned());
        if let Some(directory) = settings.resolved_working_directory() {
            command.current_dir(directory);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("can't start {program:?}: {error}"))?;

        let log = Arc::new(Mutex::new(Vec::new()));
        // The pipes must be drained or the child blocks once they fill.
        if let Some(stdout) = child.stdout.take() {
            pipe_to_log(stdout, Arc::clone(&log), "out");
        }
        if let Some(stderr) = child.stderr.take() {
            pipe_to_log(stderr, Arc::clone(&log), "err");
        }

        let child = Arc::new(Mutex::new(Some(child)));
        let state = Arc::new(Mutex::new(ServerState::Starting));
        let stop = Arc::new(AtomicBool::new(false));
        let supervisor = Supervisor {
            child: Arc::clone(&child),
            state: Arc::clone(&state),
            log: Arc::clone(&log),
            stop: Arc::clone(&stop),
            ready_timeout,
        };
        thread::Builder::new()
            .name("sh3d-workshop-server".to_owned())
            .spawn(move || supervisor.run(is_ready))
            .map_err(|error| format!("can't supervise the model server: {error}"))?;

        Ok(Self {
            child,
            state,
            log,
            stop,
            started: Instant::now(),
        })
    }

    #[must_use]
    pub fn state(&self) -> ServerState {
        self.state.lock().map_or_else(
            |_| ServerState::Failed("the supervisor panicked".to_owned()),
            |state| state.clone(),
        )
    }

    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    #[must_use]
    pub fn log_lines(&self) -> Vec<String> {
        self.log.lock().map(|log| log.clone()).unwrap_or_default()
    }

    #[must_use]
    pub fn status_message(&self) -> String {
        let state = self.state();
        if !matches!(state, ServerState::Starting) {
            return state.message();
        }

        let log = self.log_lines();
        let recent = log
            .iter()
            .rev()
            .take(30)
            .map(|line| line.to_ascii_lowercase())
            .collect::<Vec<_>>();
        if recent.iter().any(|line| line.contains("loading the model")) {
            "Loading Hunyuan3D weights onto the GPU…".to_owned()
        } else if recent.iter().any(|line| {
            line.contains("application startup complete") || line.contains("uvicorn running")
        }) {
            "Inference API started. Running the health check…".to_owned()
        } else if self.elapsed() < Duration::from_secs(3) {
            "Launching the local Python inference process…".to_owned()
        } else {
            "Initializing CUDA and loading the inference libraries…".to_owned()
        }
    }

    /// Stops the process and the supervisor.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(mut guard) = self.child.lock()
            && let Some(child) = guard.as_mut()
        {
            let _ = child.kill();
            let _ = child.wait();
            *guard = None;
        }
    }
}

impl Drop for ManagedServer {
    fn drop(&mut self) {
        // A server the app started must not outlive it.
        self.stop();
    }
}

struct Supervisor {
    child: Arc<Mutex<Option<Child>>>,
    state: Arc<Mutex<ServerState>>,
    log: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    ready_timeout: Duration,
}

impl Supervisor {
    fn run(self, is_ready: impl Fn() -> Result<String, String>) {
        let deadline = Instant::now() + self.ready_timeout;
        let mut last_error = "it hasn't answered yet".to_owned();
        loop {
            if self.stop.load(Ordering::Acquire) {
                return;
            }
            // A process that exits during start-up will never be reachable, so
            // report its exit rather than waiting out the whole timeout.
            if let Some(status) = self.exit_status() {
                self.set(ServerState::Exited(format!(
                    "the process exited with {status}. {}",
                    tail_hint(&self.log)
                )));
                return;
            }
            if Instant::now() >= deadline {
                self.set(ServerState::Failed(format!(
                    "it didn't answer within {} s. Last error: {last_error}",
                    self.ready_timeout.as_secs()
                )));
                return;
            }
            match is_ready() {
                Ok(detail) => {
                    append_log(&self.log, format!("[workshop] server is ready: {detail}"));
                    self.set(ServerState::Ready(detail));
                    self.watch_until_stopped();
                    return;
                }
                Err(error) => last_error = error,
            }
            thread::sleep(Duration::from_millis(500));
        }
    }

    /// Keeps reporting the process's own exit once it is up.
    fn watch_until_stopped(&self) {
        while !self.stop.load(Ordering::Acquire) {
            if let Some(status) = self.exit_status() {
                self.set(ServerState::Exited(format!(
                    "the process exited with {status}. {}",
                    tail_hint(&self.log)
                )));
                return;
            }
            thread::sleep(Duration::from_millis(750));
        }
    }

    fn exit_status(&self) -> Option<String> {
        let mut guard = self.child.lock().ok()?;
        let child = guard.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => Some(
                status
                    .code()
                    .map_or_else(|| "no exit code".to_owned(), |code| format!("code {code}")),
            ),
            _ => None,
        }
    }

    fn set(&self, state: ServerState) {
        if let Ok(mut guard) = self.state.lock() {
            *guard = state;
        }
    }
}

/// Streams a child pipe into the bounded log on its own thread.
fn pipe_to_log<R>(stream: R, log: Arc<Mutex<Vec<String>>>, label: &str)
where
    R: std::io::Read + Send + 'static,
{
    thread::Builder::new()
        .name(format!("sh3d-workshop-server-{label}"))
        .spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                append_log(&log, line);
            }
        })
        .ok();
}

fn append_log(log: &Arc<Mutex<Vec<String>>>, line: String) {
    if let Ok(mut log) = log.lock() {
        if log.len() >= MAX_LOG_LINES {
            log.remove(0);
        }
        log.push(line);
    }
}

/// Points at the captured output when a server dies without explanation.
fn tail_hint(log: &Arc<Mutex<Vec<String>>>) -> String {
    log.lock()
        .ok()
        .and_then(|log| log.last().cloned())
        .map_or_else(
            || "It produced no output.".to_owned(),
            |line| format!("Last output: {line}"),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command that exists on every supported platform.
    fn shell(script: &str) -> ServerLaunchSettings {
        if cfg!(windows) {
            ServerLaunchSettings {
                program: "cmd".to_owned(),
                arguments: format!("/c {script}"),
                working_directory: String::new(),
            }
        } else {
            ServerLaunchSettings {
                program: "sh".to_owned(),
                arguments: format!("-c \"{script}\""),
                working_directory: String::new(),
            }
        }
    }

    fn wait_for(server: &ManagedServer, accept: impl Fn(&ServerState) -> bool) -> ServerState {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let state = server.state();
            if accept(&state) || Instant::now() > deadline {
                return state;
            }
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn wait_for_log(server: &ManagedServer, expected: &str) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let log = server.log_lines();
            if log.iter().any(|line| line.contains(expected)) || Instant::now() > deadline {
                return log;
            }
            thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn arguments_split_on_whitespace_and_respect_quotes() {
        let settings = ServerLaunchSettings {
            program: "server".to_owned(),
            arguments: "-lib \"C:\\Program Files\\lib.so\" -port 8742".to_owned(),
            working_directory: String::new(),
        };
        assert_eq!(
            settings.split_arguments(),
            vec!["-lib", "C:\\Program Files\\lib.so", "-port", "8742"]
        );
    }

    #[test]
    fn the_working_directory_defaults_to_the_program_folder() {
        let mut settings = ServerLaunchSettings {
            program: "/opt/trellis/trellis2-server".to_owned(),
            ..ServerLaunchSettings::default()
        };
        assert_eq!(
            settings.resolved_working_directory(),
            Some(PathBuf::from("/opt/trellis"))
        );

        settings.working_directory = "/var/models".to_owned();
        assert_eq!(
            settings.resolved_working_directory(),
            Some(PathBuf::from("/var/models"))
        );
    }

    #[test]
    fn an_unconfigured_launch_is_refused_before_spawning() {
        let error = ManagedServer::start(
            &ServerLaunchSettings::default(),
            Duration::from_secs(1),
            || Ok("ready".to_owned()),
        )
        .expect_err("nothing to run");
        assert!(error.contains("choose the model server program"));
    }

    #[test]
    fn a_missing_program_reports_why_it_could_not_start() {
        let settings = ServerLaunchSettings {
            program: "sh3d-no-such-server-binary".to_owned(),
            ..ServerLaunchSettings::default()
        };
        let error =
            ManagedServer::start(&settings, Duration::from_secs(1), || Ok("ready".to_owned()))
                .expect_err("no such program");
        assert!(error.contains("can't start"), "{error}");
    }

    #[test]
    fn a_server_that_answers_becomes_ready_and_captures_its_output() {
        let server = ManagedServer::start(
            // Sleep long enough that the process is still alive when probed.
            &shell("echo listening on 8742 && ping -n 20 127.0.0.1 > nul"),
            Duration::from_secs(10),
            || Ok("stub-free readiness".to_owned()),
        )
        .expect("spawns");

        let state = wait_for(&server, ServerState::is_ready);
        assert!(state.is_ready(), "unexpected state {state:?}");
        assert!(state.message().contains("healthy"));

        let log = wait_for_log(&server, "listening on 8742");
        assert!(
            log.iter().any(|line| line.contains("listening on 8742")),
            "server output must be captured: {log:?}"
        );

        server.stop();
    }

    #[test]
    fn a_process_that_exits_during_start_up_is_reported_immediately() {
        let started = Instant::now();
        let server = ManagedServer::start(
            &shell("echo fatal: no GPU found && exit 3"),
            // The timeout is long, so finishing quickly proves the exit was
            // detected rather than waited out.
            Duration::from_secs(60),
            || Err("connection refused".to_owned()),
        )
        .expect("spawns");

        let state = wait_for(&server, |state| matches!(state, ServerState::Exited(_)));
        assert!(
            matches!(&state, ServerState::Exited(reason) if reason.contains("code 3")),
            "unexpected state {state:?}"
        );
        assert!(state.message().contains("fatal: no GPU found"));
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_server_that_never_answers_times_out() {
        let server = ManagedServer::start(
            &shell("ping -n 20 127.0.0.1 > nul"),
            Duration::from_millis(300),
            || Err("connection refused".to_owned()),
        )
        .expect("spawns");

        let state = wait_for(&server, |state| matches!(state, ServerState::Failed(_)));
        assert!(
            matches!(&state, ServerState::Failed(reason) if reason.contains("connection refused")),
            "unexpected state {state:?}"
        );
        server.stop();
    }

    #[test]
    fn stopping_terminates_the_process() {
        let server = ManagedServer::start(
            &shell("ping -n 60 127.0.0.1 > nul"),
            Duration::from_secs(10),
            || Ok("ready".to_owned()),
        )
        .expect("spawns");
        wait_for(&server, ServerState::is_ready);

        server.stop();
        // Once stopped the child handle is released, so no exit is reported.
        assert!(server.child.lock().expect("lock").is_none());
    }

    #[test]
    fn the_log_is_bounded() {
        let log = Arc::new(Mutex::new(Vec::new()));
        for index in 0..(MAX_LOG_LINES + 50) {
            append_log(&log, format!("line {index}"));
        }
        let lines = log.lock().expect("lock");
        assert_eq!(lines.len(), MAX_LOG_LINES);
        // The oldest lines are the ones dropped.
        assert_eq!(lines[0], format!("line {}", 50));
    }
}
