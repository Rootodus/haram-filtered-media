//! Automation tasks for workspace crates.
//!
//! Usage: cargo xtask [TASK] [CRATE] [--profile PROFILE]
//!
//! Tasks:
//!   clean         Remove dist/ and target/cache/
//!   build         Build the server
//!   dist          Build + bundle into dist/ (default)
//!   check-urls    Validate download URLs
//!
//! CRATE defaults to "hfm-server" if not specified.
//! PROFILE defaults to "final-release" if not specified.

mod pack;

use pack::{get_config, server_features};
use std::env;
use std::process::Command;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut positional: Vec<&str> = Vec::new();
    let mut profile = "final-release";

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--profile" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("--profile requires a value (e.g., release, final-release)");
                    std::process::exit(1);
                };
                profile = val.as_str();
                i += 2;
            }
            arg if arg.starts_with("--profile=") => {
                profile = &arg["--profile=".len()..];
                i += 1;
            }
            arg if arg.starts_with('-') => {
                eprintln!("Unknown flag: {arg}");
                std::process::exit(1);
            }
            arg => {
                positional.push(arg);
                i += 1;
            }
        }
    }

    let task = positional.first().copied().unwrap_or("dist");
    let crate_name = positional.get(1).copied().unwrap_or("hfm-server");

    match task {
        "clean" => clean(),
        "build" => build(profile),
        "dist" => dist(crate_name, profile),
        "check-urls" => check_urls(),
        _ => {
            eprintln!("Unknown task: {}", task);
            eprintln!("Available: clean, build, dist, check-urls");
            eprintln!(
                "Usage: cargo xtask [TASK] [CRATE] [--profile PROFILE]  (default CRATE = hfm-server, PROFILE = final-release)"
            );
            std::process::exit(1);
        }
    }
}

fn clean() {
    if let Err(e) = pack::clean() {
        eprintln!("Clean failed: {}", e);
        std::process::exit(1);
    }
}

fn check_urls() {
    if let Err(e) = pack::check_urls() {
        eprintln!("URL check failed: {}", e);
        std::process::exit(1);
    }
}

fn build(profile: &str) {
    let mut cmd = Command::new("cargo");
    cmd.args(["build", "--package", "hfm-server", "--profile", profile]);
    for feature in server_features() {
        cmd.args(["--features", feature]);
    }
    run_cargo_cmd(cmd);
}

fn run_cargo_cmd(mut cmd: Command) {
    let status = cmd.status().expect("Failed to run cargo");
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
}

fn dist(crate_name: &str, profile: &str) {
    let config = match get_config(crate_name) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    if let Err(e) = pack::run(config, profile) {
        eprintln!("Dist failed: {}", e);
        std::process::exit(1);
    }
}
