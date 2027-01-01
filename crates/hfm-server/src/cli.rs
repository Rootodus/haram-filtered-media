//! CLI argument parsing and network helpers for `hfm-server`.

use std::net::{IpAddr, UdpSocket};

use hfm_ml::VocalModel;

use crate::state::BackendChoice;

pub const DEFAULT_PORT: u16 = 8377;

pub struct CliArgs {
    pub lan_mode: bool,
    pub port: u16,
    pub vision_backend: BackendChoice,
    pub audio_backend: BackendChoice,
    pub audio_model: VocalModel,
}

impl CliArgs {
    pub fn parse() -> Self {
        let mut lan_mode = false;
        let mut port = DEFAULT_PORT;
        let mut vision_backend = BackendChoice::Cpu;
        let mut audio_backend = BackendChoice::Cpu;
        let mut audio_model = VocalModel::default();

        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--lan" => lan_mode = true,
                "--port" => {
                    let val = require_value(&mut args, "--port");
                    port = parse_port(&val);
                }
                s if s.starts_with("--port=") => {
                    port = parse_port(&s["--port=".len()..]);
                }
                "--vision-backend" => {
                    let val = require_value(&mut args, "--vision-backend");
                    vision_backend = parse_backend(&val, "--vision-backend");
                }
                s if s.starts_with("--vision-backend=") => {
                    vision_backend =
                        parse_backend(&s["--vision-backend=".len()..], "--vision-backend");
                }
                "--audio-backend" => {
                    let val = require_value(&mut args, "--audio-backend");
                    audio_backend = parse_backend(&val, "--audio-backend");
                }
                s if s.starts_with("--audio-backend=") => {
                    audio_backend =
                        parse_backend(&s["--audio-backend=".len()..], "--audio-backend");
                }
                "--audio-model" => {
                    let val = require_value(&mut args, "--audio-model");
                    audio_model = parse_audio_model(&val);
                }
                s if s.starts_with("--audio-model=") => {
                    audio_model = parse_audio_model(&s["--audio-model=".len()..]);
                }
                "--help" | "-h" => {
                    println!(
                        "Usage: hfm-server [OPTIONS]\n\n\
                         Options:\n  \
                           --port <PORT>                Listen port (default: {DEFAULT_PORT})\n  \
                           --lan                        Bind to 0.0.0.0 for LAN/mobile access\n  \
                           --vision-backend <cpu|gpu>   Vision execution backend (default: cpu)\n  \
                           --audio-backend <cpu|gpu>    Audio execution backend (default: cpu)\n  \
                           --audio-model <MODEL>        Vocal model: dttnet, mdx, kim (default: dttnet)\n  \
                           -h, --help                   Print this help message"
                    );
                    std::process::exit(0);
                }
                other => {
                    eprintln!("Unknown argument: {other} (try --help)");
                    std::process::exit(2);
                }
            }
        }

        Self {
            lan_mode,
            port,
            vision_backend,
            audio_backend,
            audio_model,
        }
    }
}

fn require_value(args: &mut impl Iterator<Item = String>, flag: &str) -> String {
    args.next().unwrap_or_else(|| {
        eprintln!("Error: {flag} requires a value (try --help)");
        std::process::exit(2);
    })
}

fn parse_port(val: &str) -> u16 {
    val.parse::<u16>().unwrap_or_else(|_| {
        eprintln!("Error: invalid port '{val}'");
        std::process::exit(2);
    })
}

fn parse_backend(val: &str, flag: &str) -> BackendChoice {
    match val.to_ascii_lowercase().as_str() {
        "cpu" => BackendChoice::Cpu,
        "gpu" => BackendChoice::Gpu,
        _ => {
            eprintln!("Error: invalid value '{val}' for {flag} (expected 'cpu' or 'gpu')");
            std::process::exit(2);
        }
    }
}

fn parse_audio_model(val: &str) -> VocalModel {
    match val.to_ascii_lowercase().as_str() {
        "dttnet" | "dttnet_vocals" => VocalModel::DttnetVocals,
        "mdx" | "uvr" | "uvr-mdx-net-voc-ft" | "uvr_mdx_voc_ft" => VocalModel::UvrMdxVocFt,
        "kim" | "kim_vocal_2" | "kim-vocal-2" => VocalModel::KimVocal2,
        _ => {
            eprintln!("Error: invalid audio model '{val}' (expected 'dttnet', 'mdx', or 'kim')");
            std::process::exit(2);
        }
    }
}

pub fn format_bind_error(addr: &str, port: u16, err: &std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::AddrInUse {
        format!("Port {port} is already in use ({addr}). Stop the other server or pass --port.")
    } else {
        format!("Failed to bind {addr}: {err}")
    }
}

/// Detect the host's primary LAN IPv4 address without sending network traffic.
pub fn detect_lan_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip())
}
