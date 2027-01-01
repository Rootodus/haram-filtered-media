//! Self-contained IPC, discovery/PID inspection, process spawning, and HTTP control
//! client for `hfm-server`.
//!
//! Keep DTOs in sync with `crates/hfm-server/src/protocol/control.rs` and `extension.rs`.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};

pub const DEFAULT_PORT: u16 = 8377;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerStatusResponse {
    pub pid: u32,
    pub port: u16,
    pub lan_mode: bool,
    #[serde(default)]
    pub lan_ip: Option<String>,
    pub vision_loaded: bool,
    pub audio_active: bool,
    pub text_loaded: bool,
    pub vision_backend: String,
    pub audio_backend: String,
    pub audio_model: String,
    pub available_audio_models: Vec<String>,
    pub image_clients: usize,
    pub media_clients: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerLogsResponse {
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfigRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vision_backend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_backend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_model: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ModelToggleRequest {
    model: &'static str,
    enabled: bool,
}

#[derive(Debug, Clone)]
pub struct LaunchConfig {
    pub port: u16,
    pub lan_mode: bool,
    pub vision_backend: String,
    pub audio_backend: String,
    pub audio_model: String,
}

/// Resolve the self-contained distribution root directory:
/// - In packaged layout (`dist/hfm-server/hfm-server`), returns `dist/hfm-server/`.
/// - In Cargo dev builds (`target/debug/...`), falls back to workspace root or cwd.
pub fn app_root_dir() -> PathBuf {
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        if exe_dir.file_name().and_then(|n| n.to_str()) == Some("lib")
            && let Some(parent) = exe_dir.parent()
        {
            return parent.to_path_buf();
        }
        if let Some(parent) = exe_dir.parent()
            && parent.file_name().and_then(|n| n.to_str()) == Some("target")
            && let Some(ws_root) = parent.parent()
        {
            return ws_root.to_path_buf();
        }
        return exe_dir.to_path_buf();
    }

    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    app_root_dir().join("data")
}

pub fn discovery_file_path() -> PathBuf {
    data_dir().join("server.json")
}

pub fn pid_file_path() -> PathBuf {
    data_dir().join("server.pid")
}

pub fn read_discovery_info() -> Option<DiscoveryInfo> {
    let raw = std::fs::read_to_string(discovery_file_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Return the currently running `hfm-server` instance if `data/server.pid` exists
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

pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }

    #[cfg(unix)]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .is_ok_and(|out| {
                let text = String::from_utf8_lossy(&out.stdout);
                text.contains(&format!("\"{pid}\""))
            })
    }
}

pub fn terminate_pid(pid: u32) -> Result<()> {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
        for _ in 0..20 {
            if !is_pid_alive(pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if is_pid_alive(pid) {
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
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


pub fn core_binary_path() -> PathBuf {
    let root = app_root_dir();
    let ext = if cfg!(windows) { ".exe" } else { "" };

    // 1. Packaged distribution: <dist_root>/lib/hfm-server-core(.exe)
    let packaged = root.join("lib").join(format!("hfm-server-core{ext}"));
    if packaged.is_file() {
        return packaged;
    }

    // 2. Development fallback: alongside hfm-gui binary in target/<profile>/
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let dev = dir.join(format!("hfm-server{ext}"));
        if dev.is_file() {
            return dev;
        }
    }

    packaged
}

/// Spawn `hfm-server` as a detached background process and wait briefly for `/health`.
pub fn spawn_server_process(cfg: &LaunchConfig) -> Result<ProcessInfo> {
    if let Some(existing) = read_running_instance() {
        return Ok(existing);
    }

    let core_bin = core_binary_path();
    if !core_bin.is_file() {
        bail!("Server binary not found at {}", core_bin.display());
    }

    let mut cmd = Command::new(&core_bin);
    cmd.current_dir(app_root_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .arg("--port")
        .arg(cfg.port.to_string())
        .arg("--vision-backend")
        .arg(&cfg.vision_backend)
        .arg("--audio-backend")
        .arg(&cfg.audio_backend)
        .arg("--audio-model")
        .arg(&cfg.audio_model);

    if cfg.lan_mode {
        cmd.arg("--lan");
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn {}", core_bin.display()))?;

    let client = Client::builder()
        .timeout(Duration::from_millis(400))
        .build()
        .unwrap_or_else(|_| Client::new());
    let health_url = format!("http://127.0.0.1:{}/health", cfg.port);

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            bail!(
                "Server exited immediately with status {status} (port {} may already be in use)",
                cfg.port
            );
        }

        if let Ok(resp) = client.get(&health_url).send()
            && resp.status().is_success()
        {
            return Ok(read_running_instance().unwrap_or(ProcessInfo {
                pid: child.id(),
                port: cfg.port,
                lan_mode: cfg.lan_mode,
            }));
        }

        std::thread::sleep(Duration::from_millis(80));
    }

    bail!(
        "Timed out waiting for hfm-server to respond on port {}",
        cfg.port
    )
}

/// Blocking HTTP client talking to the local `hfm-server` control endpoints.
#[derive(Clone)]
pub struct ServerClient {
    http: Client,
    base_url: String,
    token: String,
}

impl ServerClient {
    pub fn connect(port: u16) -> Self {
        let token = read_discovery_info()
            .filter(|d| d.port == port || !d.token.is_empty())
            .map(|d| d.token)
            .unwrap_or_default();

        let http = Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            http,
            base_url: format!("http://127.0.0.1:{port}"),
            token,
        }
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    fn refresh_token_if_needed(&mut self) {
        if self.token.is_empty()
            && let Some(info) = read_discovery_info()
        {
            self.token = info.token;
        }
    }

    fn get(&mut self, path: &str) -> reqwest::blocking::RequestBuilder {
        self.refresh_token_if_needed();
        let req = self.http.get(format!("{}{}", self.base_url, path));
        if self.token.is_empty() {
            req
        } else {
            req.bearer_auth(&self.token)
        }
    }

    fn post(&mut self, path: &str) -> reqwest::blocking::RequestBuilder {
        self.refresh_token_if_needed();
        let req = self.http.post(format!("{}{}", self.base_url, path));
        if self.token.is_empty() {
            req
        } else {
            req.bearer_auth(&self.token)
        }
    }

    pub fn fetch_status(&mut self) -> Result<ServerStatusResponse> {
        let resp = self
            .get("/server/status")
            .send()
            .context("Failed to reach hfm-server")?;
        if !resp.status().is_success() {
            bail!("GET /server/status failed: {}", resp.status());
        }
        resp.json::<ServerStatusResponse>()
            .context("Invalid /server/status JSON")
    }

    pub fn fetch_logs(&mut self) -> Result<Vec<String>> {
        let resp = self
            .get("/server/logs")
            .send()
            .context("Failed to fetch logs")?;
        if !resp.status().is_success() {
            bail!("GET /server/logs failed: {}", resp.status());
        }
        Ok(resp.json::<ServerLogsResponse>()?.lines)
    }

    pub fn clear_logs(&mut self) -> Result<()> {
        let resp = self
            .post("/server/logs/clear")
            .send()
            .context("Failed to clear logs")?;
        if !resp.status().is_success() {
            bail!("POST /server/logs/clear failed: {}", resp.status());
        }
        Ok(())
    }

    pub fn unload_model(&mut self, model: &'static str) -> Result<()> {
        let resp = self
            .post("/models/toggle")
            .json(&ModelToggleRequest {
                model,
                enabled: false,
            })
            .send()
            .context("Failed to toggle model")?;
        if !resp.status().is_success() {
            bail!("POST /models/toggle failed: {}", resp.status());
        }
        Ok(())
    }

    pub fn update_config(&mut self, req: &ModelConfigRequest) -> Result<ServerStatusResponse> {
        let resp = self
            .post("/models/config")
            .json(req)
            .send()
            .context("Failed to update model config")?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            bail!("POST /models/config failed ({status}): {body}");
        }
        resp.json::<ServerStatusResponse>()
            .context("Invalid /models/config JSON")
    }

    pub fn shutdown(&mut self, fallback_pid: Option<u32>) -> Result<()> {
        let _ = self.post("/server/shutdown").send();

        if let Some(pid) = fallback_pid {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if !is_pid_alive(pid) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            terminate_pid(pid)?;
        }

        Ok(())
    }
}
