//! The main application state and event loop.

use crate::config::*;
use crate::gui::{AppMode, AppState, Bridge, GuiCommand};
use crate::oxide_source::MediaInput;
use crate::pipeline_manager::PipelineManager;
use crate::pts_offset::SyncState;
use crate::renderer::Renderer;
use crossbeam_channel::{Receiver, unbounded};
use hfm_media::coordination::{AudioClock, BufferingFlag, PlaybackState, SeekGeneration};
use hfm_media::pipeline::SeekDelta;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

pub(crate) struct App {
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    pipeline_manager: PipelineManager,

    audio_clock: Arc<AudioClock>,
    buffering: Arc<BufferingFlag>,
    audio_clear_requested: Arc<AtomicBool>,

    has_audio: bool,
    frame_count: u32,
    fps_timer: Instant,
    last_frame: Option<Vec<u8>>,
    last_seek_time: Instant,

    state: Arc<Mutex<AppState>>,
    bridge: Bridge,
    cmd_rx: Receiver<GuiCommand>,
    sync_state: SyncState,
    volume_atomic: Arc<AtomicU8>,
    start_instant: Instant,
    pending_seek_preview: bool,
}

impl App {
    pub(crate) fn new() -> Self {
        let (cmd_tx, cmd_rx) = unbounded();
        let bridge = Bridge::new(cmd_tx);
        let state = Arc::new(Mutex::new(AppState::default()));
        let volume_atomic = Arc::new(AtomicU8::new(state.lock().volume.get()));
        let generation = Arc::new(SeekGeneration::new());
        let audio_clock = Arc::new(AudioClock::new());
        let buffering = Arc::new(BufferingFlag::new(true));
        let audio_clear_requested = Arc::new(AtomicBool::new(false));

        // Create the state atomic (Stopped initially)
        let state_atomic = Arc::new(AtomicU8::new(PlaybackState::Stopped.into()));

        let pipeline_manager = PipelineManager::new(
            generation.clone(),
            audio_clock.clone(),
            buffering.clone(),
            audio_clear_requested.clone(),
            volume_atomic.clone(),
            state_atomic.clone(),
        );

        Self {
            window: None,
            renderer: None,
            pipeline_manager,
            audio_clock,
            buffering,
            audio_clear_requested,
            has_audio: false,
            frame_count: 0,
            fps_timer: Instant::now(),
            last_frame: None,
            last_seek_time: Instant::now(),
            state,
            bridge,
            cmd_rx,
            sync_state: SyncState::new(),
            volume_atomic,
            start_instant: Instant::now(),
            pending_seek_preview: false,
        }
    }

    fn start_pipeline_with_input(&mut self, input: MediaInput) {
        self.state.lock().mode = AppMode::Playback;
        self.state.lock().is_loading = true;
        self.sync_state.reset();

        let (video_backend, audio_backend, vocal_model, filter_enabled, audio_enabled) = {
            let state = self.state.lock();
            (
                state.video_backend,
                state.audio_backend,
                state.vocal_model,
                state.video_filter_enabled,
                state.audio_processing_enabled,
            )
        };

        match self.pipeline_manager.restart(
            input,
            video_backend,
            audio_backend,
            vocal_model,
            filter_enabled,
            audio_enabled,
        ) {
            Ok(duration) => {
                self.state.lock().total_duration_ns = duration;
                self.has_audio = self.pipeline_manager.has_audio;
                if !self.has_audio {
                    self.buffering.set(false);
                }
                self.state.lock().playback_state = PlaybackState::Playing;
                self.start_instant = Instant::now();
            }
            Err(e) => {
                eprintln!("Restart failed: {}", e);
                let mut state = self.state.lock();
                state.log_lines.push(e);
                state.mode = AppMode::Setup;
                state.playback_state = PlaybackState::Paused;
                state.is_loading = false;
            }
        }
    }

    fn handle_gui_command(&mut self, cmd: GuiCommand) {
        match cmd {
            GuiCommand::LoadVideo(path) => {
                let mut state = self.state.lock();
                state.video_path = Some(path);
                state.stream_url.clear();
                state.resolved_media = None;
                // Don't restart automatically – wait for ConfirmSetup.
            }
            GuiCommand::StreamResolved(result) => {
                self.state.lock().is_resolving_url = false;
                match result {
                    Ok(media) => {
                        {
                            let mut state = self.state.lock();
                            state.log_lines.push(format!("Loaded: {}", media.title));
                            state.resolved_media = Some(media.clone());
                        }
                        self.start_pipeline_with_input(MediaInput::Stream(media));
                    }
                    Err(e) => {
                        eprintln!("Stream resolve failed: {}", e);
                        self.state.lock().log_lines.push(e);
                    }
                }
            }
            GuiCommand::SearchCompleted(result) => {
                let mut state = self.state.lock();
                state.is_searching = false;
                match result {
                    Ok(results) => {
                        state.search_results = results;
                        state.search_error = None;
                    }
                    Err(e) => {
                        eprintln!("YouTube search failed: {}", e);
                        state.search_error = Some(e);
                    }
                }
            }
            GuiCommand::ToggleVideoFilter => {
                let mut state = self.state.lock();
                state.video_filter_enabled = !state.video_filter_enabled;
            }
            GuiCommand::ToggleAudioProcessing => {
                let mut state = self.state.lock();
                state.audio_processing_enabled = !state.audio_processing_enabled;
            }
            GuiCommand::ChangeVideoBackend(backend) => {
                self.state.lock().video_backend = backend;
            }
            GuiCommand::ChangeAudioBackend(backend) => {
                self.state.lock().audio_backend = backend;
            }
            GuiCommand::ChangeVocalModel(model) => {
                self.state.lock().vocal_model = model;
            }
            GuiCommand::TogglePlayPause => {
                let can_toggle = self.state.lock().is_video_loaded();
                if !can_toggle {
                    eprintln!("Cannot toggle play/pause: no video loaded");
                    return;
                }
                self.sync_state.reset();

                let current_state = self.state.lock().playback_state;
                match current_state {
                    PlaybackState::Playing => {
                        if let Err(e) = self.pipeline_manager.pause_playback() {
                            eprintln!("Pause failed: {}", e);
                        } else {
                            self.state.lock().playback_state = PlaybackState::Paused;
                        }
                    }
                    PlaybackState::Paused => {
                        if self.pipeline_manager.is_video_eos() {
                            self.last_seek_time =
                                Instant::now() - Duration::from_millis(SEEK_DEBOUNCE_MS);
                            self.trigger_seek(SeekDelta::Backward(i64::MAX as u64));
                        }
                        if let Err(e) = self.pipeline_manager.resume_playback() {
                            eprintln!("Resume failed: {}", e);
                        } else {
                            self.state.lock().playback_state = PlaybackState::Playing;
                        }
                    }
                    _ => {} // Stopped – ignore
                }
            }
            GuiCommand::Seek(delta) => {
                self.trigger_seek(delta);
            }
            GuiCommand::VolumeUp(step) => {
                let mut state = self.state.lock();
                state.volume.step_up(step);
                self.volume_atomic
                    .store(state.volume.get(), Ordering::Release);
            }
            GuiCommand::VolumeDown(step) => {
                let mut state = self.state.lock();
                state.volume.step_down(step);
                self.volume_atomic
                    .store(state.volume.get(), Ordering::Release);
            }
            GuiCommand::ConfirmSetup => {
                let (stream_url, cached_media, selected_path) = {
                    let state = self.state.lock();
                    (
                        state.stream_url.trim().to_string(),
                        state.resolved_media.clone(),
                        state.video_path.clone(),
                    )
                };

                if !stream_url.is_empty() {
                    if let Some(media) = cached_media {
                        self.start_pipeline_with_input(MediaInput::Stream(media));
                    } else {
                        let mut state = self.state.lock();
                        if !state.is_resolving_url {
                            state.is_resolving_url = true;
                            state
                                .log_lines
                                .push(format!("Resolving stream: {stream_url}"));
                            self.bridge.resolve_stream_url(stream_url);
                        }
                    }
                    return;
                }

                let video_path = if let Some(path) = selected_path {
                    path
                } else {
                    #[cfg(not(feature = "no-default-video"))]
                    {
                        let default_path = format!(
                            "{}/../hfm-media/assets/video_with_music.mp4",
                            env!("CARGO_MANIFEST_DIR")
                        );
                        std::path::PathBuf::from(default_path)
                    }
                    #[cfg(feature = "no-default-video")]
                    {
                        let mut state = self.state.lock();
                        eprintln!("No video selected. Choose a file or enter a Stream URL.");
                        state
                            .log_lines
                            .push("No video selected. Choose a file or enter a Stream URL.".into());
                        state.mode = AppMode::Setup;
                        return;
                    }
                };

                self.state.lock().video_path = Some(video_path.clone());
                self.start_pipeline_with_input(MediaInput::File(video_path));
            }
            GuiCommand::BackToSetup => {
                self.pipeline_manager.stop();
                let mut state = self.state.lock();
                state.mode = AppMode::Setup;
                state.current_time_ns = 0;
                state.total_duration_ns = 0;
                state.playback_state = PlaybackState::Paused;
                state.is_loading = false;
                // Reset fallback clock when going back to setup
                self.start_instant = Instant::now();
                self.pending_seek_preview = false;
                self.sync_state.reset();
                self.last_frame = None;
            }
        }
    }

    fn trigger_seek(&mut self, delta: SeekDelta) {
        let now = Instant::now();
        if now - self.last_seek_time < Duration::from_millis(SEEK_DEBOUNCE_MS) {
            return;
        }
        self.last_seek_time = now;

        let target_ns = {
            let mut state = self.state.lock();
            let current = state.current_time_ns as i64;
            let max_ns = state.total_duration_ns as i64;
            let target = (current + delta.to_i64()).clamp(0, max_ns) as u64;
            state.current_time_ns = target;
            target
        };

        self.sync_state.reset();
        self.audio_clock.seek_to(target_ns);
        let is_paused = self.state.lock().playback_state == PlaybackState::Paused;
        self.pending_seek_preview = is_paused;
        if self.has_audio {
            self.buffering.set(true);
            self.audio_clear_requested.store(true, Ordering::SeqCst);
        }
        if let Err(e) = self.pipeline_manager.seek(delta) {
            eprintln!("Seek failed: {}", e);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let window = Arc::new(
            event_loop
                .create_window(
                    winit::window::WindowAttributes::default()
                        .with_title("hfm-player")
                        .with_inner_size(winit::dpi::LogicalSize::new(1024, 660)),
                )
                .unwrap(),
        );
        self.window = Some(window.clone());

        let renderer = pollster::block_on(Renderer::new(window));
        self.renderer = Some(renderer);

        // Start in Setup mode
        self.state.lock().mode = AppMode::Setup;
        self.window.as_ref().unwrap().request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.handle_window_event(&event);
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::RedrawRequested => {
                let renderer = self.renderer.as_mut().unwrap();
                let state = self.state.clone();
                let bridge = &self.bridge;
                let is_source_eos = self.pipeline_manager.is_source_eos();
                let is_video_eos = self.pipeline_manager.is_video_eos();

                let (playback_state, now) = {
                    let mut s = state.lock();
                    let raw_now = if self.audio_clock.is_initialized() {
                        self.audio_clock.now_ns()
                    } else {
                        self.start_instant.elapsed().as_nanos() as u64
                    };
                    let now = if s.playback_state == PlaybackState::Playing
                        && is_source_eos
                        && raw_now <= s.current_time_ns
                    {
                        s.current_time_ns.saturating_add(16_666_667)
                    } else {
                        raw_now
                    };
                    s.current_time_ns = if s.total_duration_ns > 0 {
                        now.min(s.total_duration_ns)
                    } else {
                        now
                    };
                    (s.playback_state, s.current_time_ns)
                };

                let mut frame_to_render = self.last_frame.clone();

                let can_advance = playback_state == PlaybackState::Playing
                    && (!self.has_audio || !self.pipeline_manager.is_buffering() || is_source_eos);

                if can_advance {
                    if let Some(front_pts) = self.pipeline_manager.peek_video_pts() {
                        let adjusted_pts = self.sync_state.adjust_pts(front_pts, now);
                        let delta = adjusted_pts - now as i64;

                        if (!self.audio_clock.is_initialized()
                            || is_source_eos
                            || delta <= SYNC_TOLERANCE_NS)
                            && let Some(frame) = self.pipeline_manager.pop_processed_frame()
                        {
                            frame_to_render = Some(frame.data);
                            if state.lock().is_loading {
                                state.lock().is_loading = false;
                            }
                            self.last_frame = frame_to_render.clone();
                            self.frame_count += 1;
                            if self.fps_timer.elapsed() >= Duration::from_secs(1) {
                                println!("Video FPS: {}", self.frame_count);
                                self.frame_count = 0;
                                self.fps_timer = Instant::now();
                            }
                        }
                    } else if is_video_eos && self.pipeline_manager.pause_playback().is_ok() {
                        let mut s = state.lock();
                        s.playback_state = PlaybackState::Paused;
                        if s.total_duration_ns > 0 {
                            s.current_time_ns = s.total_duration_ns;
                        }
                    }
                } else if playback_state == PlaybackState::Paused
                    && self.pending_seek_preview
                    && let Some(frame) = self.pipeline_manager.pop_processed_frame()
                {
                    frame_to_render = Some(frame.data);
                    self.last_frame = frame_to_render.clone();
                    self.pending_seek_preview = false;
                }

                renderer.render(frame_to_render, state, bridge);

                self.window.as_ref().unwrap().request_redraw();
            }

            WindowEvent::Resized(size) => {
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.resize(size.width, size.height);
                }
            }

            WindowEvent::KeyboardInput {
                event:
                    winit::event::KeyEvent {
                        logical_key: winit::keyboard::Key::Named(named_key),
                        state: winit::event::ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                let delta = match named_key {
                    winit::keyboard::NamedKey::ArrowLeft => {
                        Some(SeekDelta::Backward(SEEK_DELTA_NS as u64))
                    }
                    winit::keyboard::NamedKey::ArrowRight => {
                        Some(SeekDelta::Forward(SEEK_DELTA_NS as u64))
                    }
                    _ => None,
                };

                if let Some(delta) = delta {
                    self.trigger_seek(delta);
                }
            }

            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            self.handle_gui_command(cmd);
        }
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }
}
