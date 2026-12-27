//! Per-launch secret token generation, discovery file persistence, and Axum auth guard.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::{
    extract::{FromRequestParts, Query},
    http::{StatusCode, header::AUTHORIZATION, request::Parts},
};
use serde::{Deserialize, Serialize};

use crate::state::ServerState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryInfo {
    pub port: u16,
    pub token: String,
}

/// Generate a 32-character hex secret token using OS randomness.
pub fn generate_token() -> String {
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
