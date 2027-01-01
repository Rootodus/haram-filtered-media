//! Per-launch secret token generation and Axum auth guard.

use axum::{
    extract::{ConnectInfo, FromRequestParts, Query},
    http::{
        StatusCode,
        header::{AUTHORIZATION, ORIGIN},
        request::Parts,
    },
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use crate::lifecycle::{DiscoveryInfo, discovery_file_path};
use crate::state::ServerState;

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
                // Firefox and native HTTP clients do not send an Origin header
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
