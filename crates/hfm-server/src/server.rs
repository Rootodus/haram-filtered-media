//! Axum HTTP and WebSocket router for `hfm-server`.

use crate::ws_media::ws_media_handler;
use axum::{
    Json, Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::oneshot;
use tower_http::cors::{Any, CorsLayer};

use crate::auth::RequireAuth;
use crate::protocol::{ModelKind, ModelToggleRequest, ModelsStatusResponse};
use crate::state::ServerState;
use crate::workers::TextFilterJob;
use crate::ws_image::ws_image_handler;

#[derive(Serialize, Deserialize)]
struct TextFilterRequest {
    text: String,
}

#[derive(Serialize, Deserialize)]
struct TextFilterResponse {
    clean_text: Option<String>,
    error: Option<String>,
}

pub fn build_router(state: Arc<ServerState>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/health", get(|| async { "OK" }))
        .route("/models/status", get(models_status_handler))
        .route("/models/toggle", post(models_toggle_handler))
        .route("/ws/image", get(ws_image_handler))
        .route("/ws/text", get(ws_text_handler))
        .route("/ws/media", get(ws_media_handler))
        .layer(cors)
        .with_state(state)
}

pub async fn run_server(
    state: Arc<ServerState>,
    listener: tokio::net::TcpListener,
) -> Result<(), String> {
    let addr = listener
        .local_addr()
        .map_err(|e| format!("Invalid listener: {e}"))?;
    state.push_log(format!("Listening on http://{addr}"));

    axum::serve(
        listener,
        build_router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await
    .map_err(|e| format!("Server error: {e}"))
}

async fn models_status_handler(
    _auth: RequireAuth,
    State(state): State<Arc<ServerState>>,
) -> Json<ModelsStatusResponse> {
    Json(state.status())
}

async fn models_toggle_handler(
    _auth: RequireAuth,
    State(state): State<Arc<ServerState>>,
    Json(req): Json<ModelToggleRequest>,
) -> Result<Json<ModelsStatusResponse>, (StatusCode, String)> {
    match req.model {
        ModelKind::Vision => {
            if req.enabled {
                state
                    .get_or_init_vision()
                    .await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            } else {
                state.unload_vision();
            }
        }
        ModelKind::Text => {
            if req.enabled {
                state
                    .get_or_init_text()
                    .await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            } else {
                state.unload_text();
            }
        }
        ModelKind::Audio => {
            *state.audio_enabled.write() = req.enabled;
            state.push_log(format!(
                "Audio filter {}",
                if req.enabled { "enabled" } else { "disabled" }
            ));
        }
    }

    Ok(Json(state.status()))
}

async fn ws_text_handler(
    _auth: RequireAuth,
    ws: WebSocketUpgrade,
    State(state): State<Arc<ServerState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_text_socket(socket, state))
}

async fn handle_text_socket(socket: WebSocket, state: Arc<ServerState>) {
    let (mut sender, mut receiver) = socket.split();

    while let Some(Ok(msg)) = receiver.next().await {
        let Message::Text(text) = msg else {
            continue;
        };

        let req: TextFilterRequest = match serde_json::from_str(&text) {
            Ok(r) => r,
            Err(e) => {
                let resp = TextFilterResponse {
                    clean_text: None,
                    error: Some(format!("Invalid JSON: {e}")),
                };
                if sender
                    .send(Message::Text(serde_json::to_string(&resp).unwrap().into()))
                    .await
                    .is_err()
                {
                    break;
                }
                continue;
            }
        };

        let worker = match state.get_or_init_text().await {
            Ok(w) => w,
            Err(e) => {
                let err_msg = format!("Text model unavailable: {e}");
                state.push_log(&err_msg);
                let resp = TextFilterResponse {
                    clean_text: None,
                    error: Some(err_msg),
                };
                if sender
                    .send(Message::Text(serde_json::to_string(&resp).unwrap().into()))
                    .await
                    .is_err()
                {
                    break;
                }
                continue;
            }
        };

        let (reply_tx, reply_rx) = oneshot::channel();
        let job = TextFilterJob {
            text: req.text,
            reply: reply_tx,
        };

        if worker.tx.send(job).is_err() {
            let resp = TextFilterResponse {
                clean_text: None,
                error: Some("Text worker stopped".to_string()),
            };
            let _ = sender
                .send(Message::Text(serde_json::to_string(&resp).unwrap().into()))
                .await;
            continue;
        }

        let resp = match reply_rx.await {
            Ok(Ok(clean)) => TextFilterResponse {
                clean_text: Some(clean),
                error: None,
            },
            Ok(Err(e)) => TextFilterResponse {
                clean_text: None,
                error: Some(e.to_string()),
            },
            Err(_) => TextFilterResponse {
                clean_text: None,
                error: Some("Text worker dropped job".to_string()),
            },
        };

        if sender
            .send(Message::Text(serde_json::to_string(&resp).unwrap().into()))
            .await
            .is_err()
        {
            break;
        }
    }
}

#[cfg(test)]
#[path = "tests/server_test.rs"]
mod tests;
