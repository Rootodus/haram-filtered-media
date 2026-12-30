//! WebSocket endpoint `/ws/media` for filtered video and audio playback.

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Result, anyhow};
use axum::{
    extract::{
        ConnectInfo, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::IntoResponse,
};
use futures_util::{SinkExt, StreamExt};
use hfm_media::oxide_source::{MediaInput, OxideSource, ReadSeek};
use hfm_media::pipeline::{HEIGHT, SeekDelta, VideoFrameProcessor, WIDTH};
use hfm_media::session::{MediaSession, MediaSessionConfig};
use hfm_media::ytdlp::{CodecPreference, resolve_url};
use hfm_ml::{VocalModel, VocalSepConfig};
use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};

use crate::auth::RequireAuth;
use crate::protocol::{
    MEDIA_AUDIO_FORMAT_F32LE, MEDIA_STREAM_AUDIO, MEDIA_STREAM_VIDEO, MEDIA_VIDEO_FORMAT_ENCODED,
    MEDIA_VIDEO_FORMAT_RGBA, MediaClientMsg, MediaServerMsg, build_media_packet,
};
use crate::state::ServerState;
use crate::workers::{VideoFrameJob, VisionWorker};

/// Routes video blackout inference through `ServerState`'s single shared `VisionWorker`
/// on the high-priority `video_tx` channel.
struct SharedVisionProcessor {
    worker: VisionWorker,
}

impl VideoFrameProcessor for SharedVisionProcessor {
    fn process_frame(&self, rgba: &mut [u8], width: u32, height: u32) -> Result<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let job = VideoFrameJob {
            rgba: rgba.to_vec(),
            width,
            height,
            reply: reply_tx,
        };
        self.worker
            .video_tx
            .send(job)
            .map_err(|_| anyhow!("Vision worker stopped"))?;

        let processed = reply_rx
            .blocking_recv()
            .map_err(|_| anyhow!("Vision worker dropped frame"))??;
        rgba.copy_from_slice(&processed);
        Ok(())
    }
}

/// Outbound byte-range read request sent from `BrowserFileReader` (blocking thread)
/// to the async WebSocket loop.
struct PendingRangeCmd {
    req_id: u64,
    offset: u64,
    length: usize,
    reply: oneshot::Sender<Result<Vec<u8>, String>>,
}

const READAHEAD_CHUNK_SIZE: usize = 256 * 1024; // 256 KiB read-ahead window

/// Implements `ReadSeek` for a browser-local `File` by fetching byte ranges over `/ws/media`.
struct BrowserFileReader {
    size: u64,
    pos: u64,
    next_req_id: AtomicU64,
    cmd_tx: mpsc::UnboundedSender<PendingRangeCmd>,
    cache_offset: u64,
    cache_data: Vec<u8>,
}

impl BrowserFileReader {
    fn new(size: u64, cmd_tx: mpsc::UnboundedSender<PendingRangeCmd>) -> Self {
        Self {
            size,
            pos: 0,
            next_req_id: AtomicU64::new(1),
            cmd_tx,
            cache_offset: 0,
            cache_data: Vec::new(),
        }
    }

    fn fill_cache(&mut self, offset: u64, min_len: usize) -> io::Result<()> {
        let remaining = self.size.saturating_sub(offset) as usize;
        if remaining == 0 {
            self.cache_offset = offset;
            self.cache_data.clear();
            return Ok(());
        }

        let want = min_len.max(READAHEAD_CHUNK_SIZE).min(remaining);
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = oneshot::channel();

        self.cmd_tx
            .send(PendingRangeCmd {
                req_id,
                offset,
                length: want,
                reply: reply_tx,
            })
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "WebSocket closed"))?;

        let data = reply_rx
            .blocking_recv()
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "Range request cancelled"))?
            .map_err(io::Error::other)?;

        self.cache_offset = offset;
        self.cache_data = data;
        Ok(())
    }
}

impl Read for BrowserFileReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.size {
            return Ok(0);
        }

        let cache_end = self.cache_offset + self.cache_data.len() as u64;
        if self.pos < self.cache_offset || self.pos >= cache_end {
            self.fill_cache(self.pos, buf.len())?;
        }

        if self.cache_data.is_empty() {
            return Ok(0);
        }

        let start = (self.pos - self.cache_offset) as usize;
        let available = self.cache_data.len().saturating_sub(start);
        let to_copy = buf.len().min(available);
        buf[..to_copy].copy_from_slice(&self.cache_data[start..start + to_copy]);
        self.pos += to_copy as u64;
        Ok(to_copy)
    }
}

impl Seek for BrowserFileReader {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let target: i64 = match style {
            SeekFrom::Start(off) => off as i64,
            SeekFrom::End(off) => self.size as i64 + off,
            SeekFrom::Current(off) => self.pos as i64 + off,
        };
        if target < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Negative seek position",
            ));
        }
        self.pos = target as u64;
        Ok(self.pos)
    }
}

fn build_audio_config(model: VocalModel) -> VocalSepConfig {
    let dev_fallback = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../hfm-media");
    let model_path = hfm_ml::resolve_asset_path(
        std::path::PathBuf::from("models").join(model.filename()),
        Some(&dev_fallback),
    );
    let provider = hfm_ml::SessionConfig::audio_default().provider;
    VocalSepConfig {
        model_path: model_path.to_string_lossy().to_string(),
        provider,
        spec: model.spec(),
    }
}

fn encode_video_payload(rgba: &[u8], is_loopback: bool) -> Result<(u8, Vec<u8>)> {
    if is_loopback {
        return Ok((MEDIA_VIDEO_FORMAT_RGBA, rgba.to_vec()));
    }

    let img = image::RgbaImage::from_raw(WIDTH, HEIGHT, rgba.to_vec())
        .ok_or_else(|| anyhow!("Invalid RGBA buffer dimensions"))?;
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut jpeg_buf = Vec::with_capacity(64 * 1024);
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_buf, 80);
    encoder.encode_image(&rgb)?;
    Ok((MEDIA_VIDEO_FORMAT_ENCODED, jpeg_buf))
}

pub async fn ws_media_handler(
    _auth: RequireAuth,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    ws: WebSocketUpgrade,
    State(state): State<Arc<ServerState>>,
) -> impl IntoResponse {
    let is_loopback = addr.ip().is_loopback();
    ws.on_upgrade(move |socket| handle_media_socket(socket, state, is_loopback))
}

async fn send_json(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    msg: &MediaServerMsg,
) -> bool {
    let text = serde_json::to_string(msg).unwrap();
    sender.send(Message::Text(text.into())).await.is_ok()
}

async fn open_browser_file(
    size: u64,
    ext_hint: Option<String>,
    range_tx: mpsc::UnboundedSender<PendingRangeCmd>,
    range_rx: &mut mpsc::UnboundedReceiver<PendingRangeCmd>,
    pending_ranges: &Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Vec<u8>, String>>>>>,
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    receiver: &mut futures_util::stream::SplitStream<WebSocket>,
) -> Result<OxideSource, String> {
    let reader: Box<dyn ReadSeek> = Box::new(BrowserFileReader::new(size, range_tx));
    let mut open_handle = tokio::task::spawn_blocking(move || {
        OxideSource::open_reader(reader, ext_hint.as_deref(), None)
    });

    loop {
        tokio::select! {
            res = &mut open_handle => {
                return res.map_err(|e| format!("Task error: {e}")).and_then(|r| r);
            }
            Some(cmd) = range_rx.recv() => {
                pending_ranges.lock().insert(cmd.req_id, cmd.reply);
                let msg = MediaServerMsg::ReadRange {
                    req_id: cmd.req_id,
                    offset: cmd.offset,
                    length: cmd.length,
                };
                if !send_json(sender, &msg).await {
                    return Err("Client disconnected".to_string());
                }
            }
            incoming = receiver.next() => {
                match incoming {
                    Some(Ok(Message::Binary(bytes))) if bytes.len() >= 8 => {
                        let req_id = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
                        if let Some(reply) = pending_ranges.lock().remove(&req_id) {
                            let _ = reply.send(Ok(bytes[8..].to_vec()));
                        }
                    }
                    None | Some(Err(_)) => return Err("Client disconnected".to_string()),
                    _ => {}
                }
            }
        }
    }
}

async fn start_session(
    state: &ServerState,
    source: OxideSource,
    title: String,
    vision: Option<bool>,
    audio: Option<bool>,
) -> Result<(MediaSession, MediaServerMsg), String> {
    let worker = state
        .get_or_init_vision()
        .await
        .map_err(|e| format!("Vision worker failed: {e}"))?;

    let session = tokio::task::spawn_blocking(move || {
        MediaSession::start(
            Box::new(source),
            MediaSessionConfig {
                video_processor: Some(Arc::new(SharedVisionProcessor { worker })),
                audio_config: Some(build_audio_config(VocalModel::default())),
                video_filter_enabled: vision.unwrap_or(true),
                audio_filter_enabled: audio.unwrap_or(true),
            },
        )
    })
    .await
    .map_err(|e| format!("Session start failed: {e}"))?;

    tracing::info!(
        title = %title,
        duration_ms = session.duration_ns() / 1_000_000,
        has_audio = session.has_audio(),
        "MediaSession started"
    );

    let msg = MediaServerMsg::Loaded {
        title,
        duration_ns: session.duration_ns(),
        has_audio: session.has_audio(),
    };
    Ok((session, msg))
}

#[allow(clippy::too_many_arguments)]
async fn handle_text_command(
    text: &str,
    state: &ServerState,
    session: &mut Option<MediaSession>,
    eos_sent: &mut bool,
    range_tx: &mpsc::UnboundedSender<PendingRangeCmd>,
    range_rx: &mut mpsc::UnboundedReceiver<PendingRangeCmd>,
    pending_ranges: &Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Vec<u8>, String>>>>>,
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    receiver: &mut futures_util::stream::SplitStream<WebSocket>,
) -> Result<Option<MediaServerMsg>, String> {
    let cmd: MediaClientMsg =
        serde_json::from_str(text).map_err(|e| format!("Invalid JSON: {e}"))?;
    match &cmd {
        MediaClientMsg::AudioProgress { .. } | MediaClientMsg::FileRangeData { .. } => {}
        other => tracing::debug!(?other, "ws_media client command"),
    }
    match cmd {
        MediaClientMsg::LoadUrl {
            url,
            prefer_h264,
            vision,
            audio,
        } => {
            session.take();
            *eos_sent = false;

            let pref = if prefer_h264.unwrap_or(true) {
                CodecPreference::PreferH264
            } else {
                CodecPreference::BestAvailable
            };

            let resolved = tokio::task::spawn_blocking(move || resolve_url(&url, pref))
                .await
                .map_err(|e| format!("Task error: {e}"))??;

            let title = resolved.title.clone();
            let source = tokio::task::spawn_blocking(move || {
                OxideSource::open(&MediaInput::Stream(resolved))
            })
            .await
            .map_err(|e| format!("Task error: {e}"))??;

            let (new_session, loaded) = start_session(state, source, title, vision, audio).await?;
            *session = Some(new_session);
            Ok(Some(loaded))
        }

        MediaClientMsg::LoadBrowserFile {
            name,
            size,
            vision,
            audio,
        } => {
            session.take();
            pending_ranges.lock().clear();
            *eos_sent = false;

            let ext_hint = std::path::Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_string);

            let source = Box::pin(open_browser_file(
                size,
                ext_hint,
                range_tx.clone(),
                range_rx,
                pending_ranges,
                sender,
                receiver,
            ))
            .await?;

            let (new_session, loaded) = start_session(state, source, name, vision, audio).await?;
            *session = Some(new_session);
            Ok(Some(loaded))
        }

        MediaClientMsg::FileRangeData { req_id, error, .. } => {
            if let Some(reply) = pending_ranges.lock().remove(&req_id) {
                let _ = reply.send(Err(error.unwrap_or_else(|| "Range read failed".to_string())));
            }
            Ok(None)
        }

        MediaClientMsg::Play => {
            if let Some(s) = session.as_mut() {
                if s.is_eos() {
                    *eos_sent = false;
                    let back = s.duration_ns().max(s.current_clock_ns());
                    let _ = s.seek(SeekDelta::Backward(back));
                }
                s.play();
            }
            Ok(None)
        }

        MediaClientMsg::Pause => {
            if let Some(s) = session.as_mut() {
                s.pause();
            }
            Ok(None)
        }

        MediaClientMsg::Seek { delta_ns } => {
            *eos_sent = false;
            let Some(s) = session.as_mut() else {
                return Ok(None);
            };
            let delta = if delta_ns >= 0 {
                SeekDelta::Forward(delta_ns as u64)
            } else {
                SeekDelta::Backward(delta_ns.unsigned_abs())
            };
            s.seek(delta)?;
            Ok(None)
        }

        MediaClientMsg::SetFilters { vision, audio } => {
            if let Some(s) = session.as_ref() {
                if let Some(v) = vision {
                    s.set_video_filter_enabled(v);
                }
                if let Some(a) = audio {
                    s.set_audio_filter_enabled(a);
                }
            }
            Ok(None)
        }

        MediaClientMsg::AudioProgress { frames } => {
            if let Some(s) = session.as_ref() {
                s.report_audio_played(frames);
            }
            Ok(None)
        }
    }
}

async fn pump_media_tick(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    session: &mut MediaSession,
    is_loopback: bool,
    eos_sent: &mut bool,
) -> bool {
    while let Some(chunk) = session.poll_audio_chunk() {
        let pcm_bytes: &[u8] = bytemuck::cast_slice(&chunk.samples);
        let pkt = build_media_packet(
            MEDIA_STREAM_AUDIO,
            MEDIA_AUDIO_FORMAT_F32LE,
            chunk.pts_ns,
            chunk.generation,
            pcm_bytes,
        );
        if sender.send(Message::Binary(pkt.into())).await.is_err() {
            return false;
        }
    }

    if let Some(frame) = session.poll_video_frame() {
        match encode_video_payload(&frame.data, is_loopback) {
            Ok((fmt, payload)) => {
                let pkt = build_media_packet(
                    MEDIA_STREAM_VIDEO,
                    fmt,
                    frame.pts.0,
                    frame.seek_gen,
                    &payload,
                );
                if sender.send(Message::Binary(pkt.into())).await.is_err() {
                    return false;
                }
            }
            Err(e) => {
                if !send_json(
                    sender,
                    &MediaServerMsg::Error {
                        message: format!("Frame encode error: {e}"),
                    },
                )
                .await
                {
                    return false;
                }
            }
        }
    }

    if session.is_eos() && !*eos_sent {
        tracing::info!(
            clock_ms = session.current_clock_ns() / 1_000_000,
            audio_eos = session.is_audio_eos(),
            video_eos = session.is_video_eos(),
            "MediaSession reached EOS"
        );
        *eos_sent = true;
        session.pause();
        return send_json(sender, &MediaServerMsg::Eos).await;
    }

    true
}

async fn handle_media_socket(socket: WebSocket, state: Arc<ServerState>, is_loopback: bool) {
    let _client_guard = ServerState::track_media_client(&state);
    let (mut sender, mut receiver) = socket.split();

    let Some(_media_guard) = ServerState::try_acquire_media_session(&state) else {
        let _ = send_json(
            &mut sender,
            &MediaServerMsg::Error {
                message: "Another media player session is already active. Close the other player tab first.".to_string(),
            },
        )
        .await;
        let _ = sender.close().await;
        return;
    };

    let (range_tx, mut range_rx) = mpsc::unbounded_channel::<PendingRangeCmd>();
    let pending_ranges: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Vec<u8>, String>>>>> =
        Arc::new(Mutex::new(HashMap::new()));

    let mut session: Option<MediaSession> = None;
    let mut eos_sent = false;

    let mut tick = tokio::time::interval(std::time::Duration::from_millis(8));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut state_tick = tokio::time::interval(std::time::Duration::from_millis(200));
    state_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            Some(cmd) = range_rx.recv() => {
                pending_ranges.lock().insert(cmd.req_id, cmd.reply);
                let msg = MediaServerMsg::ReadRange {
                    req_id: cmd.req_id,
                    offset: cmd.offset,
                    length: cmd.length,
                };
                if !send_json(&mut sender, &msg).await {
                    break;
                }
            }

            incoming = receiver.next() => {
                let Some(Ok(msg)) = incoming else { break };
                match msg {
                    Message::Binary(bytes) if bytes.len() >= 8 => {
                        let req_id = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
                        if let Some(reply) = pending_ranges.lock().remove(&req_id) {
                            let _ = reply.send(Ok(bytes[8..].to_vec()));
                        }
                    }
                    Message::Text(text) => {
                        let reply = match Box::pin(handle_text_command(
                            &text,
                            &state,
                            &mut session,
                            &mut eos_sent,
                            &range_tx,
                            &mut range_rx,
                            &pending_ranges,
                            &mut sender,
                            &mut receiver,
                        ))
                        .await
                        {
                            Ok(msg) => msg,
                            Err(message) => Some(MediaServerMsg::Error { message }),
                        };
                        if let Some(msg) = reply
                            && !send_json(&mut sender, &msg).await
                        {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }

            _ = tick.tick(), if session.is_some() => {
                if !pump_media_tick(&mut sender, session.as_mut().unwrap(), is_loopback, &mut eos_sent).await {
                    break;
                }
            }

            _ = state_tick.tick(), if session.is_some() => {
                let s = session.as_mut().unwrap();
                tracing::trace!(
                    state = ?s.playback_state(),
                    buffering = s.is_buffering(),
                    clock_ms = s.current_clock_ns() / 1_000_000,
                    audio_eos = s.is_audio_eos(),
                    video_eos = s.is_video_eos(),
                    "state_tick"
                );
                let msg = MediaServerMsg::State {
                    state: format!("{:?}", s.playback_state()),
                    buffering: s.is_buffering(),
                    position_ns: s.current_clock_ns(),
                };
                if !send_json(&mut sender, &msg).await {
                    break;
                }
            }
        }
    }
}
