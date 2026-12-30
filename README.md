# Haram-Filtered Media

Locally filter haram content from web images, video/audio, and text using on-device ONNX models.

## Architecture

The project consists of **one unified Rust server (`hfm-server`)** paired with **one browser extension (`hfm-extension`)**, allowing you to browse websites normally while running hardware-accelerated ML filtering locally (or over your local network for mobile/secondary devices):

- **`crates/hfm-ml`**: Shared ONNX Runtime session management, hardware execution providers (DirectML on Windows, OpenVINO on Linux, CoreML on Apple, plus CPU), unified filter traits, and model implementations (vision, audio, text).
- **`crates/hfm-media`**: Real-time audio/video demuxing and decoding (`oxideav`), `yt-dlp` + QuickJS stream resolution, A/V clock synchronization, and ML pipeline orchestration.
- **`crates/hfm-server`**: Self-contained localhost/LAN WebSocket server, `eframe` GUI launcher and control panel (plus `--daemon` headless mode), serving `/ws/image`, `/ws/media`, and `/ws/text`.
- **`extensions/hfm-extension`**: WXT Manifest V3 browser extension (Chrome & Firefox) providing zero-flash inline webpage image filtering and an in-tab filtered video/audio player (`player.html`) with Web Audio PCM playback. *(Text filtering is currently in development.)*
- **`xtask`**: Build and packaging tool that downloads ONNX models, runtimes, and `yt-dlp`/`qjs`, and bundles release archives for `hfm-server` and the Chrome/Firefox extensions into `dist/`.

> **Legacy Standalone Desktop Player:** The former `egui`/`wgpu` desktop media player (`crates/hfm-player`) has been retired in favor of the unified server + browser extension player. Pre-built binaries for its final standalone release remain available under the **`2026.12.26`** GitHub Release (and in Git at tag `archive/pre-unified-server`).

## Building & Packaging

### Build Release Bundles (`dist/`)
```bash
cargo xtask
```
This builds `hfm-server` (with `--profile final-release`), downloads required ONNX models and runtimes, packages `dist/hfm-server/` + archive, and builds both Chrome and Firefox WXT extensions into `dist/`.

### Run in Development
```bash
# Start the server GUI control panel (or pass --daemon / --lan / --port <PORT>)
cargo run -p hfm-server

# Build the browser extension for development
cd extensions/hfm-extension && npm install && npm run dev
```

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
