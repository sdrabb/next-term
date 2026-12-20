//! A small system monitor for the bar: CPU, memory, network traffic and
//! the network's setup (addresses, gateway, DNS).
//!
//! [`Sampler`] keeps the state needed between samples (CPU usage and
//! network rates are differences between two readings) and is called every
//! couple of seconds on a background thread; each call returns a
//! [`Snapshot`] for the UI. The workspace shows a one-line summary at the
//! right of the bar, and the details in a panel when it's clicked.

use std::net::IpAddr;
use std::time::Instant;

use sysinfo::{MemoryRefreshKind, Networks, System};

/// How often the monitor is refreshed.
pub const INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// One network interface.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Interface {
    pub name: String,
    pub mac: String,
    /// Addresses with their prefix length, e.g. "192.168.1.20/24".
    pub addresses: Vec<String>,
    /// Bytes per second, received and sent.
    pub rx_rate: f64,
    pub tx_rate: f64,
    /// Bytes since boot, received and sent.
    pub rx_total: u64,
    pub tx_total: u64,
}

impl Interface {
    /// The first IPv4 address, without the prefix.
    pub fn ipv4(&self) -> Option<&str> {
        self.addresses
            .iter()
            .map(|address| address.split('/').next().unwrap_or(address))
            .find(|address| address.parse::<std::net::Ipv4Addr>().is_ok())
    }
}

/// The system's state at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// CPU use of all cores, 0–100.
    pub cpu: f32,
    pub cores: usize,
    /// Memory in bytes.
    pub memory_used: u64,
    pub memory_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    /// Load average over 1, 5 and 15 minutes (0 where unknown).
    pub load: [f64; 3],
    pub uptime_seconds: u64,
    pub host_name: String,
    /// Network traffic of all interfaces but loopback, bytes per second.
    pub rx_rate: f64,
    pub tx_rate: f64,
    /// Interfaces with an address (loopback last), by name.
    pub interfaces: Vec<Interface>,
    /// The default route: gateway address and its interface.
    pub gateway: Option<(String, String)>,
    pub dns: Vec<String>,
}

impl Snapshot {
    /// The interface used to reach the internet: the default route's, else
    /// the first with an IPv4 address that isn't loopback.
    pub fn primary(&self) -> Option<&Interface> {
        let by_route = self.gateway.as_ref().and_then(|(_, name)| {
            self.interfaces.iter().find(|interface| interface.name == *name)
        });
        by_route.or_else(|| {
            self.interfaces
                .iter()
                .find(|interface| !is_loopback(&interface.name) && interface.ipv4().is_some())
        })
    }
}

/// Keeps what's needed between samples.
pub struct Sampler {
    system: System,
    networks: Networks,
    last: Instant,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
        let mut system = System::new();
        system.refresh_cpu_usage();
        Self {
            system,
            networks: Networks::new_with_refreshed_list(),
            last: Instant::now(),
        }
    }

    /// Reads the system now. Rates are averages since the previous call.
    pub fn sample(&mut self) -> Snapshot {
        let now = Instant::now();
        let seconds = now.duration_since(self.last).as_secs_f64().max(0.001);
        self.last = now;

        self.system.refresh_cpu_usage();
        self.system
            .refresh_memory_specifics(MemoryRefreshKind::new().with_ram().with_swap());
        // Also notices interfaces that came or went (VPN, Wi-Fi).
        self.networks.refresh_list();

        let mut interfaces: Vec<Interface> = self
            .networks
            .iter()
            .map(|(name, data)| {
                let mut addresses: Vec<(IpAddr, u8)> = data
                    .ip_networks()
                    .iter()
                    .map(|network| (network.addr, network.prefix))
                    .collect();
                // IPv4 first: it's the one people usually look for.
                addresses.sort_by_key(|(address, _)| (address.is_ipv6(), *address));
                Interface {
                    name: name.clone(),
                    mac: data.mac_address().to_string(),
                    addresses: addresses
                        .into_iter()
                        .map(|(address, prefix)| format!("{address}/{prefix}"))
                        .collect(),
                    rx_rate: data.received() as f64 / seconds,
                    tx_rate: data.transmitted() as f64 / seconds,
                    rx_total: data.total_received(),
                    tx_total: data.total_transmitted(),
                }
            })
            .collect();
        let (rx_rate, tx_rate) = interfaces
            .iter()
            .filter(|interface| !is_loopback(&interface.name))
            .fold((0.0, 0.0), |(rx, tx), interface| {
                (rx + interface.rx_rate, tx + interface.tx_rate)
            });
        // Interfaces without an address (down, or bridges) are noise.
        interfaces.retain(|interface| !interface.addresses.is_empty());
        interfaces.sort_by(|a, b| {
            (is_loopback(&a.name), &a.name).cmp(&(is_loopback(&b.name), &b.name))
        });

        let load = System::load_average();
        Snapshot {
            cpu: self.system.global_cpu_usage(),
            cores: self.system.cpus().len(),
            memory_used: self.system.used_memory(),
            memory_total: self.system.total_memory(),
            swap_used: self.system.used_swap(),
            swap_total: self.system.total_swap(),
            load: [load.one, load.five, load.fifteen],
            uptime_seconds: System::uptime(),
            host_name: System::host_name().unwrap_or_default(),
            rx_rate,
            tx_rate,
            interfaces,
            gateway: default_gateway(),
            dns: dns_servers(),
        }
    }
}

fn is_loopback(name: &str) -> bool {
    name == "lo" || name.starts_with("lo0")
}

/// The default route's gateway and interface.
#[cfg(target_os = "linux")]
fn default_gateway() -> Option<(String, String)> {
    let table = std::fs::read_to_string("/proc/net/route").ok()?;
    parse_route_table(&table)
}

/// The default route's gateway and interface (from `route -n get default`).
#[cfg(not(target_os = "linux"))]
fn default_gateway() -> Option<(String, String)> {
    let output = std::process::Command::new("route")
        .args(["-n", "get", "default"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let (key, value) = line.trim().split_once(':')?;
            (key.trim() == name).then(|| value.trim().to_string())
        })
    };
    Some((field("gateway")?, field("interface").unwrap_or_default()))
}

/// Finds the default route in Linux's `/proc/net/route`: destination
/// 00000000, gateway as little-endian hex.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_route_table(table: &str) -> Option<(String, String)> {
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (interface, destination, gateway) = (fields.first()?, fields.get(1)?, fields.get(2)?);
        if *destination != "00000000" {
            return None;
        }
        let gateway = u32::from_str_radix(gateway, 16).ok()?;
        let address = std::net::Ipv4Addr::from(gateway.to_le_bytes());
        Some((address.to_string(), interface.to_string()))
    })
}

/// The DNS servers in use. With systemd-resolved, `/etc/resolv.conf` only
/// names its local stub (127.0.0.53); the real servers are in its own copy.
fn dns_servers() -> Vec<String> {
    let read = |path: &str| {
        std::fs::read_to_string(path)
            .map(|text| parse_resolv_conf(&text))
            .unwrap_or_default()
    };
    let servers = read("/etc/resolv.conf");
    if servers.iter().any(|server| server.starts_with("127.0.0.53")) {
        let upstream = read("/run/systemd/resolve/resolv.conf");
        if !upstream.is_empty() {
            return upstream;
        }
    }
    servers
}

/// The `nameserver` lines of a resolv.conf.
fn parse_resolv_conf(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some("nameserver")).then(|| words.next().map(str::to_string))?
        })
        .collect()
}

/// A byte count, short: "512B", "3.4K", "12M", "1.5G".
pub fn bytes(value: f64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut value = value.max(0.0);
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 10.0 {
        format!("{value:.0}{}", UNITS[unit])
    } else {
        format!("{value:.1}{}", UNITS[unit])
    }
}

/// A duration, short: "3d 4h", "5h 12m", "7m".
pub fn duration(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_default_route() {
        let table = "Iface\tDestination\tGateway \tFlags\n\
                     wlp3s0\t0000A8C0\t00000000\t0001\n\
                     wlp3s0\t00000000\t0101A8C0\t0003\n";
        assert_eq!(
            parse_route_table(table),
            Some(("192.168.1.1".to_string(), "wlp3s0".to_string()))
        );
        assert_eq!(parse_route_table("Iface\tDestination\n"), None);
    }

    #[test]
    fn reads_nameservers() {
        let text = "# comment\nnameserver 1.1.1.1\nsearch lan\nnameserver ::1\n";
        assert_eq!(parse_resolv_conf(text), ["1.1.1.1", "::1"]);
    }

    #[test]
    fn formats_sizes_and_durations() {
        assert_eq!(bytes(512.0), "512B");
        assert_eq!(bytes(3.5 * 1024.0), "3.5K");
        assert_eq!(bytes(12.0 * 1024.0 * 1024.0), "12M");
        assert_eq!(duration(90), "1m");
        assert_eq!(duration(3 * 86_400 + 4 * 3600), "3d 4h");
    }

    #[test]
    fn samples_this_machine() {
        let mut sampler = Sampler::new();
        let snapshot = sampler.sample();
        assert!(snapshot.memory_total > 0);
        assert!(snapshot.cores > 0);
    }
}
