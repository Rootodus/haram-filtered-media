Haram-Filtered Media: Remove haram content from video, audio, and web text locally (all components are currently works in progress).

- crates/hfm-core (WIP): core media processing library for video person blackout and music removal, intended to be used by hfm-player.
- crates/hfm-player (WIP): video and audio player (plan is to also support YouTube videos and online videos).
- crates/hfm-text-filter (WIP): local WebSocket server and control app for filtering/detoxifying text using an on-device BART ONNX model.
- extensions/hfm-text-filter (WIP): browser extension that connects to hfm-text-filter to filter webpage text.
- xtask (WIP): build and packaging tool for downloading models/runtimes and creating release bundles.

## License
Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

### Contribution
Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.
