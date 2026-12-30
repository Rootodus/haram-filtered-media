//! WebSocket endpoint `/ws/image` for webpage image classification.

use std::sync::Arc;

use axum::{
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::IntoResponse,
};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::oneshot;

use crate::auth::RequireAuth;
use crate::protocol::{DEFAULT_MIN_PERSON_COVERAGE, ImageFilterResponse, ImageFrameRequest};
use crate::state::ServerState;
use crate::workers::ImageClassJob;

pub async fn ws_image_handler(
    _auth: RequireAuth,
    ws: WebSocketUpgrade,
    State(state): State<Arc<ServerState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_image_socket(socket, state))
}

async fn handle_image_socket(socket: WebSocket, state: Arc<ServerState>) {
    let _client_guard = ServerState::track_image_client(&state);
    let (mut sender, mut receiver) = socket.split();

    while let Some(Ok(msg)) = receiver.next().await {
        let Message::Binary(bytes) = msg else {
            continue;
        };

        // Decode header + payload (offload compressed image decoding to blocking pool)
        let req = match tokio::task::spawn_blocking(move || ImageFrameRequest::from_binary(&bytes))
            .await
        {
            Ok(Ok(req)) => req,
            Ok(Err(e)) => {
                let err_msg = format!("Invalid image payload: {e}");
                state.push_log(&err_msg);
                let resp = ImageFilterResponse {
                    id: 0,
                    safe: None,
                    coverage: None,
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
            Err(e) => {
                state.push_log(format!("Image decode task panicked: {e}"));
                continue;
            }
        };

        let req_id = req.id;

        // Ensure Vision worker is running (auto-loads on first request)
        let worker = match state.get_or_init_vision().await {
            Ok(w) => w,
            Err(e) => {
                let err_msg = format!("Vision model unavailable: {e}");
                state.push_log(&err_msg);
                let resp = ImageFilterResponse {
                    id: req_id,
                    safe: None,
                    coverage: None,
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
        let job = ImageClassJob {
            rgba: req.rgba,
            width: req.width,
            height: req.height,
            reply: reply_tx,
        };

        if worker.image_tx.send(job).is_err() {
            let resp = ImageFilterResponse {
                id: req_id,
                safe: None,
                coverage: None,
                error: Some("Vision worker stopped".to_string()),
            };
            let _ = sender
                .send(Message::Text(serde_json::to_string(&resp).unwrap().into()))
                .await;
            continue;
        }

        let resp = match reply_rx.await {
            Ok(Ok(coverage)) => ImageFilterResponse {
                id: req_id,
                safe: Some(coverage < DEFAULT_MIN_PERSON_COVERAGE),
                coverage: Some(coverage),
                error: None,
            },
            Ok(Err(e)) => {
                let err_msg = format!("Vision inference error: {e}");
                state.push_log(&err_msg);
                ImageFilterResponse {
                    id: req_id,
                    safe: None,
                    coverage: None,
                    error: Some(err_msg),
                }
            }
            Err(_) => ImageFilterResponse {
                id: req_id,
                safe: None,
                coverage: None,
                error: Some("Vision worker dropped job".to_string()),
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
