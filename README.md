Haram-Filtered Media: Remove haram content from video, audio, and web text locally (all components are currently works in progress).

- crates/hfm-ml (WIP): shared ONNX Runtime session management, unified filter traits, and asset path resolution.
- crates/hfm-media (WIP): real-time audio/video media processing engine for video person blackout and music removal, used by hfm-player.
- crates/hfm-player (WIP): native video and audio player with local file and YouTube streaming support.
- crates/hfm-text-filter (WIP): local WebSocket server and control app for filtering/detoxifying text using an on-device BART ONNX model.
- extensions/hfm-text-filter (WIP): browser extension that connects to hfm-text-filter to filter webpage text.
- xtask (WIP): build and packaging tool for downloading models/runtimes and creating release bundles.

## License
Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

As for the bundled third-party runtimes, tools, and ONNX models: See [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md). Note that the bundled `bart-base-detox` model is governed by the **OpenRAIL++** license and remains subject to its use-based restrictions.

### Contribution
Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.
