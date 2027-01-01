//! Self-contained `data/` directory resolution, discovery file (`server.json`),
//! and single-instance PID lock (`server.pid`) for `hfm-server`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryInfo {
    pub port: u16,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub port: u16,
    pub lan_mode: bool,
}

/// Resolve the self-contained distribution root directory:
/// - In packaged layout (`dist/hfm-server/hfm-server` or `dist/hfm-server/lib/hfm-server-core`),
///   returns `dist/hfm-server/`.
/// - In Cargo dev builds (`target/debug/...`), falls back to workspace root or current working dir.
pub fn app_root_dir() -> PathBuf {
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        if exe_dir.file_name().and_then(|n| n.to_str()) == Some("lib")
            && let Some(parent) = exe_dir.parent()
        {
            return parent.to_path_buf();
        }
        // If running from Cargo's target/{debug,release,final-release}, use workspace root
        if let Some(parent) = exe_dir.parent()
            && parent.file_name().and_then(|n| n.to_str()) == Some("target")
            && let Some(ws_root) = parent.parent()
        {
            return ws_root.to_path_buf();
        }
        return exe_dir.to_path_buf();
    }

    hfm_ml::assets::workspace_root()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Self-contained runtime data directory (`<app_root>/data/`).
pub fn data_dir() -> PathBuf {
    app_root_dir().join("data")
}

/// Discovery file path (`<app_root>/data/server.json`).
pub fn discovery_file_path() -> PathBuf {
    data_dir().join("server.json")
}

/// PID file path (`<app_root>/data/server.pid`).
pub fn pid_file_path() -> PathBuf {
    data_dir().join("server.pid")
}

/// Persist `{ port, token }` inside `<app_root>/data/server.json`.
pub fn write_discovery_file(port: u16, token: &str) -> anyhow::Result<PathBuf> {
    let path = discovery_file_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_string_pretty(&DiscoveryInfo {
        port,
        token: token.to_string(),
    })?;
    std::fs::write(&path, payload)?;
    Ok(path)
}

/// Record the active core server process in `<app_root>/data/server.pid`.
pub fn write_pid_file(port: u16, lan_mode: bool) -> anyhow::Result<PathBuf> {
    let path = pid_file_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_string_pretty(&ProcessInfo {
        pid: std::process::id(),
        port,
        lan_mode,
    })?;
    std::fs::write(&path, payload)?;
    Ok(path)
}

/// Remove `<app_root>/data/server.pid` if it belongs to the current process.
pub fn remove_own_pid_file() {
    let path = pid_file_path();
    if let Ok(raw) = std::fs::read_to_string(&path)
        && let Ok(info) = serde_json::from_str::<ProcessInfo>(&raw)
        && info.pid == std::process::id()
    {
        let _ = std::fs::remove_file(path);
    }
}

/// Return the currently running `hfm-server` instance if `server.pid` exists
/// and its PID is still alive. Stale PID files are cleaned up automatically.
pub fn read_running_instance() -> Option<ProcessInfo> {
    let path = pid_file_path();
    let raw = std::fs::read_to_string(&path).ok()?;
    let info: ProcessInfo = serde_json::from_str(&raw).ok()?;
    if info.pid != std::process::id() && is_pid_alive(info.pid) {
        Some(info)
    } else {
        if info.pid != std::process::id() {
            let _ = std::fs::remove_file(path);
        }
        None
    }
}

/// Check whether an OS process with `pid` is currently running.
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }

    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .is_ok_and(|out| {
                let text = String::from_utf8_lossy(&out.stdout);
                text.contains(&format!("\"{pid}\""))
            })
    }
}
