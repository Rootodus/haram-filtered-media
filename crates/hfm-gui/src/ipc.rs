//! HTTP control client and wire DTOs for talking to `hfm-server`.
//!
//! Keep DTOs in sync with `crates/hfm-server/src/protocol/control.rs` and `extension.rs`.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use reqwest::blocking::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};

use crate::process::{is_pid_alive, read_discovery_info, terminate_pid};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ServerStatusResponse {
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
pub(crate) struct ServerLogsResponse {
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ModelConfigRequest {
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

/// Blocking HTTP client talking to the local `hfm-server` control endpoints.
#[derive(Clone)]
pub(crate) struct ServerClient {
    http: Client,
    base_url: String,
    token: String,
}

impl ServerClient {
    pub(crate) fn connect(port: u16) -> Self {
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

    fn refresh_token_if_needed(&mut self) {
        if self.token.is_empty()
            && let Some(info) = read_discovery_info()
        {
            self.token = info.token;
        }
    }

    fn get(&mut self, path: &str) -> RequestBuilder {
        self.refresh_token_if_needed();
        let req = self.http.get(format!("{}{}", self.base_url, path));
        if self.token.is_empty() {
            req
        } else {
            req.bearer_auth(&self.token)
        }
    }

    fn post(&mut self, path: &str) -> RequestBuilder {
        self.refresh_token_if_needed();
        let req = self.http.post(format!("{}{}", self.base_url, path));
        if self.token.is_empty() {
            req
        } else {
            req.bearer_auth(&self.token)
        }
    }

    pub(crate) fn fetch_status(&mut self) -> Result<ServerStatusResponse> {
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

    pub(crate) fn fetch_logs(&mut self) -> Result<Vec<String>> {
        let resp = self
            .get("/server/logs")
            .send()
            .context("Failed to fetch logs")?;
        if !resp.status().is_success() {
            bail!("GET /server/logs failed: {}", resp.status());
        }
        Ok(resp.json::<ServerLogsResponse>()?.lines)
    }

    pub(crate) fn clear_logs(&mut self) -> Result<()> {
        let resp = self
            .post("/server/logs/clear")
            .send()
            .context("Failed to clear logs")?;
        if !resp.status().is_success() {
            bail!("POST /server/logs/clear failed: {}", resp.status());
        }
        Ok(())
    }

    pub(crate) fn unload_model(&mut self, model: &'static str) -> Result<()> {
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

    pub(crate) fn update_config(&mut self, req: &ModelConfigRequest) -> Result<ServerStatusResponse> {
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

    pub(crate) fn shutdown(&mut self, fallback_pid: Option<u32>) -> Result<()> {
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
