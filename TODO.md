# Project TODO

> **Note:** Ordered roughly by dependency and risk reduction, not a strict lock. Independent tracks can be tackled in any order.

## 1. Measurement & ML Upgrades (`hfm-media`, `hfm-ml`)
- [x] **Consolidate ML models into `hfm-ml`:** Move `PeopleSegFilter` (`feature = "vision"`) and `BartDetoxFilter` (`feature = "text"`) into `hfm-ml` so all downstream crates share model implementations cleanly.
- [ ] Maybe set graph opt level to disable cuz openvino recomends so? Or keep at 1?
- [ ] Before continuing with others, analyze if `spectrogram_sep.rs` should be moved into `hfm-ml` so that no other crate has ml section and just merely imports from `hfm-ml`.
- [ ] **Evaluate `PPHumanSeg` INT8 quantization & static image inference (`hfm-ml`):**
  - Benchmark `human_segmentation_pphumanseg_2023mar_int8.onnx` vs. FP32 across CPU (AVX2/VNNI) and GPU backends (OpenVINO / DirectML), checking input tensor dtype (`f32` vs `u8`/`i8`) and accuracy.
  - Extend `PeopleSegFilter` (or add a static-image helper) to return person presence / mask coverage ratio (with configurable confidence/coverage thresholds) in addition to in-place RGBA frame blackout.
- [ ] **Check `oxideav` hardware video decode support:** Verify whether `oxideav` exposes hardware-accelerated video decoding (VAAPI / D3D11VA / VideoToolbox) to offload 1080p H.264 CPU decode work.
- [ ] **Profile heap & RSS memory usage (~2+ GB):** Use `heaptrack` or `DHAT` during playback (comparing 0-ML, `Cpu`, and `OpenVINO GPU`) to pinpoint what holds ~2+ GB RSS (OpenVINO compiled GPU contexts, `SlotPool`/`MediaBuffer` ring sizes, or `oxideav` frame buffers).
- [ ] **Improve person blackout accuracy:** Reduce `pphumanseg` non-human false positives (confidence thresholding, temporal smoothing, or a lighter modern segmentation ONNX model).
- [ ] **Add female-to-male voice conversion:** Classify voice pitch/gender and convert female speech to a natural male tone while passing male speech through untouched.

## 2. Text & Image Filter Servers + Extensions (`hfm-server`, `hfm-text-filter`, `hfm-image-filter`)
- [ ] **Extract shared Axum + `eframe` server boilerplate:** Pull the localhost Axum WebSocket server (`/ws`, `/health`, CORS, `spawn_blocking` inference dispatch, graceful shutdown) and `eframe` Start/Stop/Port control panel out of `hfm-text-filter` into a reusable crate or module shared by both `hfm-text-filter` and `hfm-image-filter`.
- [ ] **Build `hfm-image-filter` server + WXT browser extension:**
  - Create `crates/hfm-image-filter` using `hfm_ml::vision::PeopleSegFilter` + the shared Axum/`eframe` server.
  - Create `extensions/hfm-image-filter` (WXT) to replace the legacy Python/YOLOv8 prototype:
    - Blur images by default via CSS until verified safe.
    - Downscale/capture images in-browser (`OffscreenCanvas` to `192×192` or fetch with browser session cookies) and send over WebSocket instead of server-side URL fetching.
    - Use `MutationObserver` + `IntersectionObserver` instead of scroll/resize/interval polling.
- [ ] **Replace `bart-base-detox` model (`hfm-text-filter`):** Swap out `s-nlp/bart-base-detox` before distributing `hfm-text-filter`—both to avoid the `OpenRAIL++` use-restriction license in favor of a permissive (`MIT` / `Apache-2.0`) model and because profanity-only detoxification cannot catch broader semantic categories (e.g., immodest/explicit descriptions, romance/erotica, or non-profane harmful themes). After that, add licensing stuff to `THIRD_PARTY_LICENSES.md`.
- [ ] **Finish text-filter browser extension (`extensions/hfm-text-filter`):** Complete WXT extension integration with the `hfm-text-filter` Axum WebSocket server (including per-launch auth token).

## 3. Player UI & Diagnostics (`hfm-player`)
- [ ] **Fix trailing video speed-up after audio EOF (`SyncState` / `app.rs`):** Anchor video PTS pacing to a monotonic wall-clock fallback once the audio clock stops advancing (or when trailing audio samples finish early) so remaining video frames continue playing at `1.0×` native FPS instead of draining at `60 Hz` vsync.
- [ ] **Route runtime errors to GUI:** Capture pipeline/ML errors and forward them to `AppState` instead of dropping to `stdout`/`stderr` when `only-gui-no-console` is enabled.
- [ ] **In-app performance telemetry:** Surface live metrics (video FPS, audio hop latency / RTF, active backend/model) in the player UI so users can compare CPU vs. iGPU runtimes and models directly.
- [ ] **Polish playback window & log viewer:** Refine the playback window layout/controls and add an expandable log drawer so runtime warnings, errors, and telemetry remain accessible without a terminal.

## 4. Backlog / Nice-to-Have
- [ ] Enable `parking_lot` background deadlock detector in debug builds.
- [ ] Consolidate playback timing/underrun state transitions in `pipeline_manager.rs`.
- [ ] Extract reusable video surface widget crate if a second UI consumer is added.
