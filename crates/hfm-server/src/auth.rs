//! Per-launch secret token generation, discovery file persistence, and Axum auth guard.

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

/// Load the persisted token from `<config_dir>/hfm/server.json` if present,
/// otherwise generate a new 32-character hex secret token using OS randomness.
pub fn load_or_generate_token() -> String {
    if let Some(path) = discovery_file_path()
        && let Ok(raw) = std::fs::read_to_string(path)
        && let Ok(info) = serde_json::from_str::<DiscoveryInfo>(&raw)
        && !info.token.trim().is_empty()
    {
        return info.token;
    }

    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS CSPRNG unavailable");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Default discovery file path (`<config_dir>/hfm/server.json`).
pub fn discovery_file_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("hfm").join("server.json"))
}

/// Persist `{ port, token }` for local extension/CLI discovery.
pub fn write_discovery_file(port: u16, token: &str) -> anyhow::Result<PathBuf> {
    let path = discovery_file_path()
        .ok_or_else(|| anyhow::anyhow!("Could not determine OS config directory"))?;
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
