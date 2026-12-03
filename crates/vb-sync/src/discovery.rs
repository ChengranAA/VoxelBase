//! Finding shares on the local network (board ShareRoles S2a, Share 03):
//! a device that shares announces itself over multicast DNS; others list
//! what they hear (the start page's NEARBY).
//!
//! What is announced is public on the network: a display name, the
//! subject's label, the author id and the server's public key. No data,
//! nothing secret; the key lets the joiner pin the server before it ever
//! connects, so a copycat announcement with another key is refused by TLS.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::identity::{self, PublicKey};
use crate::protocol::PROTOCOL;

/// The DNS-SD service type.
pub const SERVICE: &str = "_voxelbase._udp.local.";

/// What a sharing device says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announce {
    /// Who shares (display name).
    pub name: String,
    /// What is shared, as the user would recognise it (e.g. `SUB-07`).
    pub subject: String,
    /// The sharer's author id (its colour on the joiner's screen).
    pub author: u32,
    /// The embedded server's key.
    pub key: PublicKey,
    /// The embedded server's port (QUIC and TCP).
    pub port: u16,
    /// The room shared (a joiner without the file joins it by this).
    pub room: String,
}

/// A share heard on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub name: String,
    pub subject: String,
    pub author: u32,
    pub key: PublicKey,
    /// The room shared.
    pub room: String,
    /// Where it answers (IPv4 first, loopback last).
    pub addrs: Vec<SocketAddr>,
}

impl Share {
    /// A `vb://` URL to connect to.
    pub fn url(&self) -> Option<String> {
        self.addrs.first().map(|a| format!("vb://{a}"))
    }
}

fn hex(k: &PublicKey) -> String {
    k.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<PublicKey> {
    let v: Option<Vec<u8>> = (0..s.len())
        .step_by(2)
        .map(|i| s.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()))
        .collect();
    v?.try_into().ok()
}

/// Keeps an announcement on the network while it lives.
pub struct Advertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advertiser {
    pub fn start(a: &Announce) -> Result<Self, String> {
        let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
        let fp = identity::fingerprint(&a.key);
        // Unique per key; the name is there for people reading raw listings.
        let instance = format!("{} {}", a.name, &fp[..8]);
        let host = format!("vb-{fp}.local.");
        let props = [
            ("n", a.name.clone()),
            ("s", a.subject.clone()),
            ("a", a.author.to_string()),
            ("k", hex(&a.key)),
            ("v", PROTOCOL.to_string()),
            ("r", a.room.clone()),
        ];
        let info = ServiceInfo::new(SERVICE, &instance, &host, "", a.port, &props[..])
            .map_err(|e| e.to_string())?
            .enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        daemon.register(info).map_err(|e| e.to_string())?;
        Ok(Self { daemon, fullname })
    }
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        // Say goodbye so listings drop it at once, not after the TTL.
        if let Ok(done) = self.daemon.unregister(&self.fullname) {
            let _ = done.recv_timeout(std::time::Duration::from_millis(500));
        }
        let _ = self.daemon.shutdown();
    }
}

/// Listens for shares; [`Nearby::poll`] takes in what was heard.
pub struct Nearby {
    daemon: ServiceDaemon,
    events: mdns_sd::Receiver<ServiceEvent>,
    shares: BTreeMap<String, Share>,
}

impl Nearby {
    pub fn start() -> Result<Self, String> {
        let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
        let events = daemon.browse(SERVICE).map_err(|e| e.to_string())?;
        Ok(Self {
            daemon,
            events,
            shares: BTreeMap::new(),
        })
    }

    /// Take in what was heard since the last call; whether the list changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                ServiceEvent::ServiceResolved(s) => {
                    let get = |k: &str| s.get_property_val_str(k).map(str::to_string);
                    // Another protocol speaks another language: not listed.
                    if get("v") != Some(PROTOCOL.to_string()) {
                        continue;
                    }
                    let Some(key) = get("k").and_then(|k| unhex(&k)) else {
                        continue;
                    };
                    let port = s.get_port();
                    let mut ips: Vec<IpAddr> =
                        s.get_addresses().iter().map(|ip| ip.to_ip_addr()).collect();
                    // The network's own addresses first; loopback (a share
                    // on this very machine) last.
                    ips.sort_by_key(|ip| (ip.is_loopback(), ip.is_ipv6(), *ip));
                    if ips.is_empty() {
                        continue;
                    }
                    let share = Share {
                        name: get("n").unwrap_or_default(),
                        subject: get("s").unwrap_or_default(),
                        author: get("a").and_then(|a| a.parse().ok()).unwrap_or(0),
                        key,
                        room: get("r").unwrap_or_default(),
                        addrs: ips
                            .into_iter()
                            .map(|ip| SocketAddr::new(ip, port))
                            .collect(),
                    };
                    let name = s.get_fullname().to_string();
                    if self.shares.get(&name) != Some(&share) {
                        self.shares.insert(name, share);
                        changed = true;
                    }
                }
                ServiceEvent::ServiceRemoved(_, name) => {
                    changed |= self.shares.remove(&name).is_some();
                }
                _ => {}
            }
        }
        changed
    }

    /// Shares heard and not gone, by announcement.
    pub fn shares(&self) -> Vec<Share> {
        self.shares.values().cloned().collect()
    }
}

impl Drop for Nearby {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_through_text() {
        let k = crate::DeviceKey::from_seed([5; 32]).public();
        assert_eq!(unhex(&hex(&k)), Some(k));
        assert_eq!(unhex("zz"), None);
    }

    /// Needs multicast on a real network interface; run by hand.
    #[test]
    #[ignore]
    fn a_share_is_heard_and_its_goodbye_too() {
        let key = crate::DeviceKey::from_seed([6; 32]).public();
        let mut near = Nearby::start().unwrap();
        let ad = Advertiser::start(&Announce {
            name: "陈".into(),
            subject: "SUB-07".into(),
            author: 9,
            key,
            port: 7999,
            room: "0123abcd".into(),
        })
        .unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let found = loop {
            near.poll();
            if let Some(s) = near.shares().into_iter().find(|s| s.key == key) {
                break s;
            }
            assert!(std::time::Instant::now() < until, "not heard");
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        assert_eq!(
            (found.name.as_str(), found.subject.as_str(), found.author),
            ("陈", "SUB-07", 9)
        );
        assert_eq!(found.addrs[0].port(), 7999);
        drop(ad);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while near.shares().iter().any(|s| s.key == key) {
            near.poll();
            assert!(std::time::Instant::now() < until, "goodbye not heard");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
