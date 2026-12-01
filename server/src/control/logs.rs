//! Exposes local log-file inspection endpoints for the desktop console.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    process::Command,
    time::SystemTime,
};

use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use crate::{config, Error, Result};

use super::ControlService;

const LOG_DIRECTORY_NAME: &str = "logs";
const LOG_FILE_PREFIX: &str = "cursor-byok.";
const LOG_FILE_SUFFIX: &str = ".log";
const DEFAULT_TAIL_BYTES: u64 = 512 * 1024;
const MAX_TAIL_BYTES: u64 = 4 * 1024 * 1024;
const MAX_MATCH_LINES: usize = 2_000;

#[derive(Clone, Debug, Serialize)]
pub struct LogFileInfo {
    pub name: String,
    pub size_bytes: u64,
    pub modified_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LogDirectoryView {
    pub directory: String,
    pub files: Vec<LogFileInfo>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LogContentView {
    pub name: String,
    pub size_bytes: u64,
    pub truncated: bool,
    pub query: String,
    pub matched_lines: Option<usize>,
    pub content: String,
}

#[derive(Deserialize)]
pub struct LogContentQuery {
    pub name: String,
    #[serde(default)]
    pub query: String,
    #[serde(default = "default_tail_bytes")]
    pub tail_bytes: u64,
}

#[derive(Deserialize)]
pub struct ClearLogsInput {
    #[serde(default)]
    pub names: Vec<String>,
}

fn default_tail_bytes() -> u64 {
    DEFAULT_TAIL_BYTES
}

pub async fn list(State(_service): State<ControlService>) -> Result<Json<LogDirectoryView>> {
    Ok(Json(tokio::task::spawn_blocking(list_logs).await.map_err(|error| {
        Error::Store(format!("log listing task failed: {error}"))
    })??))
}

pub async fn content(
    State(_service): State<ControlService>,
    Query(query): Query<LogContentQuery>,
) -> Result<Json<LogContentView>> {
    Ok(Json(
        tokio::task::spawn_blocking(move || read_log_content(query))
            .await
            .map_err(|error| Error::Store(format!("log read task failed: {error}")))??,
    ))
}

pub async fn clear(
    State(_service): State<ControlService>,
    input: Option<Json<ClearLogsInput>>,
) -> Result<Json<LogDirectoryView>> {
    let names = input.map(|Json(body)| body.names).unwrap_or_default();
    Ok(Json(
        tokio::task::spawn_blocking(move || clear_logs(names))
            .await
            .map_err(|error| Error::Store(format!("log clear task failed: {error}")))??,
    ))
}

pub async fn open_directory(State(_service): State<ControlService>) -> Result<StatusCode> {
    tokio::task::spawn_blocking(|| {
        let directory = log_directory()?;
        open_path(&directory)
    })
    .await
    .map_err(|error| Error::Store(format!("log directory open task failed: {error}")))??;
    Ok(StatusCode::NO_CONTENT)
}

fn list_logs() -> Result<LogDirectoryView> {
    let directory = log_directory()?;
    fs::create_dir_all(&directory)?;
    let mut files = Vec::new();
    for entry in fs::read_dir(&directory)? {
        let entry = entry?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if !is_managed_log_name(name) {
            continue;
        }
        let metadata = entry.metadata()?;
        if !metadata.is_file() {
            continue;
        }
        files.push(LogFileInfo {
            name: name.to_owned(),
            size_bytes: metadata.len(),
            modified_at_ms: system_time_to_ms(metadata.modified().ok()),
        });
    }
    files.sort_by(|left, right| right.name.cmp(&left.name));
    Ok(LogDirectoryView {
        directory: directory.display().to_string(),
        files,
    })
}

fn read_log_content(query: LogContentQuery) -> Result<LogContentView> {
    let path = resolve_log_file(&query.name)?;
    let metadata = fs::metadata(&path)?;
    let size_bytes = metadata.len();
    let tail_bytes = query.tail_bytes.clamp(16 * 1024, MAX_TAIL_BYTES);
    let (raw, truncated) = read_tail(&path, size_bytes, tail_bytes)?;
    let needle = query.query.trim();
    if needle.is_empty() {
        return Ok(LogContentView {
            name: query.name,
            size_bytes,
            truncated,
            query: String::new(),
            matched_lines: None,
            content: raw,
        });
    }

    let lowered = needle.to_ascii_lowercase();
    let mut matched = Vec::new();
    for line in raw.lines() {
        if line.to_ascii_lowercase().contains(&lowered) {
            matched.push(line);
            if matched.len() >= MAX_MATCH_LINES {
                break;
            }
        }
    }
    let matched_lines = matched.len();
    Ok(LogContentView {
        name: query.name,
        size_bytes,
        truncated,
        query: needle.to_owned(),
        matched_lines: Some(matched_lines),
        content: matched.join("\n"),
    })
}

fn clear_logs(names: Vec<String>) -> Result<LogDirectoryView> {
    let targets = if names.is_empty() {
        list_logs()?.files.into_iter().map(|file| file.name).collect()
    } else {
        names
    };
    for name in targets {
        let path = resolve_log_file(&name)?;
        truncate_or_remove(&path)?;
    }
    list_logs()
}

fn truncate_or_remove(path: &Path) -> Result<()> {
    match OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
    {
        Ok(mut file) => {
            file.write_all(b"")?;
            file.flush()?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            // Fall back to delete when another process holds an exclusive lock.
            fs::remove_file(path)?;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn read_tail(path: &Path, size_bytes: u64, tail_bytes: u64) -> Result<(String, bool)> {
    let truncated = size_bytes > tail_bytes;
    let mut file = File::open(path)?;
    if truncated {
        file.seek(SeekFrom::End(-(tail_bytes as i64)))?;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    if !truncated {
        return Ok((text.into_owned(), false));
    }
    // Drop the first partial line so the viewer always starts on a full entry.
    let content = match text.find('\n') {
        Some(index) => text[index + 1..].to_owned(),
        None => text.into_owned(),
    };
    Ok((content, true))
}

fn resolve_log_file(name: &str) -> Result<PathBuf> {
    if !is_managed_log_name(name) {
        return Err(Error::Protocol(format!("unsupported log file name: {name}")));
    }
    if Path::new(name).components().any(|part| !matches!(part, Component::Normal(_))) {
        return Err(Error::Protocol("log file name must be a plain file name".into()));
    }
    let path = log_directory()?.join(name);
    if !path.is_file() {
        return Err(Error::Protocol(format!("log file not found: {name}")));
    }
    Ok(path)
}

fn is_managed_log_name(name: &str) -> bool {
    name.starts_with(LOG_FILE_PREFIX)
        && name.ends_with(LOG_FILE_SUFFIX)
        && !name.contains(['/', '\\'])
        && !name.contains("..")
}

fn log_directory() -> Result<PathBuf> {
    Ok(config::managed_data_dir()?.join(LOG_DIRECTORY_NAME))
}

fn system_time_to_ms(value: Option<SystemTime>) -> Option<i64> {
    value.and_then(|time| {
        time.duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_millis() as i64)
    })
}

fn open_path(path: &Path) -> Result<()> {
    let mut command = if cfg!(target_os = "windows") {
        let mut command = Command::new("explorer");
        command.arg(path);
        command
    } else if cfg!(target_os = "macos") {
        let mut command = Command::new("open");
        command.arg(path);
        command
    } else {
        let mut command = Command::new("xdg-open");
        command.arg(path);
        command
    };
    command
        .spawn()
        .map_err(|error| Error::Store(format!("failed to open log directory: {error}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn rejects_path_traversal_names() {
        assert!(!is_managed_log_name("../cursor-byok.2026-12-01.log"));
        assert!(!is_managed_log_name("cursor-byok.2026-12-01.log/../x"));
        assert!(is_managed_log_name("cursor-byok.2026-12-01.log"));
    }

    #[test]
    fn tail_reader_drops_partial_first_line() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("cursor-byok.2026-12-01.log");
        let mut file = File::create(&path).unwrap();
        write!(file, "AAAA\nBBBB\nCCCC\n").unwrap();
        let (content, truncated) = read_tail(&path, 14, 9).unwrap();
        assert!(truncated);
        assert!(content.starts_with("BBBB") || content.starts_with("CCCC"));
        assert!(!content.starts_with('A'));
    }
}
