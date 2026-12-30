//! CLI argument parsing and network helpers for `hfm-server`.

use std::net::{IpAddr, UdpSocket};

pub(crate) const DEFAULT_PORT: u16 = 8377;

pub(crate) struct CliArgs {
    pub lan_mode: bool,
    pub daemon_mode: bool,
    pub port: u16,
}

impl CliArgs {
    pub(crate) fn parse() -> Self {
        let mut lan_mode = false;
        let mut daemon_mode = false;
        let mut port = DEFAULT_PORT;

        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--lan" => lan_mode = true,
                "--daemon" => daemon_mode = true,
                "--port" => {
                    let val = args.next().unwrap_or_else(|| {
                        eprintln!("Error: --port requires a port number (e.g. --port 8377)");
                        std::process::exit(2);
                    });
                    port = parse_port(&val);
                }
                s if s.starts_with("--port=") => {
                    port = parse_port(&s["--port=".len()..]);
                }
                "--help" | "-h" => {
                    println!(
                        "Usage: hfm-server [OPTIONS]\n\n\
                         Options:\n  \
                           --port <PORT>   Listen port (default: {DEFAULT_PORT})\n  \
                           --lan           Bind to 0.0.0.0 for LAN/mobile access\n  \
                           --daemon        Run headless without the GUI control panel\n  \
                           -h, --help      Print this help message"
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
            daemon_mode,
            port,
        }
    }
}

fn parse_port(val: &str) -> u16 {
    val.parse::<u16>().unwrap_or_else(|_| {
        eprintln!("Error: invalid port '{val}'");
        std::process::exit(2);
    })
}

pub(crate) fn format_bind_error(addr: &str, port: u16, err: &std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::AddrInUse {
        format!("Port {port} is already in use ({addr}). Stop the other server or pass --port.")
    } else {
        format!("Failed to bind {addr}: {err}")
    }
}

/// Detect the host's primary LAN IPv4 address without sending network traffic.
pub(crate) fn detect_lan_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip())
}
