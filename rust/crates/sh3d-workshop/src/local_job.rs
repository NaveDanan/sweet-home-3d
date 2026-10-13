//! One GPU generation at a time, including across application windows.
use crate::GenerationError;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Own a worker until completion or cancellation; retain diagnostics on disk.
pub fn run(
    mut command: Command,
    log_path: &Path,
    timeout: Duration,
    on_line: &mut dyn FnMut(&str),
    cancelled: &dyn Fn() -> bool,
) -> Result<(), GenerationError> {
    let fail = |e: String| GenerationError::Server(e);
    let mut log = File::create(log_path).map_err(|e| fail(e.to_string()))?;
    crate::native::hide_window(&mut command);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| fail(e.to_string()))?;
    let (sender, receiver) = std::sync::mpsc::channel();
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let sender = sender.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
    }
    drop(sender);
    let started = Instant::now();
    let mut tail = std::collections::VecDeque::new();
    let mut record = |line: String| {
        let _ = writeln!(log, "{line}");
        on_line(&line);
        if tail.len() == 12 {
            tail.pop_front();
        }
        tail.push_back(line);
    };
    let status = loop {
        if cancelled() || started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancelled() {
                GenerationError::Cancelled
            } else {
                GenerationError::TimedOut(timeout)
            });
        }
        while let Ok(line) = receiver.try_recv() {
            record(line);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail(e.to_string()));
            }
        }
    };
    for line in receiver {
        record(line);
    }
    if !status.success() {
        return Err(fail(format!(
            "Generation stopped ({status}). Log: {}\n{}",
            log_path.display(),
            tail.into_iter().collect::<Vec<_>>().join("\n")
        )));
    }
    Ok(())
}

pub fn acquire_gpu() -> Result<File, GenerationError> {
    lock_at(&std::env::temp_dir().join("sweet-home-3d-workshop-gpu.lock"))
}

fn lock_at(path: &Path) -> Result<File, GenerationError> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| GenerationError::Server(format!("Cannot reserve the GPU: {e}")))?;
    file.try_lock().map_err(|e| GenerationError::Server(format!(
        "Another Furniture Workshop job may be using the GPU. Wait for it to finish or cancel it ({e}).")))?;
    // The OS releases this lock even if the owning application exits abruptly.
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn another_window_cannot_generate_until_the_owner_releases_the_gpu() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("gpu.lock");
        let first = lock_at(&path).unwrap();
        assert!(lock_at(&path).is_err());
        drop(first);
        assert!(lock_at(&path).is_ok());
    }
}
