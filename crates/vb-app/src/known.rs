//! The devices this one has met on a share (board ShareRoles 01′, 02 A):
//! after the six digits were compared once, a device is known and its
//! knock carries no code; the role it was given last is offered again.
//! A known name with another key is a new device (the code must match),
//! and once let in it takes the old one's place. Kept in `devices.json`
//! in the settings directory, by key (hex).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use vb_sync::{PublicKey, Role};

/// One device met.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnownDevice {
    /// Its key, hex.
    pub key: String,
    pub name: String,
    /// The role it had last on one of this device's shares (None: this
    /// device was the one let in).
    #[serde(default)]
    pub role: Option<Role>,
    /// When it was last let in or let us in (seconds since 1970).
    #[serde(default)]
    pub seen: u64,
}

/// What a knock is to this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Met {
    /// Never seen: compare the code.
    New,
    /// Known: no code; the role it had last.
    Known(Option<Role>),
    /// A known name with another key: a new device, the code must match.
    OtherKey,
}

fn file() -> PathBuf {
    crate::config::path("devices.json")
}

fn hex(k: &PublicKey) -> String {
    k.iter().map(|b| format!("{b:02x}")).collect()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The devices met, most recent first.
pub fn devices() -> Vec<KnownDevice> {
    devices_at(&file())
}

/// What the device `key` calling itself `name` is to this one.
pub fn met(key: &PublicKey, name: &str) -> Met {
    met_at(&file(), key, name)
}

/// Remember `key` as `name` (the code was compared, or it was known).
/// A known device of the same name with another key is forgotten: this
/// one takes its place. `role`: what it was given here (None keeps what
/// was remembered).
pub fn remember(key: &PublicKey, name: &str, role: Option<Role>) -> Result<(), String> {
    remember_at(&file(), key, name, role)
}

/// The role given to a known device changed.
pub fn set_role(key: &PublicKey, role: Role) -> Result<(), String> {
    set_role_at(&file(), key, role)
}

/// Forget a device: its next knock compares the code again.
pub fn forget(key_hex: &str) -> Result<(), String> {
    forget_at(&file(), key_hex)
}

fn devices_at(f: &Path) -> Vec<KnownDevice> {
    let mut v: Vec<KnownDevice> = crate::config::load(f, |_| Vec::new()).unwrap_or_default();
    v.sort_by_key(|a| std::cmp::Reverse(a.seen));
    v
}

fn save(f: &Path, v: &[KnownDevice]) -> Result<(), String> {
    crate::config::save(f, v).map_err(|e| format!("devices.json: {e}"))
}

fn met_at(f: &Path, key: &PublicKey, name: &str) -> Met {
    let h = hex(key);
    let all = devices_at(f);
    if let Some(d) = all.iter().find(|d| d.key == h) {
        return Met::Known(d.role);
    }
    if all.iter().any(|d| d.name == name) {
        Met::OtherKey
    } else {
        Met::New
    }
}

fn remember_at(f: &Path, key: &PublicKey, name: &str, role: Option<Role>) -> Result<(), String> {
    let h = hex(key);
    let mut all = devices_at(f);
    let old = all.iter().find(|d| d.key == h).and_then(|d| d.role);
    all.retain(|d| d.key != h && d.name != name);
    all.push(KnownDevice {
        key: h,
        name: name.to_string(),
        role: role.or(old),
        seen: now(),
    });
    save(f, &all)
}

fn set_role_at(f: &Path, key: &PublicKey, role: Role) -> Result<(), String> {
    let h = hex(key);
    let mut all = devices_at(f);
    let Some(d) = all.iter_mut().find(|d| d.key == h) else {
        return Ok(());
    };
    d.role = Some(role);
    save(f, &all)
}

fn forget_at(f: &Path, key_hex: &str) -> Result<(), String> {
    let mut all = devices_at(f);
    let n = all.len();
    all.retain(|d| d.key != key_hex);
    if all.len() == n {
        return Ok(());
    }
    save(f, &all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_then_other_key_then_forgotten() {
        let dir = std::env::temp_dir().join(format!("vb-known-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let f = dir.join("devices.json");
        let a = [1u8; 32];
        let b = [2u8; 32];
        assert_eq!(met_at(&f, &a, "Li"), Met::New);
        remember_at(&f, &a, "Li", Some(Role::View)).unwrap();
        assert_eq!(met_at(&f, &a, "Li"), Met::Known(Some(Role::View)));
        assert_eq!(met_at(&f, &b, "Li"), Met::OtherKey, "a known name, another key");
        set_role_at(&f, &a, Role::Edit).unwrap();
        assert_eq!(met_at(&f, &a, "Li"), Met::Known(Some(Role::Edit)));
        remember_at(&f, &b, "Li", Some(Role::View)).unwrap();
        assert_eq!(met_at(&f, &a, "Li"), Met::OtherKey, "the new key took its place");
        assert_eq!(devices_at(&f).len(), 1);
        forget_at(&f, &hex(&b)).unwrap();
        assert_eq!(met_at(&f, &b, "Li"), Met::New);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
