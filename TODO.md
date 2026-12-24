# Project TODO

> **Note:** Ordered roughly by dependency and risk reduction (safety net -> measurement -> model upgrades -> new features), not a strict lock. Independent tracks (e.g., browser extension, licensing) can be tackled in any order.

## 1. Safety Net & Testing
> **Testing Scope:** Use tests as a regression shield for real playback, not a parser-level perfection checklist. Prioritize user-visible bugs (crashes, deadlocks, A/V desync, stream URL parsing); quarantine harmless or synthetic edge cases with `#[ignore = "..."]` instead of making risky pipeline edits.

- [x] **Add targeted unit, property, & mutation tests:** Cover pure state machines and invariants in `SEMANTICS.md` (`MediaBuffer` flush/seek epochs, `SyncState` A/V clock math, `ytdlp` JSON parsing, and text Trie/regex masking) using `proptest` where appropriate. Keep heavy ONNX inference tests `#[ignore]` so `cargo test` and `cargo-mutants` stay fast.

## 2. Measurement & ML Upgrades (`hfm-media`, `hfm-ml`)
- [x] **Profile ML & A/V latency:** Benchmark 0-ML, video-only, audio-only, and full-ML pipelines (`flamegraph` / `criterion`) to establish a baseline.
- [x] **Upgrade audio music-removal model:** Replace 4-stem `htdemucs.onnx` with a faster 2-stem vocal-isolation ONNX model (candidates to benchmark on `ort` + OpenVINO: **SCNet Small**, **DTTNet**, and **MDX-Net** 2-stem `.onnx` models such as `UVR-MDX-NET-Voc_FT` / `Inst_HQ_3`; avoid `Causal Demucs dns64` since it is a 16 kHz speech denoiser, and ensure permissive `MIT`/`Apache-2.0` licensing + OpenVINO op compatibility).
- [ ] **Improve person blackout accuracy:** Reduce `pphumanseg` non-human false positives (confidence thresholding, temporal smoothing, or a lighter modern segmentation ONNX model).
- [ ] **Add female-to-male voice conversion:** Classify voice pitch/gender and convert female speech to a natural male tone while passing male speech through untouched.

## 3. Text Filter & Compliance
- [x] **Model licensing & attribution:** Create `THIRD_PARTY_LICENSES.md` covering all bundled `hfm-player` ONNX models/runtimes and include it in `xtask` release bundles. (`hfm-text-filter` excluded from releases until its model is replaced.)
- [ ] **Replace `bart-base-detox` model (`hfm-text-filter`):** Swap out `s-nlp/bart-base-detox` before distributing `hfm-text-filter`—both to avoid the `OpenRAIL++` use-restriction license in favor of a permissive (`MIT` / `Apache-2.0`) model and because profanity-only detoxification cannot catch broader semantic categories (e.g., immodest/explicit descriptions, romance/erotica, or non-profane harmful themes).
- [ ] **Finish browser extension (`extensions/hfm-text-filter`):** Complete WXT extension integration with the `hfm-text-filter` Axum WebSocket server.

## 4. Player UI & Diagnostics (`hfm-player`)
- [ ] **Fix trailing video speed-up after audio EOF (`SyncState` / `app.rs`):** Anchor video PTS pacing to a monotonic wall-clock fallback once the audio clock stops advancing (or when trailing audio samples finish early) so remaining video frames continue playing at `1.0×` native FPS instead of draining at `60 Hz` vsync.
- [ ] **Route runtime errors to GUI:** Capture pipeline/ML errors and forward them to `AppState` instead of dropping to `stdout`/`stderr` when `only-gui-no-console` is enabled.
- [ ] **In-app performance telemetry:** Surface live metrics (video FPS, audio hop latency / RTF, active backend/model) in the player UI so users can compare CPU vs. iGPU runtimes and models directly.
- [ ] **Polish playback window & log viewer:** Refine the playback window layout/controls and add an expandable log drawer so runtime warnings, errors, and telemetry remain accessible without a terminal.

## 5. Backlog / Nice-to-Have
- [ ] Enable `parking_lot` background deadlock detector in debug builds.
- [ ] Consolidate playback timing/underrun state transitions in `pipeline_manager.rs`.
- [ ] Extract reusable video surface widget crate if a second UI consumer is added.
