use std::fs;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::HelpError;

const SERVICE_CLASS: &str = "sh3d.help.ExactHelpService";
const SERVICE_SOURCE: &str = include_str!("../java/sh3d/help/ExactHelpService.java");
const PARSE: i32 = 1;
const NORMALIZE: i32 = 2;
const URL_EQUALS: i32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JdkHelpOracleConfig {
    pub java: PathBuf,
    pub javac: PathBuf,
    pub cache_dir: PathBuf,
}

impl JdkHelpOracleConfig {
    #[must_use]
    pub fn bundled(workspace_root: impl AsRef<Path>) -> Self {
        let root = portable_windows_path(workspace_root.as_ref());
        Self {
            java: root.join(".tools/jdk8u502-b07/bin/java.exe"),
            javac: root.join(".tools/jdk8u502-b07/bin/javac.exe"),
            cache_dir: root.join("rust/target/sh3d-help-jdk-service"),
        }
    }
}

fn portable_windows_path(path: &Path) -> PathBuf {
    let value = path.to_string_lossy();
    value
        .strip_prefix(r"\\?\")
        .map_or_else(|| path.to_owned(), PathBuf::from)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JdkParsedHelp {
    pub title: String,
    pub relevance: usize,
    pub referenced_documents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JdkNormalizedUrl {
    pub resolved: String,
    pub without_anchor: String,
    pub browser_page: bool,
    pub html_document: bool,
}

#[derive(Clone)]
pub struct JdkHelpOracle {
    process: Arc<Mutex<OracleProcess>>,
}

impl std::fmt::Debug for JdkHelpOracle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("JdkHelpOracle")
    }
}

impl JdkHelpOracle {
    pub fn launch(config: &JdkHelpOracleConfig) -> Result<Self, HelpError> {
        let classes = ensure_compiled(config)?;
        let mut child = Command::new(&config.java)
            .arg("-Djava.awt.headless=true")
            .arg("-cp")
            .arg(classes)
            .arg(SERVICE_CLASS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| HelpError::Jvm(format!("start JDK Help service: {error}")))?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| HelpError::Jvm("JDK Help service has no stdin".to_owned()))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| HelpError::Jvm("JDK Help service has no stdout".to_owned()))?;
        Ok(Self {
            process: Arc::new(Mutex::new(OracleProcess {
                child,
                input: BufWriter::new(input),
                output: BufReader::new(output),
            })),
        })
    }

    pub fn parse_document(
        &self,
        locale: &str,
        base_url: &str,
        query: &str,
        bytes: &[u8],
    ) -> Result<JdkParsedHelp, HelpError> {
        let mut process = self.lock()?;
        write_i32(&mut process.input, PARSE)?;
        write_string(&mut process.input, locale)?;
        write_string(&mut process.input, base_url)?;
        write_string(&mut process.input, query)?;
        write_bytes(&mut process.input, bytes)?;
        process.input.flush().map_err(jvm_io)?;
        process.read_success()?;
        let title = read_string(&mut process.output)?;
        let relevance = read_count(&mut process.output, 1_000_000, "relevance")?;
        let count = read_count(&mut process.output, 1_000_000, "reference")?;
        let mut referenced_documents = Vec::with_capacity(count);
        for _ in 0..count {
            referenced_documents.push(read_string(&mut process.output)?);
        }
        Ok(JdkParsedHelp {
            title,
            relevance,
            referenced_documents,
        })
    }

    pub fn normalize_url(&self, base_url: &str, href: &str) -> Result<JdkNormalizedUrl, HelpError> {
        let mut process = self.lock()?;
        write_i32(&mut process.input, NORMALIZE)?;
        write_string(&mut process.input, base_url)?;
        write_string(&mut process.input, href)?;
        process.input.flush().map_err(jvm_io)?;
        process.read_success()?;
        Ok(JdkNormalizedUrl {
            resolved: read_string(&mut process.output)?,
            without_anchor: read_string(&mut process.output)?,
            browser_page: read_bool(&mut process.output)?,
            html_document: read_bool(&mut process.output)?,
        })
    }

    pub fn urls_equal(&self, left: &str, right: &str) -> Result<bool, HelpError> {
        let mut process = self.lock()?;
        write_i32(&mut process.input, URL_EQUALS)?;
        write_string(&mut process.input, left)?;
        write_string(&mut process.input, right)?;
        process.input.flush().map_err(jvm_io)?;
        process.read_success()?;
        read_bool(&mut process.output)
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, OracleProcess>, HelpError> {
        self.process
            .lock()
            .map_err(|_| HelpError::Jvm("JDK Help service mutex poisoned".to_owned()))
    }
}

struct OracleProcess {
    child: Child,
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl OracleProcess {
    fn read_success(&mut self) -> Result<(), HelpError> {
        if read_bool(&mut self.output)? {
            Ok(())
        } else {
            Err(HelpError::Jvm(read_string(&mut self.output)?))
        }
    }
}

impl Drop for OracleProcess {
    fn drop(&mut self) {
        let _ = write_i32(&mut self.input, -1);
        let _ = self.input.flush();
        let _ = self.child.wait();
    }
}

fn ensure_compiled(config: &JdkHelpOracleConfig) -> Result<PathBuf, HelpError> {
    if !config.java.is_file() || !config.javac.is_file() {
        return Err(HelpError::Jvm(
            "bundled JDK java/javac executables are missing".to_owned(),
        ));
    }
    let source = config.cache_dir.join("src/sh3d/help/ExactHelpService.java");
    let classes = config.cache_dir.join("classes");
    let class = classes.join("sh3d/help/ExactHelpService.class");
    let source_matches = fs::read(&source)
        .ok()
        .is_some_and(|bytes| bytes == SERVICE_SOURCE.as_bytes());
    if source_matches && class.is_file() {
        return Ok(classes);
    }
    if let Some(parent) = source.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| HelpError::Jvm(format!("create JDK service source: {error}")))?;
    }
    fs::create_dir_all(&classes)
        .map_err(|error| HelpError::Jvm(format!("create JDK service classes: {error}")))?;
    fs::write(&source, SERVICE_SOURCE)
        .map_err(|error| HelpError::Jvm(format!("write JDK service source: {error}")))?;
    let output = Command::new(&config.javac)
        .arg("-encoding")
        .arg("UTF-8")
        .arg("-d")
        .arg(&classes)
        .arg(&source)
        .output()
        .map_err(|error| HelpError::Jvm(format!("compile JDK Help service: {error}")))?;
    if !output.status.success() {
        return Err(HelpError::Jvm(format!(
            "compile JDK Help service failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(classes)
}

fn write_i32(output: &mut impl Write, value: i32) -> Result<(), HelpError> {
    output.write_all(&value.to_be_bytes()).map_err(jvm_io)
}

fn write_bytes(output: &mut impl Write, bytes: &[u8]) -> Result<(), HelpError> {
    let length = i32::try_from(bytes.len())
        .map_err(|_| HelpError::Limit("JDK Help service request bytes"))?;
    write_i32(output, length)?;
    output.write_all(bytes).map_err(jvm_io)
}

fn write_string(output: &mut impl Write, value: &str) -> Result<(), HelpError> {
    write_bytes(output, value.as_bytes())
}

fn read_i32(input: &mut impl Read) -> Result<i32, HelpError> {
    let mut bytes = [0_u8; 4];
    input.read_exact(&mut bytes).map_err(jvm_io)?;
    Ok(i32::from_be_bytes(bytes))
}

fn read_count(
    input: &mut impl Read,
    limit: usize,
    description: &'static str,
) -> Result<usize, HelpError> {
    let value = read_i32(input)?;
    let value = usize::try_from(value)
        .map_err(|_| HelpError::Jvm(format!("negative JDK Help {description} count")))?;
    if value > limit {
        Err(HelpError::Limit(description))
    } else {
        Ok(value)
    }
}

fn read_string(input: &mut impl Read) -> Result<String, HelpError> {
    let length = read_count(input, 16 * 1024 * 1024, "JDK Help string bytes")?;
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes).map_err(jvm_io)?;
    String::from_utf8(bytes).map_err(|error| HelpError::Jvm(error.to_string()))
}

fn read_bool(input: &mut impl Read) -> Result<bool, HelpError> {
    let mut value = [0_u8; 1];
    input.read_exact(&mut value).map_err(jvm_io)?;
    match value[0] {
        0 => Ok(false),
        1 => Ok(true),
        value => Err(HelpError::Jvm(format!("invalid JDK Help boolean {value}"))),
    }
}

fn jvm_io(error: std::io::Error) -> HelpError {
    HelpError::Jvm(format!("JDK Help service I/O: {error}"))
}
