use super::*;
use crate::protocol::{IMAGE_FORMAT_RGBA, IMAGE_HEADER_LEN, ImageFilterResponse};
use crate::workers::TextWorker;
use hfm_ml::text::filter::UppercaseFilter;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;

const TEST_TOKEN: &str = "test-secret-token-123";

async fn spawn_test_server() -> (u16, Arc<ServerState>) {
    let state = ServerState::new(TEST_TOKEN.to_string(), crate::cli::DEFAULT_PORT, false);
    *state.text.write() = Some(TextWorker::from_filter(UppercaseFilter::new()));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server_state = state.clone();
    tokio::spawn(async move {
        let _ = run_server(server_state, listener).await;
    });

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    (port, state)
}

#[tokio::test]
async fn test_ws_requires_valid_token() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let (port, _) = spawn_test_server().await;
    let mut req = format!("ws://127.0.0.1:{port}/ws/text")
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("Origin", "https://evil.example".parse().unwrap());

    let res = connect_async(req).await;
    assert!(
        res.is_err(),
        "Expected unauthorized WebSocket handshake from untrusted origin to fail"
    );
}

#[tokio::test]
async fn test_websocket_uppercase() {
    let (port, _) = spawn_test_server().await;
    let url = format!("ws://127.0.0.1:{port}/ws/text?token={TEST_TOKEN}");
    let (mut ws, _) = connect_async(url).await.expect("Failed to connect");

    let req = TextFilterRequest {
        text: "hello world".to_string(),
    };
    ws.send(WsMessage::Text(serde_json::to_string(&req).unwrap().into()))
        .await
        .unwrap();

    let msg = ws.next().await.unwrap().unwrap();
    if let WsMessage::Text(text) = msg {
        let resp: TextFilterResponse = serde_json::from_str(&text).unwrap();
        assert_eq!(resp.clean_text.unwrap(), "HELLO WORLD");
        assert!(resp.error.is_none());
    } else {
        panic!("Expected text message");
    }
}

#[tokio::test]
async fn test_websocket_invalid_json() {
    let (port, _) = spawn_test_server().await;
    let url = format!("ws://127.0.0.1:{port}/ws/text?token={TEST_TOKEN}");
    let (mut ws, _) = connect_async(url).await.expect("Failed to connect");

    ws.send(WsMessage::Text("not json".into())).await.unwrap();

    let msg = ws.next().await.unwrap().unwrap();
    if let WsMessage::Text(text) = msg {
        let resp: TextFilterResponse = serde_json::from_str(&text).unwrap();
        assert!(resp.clean_text.is_none());
        let err = resp.error.unwrap();
        assert!(
            err.contains("Invalid JSON"),
            "Expected error to mention 'Invalid JSON', got: {err}"
        );
    } else {
        panic!("Expected text message");
    }
}

#[tokio::test]
async fn test_ws_image_rejects_short_header() {
    let (port, _) = spawn_test_server().await;
    let url = format!("ws://127.0.0.1:{port}/ws/image?token={TEST_TOKEN}");
    let (mut ws, _) = connect_async(url).await.expect("Failed to connect");

    ws.send(WsMessage::Binary(vec![0u8; IMAGE_HEADER_LEN - 1].into()))
        .await
        .unwrap();

    let msg = ws.next().await.unwrap().unwrap();
    if let WsMessage::Text(text) = msg {
        let resp: ImageFilterResponse = serde_json::from_str(&text).unwrap();
        assert!(resp.safe.is_none());
        assert!(resp.error.unwrap().contains("too short"));
    } else {
        panic!("Expected text response");
    }
}

#[tokio::test]
async fn test_ws_image_rejects_mismatched_rgba_size() {
    let (port, _) = spawn_test_server().await;
    let url = format!("ws://127.0.0.1:{port}/ws/image?token={TEST_TOKEN}");
    let (mut ws, _) = connect_async(url).await.expect("Failed to connect");

    let mut frame = Vec::with_capacity(IMAGE_HEADER_LEN + 4);
    frame.extend_from_slice(&42u64.to_le_bytes());
    frame.push(IMAGE_FORMAT_RGBA);
    frame.extend_from_slice(&4u16.to_le_bytes());
    frame.extend_from_slice(&4u16.to_le_bytes());
    frame.extend_from_slice(&[0u8; 4]);

    ws.send(WsMessage::Binary(frame.into())).await.unwrap();

    let msg = ws.next().await.unwrap().unwrap();
    if let WsMessage::Text(text) = msg {
        let resp: ImageFilterResponse = serde_json::from_str(&text).unwrap();
        assert!(resp.safe.is_none());
        assert!(resp.error.unwrap().contains("mismatch"));
    } else {
        panic!("Expected text response");
    }
}
