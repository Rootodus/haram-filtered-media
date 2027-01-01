# Migration: Split `hfm-gui` from `hfm-server`

Goal: Make `hfm-server` a pure headless daemon and `crates/hfm-gui` a standalone `eframe` remote control panel that can spawn, attach to, hide from (exiting the GUI process with zero taskbar entry), and shut down `hfm-server`.

## Phase 1: Preserve GUI Files in `crates/hfm-gui`
- [ ] Create `crates/hfm-gui/Cargo.toml` (`eframe`, `serde`, `serde_json`, `reqwest` with `blocking`+`json`, `crossbeam-channel`, plus `gui-subsystem` feature).
- [ ] Copy `crates/hfm-server/src/theme.rs` -> `crates/hfm-gui/src/theme.rs`.
- [ ] Copy `crates/hfm-server/src/gui.rs` -> `crates/hfm-gui/src/app.rs`.
- [ ] Copy `crates/hfm-server/src/bin/launcher.rs` -> `crates/hfm-gui/src/main.rs`.
- [ ] *(Do not add `"crates/hfm-gui"` to workspace `Cargo.toml` until Phase 3 so `cargo check` stays green during Phase 2.)*

## Phase 2: Strip `eframe` & Convert `crates/hfm-server` to Headless-Only
- [ ] Update `crates/hfm-server/src/cli.rs`: replace `--daemon` with `--vision-backend <cpu|gpu>`, `--audio-backend <cpu|gpu>`, and `--audio-model <dttnet|mdx|kim>`.
- [ ] Update `crates/hfm-server/src/auth.rs`: store `lan_mode: bool` in `ProcessInfo` (`data/server.pid`) and remove `ServerMode` enum.
- [ ] Add control endpoints in `crates/hfm-server/src/server.rs` & `protocol.rs`:
  - `GET /server/status` (port, `lan_mode`, loaded models, active backends, client counts)
  - `GET /server/logs` & `POST /server/logs/clear`
  - `POST /models/config` (live update `vision_backend`, `audio_backend`, `audio_model`)
  - `POST /server/shutdown` (triggers graceful shutdown via `tokio::sync::Notify`)
- [ ] Simplify `crates/hfm-server/src/main.rs` to always run `run_server` directly.
- [ ] Remove `gui.rs`, `theme.rs`, `bin/launcher.rs`, `eframe`, and `gui-subsystem` from `crates/hfm-server`.

## Phase 3: Wire `crates/hfm-gui` to Control `hfm-server`
- [ ] Add self-contained discovery/PID helpers in `crates/hfm-gui/src/ipc.rs` (reads `data/server.pid` & `data/server.json`, spawns `lib/hfm-server-core` or `target/.../hfm-server`, and calls `reqwest::blocking` endpoints).
- [ ] Update `crates/hfm-gui/src/app.rs`:
  - Auto-attach on startup if `data/server.pid` is active.
  - Poll `GET /server/status` (and `GET /server/logs` when drawer is open) on a background thread.
  - Update `X` close modal to 3 buttons: **Stop & Close** (`POST /server/shutdown` + exit), **Run in Background** (exit GUI only, zero taskbar entry), and **Cancel**.
- [ ] Add `"crates/hfm-gui"` to root `Cargo.toml` and verify `cargo clippy --workspace --all-targets`.

## Phase 4: Update `xtask` & Cleanup
- [ ] Update `xtask/src/pack/` to build `hfm-gui` (`--features gui-subsystem` on Windows) -> `dist/hfm-server/hfm-server` and `hfm-server` -> `dist/hfm-server/lib/hfm-server-core`.
- [ ] Delete `MIGRATION_GUI.md` and update `TODO.md` / `README.md`.
