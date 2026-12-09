// Network reachability: TCP port probes against a host:port. ICMP echo
// (ping) is intentionally not implemented here — it needs a raw socket and
// elevated privileges; this module only measures TCP connect reachability
// and handshake latency via the standard library.

use serde::Serialize;
use std::net::ToSocketAddrs;
use std::time::{Duration, Instant};

/// Result of one TCP connect probe.
#[derive(Debug, Clone, Serialize)]
pub struct PortProbe {
    /// Target host as entered.
    pub host: String,
    /// Target port.
    pub port: u16,
    /// Whether a TCP connection was established.
    pub reachable: bool,
    /// Connect handshake latency in milliseconds, when reachable.
    pub latency_ms: Option<u64>,
    /// Human-readable error when unreachable; empty on success.
    pub error: String,
}

/// Probe a host:port with a TCP connect. All resolved addresses are tried
/// until one connects; the last error is retained if none do.
pub fn probe(host: &str, port: u16, timeout_ms: u64) -> PortProbe {
    let host = host.trim().to_string();
    if host.is_empty() {
        return PortProbe {
            host,
            port,
            reachable: false,
            latency_ms: None,
            error: "host is empty".into(),
        };
    }

    let addrs = match (host.as_str(), port).to_socket_addrs() {
        Ok(addrs) => addrs,
        Err(e) => {
            return PortProbe {
                host,
                port,
                reachable: false,
                latency_ms: None,
                error: e.to_string(),
            };
        }
    };

    let timeout = Duration::from_millis(timeout_ms);
    let mut last_err = String::new();

    for sock in addrs {
        let start = Instant::now();
        match std::net::TcpStream::connect_timeout(&sock, timeout) {
            Ok(_) => {
                let latency = start.elapsed().as_millis() as u64;
                return PortProbe {
                    host,
                    port,
                    reachable: true,
                    latency_ms: Some(latency),
                    error: String::new(),
                };
            }
            Err(e) => last_err = e.to_string(),
        }
    }

    PortProbe {
        host,
        port,
        reachable: false,
        latency_ms: None,
        error: last_err,
    }
}
