use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::locale::java_filter_criteria;
use crate::{I18nError, LocaleId, PrimaryCollator};

const SERVICE_CLASS: &str = "sh3d.i18n.ExactLocaleService";
const SERVICE_SOURCE: &str = include_str!("../java/sh3d/i18n/ExactLocaleService.java");
const COMPARE: i32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JdkLocaleOracleConfig {
    pub java: PathBuf,
    pub javac: PathBuf,
    pub cache_dir: PathBuf,
}

impl JdkLocaleOracleConfig {
    #[must_use]
    pub fn bundled(workspace_root: impl AsRef<Path>) -> Self {
        let root = portable_windows_path(workspace_root.as_ref());
        Self {
            java: root.join(".tools/jdk8u502-b07/bin/java.exe"),
            javac: root.join(".tools/jdk8u502-b07/bin/javac.exe"),
            cache_dir: root.join("rust/target/sh3d-i18n-jdk-service"),
        }
    }
}

fn portable_windows_path(path: &Path) -> PathBuf {
    let value = path.to_string_lossy();
    value
        .strip_prefix(r"\\?\")
        .map_or_else(|| path.to_owned(), PathBuf::from)
}

#[derive(Clone)]
pub struct JdkLocaleOracle {
    process: Arc<Mutex<OracleProcess>>,
}

impl std::fmt::Debug for JdkLocaleOracle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("JdkLocaleOracle")
    }
}

impl JdkLocaleOracle {
    pub fn launch(config: &JdkLocaleOracleConfig) -> Result<Self, I18nError> {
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
            .map_err(|error| I18nError::Jvm(format!("start JDK locale service: {error}")))?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| I18nError::Jvm("JDK locale service has no stdin".to_owned()))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| I18nError::Jvm("JDK locale service has no stdout".to_owned()))?;
        Ok(Self {
            process: Arc::new(Mutex::new(OracleProcess {
                child,
                input: BufWriter::new(input),
                output: BufReader::new(output),
            })),
        })
    }

    pub fn compare(
        &self,
        locale: &LocaleId,
        left: &str,
        right: &str,
    ) -> Result<Ordering, I18nError> {
        let mut process = self
            .process
            .lock()
            .map_err(|_| I18nError::Jvm("JDK locale service mutex poisoned".to_owned()))?;
        write_i32(&mut process.input, COMPARE)?;
        write_string(&mut process.input, &locale.code())?;
        write_string(&mut process.input, left)?;
        write_string(&mut process.input, right)?;
        process.input.flush().map_err(jvm_io)?;
        if !read_bool(&mut process.output)? {
            return Err(I18nError::Jvm(read_string(&mut process.output)?));
        }
        match read_i32(&mut process.output)? {
            value if value < 0 => Ok(Ordering::Less),
            0 => Ok(Ordering::Equal),
            _ => Ok(Ordering::Greater),
        }
    }
}

pub struct ExactPrimaryCollator {
    locale: LocaleId,
    fast: PrimaryCollator,
    oracle: JdkLocaleOracle,
    cache: Mutex<BTreeMap<(String, String), Ordering>>,
}

impl std::fmt::Debug for ExactPrimaryCollator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ExactPrimaryCollator")
            .field("locale", &self.locale)
            .finish_non_exhaustive()
    }
}

impl ExactPrimaryCollator {
    pub fn new(locale: LocaleId, oracle: JdkLocaleOracle) -> Result<Self, I18nError> {
        let fast = PrimaryCollator::new(&locale)?;
        Ok(Self {
            locale,
            fast,
            oracle,
            cache: Mutex::new(BTreeMap::new()),
        })
    }

    pub fn compare(&self, left: &str, right: &str) -> Result<Ordering, I18nError> {
        if left == right {
            return Ok(Ordering::Equal);
        }
        if fast_ascii_path(&self.locale, left, right) {
            return Ok(self.fast.compare(left, right));
        }
        let key = (left.to_owned(), right.to_owned());
        if let Some(ordering) = self
            .cache
            .lock()
            .map_err(|_| I18nError::CachePoisoned)?
            .get(&key)
            .copied()
        {
            return Ok(ordering);
        }
        let ordering = self.oracle.compare(&self.locale, left, right)?;
        self.cache
            .lock()
            .map_err(|_| I18nError::CachePoisoned)?
            .insert(key, ordering);
        Ok(ordering)
    }

    pub fn equals(&self, left: &str, right: &str) -> Result<bool, I18nError> {
        Ok(self.compare(left, right)? == Ordering::Equal)
    }

    pub fn contains(&self, text: &str, criterion: &str) -> Result<bool, I18nError> {
        if criterion.is_empty() {
            return Ok(true);
        }
        let boundaries = text
            .char_indices()
            .map(|(index, _)| index)
            .chain(std::iter::once(text.len()))
            .collect::<Vec<_>>();
        for start in 0..boundaries.len().saturating_sub(1) {
            for end in start + 1..boundaries.len() {
                if self.equals(&text[boundaries[start]..boundaries[end]], criterion)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn matches_all(&self, text: &str, filter: &str) -> Result<bool, I18nError> {
        for criterion in java_filter_criteria(filter) {
            if !self.contains(text, criterion)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub(crate) fn fast_ascii_path(locale: &LocaleId, left: &str, right: &str) -> bool {
    matches!(
        locale.language.as_str(),
        "bg" | "cs"
            | "de"
            | "el"
            | "en"
            | "es"
            | "fr"
            | "hu"
            | "it"
            | "ja"
            | "nl"
            | "pl"
            | "pt"
            | "ru"
            | "sv"
            | "vi"
            | "zh"
    ) && left.is_ascii()
        && right.is_ascii()
}

struct OracleProcess {
    child: Child,
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Drop for OracleProcess {
    fn drop(&mut self) {
        let _ = write_i32(&mut self.input, -1);
        let _ = self.input.flush();
        let _ = self.child.wait();
    }
}

fn ensure_compiled(config: &JdkLocaleOracleConfig) -> Result<PathBuf, I18nError> {
    if !config.java.is_file() || !config.javac.is_file() {
        return Err(I18nError::Jvm(
            "bundled JDK java/javac executables are missing".to_owned(),
        ));
    }
    let source = config
        .cache_dir
        .join("src/sh3d/i18n/ExactLocaleService.java");
    let classes = config.cache_dir.join("classes");
    let class = classes.join("sh3d/i18n/ExactLocaleService.class");
    let source_matches = fs::read(&source)
        .ok()
        .is_some_and(|bytes| bytes == SERVICE_SOURCE.as_bytes());
    if source_matches && class.is_file() {
        return Ok(classes);
    }
    if let Some(parent) = source.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| I18nError::Jvm(format!("create JDK locale source: {error}")))?;
    }
    fs::create_dir_all(&classes)
        .map_err(|error| I18nError::Jvm(format!("create JDK locale classes: {error}")))?;
    fs::write(&source, SERVICE_SOURCE)
        .map_err(|error| I18nError::Jvm(format!("write JDK locale source: {error}")))?;
    let output = Command::new(&config.javac)
        .arg("-encoding")
        .arg("UTF-8")
        .arg("-d")
        .arg(&classes)
        .arg(&source)
        .output()
        .map_err(|error| I18nError::Jvm(format!("compile JDK locale service: {error}")))?;
    if !output.status.success() {
        return Err(I18nError::Jvm(format!(
            "compile JDK locale service failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(classes)
}

fn write_i32(output: &mut impl Write, value: i32) -> Result<(), I18nError> {
    output.write_all(&value.to_be_bytes()).map_err(jvm_io)
}

fn write_string(output: &mut impl Write, value: &str) -> Result<(), I18nError> {
    let bytes = value.as_bytes();
    let length = i32::try_from(bytes.len()).map_err(|_| I18nError::Limit("JDK string bytes"))?;
    write_i32(output, length)?;
    output.write_all(bytes).map_err(jvm_io)
}

fn read_i32(input: &mut impl Read) -> Result<i32, I18nError> {
    let mut bytes = [0_u8; 4];
    input.read_exact(&mut bytes).map_err(jvm_io)?;
    Ok(i32::from_be_bytes(bytes))
}

fn read_bool(input: &mut impl Read) -> Result<bool, I18nError> {
    let mut byte = [0_u8; 1];
    input.read_exact(&mut byte).map_err(jvm_io)?;
    match byte[0] {
        0 => Ok(false),
        1 => Ok(true),
        value => Err(I18nError::Jvm(format!("invalid JDK boolean {value}"))),
    }
}

fn read_string(input: &mut impl Read) -> Result<String, I18nError> {
    let length = usize::try_from(read_i32(input)?)
        .map_err(|_| I18nError::Jvm("negative JDK string length".to_owned()))?;
    if length > 16 * 1024 * 1024 {
        return Err(I18nError::Limit("JDK string bytes"));
    }
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes).map_err(jvm_io)?;
    String::from_utf8(bytes).map_err(|error| I18nError::Jvm(error.to_string()))
}

fn jvm_io(error: std::io::Error) -> I18nError {
    I18nError::Jvm(format!("JDK locale service I/O: {error}"))
}
