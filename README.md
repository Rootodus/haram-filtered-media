Haram-Filtered Media: Locally filter haram content from web images, video/audio, and text using on-device ONNX models (currently in active development).

## Architecture (In Transition)
The project is migrating from standalone apps into **one unified Rust server** paired with **one browser extension**, allowing you to browse websites normally while running hardware-accelerated ML filtering locally (or over your local network for mobile devices):

- **`crates/hfm-ml`** (WIP): Shared ONNX Runtime session management, execution providers (CPU, DirectML, OpenVINO, CoreML), unified filter traits, and model implementations (vision, audio, text).
- **`crates/hfm-media`** (WIP): Real-time audio/video demuxing, decoding (`oxideav`), `yt-dlp` stream resolution, and ML pipeline orchestration.
- **`crates/hfm-text-filter` → `crates/hfm-server`** (WIP): Localhost/LAN WebSocket server and `eframe` control panel serving image, video/audio, and text filtering endpoints.
- **`extensions/hfm-text-filter` → `extensions/hfm-extension`** (WIP): Unified WXT browser extension for inline webpage image/text filtering and in-tab filtered media playback.
- **`xtask`** (WIP): Build and packaging tool for downloading ONNX models, runtimes, and creating release bundles.

> **Note on `crates/hfm-player`:** The standalone `egui`/`wgpu` desktop media player is being retired in favor of the unified server + browser extension tab player. Pre-built desktop binaries for the final standalone version are available under the **`2026.12.26`** GitHub Release (and preserved in Git at tag `archive/pre-unified-server`).

## License
Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Bundled third-party runtimes, tools, and ONNX models are documented in [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).

### Contribution
Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.
