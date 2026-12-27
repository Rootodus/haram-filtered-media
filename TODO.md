# Project TODO

> **Architectural Direction:**
> Retiring the standalone `wgpu`/`egui` desktop media player (`crates/hfm-player`, archived at tags `2026.12.26` and `archive/pre-unified-server`) and unifying all filtering (image, video/audio, and text) into **one Rust server (`crates/hfm-server`)** (supporting both localhost `127.0.0.1` and opt-in LAN `0.0.0.0` access for mobile/secondary devices) paired with **one WXT browser extension (`extensions/hfm-extension`)**.
>
> **Why:**
> - Users stay inside their normal browser workflow (YouTube, Reddit, X, etc.) for search, browsing, inline image/text filtering, and video playback in an extension-hosted tab (`player.html`) instead of juggling separate apps.
> - Heavy ML inference (`PPHumanSeg`, `DTTNet`/`UVR-MDX-NET`, text models), `yt-dlp`, and `oxideav` remain native on the host PC/laptop for full hardware acceleration (DirectML/OpenVINO/CoreML), shared model memory, CORS/DRM bypass, and offloading filtering for mobile browsers.
> - One binary + one extension prevents duplicate model RAM allocations, multiple ports/auth tokens, DOM mutation races, and redundant `xtask` runtime bundles.
>
> **Execution Priority Order:**
> 1. **Core ML & Server Foundation** (`hfm-ml` consolidation + `hfm-server` shell)
> 2. **Image Filter** (`/ws/image` + extension DOM blur/unblur — highest immediate utility)
> 3. **Web Video/Audio Player** (`hfm-media` headless session + `/ws/media` + `player.html` tab + `hfm-player` retirement)
> 4. **Text Filter** (replace `bart-base-detox` + `/ws/text` — deferred last due to broader semantic filtering requirements)
> 5. **Optimization, Telemetry & Packaging** (`xtask` update + memory/INT8 tuning)

---

## 1. Core ML Consolidation (`crates/hfm-ml`)
Goal: Make `hfm-ml` the sole crate owning ONNX Runtime sessions, execution providers, and model implementations across vision, audio, and text.

- [x] **Consolidate `PeopleSegFilter` and `BartDetoxFilter` into `hfm-ml`.**
- [x] **Gate `ort` `openvino` feature to Linux only (`crates/hfm-ml/Cargo.toml` & `crates/hfm-ml/src/engine.rs`):** Keep `openvino` restricted to `target_os = "linux"` (with `directml` on Windows and `coreml` on Apple), because `ort` prebuilt binaries do not bundle multiple GPU execution providers together and fail to link on Windows.
- [x] **Move `spectrogram_sep.rs` from `hfm-media` into `hfm-ml::audio`:**
  - Move `crates/hfm-media/src/ml/spectrogram_sep.rs` -> `crates/hfm-ml/src/audio/spectrogram_sep.rs` (moving `realfft` dependency to `crates/hfm-ml/Cargo.toml`).
  - Re-export `VocalModel`, `SpectrogramModelSpec`, `SpectrogramSepConfig`, `StereoStftProcessor`, and `spawn_spectrogram_sep_worker` from `hfm-media::ml` temporarily so `hfm-player` stays green until Phase 3 retires it.
- [x] **Extend `PeopleSegFilter` (`crates/hfm-ml/src/vision/peopleseg.rs`) for static webpage images:**
  - Keep `filter_frame(&self, rgba: &mut [u8], width: u32, height: u32) -> Result<()>` for in-place video blackout.
  - Add `person_coverage_ratio(&self, rgba: &[u8], width: u32, height: u32) -> Result<f32>` (and `contains_person(..., min_coverage: f32) -> Result<bool>`) returning the fraction of pixels exceeding `mask_threshold` so `/ws/image` can classify webpage images without loading a second model.

---

## 2. Unified Server (`crates/hfm-server`) & Image Filter (`extensions/hfm-extension`)
Goal: Evolve `crates/hfm-text-filter` into `crates/hfm-server` and `extensions/hfm-text-filter` into `extensions/hfm-extension`, shipping **Image Filtering** first (with localhost default + opt-in LAN support).

- [ ] **Rename/evolve `crates/hfm-text-filter` -> `crates/hfm-server`:**
  - **Actor / worker-thread model ownership (zero nested locks):** Never wrap ML models in `Arc<Mutex<Option<Box<dyn ...>>>>`. Own each model exclusively on a dedicated background worker thread and communicate over bounded `tokio::sync::mpsc` channels (`ServerState` holds `RwLock<Option<WorkerHandle>>`; dropping the sender terminates the worker and frees RAM/VRAM immediately).
  - **Single shared Vision worker with priority channels:** Share one `PeopleSegFilter` across `/ws/media` (high-priority `video_tx`) and `/ws/image` (normal-priority `image_tx`), always draining `video_rx.try_recv()` before pulling from `image_rx`. Auto-load on first request (guarded by a single-flight init lock) and unload explicitly via `/models/toggle`.
  - **Network & CLI launch modes (`main.rs`):**
    - Default bind `127.0.0.1:8377`, with an opt-in `--lan` CLI flag / UI toggle to bind `0.0.0.0:8377` and display the host's LAN IP (`http://192.168.x.x:8377`) for pairing mobile/secondary devices.
    - Default UI: Compact `eframe`/`egui` control panel (Start/Stop, port & LAN IP display, auth token copy, loaded models + RAM "Unload" buttons, and an "Open Media Player" button).
    - Headless: `--daemon` CLI flag that skips `eframe` and runs the Axum server directly in the background.
  - **Expandable log & error viewer:** Route runtime/ML/pipeline errors into an expandable log drawer inside the `eframe` control panel (and forward them as JSON error messages to connected `/ws/*` clients) so warnings and failures remain visible without a console window.
  - **Per-launch auth token & discovery file:** Generate a random secret token on startup and write `{ port, token }` to an OS app-data/config path for local discovery (and display in UI for mobile pairing); strictly require bearer or `?token=` auth on all `/ws/*` and `/models/*` endpoints while keeping `/health` public.
  - **Lazy / on-demand model endpoints:** Implement `GET /models/status` and `POST /models/toggle` (`vision`, `audio`, `text`) so users can load or drop individual ONNX sessions from the extension popup or `egui` window to reclaim RAM at any time.
- [ ] **Implement `/ws/image` endpoint (`crates/hfm-server`):**
  - Accept downscaled image payloads (`192×192` RGBA or PNG/WebP bytes + request ID) over WebSocket using a 13-byte binary header `[req_id: u64 LE][format: u8 (0 = Raw RGBA, 1 = WebP/PNG)][width: u16 LE][height: u16 LE]` + payload (raw RGBA on loopback to hit `PeopleSegFilter`'s fast path; WebP on LAN to save Wi-Fi bandwidth).
  - Dispatch `PeopleSegFilter::contains_person` / `person_coverage_ratio` via `image_tx` to the Vision worker and return JSON `{ id, safe: bool, coverage: f32 }`.
- [ ] **Evolve `extensions/hfm-text-filter` -> `extensions/hfm-extension` & ship Image Filter UI:**
  - **Popup (`entrypoints/popup/`):** Master enable toggle, per-site allowlist, configurable `serverUrl` + `authToken` (defaulting to `http://127.0.0.1:8377`, editable for LAN/mobile), `/health` server status indicator, feature toggles (**Images**, **Video**, **Text**) wired to `/models/toggle`, and **"Open Media Player"** button.
  - **Background WebSocket bridge & CORS-safe fetcher (`entrypoints/background.ts`):** Route `/ws/*` and `/models/*` connections through the background service worker so `https://` pages do not hit Mixed Content blocks when connecting to `ws://` on LAN IPs. Perform `fetch` + `createImageBitmap` + `192×192` `OffscreenCanvas` downscaling inside `background.ts` (using `host_permissions` to include browser session cookies and avoid cross-origin tainted canvas errors), backed by a viewport-prioritized concurrency queue (max 4 in-flight).
  - **Zero-flash image content script (`entrypoints/content.ts`):**
    - Inject CSS immediately at `document_start` on allowlisted sites to blur `<img>` / `background-image` elements by default until verified safe (`[data-hfm-safe="1"]`), preventing flash of unfiltered content.
    - Use `MutationObserver` + `IntersectionObserver` to process visible/newly added images, send URLs to `background.ts`, and unblur when `/ws/image` returns `safe: true`.

---

## 3. Web Video & Audio Player (`hfm-media` + `/ws/media` + `player.html`)
Goal: Move media demuxing, `yt-dlp`, and A/V sync into `hfm-media`, stream filtered frames/audio to an extension tab, and retire `crates/hfm-player`.

- [ ] **Move `oxide_source.rs` and `ytdlp.rs` from `hfm-player` into `hfm-media`:**
  - Keep `OxideSource` (muxed + split adaptive streams) and `ytdlp` resolution (`yt-dlp` + `qjs`) pure Rust inside `hfm-media`.
  - Check whether `oxideav` exposes hardware-accelerated video decode (VAAPI / D3D11VA / VideoToolbox) to offload 1080p CPU decoding.
- [ ] **Create headless `MediaSession` in `hfm-media`:**
  - Refactor `crates/hfm-player/src/pipeline_manager.rs` into a headless `MediaSession` inside `hfm-media` (removing `cpal`, `winit`, `wgpu`, `egui`, and `rfd` dependencies).
  - Preserve `MediaBuffer`, `SlotPool`, `AudioClock`, `SeekGeneration`, and `SEMANTICS.md` invariants.
  - **Fix trailing video speed-up after audio EOF:** Anchor video PTS pacing to a monotonic wall-clock fallback once audio hits EOS so trailing video frames play at `1.0×` native FPS instead of draining fast.
- [ ] **Implement `/ws/media` endpoint (`crates/hfm-server`):**
  - Accept JSON control messages (`load_url`, `load_file_path` / uploaded stream, `play`, `pause`, `seek`, `set_filters` for blackout & vocal isolation).
  - Stream binary frames (`960×540` raw RGBA on loopback or fast JPEG/WebP-encoded frames on LAN to fit Wi-Fi bandwidth + `pts_ns`) and binary audio chunks (`44.1 kHz` stereo `f32` PCM + `pts_ns`) to the connected tab.
- [ ] **Build extension player tab (`extensions/hfm-extension/entrypoints/player/`):**
  - `player.html`: Renders video frames to `<canvas>` (`putImageData` / WebGL2), plays PCM audio via a ring-buffered `AudioWorkletProcessor`, reports played audio frames back to drive `AudioClock`/scrubber sync, and provides HTML/CSS transport controls + `<input type="file">` drag-and-drop for local files.
  - **In-tab telemetry & error drawer (`player.html`):** Include a collapsible stats & log drawer showing live video FPS, ML inference latency / audio hop RTF, active execution backend/model, and streamed server errors so CPU vs. GPU performance can be compared directly in the browser.
  - **Video interception in `content.ts`:**
    - Generic `<video>` detector (`MutationObserver` + `play` listener / floating "Filter Video" badge) that pauses native playback and opens `player.html?url=<window.location.href>`.
    - Thin YouTube SPA handler (`yt-navigate-finish` on `/watch` and `/shorts/`, ignoring hover previews inside `ytd-video-preview`).
- [ ] **Retire `crates/hfm-player`:**
  - Once `/ws/media` + `player.html` reaches feature parity, remove `crates/hfm-player` from workspace `Cargo.toml` (the standalone desktop version remains preserved at tags `2026.12.26` and `archive/pre-unified-server`).

---

## 4. Text Filter Upgrade (`crates/hfm-ml` + `/ws/text`)
Goal: Replace the placeholder detox model with a permissively licensed model capable of catching broader semantic categories beyond profanity.

- [ ] **Replace `s-nlp/bart-base-detox` (`crates/hfm-ml/src/text/`):**
  - Swap `bart-base-detox` (`OpenRAIL++` use-restriction license, profanity-only scope) for a permissive (`MIT` / `Apache-2.0`) model/classifier capable of detecting broader harmful/immodest semantic categories (explicit descriptions, romance/erotica, etc.) alongside regex fallback.
  - Document the new model and license in `THIRD_PARTY_LICENSES.md`.
- [ ] **Wire `/ws/text` in `crates/hfm-server` and text DOM observer in `extensions/hfm-extension`:**
  - Connect `MutationObserver` text node batching on allowlisted sites to `/ws/text` (requiring per-launch auth token).

---

## 5. Performance, Memory & Packaging (`xtask`)
- [ ] **Verify OpenVINO graph optimization level (`crates/hfm-ml/src/config.rs`):**
  - Benchmark `GraphOptimizationLevel::Disable` vs. `GraphOptimizationLevel::Level1` for `ExecutionProvider::OpenVINO` (per OpenVINO recommendations) and update `default_optimization_level()` if latency or cold-start improves.
- [ ] **Profile heap & RSS memory (~2+ GB):** Run `heaptrack` or `DHAT` on `hfm-server` (comparing idle daemon vs. Vision-only vs. Vision+Audio active) to identify what holds ~2+ GB RSS (OpenVINO compiled GPU contexts, `SlotPool`/`MediaBuffer` capacities, or `oxideav` buffers).
- [ ] **Evaluate `PPHumanSeg` INT8 quantization (`crates/hfm-ml`):** Benchmark `human_segmentation_pphumanseg_2023mar_int8.onnx` vs. FP32 across CPU (AVX2/VNNI) and GPU (OpenVINO / DirectML) for both latency and mask accuracy; also explore reducing non-human false positives (confidence thresholding / temporal smoothing).
- [ ] **Future audio ML (`crates/hfm-ml::audio`):** Add female-to-male voice pitch/gender classification and conversion while passing male speech through untouched.
- [ ] **Update & harden `xtask` (`xtask/src/pack/`):**
  - Replace `hfm-player` packaging config with `hfm-server` (bundling `hfm-server` launcher + core binary, OpenVINO libraries on Linux, `yt-dlp` + `qjs`, and ONNX models into one distribution archive).
  - Gate `needs_openvino` to `cfg!(target_os = "linux")` (matching `crates/hfm-ml/Cargo.toml` and `SessionConfig::video_default()`, since Windows uses DirectML and macOS uses CoreML).
  - Replace the Rust `tar` crate extraction with built-in system `tar -xzf` (available natively on Linux, macOS, and Windows 10+) so Intel's OpenVINO `.tgz` archives never fail on PAX/extended headers.
  - Host `dttnet_vocals.onnx` at a direct download URL so `xtask` fetches and caches it automatically on clean machines/CI without requiring a manual Python export first.
  - Note: If Apple `ld` hits symbol errors on `hfm-server` under `[profile.final-release]` (`lto = "fat"`), override `CARGO_PROFILE_FINAL_RELEASE_LTO=thin` on macOS.
- [ ] **Debug ergonomics:** Enable `parking_lot` background deadlock detector in debug builds.
