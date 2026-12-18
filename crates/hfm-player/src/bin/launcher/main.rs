//! Launcher that sets PATH and spawns the core binary from lib/.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::env;
use std::process::Command;

fn main() {
    let exe_path = env::current_exe().expect("Failed to get executable path");
    let root_dir = exe_path.parent().expect("Executable has no parent");

    // The core binary is now named hfm-player-core (or .exe on Windows)
    let core_name = if cfg!(windows) {
        "hfm-player-core.exe"
    } else {
        "hfm-player-core"
    };
    let real_exe = root_dir.join("lib").join(core_name);

    if !real_exe.exists() {
        eprintln!("Error: Core binary not found at {:?}", real_exe);
        std::process::exit(1);
    }

    let lib_dir = root_dir.join("lib");
    let current_path = env::var_os("PATH").unwrap_or_default();
    let new_path = env::join_paths(std::iter::once(lib_dir).chain(env::split_paths(&current_path)))
        .expect("Failed to join PATH");

    let status = Command::new(real_exe)
        .env("PATH", new_path)
        .status()
        .expect("Failed to launch core binary");

    std::process::exit(status.code().unwrap_or(1));
}
