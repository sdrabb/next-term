//! Which network the computer reaches the internet through, and switching
//! to another one, with NetworkManager (`nmcli`) and `ip`. Linux only:
//! elsewhere [`Routes::read`] finds nothing and the bar shows nothing.
//!
//! With several networks connected, each has a default route and the one
//! with the lowest metric is used. Choosing a network changes the metrics
//! of the live devices only (`nmcli device modify`), never the saved
//! profiles: reconnecting a network or rebooting undoes it.
//!
//! Network cards can also be turned off and on ([`turn_off`], [`turn_on`]):
//! NetworkManager disconnects the card and leaves it so until it's turned
//! on again. The hardware itself stays powered (that needs root).

use std::process::Command;
use std::time::Duration;

use anyhow::{Context as _, bail};

/// The chosen network's metric.
const CHOSEN: u32 = 50;
/// NetworkManager adds this to the metric of a network that fails its
/// internet check.
const PENALTY: u32 = 20_000;
/// The other networks' metric: above a chosen one with the penalty.
const OTHERS: u32 = 21_000;

/// What NetworkManager's check says about a network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Internet {
    Full,
    /// A login page (hotel, guest Wi-Fi) is in the way.
    Portal,
    /// Connected, but the check failed (no internet, or only by proxy).
    Limited,
    Unknown,
}

impl Internet {
    pub fn label(self) -> &'static str {
        match self {
            Internet::Full => "internet OK",
            Internet::Portal => "needs a login page",
            Internet::Limited => "no internet detected",
            Internet::Unknown => "not checked",
        }
    }
}

/// A connected network with a gateway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    /// The device, e.g. `wlan0`.
    pub device: String,
    /// `Wi-Fi`, `Ethernet`, ...
    pub kind: String,
    /// The connection's name, e.g. the Wi-Fi's.
    pub name: String,
    /// The saved profile's id.
    uuid: String,
    pub internet: Internet,
}

impl Network {
    pub fn label(&self) -> String {
        format!("{} · {}", self.kind, self.name)
    }
}

/// A network card that can be turned off, or on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub device: String,
    /// `Wi-Fi`, `Ethernet`, ...
    pub kind: String,
    /// The connection's name, while on.
    pub name: Option<String>,
    pub on: bool,
}

impl Card {
    /// The network it's on, or (off) which card it is.
    pub fn label(&self) -> String {
        format!("{} · {}", self.kind, self.name.as_ref().unwrap_or(&self.device))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Routes {
    pub networks: Vec<Network>,
    /// The cards that can be turned off or on: not those without a cable.
    pub cards: Vec<Card>,
    /// The device internet traffic goes out of now (it can be one that
    /// isn't in `networks`, such as a VPN's).
    pub current: Option<String>,
    /// Whether a network was chosen here (its metric says so).
    pub chosen: bool,
}

impl Routes {
    /// The state now; `None` without NetworkManager.
    pub fn read() -> Option<Self> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        // `-e no`: names are shown as they are, without backslashes.
        let devices = run("nmcli", &["-t", "-e", "no", "-f", "GENERAL,IP4.GATEWAY,IP6.GATEWAY", "device", "show"]).ok()?;
        let current = current_device();
        let defaults = run("ip", &["-4", "route", "show", "default"]).unwrap_or_default();
        let chosen = current.as_deref().is_some_and(|device| was_chosen(&defaults, device));
        Some(Self { networks: parse_devices(&devices), cards: parse_cards(&devices), current, chosen })
    }

    /// The network in use, if it's one of the listed ones.
    pub fn current_network(&self) -> Option<&Network> {
        let current = self.current.as_deref()?;
        self.networks.iter().find(|network| network.device == current)
    }

    /// Sends internet traffic through `device`, then checks it took effect.
    /// Blocks for up to a few seconds.
    pub fn choose(&self, device: &str) -> anyhow::Result<()> {
        if !self.networks.iter().any(|network| network.device == device) {
            bail!("{device} isn't connected any more");
        }
        for network in &self.networks {
            let metric = if network.device == device { CHOSEN } else { OTHERS };
            let metric = metric.to_string();
            if let Err(error) = set_metrics(&network.device, &metric, &metric) {
                // Not half-way: back to how the system had it.
                let _ = self.automatic();
                return Err(error);
            }
        }
        for _ in 0..10 {
            if current_device().as_deref() == Some(device) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        match current_device() {
            Some(other) => bail!("the system still uses {other} (a VPN, or another route, comes first)"),
            None => bail!("the system has no route to the internet now"),
        }
    }

    /// Back to the metrics of the saved profiles (normally: the system's).
    pub fn automatic(&self) -> anyhow::Result<()> {
        let mut result = Ok(());
        for network in &self.networks {
            let saved = |property: &str| {
                run("nmcli", &["-g", property, "connection", "show", "uuid", &network.uuid])
                    .ok()
                    .map(|metric| metric.trim().to_string())
                    .filter(|metric| !metric.is_empty())
                    .unwrap_or_else(|| "-1".into())
            };
            let restored = set_metrics(&network.device, &saved("ipv4.route-metric"), &saved("ipv6.route-metric"));
            // One failing doesn't stop the others from being restored.
            if restored.is_err() {
                result = restored;
            }
        }
        result
    }
}

/// Disconnects a card. It stays off (NetworkManager doesn't reconnect it by
/// itself) until [`turn_on`].
pub fn turn_off(device: &str) -> anyhow::Result<()> {
    run("nmcli", &["--wait", "10", "device", "disconnect", device]).map(drop)
}

/// Connects a card again, with the saved network that suits it best.
/// Blocks until it's connected (Wi-Fi takes some seconds).
pub fn turn_on(device: &str) -> anyhow::Result<()> {
    run("nmcli", &["--wait", "30", "device", "connect", device]).map(drop)
}

/// Changes a live device's metrics (not its saved profile).
fn set_metrics(device: &str, ipv4: &str, ipv6: &str) -> anyhow::Result<()> {
    run(
        "nmcli",
        &["--wait", "10", "device", "modify", device, "ipv4.route-metric", ipv4, "ipv6.route-metric", ipv6],
    )
    .map(drop)
}

/// The device the system would use for an internet address. Only looks in
/// the routing tables: nothing is sent.
fn current_device() -> Option<String> {
    let lookup = |family: &str, address: &str| {
        run("ip", &[family, "route", "get", address]).ok().and_then(|route| word_after(&route, "dev"))
    };
    lookup("-4", "1.1.1.1").or_else(|| lookup("-6", "2606:4700:4700::1111"))
}

fn word_after(text: &str, name: &str) -> Option<String> {
    let mut words = text.split_whitespace();
    words.find(|word| *word == name)?;
    words.next().map(str::to_string)
}

/// Whether `device`'s default route (in `ip route show default`) has the
/// metric [`Routes::choose`] gives.
fn was_chosen(defaults: &str, device: &str) -> bool {
    defaults
        .lines()
        .filter(|line| word_after(line, "dev").as_deref() == Some(device))
        .filter_map(|line| word_after(line, "metric")?.parse::<u32>().ok())
        .any(|metric| metric == CHOSEN || metric == CHOSEN + PENALTY)
}

/// The value of `name` in one device's block of `nmcli device show`.
fn field<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    block
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty() && *value != "--")
}

/// A device type as people call it.
fn kind_name(kind: &str) -> &str {
    match kind {
        "wifi" => "Wi-Fi",
        "ethernet" => "Ethernet",
        "gsm" | "cdma" | "wwan" => "Mobile",
        "bt" | "bluetooth" => "Bluetooth",
        "tun" | "wireguard" | "vpn" => "VPN",
        other => other,
    }
}

/// The cards that can be turned off or on, from `nmcli device show`.
fn parse_cards(text: &str) -> Vec<Card> {
    text.split("\n\n")
        .filter_map(|block| {
            let device = field(block, "GENERAL.DEVICE")?;
            let kind = field(block, "GENERAL.TYPE").filter(|kind| matches!(*kind, "wifi" | "ethernet" | "gsm" | "cdma"))?;
            let state = field(block, "GENERAL.STATE").filter(|state| !state.contains("externally"))?;
            // 10: not NetworkManager's; 20: no cable, or the radio is off;
            // 30: disconnected; 40-100: connecting or connected; 110:
            // disconnecting; 120: couldn't connect.
            let on = match state.split(' ').next()?.parse::<u32>().ok()? {
                30 | 110 | 120 => false,
                40..=100 => true,
                _ => return None,
            };
            Some(Card {
                device: device.to_string(),
                kind: kind_name(kind).to_string(),
                name: field(block, "GENERAL.CONNECTION").filter(|_| on).map(str::to_string),
                on,
            })
        })
        .collect()
}

/// The connected networks that have a gateway, from `nmcli device show`.
fn parse_devices(text: &str) -> Vec<Network> {
    let mut networks = Vec::new();
    for block in text.split("\n\n") {
        let field = |name: &str| field(block, name);
        let (Some(device), Some(uuid)) = (field("GENERAL.DEVICE"), field("GENERAL.CON-UUID")) else { continue };
        // "externally": made by something else (Docker, a VPN client), not
        // NetworkManager's to change.
        let connected = field("GENERAL.STATE")
            .is_some_and(|state| state.starts_with("100") && !state.contains("externally"));
        if !connected || (field("IP4.GATEWAY").is_none() && field("IP6.GATEWAY").is_none()) {
            continue;
        }
        let kind = kind_name(field("GENERAL.TYPE").unwrap_or_default());
        let connectivity = field("GENERAL.IP4-CONNECTIVITY").and_then(|value| value.chars().next());
        networks.push(Network {
            device: device.to_string(),
            kind: kind.to_string(),
            name: field("GENERAL.CONNECTION").unwrap_or(device).to_string(),
            uuid: uuid.to_string(),
            internet: match connectivity {
                Some('4') => Internet::Full,
                Some('2') => Internet::Portal,
                Some('1' | '3') => Internet::Limited,
                _ => Internet::Unknown,
            },
        });
    }
    networks
}

/// Runs a command, returning its output, or its error message.
fn run(program: &str, args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C") // "connected", not its translation.
        .stdin(std::process::Stdio::null())
        .output()
        .with_context(|| format!("can't run {program}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!("{}", error.trim().trim_start_matches("Error: "));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICES: &str = "\
GENERAL.DEVICE:wlan0
GENERAL.TYPE:wifi
GENERAL.STATE:100 (connected)
GENERAL.IP4-CONNECTIVITY:4 (full)
GENERAL.CONNECTION:Guest: 2nd floor
GENERAL.CON-UUID:aaaa
IP4.GATEWAY:192.168.1.1
IP6.GATEWAY:

GENERAL.DEVICE:eth0
GENERAL.TYPE:ethernet
GENERAL.STATE:100 (connected)
GENERAL.IP4-CONNECTIVITY:3 (limited)
GENERAL.CONNECTION:Office
GENERAL.CON-UUID:bbbb
IP4.GATEWAY:10.0.0.1

GENERAL.DEVICE:docker0
GENERAL.TYPE:bridge
GENERAL.STATE:100 (connected (externally))
GENERAL.CONNECTION:docker0
GENERAL.CON-UUID:cccc
IP4.GATEWAY:

GENERAL.DEVICE:eth1
GENERAL.TYPE:ethernet
GENERAL.STATE:20 (unavailable)
GENERAL.CONNECTION:
GENERAL.CON-UUID:

GENERAL.DEVICE:eth2
GENERAL.TYPE:ethernet
GENERAL.STATE:30 (disconnected)
GENERAL.CONNECTION:
GENERAL.CON-UUID:

GENERAL.DEVICE:p2p-dev-wlan0
GENERAL.TYPE:wifi-p2p
GENERAL.STATE:30 (disconnected)

GENERAL.DEVICE:veth01
GENERAL.TYPE:ethernet
GENERAL.STATE:10 (unmanaged)
";

    #[test]
    fn cards_to_turn_off_or_on() {
        let cards = parse_cards(DEVICES);
        let seen: Vec<_> = cards.iter().map(|card| (card.device.as_str(), card.label(), card.on)).collect();
        // Not Docker's, nor one without a cable (eth1).
        assert_eq!(
            seen,
            [
                ("wlan0", "Wi-Fi · Guest: 2nd floor".to_string(), true),
                ("eth0", "Ethernet · Office".to_string(), true),
                ("eth2", "Ethernet · eth2".to_string(), false),
            ]
        );
    }

    #[test]
    fn only_connected_networks_with_a_gateway() {
        let networks = parse_devices(DEVICES);
        let seen: Vec<_> = networks.iter().map(|n| (n.device.as_str(), n.label(), n.internet)).collect();
        assert_eq!(
            seen,
            [
                // A name with a colon is kept whole.
                ("wlan0", "Wi-Fi · Guest: 2nd floor".to_string(), Internet::Full),
                ("eth0", "Ethernet · Office".to_string(), Internet::Limited),
            ]
        );
    }

    #[test]
    fn the_device_in_use() {
        let route = "1.1.1.1 via 192.168.1.1 dev wlan0 src 192.168.1.7 uid 1000 \n    cache \n";
        assert_eq!(word_after(route, "dev").as_deref(), Some("wlan0"));
        assert_eq!(word_after("", "dev"), None);
    }

    #[test]
    fn a_chosen_network_is_recognised() {
        let automatic = "default via 192.168.1.1 dev wlan0 proto dhcp metric 600 \n\
                         default via 10.0.0.1 dev eth0 proto dhcp metric 20100 \n";
        assert!(!was_chosen(automatic, "wlan0"));
        // Chosen, and failing the internet check: still before the other.
        let chosen = "default via 10.0.0.1 dev eth0 proto dhcp metric 20050 \n\
                      default via 192.168.1.1 dev wlan0 proto dhcp metric 21000 \n";
        assert!(was_chosen(chosen, "eth0"));
        assert!(!was_chosen(chosen, "wlan0"));
        assert!(CHOSEN + PENALTY < OTHERS);
    }

    /// Only reads: `cargo test real_routes -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs NetworkManager"]
    fn real_routes() {
        println!("{:#?}", Routes::read());
    }
}
