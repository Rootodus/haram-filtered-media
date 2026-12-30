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
- [x] **Lazy / on-demand model endpoints (`crates/hfm-server/src/server.rs`):** Implement `GET /models/status` and `POST /models/toggle` (`vision`, `audio`, `text`) plus per-model Load/Unload controls in the `eframe` UI.
- [ ] **Control panel UI/UX polish, CLI overrides & broadcast error forwarding (`crates/hfm-server`):**
  - *(Done: Copy Token button with toast + expandable Show/Hide/Clear log drawer.)*
  - **UI/UX overhaul (`eframe`):**
    - Replace raw separator stacking with clean grouped cards (`egui::Frame::group`), status pill badge, right-aligned action buttons, and tighter vertical layout without dead bottom space.
    - **Progressive disclosure / collapsibles:** Only reveal the **Auth Token** and **LAN IP URL** (with one-click **Copy LAN URL** & **Copy Token** buttons) when **Allow LAN access (0.0.0.0)** is enabled (or inside an expandable `"Advanced / Auth Token"` header for localhost), since loopback extensions authenticate automatically.
    - Display live active `/ws/image` & `/ws/media` client counts, loaded model RAM/VRAM & active execution backend (`OpenVINO` / `DirectML` / `CoreML` / `CPU`), and an `"Open Media Player"` button.
  - **CLI & network ergonomics:** Add `--port <u16>` (with a clear bind-conflict error banner/message) and `--token <string>` / `HFM_TOKEN` env var override so LAN/mobile setups don't have to re-paste a rotating token after server restarts, plus runtime LAN toggle error recovery if binding `0.0.0.0` fails.
  - **Window & tray behavior:** Warn/confirm before closing the `eframe` window if `/ws/*` clients are actively connected (or offer minimize-to-tray / keep-running mode) so closing the GUI doesn't silently kill active browser filtering.
  - **Windows console gating:** Gate `#![windows_subsystem = "windows"]` behind a `gui-subsystem` Cargo feature (enabled only by `xtask`) or attach parent console on Windows so CLI flags (`--daemon`, `--lan`, `--help`) and startup tokens still output in PowerShell/CMD.
  - **Broadcast error forwarding:** Forward unsolicited background runtime/pipeline errors as JSON messages to all connected `/ws/*` clients alongside the `eframe` expandable log drawer (with Copy Logs / Clear Logs controls).
- [x] **Implement `/ws/image` endpoint (`crates/hfm-server/src/ws_image.rs`):**
  - Accept downscaled image payloads (`192×192` RGBA or PNG/WebP bytes + request ID) over WebSocket using a 13-byte binary header `[req_id: u64 LE][format: u8 (0 = Raw RGBA, 1 = WebP/PNG)][width: u16 LE][height: u16 LE]` + payload.
  - Dispatch `PeopleSegFilter::person_coverage_ratio` via `image_tx` to the Vision worker and return JSON `{ id, safe: bool, coverage: f32 }`.
- [x] **Evolve `extensions/hfm-text-filter` -> `extensions/hfm-extension` & ship Image Filter UI:**
  - **Popup (`entrypoints/popup/`):** Master enable toggle, per-site allowlist, configurable `serverUrl` + `authToken` (defaulting to `http://127.0.0.1:8377`, editable for LAN/mobile), `/health` + `/models/status` server indicator, and feature toggles (**Images**, **Video**, **Text**) wired to `/models/toggle`.
  - **Background WebSocket bridge & CORS-safe fetcher (`entrypoints/background.ts`):** Route `/ws/*` and `/models/*` connections through the background service worker so `https://` pages do not hit Mixed Content blocks when connecting to `ws://` on LAN IPs. Perform `fetch` + `createImageBitmap` + `192×192` `OffscreenCanvas` downscaling inside `background.ts` (using `host_permissions` to include browser session cookies and avoid cross-origin tainted canvas errors), backed by a viewport-prioritized concurrency queue (max 4 in-flight).
  - **Zero-flash image content script (`entrypoints/content.ts`):**
    - Inject CSS immediately at `document_start` on allowlisted sites to blur `<img>` / `background-image` elements by default until verified safe (`[data-hfm-safe="1"]`), preventing flash of unfiltered content.
    - Use `MutationObserver` + `IntersectionObserver` to process visible/newly added images, send URLs to `background.ts`, and unblur when `/ws/image` returns `safe: true`.
- [ ] **Extension permissions & Clippy pass (`extensions/hfm-extension` & `crates/hfm-ml` / `crates/hfm-server`):**
  - *(Done: `chrome.storage.local` persistence and `<all_urls>` host permissions + runtime permission grant banner verified in `wxt.config.ts` and `popup/main.ts`.)*
  - Verify Manifest V3 `host_permissions` (`http://127.0.0*`, `http://localhost/*`, `http://192.168.*/*`, `http://10.*/*`, `http://172.16.*/*`, `<all_urls>`) if tightening permissions, and clean up Clippy warnings in `hfm-ml` and `hfm-server` (`cargo clippy --workspace --all-targets`).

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
- [ ] **Enforce server-wide single active `/ws/media` session (`crates/hfm-server/src/ws_media.rs`):** Reject new `/ws/media` connections with a clear JSON error or cleanly preempt the prior session so multiple open tabs cannot run duplicate decode/ML pipelines simultaneously.
- [x] **Build extension player tab (`extensions/hfm-extension/entrypoints/player/`):**
  - **"Open Media Player"** button added to `entrypoints/popup/`.
  - `player.html`: Renders video frames to `<canvas>` (`putImageData`), plays PCM audio via a ring-buffered `AudioWorkletProcessor`, reports played audio frames back to drive `AudioClock`/scrubber sync, and provides HTML/CSS transport controls + `<input type="file">` drag-and-drop / File System Access API for local files.
  - **Browser runtime handling:** Resume `AudioContext` on user gesture (`audioCtx.resume()`), keep audio playback and frame draining decoupled from `requestAnimationFrame` so background tab throttling does not stall A/V sync, and verify Manifest V3 CSP in `wxt.config.ts` for `AudioWorkletProcessor`.
  - **In-tab telemetry & error drawer (`player.html`):** Collapsible stats & log drawer showing live video FPS, audio chunks, playback state, and streamed server errors.
  - **Video interception in `content.ts`:**
    - Generic `<video>` detector (`MutationObserver` + `play` listener / floating "Filter Video" badge) that pauses native playback and opens `player.html?url=<window.location.href>`.
    - Thin YouTube SPA handler (`yt-navigate-finish` on `/watch` and `/shorts/`, ignoring hover previews inside `ytd-video-preview`).
- [x] **Retire `crates/hfm-player`:**
  - Removed `crates/hfm-player` from workspace `Cargo.toml` (the standalone desktop version remains preserved at tags `2026.12.26` and `archive/pre-unified-server`).

---

## 4. Text Filter Upgrade (`crates/hfm-ml` + `/ws/text`)
Goal: Replace the placeholder detox model with a permissively licensed model capable of catching broader semantic categories beyond profanity.

- [ ] **Replace `s-nlp/bart-base-detox` (`crates/hfm-ml/src/text/`):**
  - Swap `bart-base-detox` (`OpenRAIL++` use-restriction license, profanity-only scope) for a permissive (`MIT` / `Apache-2.0`) model/classifier capable of detecting broader harmful/immodest semantic categories (explicit descriptions, romance/erotica, etc.) alongside regex fallback.
  - Document the new model and license in `THIRD_PARTY_LICENSES.md`.
- [ ] **Wire `/ws/text` in `crates/hfm-server` and text DOM observer in `extensions/hfm-extension`:**
  - Connect `MutationObserver` text node batching on allowlisted sites to `/ws/text` (requiring per-launch auth token).
  - Retire `extensions/hfm-text-filter` once text filtering is integrated into `extensions/hfm-extension`.

---

## 5. Performance, Memory, Packaging & Misc (`xtask`)
- [ ] **Investigate ~30%+ idle-model CPU usage during video playback (`crates/hfm-media/src/oxide_source.rs`):** Verify whether `oxideav`'s `StreamDecoder` is actually selecting hardware decoding (`vaapi` / `vulkan-video` / `videotoolbox`) vs. falling back to CPU software decode, log the active decoder name, and profile `oxideav_pixfmt::convert` + nearest-neighbor scaling overhead.
- [ ] **Verify OpenVINO graph optimization level (`crates/hfm-ml/src/config.rs`):**
  - Benchmark `GraphOptimizationLevel::Disable` vs. `GraphOptimizationLevel::Level1` for `ExecutionProvider::OpenVINO` (per OpenVINO recommendations) and update `default_optimization_level()` if latency or cold-start improves.
- [ ] **Profile heap & RSS memory (~2+ GB):** Run `heaptrack` or `DHAT` on `hfm-server` (comparing idle daemon vs. Vision-only vs. Vision+Audio active) to identify what holds ~2+ GB RSS (OpenVINO compiled GPU contexts, `SlotPool`/`MediaBuffer` capacities, or `oxideav` buffers).
- [ ] **Evaluate `PPHumanSeg` INT8 quantization (`crates/hfm-ml`):** Benchmark `human_segmentation_pphumanseg_2023mar_int8.onnx` vs. FP32 across CPU (AVX2/VNNI) and GPU (OpenVINO / DirectML) for both latency and mask accuracy; also explore reducing non-human false positives (confidence thresholding / temporal smoothing).
- [ ] **Future audio ML (`crates/hfm-ml::audio`):** Add female-to-male voice pitch/gender classification and conversion while passing male speech through untouched.
- [ ] **Update & harden `xtask` (`xtask/src/pack/`):**
  - Replace `hfm-player` packaging config with `hfm-server` (building with `--features gui-subsystem` on Windows, bundling `hfm-server` launcher + core binary, OpenVINO libraries on Linux, `yt-dlp` + `qjs`, ONNX models, and the built WXT extension from `extensions/hfm-extension` into one distribution archive).
  - Gate `needs_openvino` to `cfg!(target_os = "linux")` (matching `crates/hfm-ml/Cargo.toml` and `SessionConfig::video_default()`, since Windows uses DirectML and macOS uses CoreML).
  - Replace the Rust `tar` crate extraction with built-in system `tar -xzf` (available natively on Linux, macOS, and Windows 10+) so Intel's OpenVINO `.tgz` archives never fail on PAX/extended headers.
  - Host `dttnet_vocals.onnx` at a direct download URL so `xtask` fetches and caches it automatically on clean machines/CI without requiring a manual Python export first.
  - Note: If Apple `ld` hits symbol errors on `hfm-server` under `[profile.final-release]` (`lto = "fat"`), override `CARGO_PROFILE_FINAL_RELEASE_LTO=thin` on macOS.
- [ ] **Workspace cleanup & full Clippy gate:** Remove unused dependencies left over from `crates/hfm-text-filter` -> `crates/hfm-server` and run `cargo clippy --workspace --all-targets -- -D warnings`.
- [ ] **Debug ergonomics:** Enable `parking_lot` background deadlock detector in debug builds.
- [ ] **Optional selective person blackout for webpage images (`/ws/image` + `content.ts`):** When `safe == false`, optionally return the `192×192` 1-bit segmentation mask (`4,608` bytes, avoiding full-res image round-trip bandwidth and `srcset` breakage) and composite a blackout mask overlay onto the native-resolution `<img>` in `content.ts`.

---

## AI Context Handoff Protocol (Repomix)
When wrapping up a task, hitting context limits, or handing off to a new chat session:
1. Update the checkboxes (`[x]`) and any relevant architectural notes in `TODO.md` first.
2. End your response with a **Next Chat Handoff** block containing:
   - A 2–3 sentence summary of what was just completed and the exact next task to tackle.
   - A single copy-pasteable `npx repomix` command scoped **only** to `TODO.md`, `SEMANTICS.md` (if invariant/pipeline rules apply), and the specific files/crates needed for the next task.

**Repomix CLI Rules (Strictly Follow):**
- **Always pass `-c repomix.clean.json`:** Do **not** run bare `npx repomix --include ...`, because Repomix concatenates CLI `--include` and `-i` arrays with the default `repomix.config.json` instead of overriding them. `repomix.clean.json` provides a clean slate (XML output + `.gitignore` only).
- **Keep `--include` tight:** List comma-separated paths/globs for only the files relevant to the upcoming task (e.g., `TODO.md,crates/hfm-media/src/**`).
- **Command Template:**
  ```bash
  npx repomix -c repomix.clean.json --include "TODO.md,<target-files-or-globs>"
  ```
