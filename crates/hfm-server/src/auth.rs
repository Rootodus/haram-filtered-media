//! Per-launch secret token generation, self-contained `data/` state persistence,
//! process lifecycle helpers, and Axum auth guard.

use axum::{
    extract::{ConnectInfo, FromRequestParts, Query},
    http::{
        StatusCode,
        header::{AUTHORIZATION, ORIGIN},
        request::Parts,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use crate::state::ServerState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryInfo {
    pub port: u16,
    pub token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerMode {
    Gui,
    Daemon,
}

impl ServerMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Gui => "Control Panel (GUI)",
            Self::Daemon => "Background Daemon",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub mode: ServerMode,
    pub port: u16,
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

/// Load the persisted token from `<app_root>/data/server.json` if present,
/// otherwise generate a new 32-character hex secret token using OS randomness.
pub fn load_or_generate_token() -> String {
    let path = discovery_file_path();
    if let Ok(raw) = std::fs::read_to_string(path)
        && let Ok(info) = serde_json::from_str::<DiscoveryInfo>(&raw)
        && !info.token.trim().is_empty()
    {
        return info.token;
    }

    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS CSPRNG unavailable");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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
pub fn write_pid_file(mode: ServerMode, port: u16) -> anyhow::Result<PathBuf> {
    let path = pid_file_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_string_pretty(&ProcessInfo {
        pid: std::process::id(),
        mode,
        port,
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

/// Return the currently running `hfm-server-core` instance if `server.pid` exists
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

/// Terminate a running server process by PID and clean up `server.pid`.
pub fn terminate_pid(pid: u32) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
        for _ in 0..20 {
            if !is_pid_alive(pid) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if is_pid_alive(pid) {
            let _ = std::process::Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    let path = pid_file_path();
    if let Ok(raw) = std::fs::read_to_string(&path)
        && let Ok(info) = serde_json::from_str::<ProcessInfo>(&raw)
        && info.pid == pid
    {
        let _ = std::fs::remove_file(path);
    }

    Ok(())
}

/// Axum extractor that validates either `Authorization: Bearer <token>`
/// or `?token=<token>` query string (used by browser WebSockets).
pub struct RequireAuth;

impl FromRequestParts<Arc<ServerState>> for RequireAuth {
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<ServerState>,
    ) -> Result<Self, Self::Rejection> {
        // 0. Zero-friction localhost for browser extensions & native tools
        if let Some(ConnectInfo(addr)) = parts.extensions.get::<ConnectInfo<SocketAddr>>()
            && addr.ip().is_loopback()
        {
            let is_trusted_origin = match parts.headers.get(ORIGIN).and_then(|v| v.to_str().ok()) {
                Some(origin) => {
                    origin.starts_with("chrome-extension://")
                        || origin.starts_with("moz-extension://")
                }
                // Firefox does not send an Origin header on GET requests
                None => true,
            };
            if is_trusted_origin {
                return Ok(RequireAuth);
            }
        }

        // 1. Check Authorization: Bearer <token>
        if let Some(auth_header) = parts.headers.get(AUTHORIZATION)
            && let Ok(val) = auth_header.to_str()
            && let Some(bearer) = val.strip_prefix("Bearer ")
            && bearer == state.token
        {
            return Ok(RequireAuth);
        }

        // 2. Check ?token=<token> query parameter (WebSocket handshake)
        if let Ok(Query(params)) =
            Query::<HashMap<String, String>>::from_request_parts(parts, state).await
            && let Some(query_token) = params.get("token")
            && query_token == &state.token
        {
            return Ok(RequireAuth);
        }

        Err((StatusCode::UNAUTHORIZED, "Invalid or missing auth token"))
    }
}
