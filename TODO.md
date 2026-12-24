# Project TODO

> **Note:** Ordered roughly by dependency and risk reduction, not a strict lock. Independent tracks can be tackled in any order.

## 1. Measurement & ML Upgrades (`hfm-media`, `hfm-ml`)
- [ ] **Check `oxideav` hardware video decode support:** Verify whether `oxideav` exposes hardware-accelerated video decoding (VAAPI / D3D11VA / VideoToolbox) to offload 1080p H.264 CPU decode work.
- [ ] **Profile heap & RSS memory usage (~2+ GB):** Use `heaptrack` or `DHAT` during playback (comparing 0-ML, `Cpu`, and `OpenVINO GPU`) to pinpoint what holds ~2+ GB RSS (OpenVINO compiled GPU contexts, `SlotPool`/`MediaBuffer` ring sizes, or `oxideav` frame buffers).
- [ ] **Improve person blackout accuracy:** Reduce `pphumanseg` non-human false positives (confidence thresholding, temporal smoothing, or a lighter modern segmentation ONNX model).
- [ ] **Add female-to-male voice conversion:** Classify voice pitch/gender and convert female speech to a natural male tone while passing male speech through untouched.

## 2. Text Filter & Compliance
- [ ] **Replace `bart-base-detox` model (`hfm-text-filter`):** Swap out `s-nlp/bart-base-detox` before distributing `hfm-text-filter`—both to avoid the `OpenRAIL++` use-restriction license in favor of a permissive (`MIT` / `Apache-2.0`) model and because profanity-only detoxification cannot catch broader semantic categories (e.g., immodest/explicit descriptions, romance/erotica, or non-profane harmful themes). After that, add licensing stuff to `THIRD_PARTY_LICENSES.md`.
- [ ] **Finish browser extension (`extensions/hfm-text-filter`):** Complete WXT extension integration with the `hfm-text-filter` Axum WebSocket server.

## 3. Player UI & Diagnostics (`hfm-player`)
- [ ] **Fix trailing video speed-up after audio EOF (`SyncState` / `app.rs`):** Anchor video PTS pacing to a monotonic wall-clock fallback once the audio clock stops advancing (or when trailing audio samples finish early) so remaining video frames continue playing at `1.0×` native FPS instead of draining at `60 Hz` vsync.
- [ ] **Route runtime errors to GUI:** Capture pipeline/ML errors and forward them to `AppState` instead of dropping to `stdout`/`stderr` when `only-gui-no-console` is enabled.
- [ ] **In-app performance telemetry:** Surface live metrics (video FPS, audio hop latency / RTF, active backend/model) in the player UI so users can compare CPU vs. iGPU runtimes and models directly.
- [ ] **Polish playback window & log viewer:** Refine the playback window layout/controls and add an expandable log drawer so runtime warnings, errors, and telemetry remain accessible without a terminal.

## 4. Backlog / Nice-to-Have
- [ ] Enable `parking_lot` background deadlock detector in debug builds.
- [ ] Consolidate playback timing/underrun state transitions in `pipeline_manager.rs`.
- [ ] Extract reusable video surface widget crate if a second UI consumer is added.
