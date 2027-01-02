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

- [x] **Actor / worker-thread model ownership (zero nested locks) (`crates/hfm-server`):** Own each ML model exclusively on a dedicated background worker thread and communicate over bounded `crossbeam_channel` channels (`ServerState` holds `RwLock<Option<WorkerHandle>>`; dropping the sender terminates the worker and frees RAM/VRAM immediately).
- [x] **Single shared Vision worker with priority channels (`crates/hfm-server`):** Share one `PeopleSegFilter` across `/ws/media` (high-priority `video_tx`) and `/ws/image` (normal-priority `image_tx`) via `select_biased!`, always draining `video_tx` before `image_tx`, with single-flight auto-load on first request.
- [x] **Network & CLI launch modes (`crates/hfm-server/src/main.rs`):** Default bind `127.0.0.1:8377`, opt-in `--lan` CLI flag / UI toggle to bind `0.0.0.0:8377` and display the host's LAN IP (`http://192.168.x.x:8377`), plus `--daemon` CLI flag for headless mode without `eframe`.
- [x] **Per-launch auth token & discovery file (`crates/hfm-server/src/auth.rs`):** Generate a random 32-hex-char token on startup, write `{ port, token }` to `<config_dir>/hfm/server.json`, and require bearer or `?token=` auth on all `/ws/*` and `/models/*` routes while keeping `/health` public.
- [x] **Lazy / on-demand model endpoints (`crates/hfm-server/src/server.rs`):** Implement `GET /models/status` and `POST /models/toggle` (`vision`, `text`) plus per-model Load/Unload controls in the `eframe` UI.
- [x] **Control panel UI/UX polish & CLI overrides (`crates/hfm-server`):**
  - **UI/UX overhaul (`eframe` `0.38.1`, split into `cli.rs` / `theme.rs` / `gui.rs`):** High-contrast dark slate theme with `1.15×` UI scale, grouped cards, status pill badge, right-aligned primary/danger buttons, editable port (`1024..=65535`), live active `/ws/image` & `/ws/media` client counts, active execution backend labels (`OpenVINO` / `DirectML` / `CoreML` / `CPU`), and expandable log drawer with Copy/Clear controls.
  - **Progressive disclosure:** Hide the Auth Token and LAN IP URL unless **Allow LAN access (0.0.0.0)** is enabled, since loopback extensions authenticate automatically.
  - **CLI & network ergonomics:** Add `--port <u16>` and `--help` flags (`cli.rs`) plus friendly `AddrInUse` bind-conflict error messages (`server.json` already persists tokens across restarts, so `--token`/`HFM_TOKEN` overrides were omitted).
  - **Window close guard:** Intercept window close requests while the server is running and show a `"Stop & Close"` / `"Cancel"` confirmation modal so closing the GUI doesn't silently interrupt active browser filtering.
  - **Windows console gating:** Gate `#![windows_subsystem = "windows"]` behind a `gui-subsystem` Cargo feature so CLI flags (`--daemon`, `--lan`, `--port`, `--help`) output normally in PowerShell/CMD.
- [x] **Implement `/ws/image` endpoint (`crates/hfm-server/src/ws_image.rs`):**
  - Accept downscaled image payloads (`192×192` RGBA or PNG/WebP bytes + request ID) over WebSocket using a 13-byte binary header `[req_id: u64 LE][format: u8 (0 = Raw RGBA, 1 = WebP/PNG)][width: u16 LE][height: u16 LE]` + payload.
  - Dispatch `PeopleSegFilter::person_coverage_ratio` via `image_tx` to the Vision worker and return JSON `{ id, safe: bool, coverage: f32 }`.
- [x] **Evolve `extensions/hfm-text-filter` -> `extensions/hfm-extension` & ship Image Filter UI:**
  - **Popup (`entrypoints/popup/`):** Master enable toggle, per-site allowlist, configurable `serverUrl` + `authToken` (defaulting to `http://127.0.0.1:8377`, editable for LAN/mobile), `/health` + `/models/status` server indicator, and feature toggles (**Images**, **Video**, **Text**).
  - **Background WebSocket bridge & CORS-safe fetcher (`entrypoints/background.ts`):** Route `/ws/*` and `/models/*` connections through the background service worker so `https://` pages do not hit Mixed Content blocks when connecting to `ws://` on LAN IPs. Perform `fetch` + `createImageBitmap` + `192×192` `OffscreenCanvas` downscaling inside `background.ts` (using `host_permissions` to include browser session cookies and avoid cross-origin tainted canvas errors), backed by a viewport-prioritized concurrency queue (max 4 in-flight).
  - **Zero-flash image content script (`entrypoints/content.ts`):**
    - Inject CSS immediately at `document_start` on allowlisted sites to blur `<img>` / `background-image` elements by default until verified safe (`[data-hfm-safe="1"]`), preventing flash of unfiltered content.
    - Use `MutationObserver` + `IntersectionObserver` to process visible/newly added images, send URLs to `background.ts`, and unblur when `/ws/image` returns `safe: true`.
- [x] **Extension permissions & Clippy pass (`extensions/hfm-extension` & `crates/hfm-ml` / `crates/hfm-server`):**
  - Verified Manifest V3 `permissions` (`activeTab`, `scripting`, `storage`) and `host_permissions` (`<all_urls>`) in `wxt.config.ts`, removed redundant dummy `audio_enabled` model toggle, and resolved all workspace Clippy warnings (`cargo clippy --workspace --all-targets`).
- [x] **Split `crates/hfm-gui` from `crates/hfm-server`:** Separated `hfm-server` into a pure headless daemon (`--port`, `--lan`, `--vision-backend`, `--audio-backend`, `--audio-model`, plus `/server/*` and `/models/config` control endpoints) and `crates/hfm-gui` into a standalone `eframe` remote control panel capable of spawning, attaching to, running in background (closing the GUI with zero taskbar entry), and shutting down `hfm-server`.

---

## 3. Web Video & Audio Player (`hfm-media` + `/ws/media` + `player.html`)
Goal: Move media demuxing, `yt-dlp`, and A/V sync into `hfm-media`, stream filtered frames/audio to an extension tab, and retire `crates/hfm-player`.

- [x] **Move `oxide_source.rs` and `ytdlp.rs` from `hfm-player` into `hfm-media`:**
  - Keep `OxideSource` (muxed + split adaptive streams) and `ytdlp` resolution (`yt-dlp` + `qjs`) pure Rust inside `hfm-media`.
  - *(Note: `vaapi` / `vulkan-video` / `videotoolbox` features enabled in `Cargo.toml`; runtime hardware decode check tracked in Section 5.)*
- [x] **Create headless `MediaSession` in `hfm-media` (`crates/hfm-media/src/session.rs`):**
  - Refactor `crates/hfm-player/src/pipeline_manager.rs` into a headless `MediaSession` inside `hfm-media` (removing `cpal`, `winit`, `wgpu`, `egui`, and `rfd` dependencies).
  - Preserve `MediaBuffer`, `SlotPool`, `AudioClock`, `SeekGeneration`, and `SEMANTICS.md` invariants.
  - **Fix trailing video speed-up after audio EOF:** Anchor video PTS pacing to a monotonic wall-clock fallback once audio hits EOS so trailing video frames play at `1.0×` native FPS instead of draining fast.
- [x] **Implement `/ws/media` endpoint (`crates/hfm-server/src/ws_media.rs`):**
  - Accept JSON control messages (`load_url`, `load_browser_file`, `play`, `pause`, `seek`, `set_filters` for blackout & vocal isolation).
  - Stream binary frames (`960×540` raw RGBA on loopback or fast JPEG/WebP-encoded frames on LAN to fit Wi-Fi bandwidth + `pts_ns`) and binary audio chunks (`44.1 kHz` stereo `f32` PCM + `pts_ns`) to the connected tab.
  - Immediately stop `MediaSession` decode/ML threads and free `SlotPool` buffers when the `player.html` WebSocket disconnects or closes.
- [x] **Enforce server-wide single active `/ws/media` session (`crates/hfm-server/src/ws_media.rs`):** Reject duplicate `/ws/media` connections via atomic `ServerState::try_acquire_media_session` (`MediaSessionGuard`) with a clear JSON error so multiple open tabs cannot run duplicate decode/ML pipelines simultaneously.
- [x] **Build extension player tab (`extensions/hfm-extension/entrypoints/player/`):**
  - **"Open Media Player"** button added to `entrypoints/popup/`.
  - `player.html`: Renders video frames to `<canvas>` (`putImageData`), plays PCM audio via a ring-buffered `AudioWorkletProcessor`, reports played audio frames back to drive `AudioClock`/scrubber sync, and provides HTML/CSS transport controls + `<input type="file">` drag-and-drop / File System Access API for local files.
  - **Browser runtime handling:** Resume `AudioContext` on user gesture (`audioCtx.resume()`), keep audio playback and frame draining decoupled from `requestAnimationFrame` so background tab throttling does not stall A/V sync, and verify Manifest V3 CSP in `wxt.config.ts` for `AudioWorkletProcessor`.
  - **In-tab telemetry & error drawer (`player.html`):** Collapsible stats & log drawer (toggled cleanly via the toolbar **Stats & Logs** button and auto-opened on server errors) showing live video FPS, audio chunks, playback state, and streamed server errors.
  - **Video interception in `content.ts`:**
    - Generic `<video>` detector (`MutationObserver` + `play` listener / floating "Filter Video" badge) that pauses native playback and opens `player.html?url=<window.location.href>`.
    - Thin YouTube SPA handler (`yt-navigate-finish` on `/watch` and `/shorts/`, ignoring hover previews inside `ytd-video-preview`).
- [x] **Retire `crates/hfm-player`:**
  - Removed `crates/hfm-player` from workspace `Cargo.toml` (the standalone desktop version remains preserved at tags `2026.12.26` and `archive/pre-unified-server`).

---

## 4. Text Filter Upgrade (`crates/hfm-text` + `crates/hfm-ml` + `/ws/text`)
Goal: Extract text filtering into a dedicated crate and replace `bart-base-detox` (`OpenRAIL++`) with a permissive, fast CPU pipeline—shipping **Phase 4A** (classical `skl2onnx` binary gate + in-place blur) first, followed by **Phase 4B** (`60M` `T5-small` distillation on flagged blocks) later.

### Phase 4A — Fast Classical Gate & In-Place Blur (Ship First)
- [ ] **1. Extract text filtering into `crates/hfm-text`:**
  - Mirror `crates/hfm-media` by moving text chunking, sliding context windows (`[n-2..n]`), lexical rules, and filtering policy orchestration out of `crates/hfm-server` / `crates/hfm-ml` into a standalone `crates/hfm-text` crate (keeping ONNX session ownership in `hfm-ml`).
- [ ] **2. Curate classification dataset, hard negatives & Golden Regression Eval Set:**
  - Combine clean real-world technical/article excerpts (`safe: true`) with **contextual hard negatives** (non-exhaustive: rubbing alcohol, Islamic rulings on intoxicants, labeled `safe: true` to prevent keyword false positives) and `safe: false` examples (profanity, `shirk`/`kufr`, intoxicants, immodest content, and so on).
  - Lock a fixed **Golden Regression Eval Set** (`must_pass` + `must_flag` examples) to gate every exported `.onnx` model before deployment.
- [ ] **3. Train & integrate Stage 1 classical binary gate (`TF-IDF` + Linear `skl2onnx`) (`crates/hfm-ml/src/text/` & `crates/hfm-text`):**
  - Add a dev-only Python training script (`train_text_gate.py` using `scikit-learn` word + char n-grams + Logistic Regression/Linear SVM -> `skl2onnx`, `<5 MB` ONNX, `<1 s` local CPU training, `<0.5 ms` Rust `ort` inference) outputting a single binary `safe: bool` decision, paired with deterministic lexical overrides in `crates/hfm-text`.
  - Document the new model/pipeline and licenses in `THIRD_PARTY_LICENSES.md`.
- [ ] **4. Wire `/ws/text`, viewport-queued in-place blur & retire `extensions/hfm-text-filter`:**
  - Skip `<pre>`/`<code>` elements in `content.ts`, queue visible text blocks via `IntersectionObserver` (`≤512` tokens per chunk, bounded concurrency) to `/ws/text` (using existing `auth.rs` / `server.json` auth), leave `safe: true` blocks untouched, and blur `safe: false` blocks in-place (with click-to-reveal original text).
  - Delete `extensions/hfm-text-filter` once integrated into `extensions/hfm-extension`.

### Phase 4B — Automatic Distillation on Flagged Blocks (Drop-In Upgrade Later)
- [ ] **5. Fine-tune & plug in Stage 2 distiller (`T5-small` / `Flan-T5-small` `60M` INT8 ONNX, `Apache-2.0`, `~60 MB` RAM, `~15–30 ms` CPU):**
  - Generate synthetic `(noisy/harmful input -> "[SUMMARY: <clean factual takeaway>]" | "[NO_INFO]")` pairs via teacher-LLM perturbation around real technical paragraphs + pure noise samples, registering `[NO_INFO]` as a single special token ID so pure noise decodes in 1 step.
  - Fine-tune on Colab/Kaggle T4 and plug into `crates/hfm-text` *only* when Stage 1 returns `safe: false`:
    - **Input:** Single flagged text chunk (`≤512` tokens, `<pre>`/`<code>` blocks already stripped).
    - **Output contract:** Either `[NO_INFO]` (blurring the block in place with `[No useful info]`) or `[SUMMARY: ...]` containing 1–2 neutral sentences with *only* the safe factual/technical points (replacing the block's text in place, with click-to-reveal original).

---

## 5. Performance, Memory, Packaging & Misc (`xtask`)
- [ ] **Profile `yt-dlp` + QuickJS (`qjs`) YouTube URL resolution latency (`crates/hfm-media/src/ytdlp.rs`):** Measure stage-by-stage timings (subprocess spawn, `qjs` JS challenge execution, format extraction, and stream open) to identify why opening YouTube videos takes a long time and cache/optimize flags where possible.
- [ ] **Create OpenVINO `.so` symlinks in `target/debug` and `target/release` (per benchmarks doc):** Replicate `xtask`'s Linux OpenVINO `.so` symlink setup directly inside `target/debug` and `target/release` (e.g., via `build.rs` or a dev setup script) so `cargo run` / `cargo test` binaries work out of the box without running `xtask` first, and append the benchmark results/notes into `TODO.md` (or `BENCHMARKS.md`).
- [ ] **Investigate ~30%+ idle-model CPU usage during video playback (`crates/hfm-media/src/oxide_source.rs`):** Verify whether `oxideav`'s `StreamDecoder` is actually selecting hardware decoding (`vaapi` / `vulkan-video` / `videotoolbox`) vs. falling back to CPU software decode, log the active decoder name, and profile `oxideav_pixfmt::convert` + nearest-neighbor scaling overhead.
- [ ] **Verify OpenVINO graph optimization level (`crates/hfm-ml/src/config.rs`):**
  - Benchmark `GraphOptimizationLevel::Disable` vs. `GraphOptimizationLevel::Level1` for `ExecutionProvider::OpenVINO` (per OpenVINO recommendations) and update `default_optimization_level()` if latency or cold-start improves.
- [ ] **Profile heap & RSS memory (~2+ GB):** Run `heaptrack` or `DHAT` on `hfm-server` (comparing idle daemon vs. Vision-only vs. Vision+Audio active) to identify what holds ~2+ GB RSS (OpenVINO compiled GPU contexts, `SlotPool`/`MediaBuffer` capacities, or `oxideav` buffers).
- [ ] **Evaluate `PPHumanSeg` INT8 quantization (`crates/hfm-ml`):** Benchmark `human_segmentation_pphumanseg_2023mar_int8.onnx` vs. FP32 across CPU (AVX2/VNNI) and GPU (OpenVINO / DirectML) for both latency and mask accuracy; also explore reducing non-human false positives (confidence thresholding / temporal smoothing).
- [ ] **Future audio ML (`crates/hfm-ml::audio`):** Add female-to-male voice pitch/gender classification and conversion while passing male speech through untouched.
- [x] **Update & harden `xtask` (`xtask/src/pack/`):**
  - [x] Replace `hfm-player` packaging config with `hfm-server` (building with `--features gui-subsystem` on Windows, bundling the GUI `hfm-server` launcher + `lib/hfm-server-core` with self-contained `data/` state, OpenVINO libraries on Linux, `yt-dlp` + `qjs`, ONNX models into `dist/hfm-server/` + archive, and separate unpacked + zipped Chrome/Firefox WXT extension bundles into `dist/`).
  - [x] Gate `needs_openvino` to `cfg!(target_os = "linux")` (matching `crates/hfm-ml/Cargo.toml` and `SessionConfig::video_default()`, since Windows uses DirectML and macOS uses CoreML).
  - [x] Replace the Rust `tar` crate extraction with built-in system `tar -xzf` (available natively on Linux, macOS, and Windows 10+) so Intel's OpenVINO `.tgz` archives never fail on PAX/extended headers.
  - [x] Host `dttnet_vocals.onnx` at a direct download URL so `xtask` fetches and caches it automatically on clean machines/CI without requiring a manual Python export first.
  - Note: If Apple `ld` hits symbol errors on `hfm-server` under `[profile.final-release]` (`lto = "fat"`), override `CARGO_PROFILE_FINAL_RELEASE_LTO=thin` on macOS.
- [ ] **Workspace cleanup & full Clippy gate:** Remove unused dependencies left over from `crates/hfm-text-filter` -> `crates/hfm-server` and run `cargo clippy --workspace --all-targets -- -D warnings`.
- [ ] **Debug ergonomics:** Enable `parking_lot` background deadlock detector in debug builds.
- [ ] **Optional selective person blackout for webpage images (`/ws/image` + `content.ts`):** When `safe == false`, optionally return the `192×192` 1-bit segmentation mask (`4,608` bytes, avoiding full-res image round-trip bandwidth and `srcset` breakage) and composite a blackout mask overlay onto the native-resolution `<img>` in `content.ts`.
- [ ] **Hybrid Semantic Filtering Exploration (Frozen Translators + Laptop-Trained `skl2onnx` Heads):**
  - *Design rule:* Do not run pure classical ML on raw pixels or waveforms, and avoid stacking heavy deep models. Keep `PPHumanSeg` + `VocalSepFilter` as-is for Phase 4A; prototype these candidates in standalone scripts under `crates/hfm-ml/tools/` first (`Apache-2.0` / `MIT` compatible weights only).
  - [ ] **Audio Semantic Censoring (`VocalSepFilter` -> Edge ASR -> Phase 4A `hfm-text`):**
    - Benchmark quantized `Moonshine-tiny` vs. `Whisper-tiny` (+ CTC word-timestamp alignment, with custom forbidden-word boosting) on isolated vocals from `VocalSepFilter` (`4.46 s` hop, running in the `~3.7 s` iGPU/CPU idle slack).
    - Route transcribed segments directly through the Phase 4A `TF-IDF` + Linear `skl2onnx` gate (reusing the webpage text model) and apply a `10 ms` cosine fade mute over flagged `[start_sample, end_sample]` spans.
  - [ ] **Vision Medium-Grid Blackout Probe (`Stride 8` / Upsampled Spatial Grid + `skl2onnx`):**
    - Benchmark frozen `DINOv3-ConvNeXt-Tiny` / `MobileNetV4` (`Stride 8`, `28×28` grid) vs. `DINOv2-small` (`16×16` patch grid + pure-Rust Joint Bilateral Upsampling to `64×64–96×96`) paired with a laptop-trained multi-class `skl2onnx` linear head (`< 2 s` CPU training) to black out custom haram objects (statues/idols, alcohol) alongside or in place of `PPHumanSeg` (throttled to ~1 FPS keyframes + tracking in `/ws/media`).
