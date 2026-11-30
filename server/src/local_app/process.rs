//! Terminates and launches the Cursor desktop process around takeover.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use tokio::process::Command;

use crate::{Error, Result};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Clone, Debug)]
pub struct CursorInstall {
    pub path: PathBuf,
    pub version: Option<String>,
}

#[derive(Default)]
struct InstallCache {
    value: Option<CursorInstall>,
    checked_at: Option<Instant>,
}

static INSTALL_CACHE: Mutex<InstallCache> = Mutex::new(InstallCache {
    value: None,
    checked_at: None,
});

const INSTALL_CACHE_TTL: Duration = Duration::from_secs(30);

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

pub async fn terminate_cursor() -> Result<()> {
    terminate_platform_cursor().await
}

/// Invalidate the cached installation so the next lookup hits the disk again.
pub fn invalidate_install_cache() {
    if let Ok(mut cache) = INSTALL_CACHE.lock() {
        cache.value = None;
        cache.checked_at = None;
    }
}

/// Resolve an installation from a user supplied executable path.
pub fn install_from_override(raw: &str) -> Option<CursorInstall> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    if path.is_file() {
        return Some(CursorInstall {
            version: read_version(&path),
            path,
        });
    }
    // Accept a directory or any file inside the install root.
    let resolved = install_root_from_hint(&path).or_else(|| {
        let exe = path.join(executable_name());
        exe.is_file().then_some(exe)
    })?;
    Some(CursorInstall {
        version: read_version(&resolved),
        path: resolved,
    })
}

fn executable_name() -> &'static str {
    #[cfg(windows)]
    {
        "Cursor.exe"
    }
    #[cfg(target_os = "macos")]
    {
        "Cursor"
    }
    #[cfg(target_os = "linux")]
    {
        "cursor"
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        "cursor"
    }
}

#[cfg(test)]
pub fn cursor_install() -> Option<CursorInstall> {
    cursor_install_with_override(None)
}

pub fn cursor_install_with_override(override_path: Option<&str>) -> Option<CursorInstall> {
    let trimmed = override_path
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty());

    // An explicit override wins over autodetection; it is cheap to re-verify.
    if let Some(raw) = trimmed.as_deref() {
        if let Some(install) = install_from_override(raw) {
            if let Ok(mut cache) = INSTALL_CACHE.lock() {
                cache.value = Some(install.clone());
                cache.checked_at = Some(Instant::now());
            }
            return Some(install);
        }
    }

    if let Ok(cache) = INSTALL_CACHE.lock() {
        if let Some(checked_at) = cache.checked_at {
            if checked_at.elapsed() < INSTALL_CACHE_TTL {
                if let Some(value) = &cache.value {
                    if value.path.is_file() {
                        return Some(value.clone());
                    }
                } else {
                    return None;
                }
            }
        }
    }

    let install = locate_cursor_executable().map(|path| CursorInstall {
        version: read_version(&path),
        path,
    });
    if let Ok(mut cache) = INSTALL_CACHE.lock() {
        cache.value = install.clone();
        cache.checked_at = Some(Instant::now());
    }
    install
}

pub async fn cursor_running() -> Result<bool> {
    cursor_running_platform().await
}

pub async fn launch_cursor(override_path: Option<&str>) -> Result<CursorInstall> {
    let install = cursor_install_with_override(override_path)
        .ok_or_else(|| Error::Config("cannot locate a Cursor installation to launch".into()))?;
    launch_executable(&install.path).await?;
    Ok(install)
}

pub async fn ensure_cursor_running(override_path: Option<&str>) -> Result<CursorInstall> {
    if cursor_running().await? {
        return cursor_install_with_override(override_path)
            .ok_or_else(|| Error::Config("cannot locate a Cursor installation to launch".into()));
    }
    let install = launch_cursor(override_path).await?;
    wait_until_running().await?;
    Ok(install)
}

pub async fn restart_cursor(override_path: Option<&str>) -> Result<CursorInstall> {
    if let Err(error) = terminate_cursor().await {
        tracing::warn!(%error, "could not terminate Cursor before restart");
    }
    wait_until_stopped().await?;
    let install = launch_cursor(override_path).await?;
    wait_until_running().await?;
    Ok(install)
}

async fn wait_until_running() -> Result<()> {
    for _ in 0..40 {
        if cursor_running().await? {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
    Err(Error::Config(
        "Cursor did not report a running process after restart".into(),
    ))
}

async fn wait_until_stopped() -> Result<()> {
    for _ in 0..40 {
        if !cursor_running().await? {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
    Ok(())
}

fn locate_cursor_executable() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        locate_windows_cursor_executable()
    }

    #[cfg(not(windows))]
    {
        for candidate in candidate_executables() {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
}

#[cfg(not(windows))]
fn candidate_executables() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    #[cfg(target_os = "macos")]
    {
        candidates.push(PathBuf::from(
            "/Applications/Cursor.app/Contents/MacOS/Cursor",
        ));
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("Applications/Cursor.app/Contents/MacOS/Cursor"));
        }
    }

    #[cfg(target_os = "linux")]
    {
        candidates.push(PathBuf::from("/usr/bin/cursor"));
        candidates.push(PathBuf::from("/usr/local/bin/cursor"));
        candidates.push(PathBuf::from("/opt/Cursor/cursor"));
        candidates.push(PathBuf::from("/opt/cursor/cursor"));
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join(".local/bin/cursor"));
            candidates.push(home.join("Applications/cursor.AppImage"));
        }
    }

    candidates
}

#[cfg(windows)]
fn locate_windows_cursor_executable() -> Option<PathBuf> {
    // Fast path first: never touch floppy/network roots or `reg query /s`.
    for candidate in windows_fast_candidates() {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(path) = resolve_from_where() {
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(path) = resolve_from_uninstall_registry() {
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

#[cfg(windows)]
fn windows_fast_candidates() -> Vec<PathBuf> {
    let exe_name = "Cursor.exe";
    let mut candidates = Vec::new();

    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        candidates.push(local.join("Programs").join("cursor").join(exe_name));
        candidates.push(local.join("cursor").join(exe_name));
    }

    for key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(root) = std::env::var_os(key) {
            let root = PathBuf::from(root);
            candidates.push(root.join("cursor").join(exe_name));
            candidates.push(root.join("Cursor").join(exe_name));
        }
    }

    // Cursor is often installed on a non-system drive while %ProgramFiles% stays on C:.
    for letter in fixed_drive_letters() {
        let drive = format!("{letter}:\\");
        candidates.push(PathBuf::from(format!(
            "{drive}Program Files\\cursor\\{exe_name}"
        )));
        candidates.push(PathBuf::from(format!(
            "{drive}Program Files\\Cursor\\{exe_name}"
        )));
    }

    candidates
}

#[cfg(windows)]
fn fixed_drive_letters() -> Vec<char> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

    const DRIVE_FIXED: u32 = 3;

    let mask = unsafe { GetLogicalDrives() };
    let mut letters = Vec::new();
    for index in 0..26u32 {
        if mask & (1 << index) == 0 {
            continue;
        }
        let letter = (b'A' + index as u8) as char;
        // Skip A:/B: — probing them can hang for seconds on machines with floppy/card readers.
        if matches!(letter, 'A' | 'B') {
            continue;
        }
        let root: Vec<u16> = format!("{letter}:\\")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let drive_type = unsafe { GetDriveTypeW(root.as_ptr()) };
        if drive_type == DRIVE_FIXED {
            letters.push(letter);
        }
    }
    letters
}

#[cfg(windows)]
fn resolve_from_where() -> Option<PathBuf> {
    let output = std::process::Command::new("where.exe")
        .arg("cursor")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| {
            let hint = PathBuf::from(line.trim());
            if hint.as_os_str().is_empty() {
                None
            } else {
                install_root_from_hint(&hint)
            }
        })
}

#[cfg(windows)]
fn resolve_from_uninstall_registry() -> Option<PathBuf> {
    let direct_keys = [
        r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Cursor",
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Cursor",
        r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Cursor",
    ];
    for key in direct_keys {
        if let Some(path) = query_uninstall_key(key) {
            return Some(path);
        }
    }
    None
}

#[cfg(windows)]
fn query_uninstall_key(key: &str) -> Option<PathBuf> {
    let output = std::process::Command::new("reg")
        .args(["query", key])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut display_name = None;
    let mut install_location = None;
    let mut display_icon = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(value) = registry_value(trimmed, "DisplayName") {
            display_name = Some(value);
        } else if let Some(value) = registry_value(trimmed, "InstallLocation") {
            install_location = Some(value);
        } else if let Some(value) = registry_value(trimmed, "DisplayIcon") {
            display_icon = Some(value);
        }
    }
    if !display_name
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case("Cursor"))
    {
        return None;
    }
    registry_install_path(install_location.as_deref(), display_icon.as_deref())
}

#[cfg(windows)]
fn registry_value(line: &str, name: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let key = parts.next()?;
    if !key.eq_ignore_ascii_case(name) {
        return None;
    }
    let _ty = parts.next()?;
    let value = parts.collect::<Vec<_>>().join(" ");
    let value = value.trim().trim_matches('"');
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

#[cfg(windows)]
fn registry_install_path(
    install_location: Option<&str>,
    display_icon: Option<&str>,
) -> Option<PathBuf> {
    if let Some(icon) = display_icon {
        let icon_path = icon
            .split(',')
            .next()
            .unwrap_or(icon)
            .trim()
            .trim_matches('"');
        let path = PathBuf::from(icon_path);
        if path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("Cursor.exe"))
            && path.is_file()
        {
            return Some(path);
        }
        if let Some(from_hint) = install_root_from_hint(&path) {
            return Some(from_hint);
        }
    }
    if let Some(location) = install_location {
        let root = PathBuf::from(location.trim().trim_matches('"'));
        let exe = root.join("Cursor.exe");
        if exe.is_file() {
            return Some(exe);
        }
    }
    None
}

fn install_root_from_hint(hint: &Path) -> Option<PathBuf> {
    if hint
        .file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("Cursor.exe"))
        && hint.is_file()
    {
        return Some(hint.to_path_buf());
    }
    let mut current = hint.to_path_buf();
    for _ in 0..6 {
        let parent = current.parent()?.to_path_buf();
        #[cfg(windows)]
        {
            let exe = parent.join("Cursor.exe");
            if exe.is_file() {
                return Some(exe);
            }
        }
        #[cfg(target_os = "macos")]
        {
            let exe = parent.join("Contents/MacOS/Cursor");
            if exe.is_file() {
                return Some(exe);
            }
            if parent.extension().is_some_and(|ext| ext == "app") {
                let exe = parent.join("Contents/MacOS/Cursor");
                if exe.is_file() {
                    return Some(exe);
                }
            }
        }
        #[cfg(target_os = "linux")]
        {
            for name in ["cursor", "Cursor"] {
                let exe = parent.join(name);
                if exe.is_file() {
                    return Some(exe);
                }
            }
        }
        current = parent;
    }
    None
}

fn read_version(executable: &Path) -> Option<String> {
    let product = product_json_path(executable)?;
    let raw = std::fs::read_to_string(product).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value
        .get("version")
        .and_then(|item| item.as_str())
        .map(str::to_string)
}

fn product_json_path(executable: &Path) -> Option<PathBuf> {
    let parent = executable.parent()?;
    #[cfg(target_os = "macos")]
    {
        // .../Cursor.app/Contents/MacOS/Cursor -> Resources/app/product.json
        return Some(
            parent
                .parent()?
                .join("Resources")
                .join("app")
                .join("product.json"),
        );
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(parent.join("resources").join("app").join("product.json"))
    }
}

async fn launch_executable(path: &Path) -> Result<()> {
    launch_platform_executable(path).await
}

#[cfg(windows)]
async fn launch_platform_executable(path: &Path) -> Result<()> {
    let mut command = std::process::Command::new(path);
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    command.spawn().map(|_| ()).map_err(|error| {
        Error::Config(format!(
            "failed to launch Cursor at {}: {error}",
            path.display()
        ))
    })
}

#[cfg(target_os = "macos")]
async fn launch_platform_executable(path: &Path) -> Result<()> {
    let app = path
        .ancestors()
        .find(|candidate| candidate.extension().is_some_and(|ext| ext == "app"))
        .map(Path::to_path_buf)
        .unwrap_or_else(|| path.to_path_buf());
    let status = Command::new("open").arg("-a").arg(&app).status().await?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "failed to launch Cursor at {}: exit {status}",
            app.display()
        )))
    }
}

#[cfg(target_os = "linux")]
async fn launch_platform_executable(path: &Path) -> Result<()> {
    Command::new(path).spawn().map(|_| ()).map_err(|error| {
        Error::Config(format!(
            "failed to launch Cursor at {}: {error}",
            path.display()
        ))
    })?;
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn launch_platform_executable(path: &Path) -> Result<()> {
    Err(Error::Config(format!(
        "launching Cursor is unsupported on {} ({})",
        std::env::consts::OS,
        path.display()
    )))
}

#[cfg(target_os = "macos")]
async fn cursor_running_platform() -> Result<bool> {
    unix_process_running("Cursor").await
}

#[cfg(target_os = "linux")]
async fn cursor_running_platform() -> Result<bool> {
    Ok(unix_process_running("cursor").await? || unix_process_running("Cursor").await?)
}

#[cfg(target_os = "windows")]
async fn cursor_running_platform() -> Result<bool> {
    let mut list = Command::new("tasklist");
    hide_console(&mut list);
    let processes = list
        .args(["/FI", "IMAGENAME eq Cursor.exe", "/NH", "/FO", "CSV"])
        .output()
        .await?;
    if !processes.status.success() {
        return Err(Error::Config(
            "failed to inspect the Cursor.exe process".into(),
        ));
    }
    Ok(String::from_utf8_lossy(&processes.stdout)
        .to_ascii_lowercase()
        .contains("cursor.exe"))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn cursor_running_platform() -> Result<bool> {
    Err(Error::Config(format!(
        "inspecting Cursor is unsupported on {}",
        std::env::consts::OS
    )))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn unix_process_running(name: &str) -> Result<bool> {
    let running = Command::new("pgrep").args(["-x", name]).status().await?;
    match running.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(Error::Config(format!(
            "failed to inspect the {name} process"
        ))),
    }
}

#[cfg(target_os = "macos")]
async fn terminate_platform_cursor() -> Result<()> {
    terminate_unix_process("Cursor").await
}

#[cfg(target_os = "linux")]
async fn terminate_platform_cursor() -> Result<()> {
    terminate_unix_process("cursor").await?;
    terminate_unix_process("Cursor").await
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn terminate_unix_process(name: &str) -> Result<()> {
    let running = Command::new("pgrep").args(["-x", name]).status().await?;
    if !running.success() {
        return match running.code() {
            Some(1) => Ok(()),
            _ => Err(Error::Config(format!(
                "failed to inspect the {name} process"
            ))),
        };
    }
    let terminated = Command::new("pkill").args(["-x", name]).status().await?;
    if terminated.success() || terminated.code() == Some(1) {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "failed to terminate the {name} process"
        )))
    }
}

#[cfg(target_os = "windows")]
async fn terminate_platform_cursor() -> Result<()> {
    let mut list = Command::new("tasklist");
    hide_console(&mut list);
    let processes = list
        .args(["/FI", "IMAGENAME eq Cursor.exe", "/NH", "/FO", "CSV"])
        .output()
        .await?;
    if !processes.status.success() {
        return Err(Error::Config(
            "failed to inspect the Cursor.exe process".into(),
        ));
    }
    if !String::from_utf8_lossy(&processes.stdout)
        .to_ascii_lowercase()
        .contains("cursor.exe")
    {
        return Ok(());
    }
    let mut kill = Command::new("taskkill");
    hide_console(&mut kill);
    let terminated = kill
        .args(["/F", "/T", "/IM", "Cursor.exe"])
        .status()
        .await?;
    if terminated.success() {
        Ok(())
    } else {
        Err(Error::Config(
            "failed to terminate the Cursor.exe process".into(),
        ))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn terminate_platform_cursor() -> Result<()> {
    Err(Error::Config(format!(
        "terminating Cursor is unsupported on {}",
        std::env::consts::OS
    )))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn locates_installed_cursor_on_this_machine() {
        let install = cursor_install().expect("Cursor should be installed for this test host");
        assert!(install.path.is_file(), "{}", install.path.display());
        assert!(install
            .path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("Cursor.exe")));
    }
}
