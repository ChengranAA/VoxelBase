//! Who is who: one Ed25519 key per device (board ServerSecure 02 · 2).
//!
//! * The key's public half is the device's identity: TLS presents it as a
//!   raw public key (no certificate authority), and every op is signed
//!   with it.
//! * The author id that the segmentation model uses (`OpId::author`) is
//!   derived from the public key, so an author id can no longer be picked
//!   at will: a forged id has no key that signs for it.
//! * Two devices meeting for the first time compare a six-digit code
//!   computed from both keys ([`short_code`]); after that they know each
//!   other.
//!
//! The private key (PKCS#8) lives in the system keychain where there is
//! one (macOS, board decision 5), else in a file readable by the user
//! alone. A key found in the file is moved into the keychain once.

use std::io;
use std::path::Path;

/// Where this device's private key is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPlace {
    Keychain,
    File,
}

use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};

/// An Ed25519 public key.
pub type PublicKey = [u8; 32];

/// The DER prefix of an Ed25519 SubjectPublicKeyInfo (RFC 8410): what TLS
/// carries as a raw public key is this followed by the 32 key bytes.
const SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// The DER prefix of an Ed25519 PKCS#8 v1 private key: then the 32-byte seed.
const PKCS8_V1_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// This device's key.
pub struct DeviceKey {
    pkcs8: Vec<u8>,
    pair: Ed25519KeyPair,
}

impl Clone for DeviceKey {
    fn clone(&self) -> Self {
        Self::from_pkcs8(&self.pkcs8).expect("a key that parsed once")
    }
}

impl std::fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the private half.
        f.debug_struct("DeviceKey")
            .field("author", &self.author())
            .finish()
    }
}

impl DeviceKey {
    /// A new key (in memory only).
    pub fn generate() -> Self {
        let rng = SystemRandom::new();
        let doc = Ed25519KeyPair::generate_pkcs8(&rng).expect("system randomness");
        Self::from_pkcs8(doc.as_ref()).expect("a key ring just made")
    }

    /// A key made from a known seed. Anyone who knows the seed has the
    /// key: for tests only.
    #[doc(hidden)]
    pub fn from_seed(seed: [u8; 32]) -> Self {
        let mut der = PKCS8_V1_PREFIX.to_vec();
        der.extend_from_slice(&seed);
        Self::from_pkcs8(&der).expect("a well-formed seed key")
    }

    /// Test device `n`: the same key every time, anyone can make it.
    #[doc(hidden)]
    pub fn test_device(n: u32) -> Self {
        let mut seed = [0u8; 32];
        seed[..4].copy_from_slice(&n.to_le_bytes());
        seed[31] = 0x7e;
        Self::from_seed(seed)
    }

    pub fn from_pkcs8(pkcs8: &[u8]) -> Result<Self, String> {
        let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(pkcs8).map_err(|e| e.to_string())?;
        Ok(Self {
            pkcs8: pkcs8.to_vec(),
            pair,
        })
    }

    /// The key in `file`, made (and written, readable by the user alone)
    /// the first time.
    pub fn load_or_create(file: &Path) -> io::Result<Self> {
        match std::fs::read(file) {
            Ok(bytes) => Self::from_pkcs8(&bytes)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let key = Self::generate();
                if let Some(dir) = file.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                let tmp = file.with_extension("partial");
                write_private(&tmp, &key.pkcs8)?;
                std::fs::rename(&tmp, file)?;
                Ok(key)
            }
            Err(e) => Err(e),
        }
    }

    /// This device's key: in the keychain where there is one (a key in
    /// `file` moves there, and the file goes once the keychain holds it),
    /// else in `file`. A keychain that refuses (locked, access denied) is
    /// an error, not a reason to make a second identity.
    pub fn load_or_create_secure(file: &Path) -> io::Result<(Self, KeyPlace)> {
        #[cfg(target_os = "macos")]
        if let Some(key) = keychain::load_or_move(file)? {
            return Ok((key, KeyPlace::Keychain));
        }
        Self::load_or_create(file).map(|k| (k, KeyPlace::File))
    }

    /// Forget this device's key: the keychain's item (where there is one,
    /// with `secure`) and `file`. Nothing there is not an error.
    pub fn forget(file: &Path, secure: bool) -> io::Result<()> {
        #[cfg(target_os = "macos")]
        if secure {
            keychain::delete()?;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = secure;
        match std::fs::remove_file(file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn public(&self) -> PublicKey {
        self.pair
            .public_key()
            .as_ref()
            .try_into()
            .expect("Ed25519 public keys are 32 bytes")
    }

    /// The author id this key signs for.
    pub fn author(&self) -> u32 {
        author_of(&self.public())
    }

    pub fn sign(&self, msg: &[u8]) -> Vec<u8> {
        self.pair.sign(msg).as_ref().to_vec()
    }

    /// The private key as PKCS#8 (for TLS).
    pub(crate) fn pkcs8(&self) -> &[u8] {
        &self.pkcs8
    }
}

#[cfg(target_os = "macos")]
mod keychain {
    use std::io;
    use std::path::Path;

    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    use super::DeviceKey;

    const SERVICE: &str = "VoxelBase device key";
    const ACCOUNT: &str = "device";
    /// errSecItemNotFound.
    const NOT_FOUND: i32 = -25300;

    fn refused(e: security_framework::base::Error) -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, format!("keychain: {e}"))
    }

    /// Take the key out of the keychain (none there is fine).
    pub(super) fn delete() -> io::Result<()> {
        match delete_generic_password(SERVICE, ACCOUNT) {
            Err(e) if e.code() != NOT_FOUND => Err(refused(e)),
            _ => Ok(()),
        }
    }

    /// The key in the keychain; one from `file` (or a new one) put there
    /// first if it holds none. `None`: the keychain would not store it,
    /// keep using the file.
    pub(super) fn load_or_move(file: &Path) -> io::Result<Option<DeviceKey>> {
        match get_generic_password(SERVICE, ACCOUNT) {
            Ok(bytes) => DeviceKey::from_pkcs8(&bytes)
                .map(Some)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("keychain: {e}"))),
            Err(e) if e.code() == NOT_FOUND => {
                let key = match std::fs::read(file) {
                    Ok(bytes) => DeviceKey::from_pkcs8(&bytes)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => DeviceKey::generate(),
                    Err(e) => return Err(e),
                };
                if set_generic_password(SERVICE, ACCOUNT, key.pkcs8()).is_err() {
                    return Ok(None);
                }
                // Only a key the keychain gives back may leave the file.
                match get_generic_password(SERVICE, ACCOUNT) {
                    Ok(back) if back == key.pkcs8() => {
                        let _ = std::fs::remove_file(file);
                        Ok(Some(key))
                    }
                    Ok(_) => Ok(None),
                    Err(e) => Err(refused(e)),
                }
            }
            Err(e) => Err(refused(e)),
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Whether `sig` is `key`'s signature of `msg`.
pub fn verify(key: &PublicKey, msg: &[u8], sig: &[u8]) -> bool {
    UnparsedPublicKey::new(&ED25519, key).verify(msg, sig).is_ok()
}

/// The author id of a public key: the first four bytes of its SHA-256,
/// never 0 (reserved).
pub fn author_of(key: &PublicKey) -> u32 {
    let d = ring::digest::digest(&ring::digest::SHA256, key);
    let id = u32::from_le_bytes(d.as_ref()[..4].try_into().unwrap());
    if id == 0 { 1 } else { id }
}

/// The six digits two people read to each other the first time their
/// devices meet (the same on both sides, whoever is first).
pub fn short_code(a: &PublicKey, b: &PublicKey) -> String {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(b"voxelbase pairing v1");
    ctx.update(lo);
    ctx.update(hi);
    let d = ctx.finish();
    let n = u32::from_le_bytes(d.as_ref()[..4].try_into().unwrap()) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// The six digits that name a server's key on their own, so a person can
/// check a key change against what the server printed at start (board
/// ShareRoles 01′).
pub fn server_code(key: &PublicKey) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(b"voxelbase server v1");
    ctx.update(key);
    let d = ctx.finish();
    let n = u32::from_le_bytes(d.as_ref()[..4].try_into().unwrap()) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// Six digits both ends of a knock show (board ShareRoles 01 A): the
/// sharer's server key and the knocking device's key go into it, so a
/// device in the middle that swapped either key shows other digits.
pub fn knock_code(server: &PublicKey, device: &PublicKey) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(b"voxelbase knock v1");
    ctx.update(server);
    ctx.update(device);
    let d = ctx.finish();
    let n = u32::from_le_bytes(d.as_ref()[..4].try_into().unwrap()) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// The DER SubjectPublicKeyInfo of `key` (what TLS sends).
pub fn spki(key: &PublicKey) -> Vec<u8> {
    let mut v = SPKI_PREFIX.to_vec();
    v.extend_from_slice(key);
    v
}

/// The key inside an Ed25519 SubjectPublicKeyInfo, if that is what it is.
pub fn from_spki(der: &[u8]) -> Option<PublicKey> {
    (der.len() == 44 && der[..12] == SPKI_PREFIX).then(|| der[12..].try_into().unwrap())
}

/// A short printable form of a key (first 8 bytes, hex), for logs.
pub fn fingerprint(key: &PublicKey) -> String {
    key[..8].iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forgotten_key_is_gone_and_the_next_is_new() {
        let dir = std::env::temp_dir().join(format!("vb-forget-{}", std::process::id()));
        let file = dir.join("device.key");
        let first = DeviceKey::load_or_create(&file).unwrap().public();
        DeviceKey::forget(&file, false).unwrap();
        assert!(!file.exists());
        // Forgetting twice is fine.
        DeviceKey::forget(&file, false).unwrap();
        assert_ne!(DeviceKey::load_or_create(&file).unwrap().public(), first);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_signature_verifies_only_with_its_key_and_message() {
        let a = DeviceKey::generate();
        let b = DeviceKey::generate();
        let sig = a.sign(b"stroke");
        assert!(verify(&a.public(), b"stroke", &sig));
        assert!(!verify(&b.public(), b"stroke", &sig));
        assert!(!verify(&a.public(), b"stroke!", &sig));
    }

    #[test]
    fn the_author_id_follows_the_key() {
        let a = DeviceKey::generate();
        assert_eq!(a.author(), author_of(&a.public()));
        assert_ne!(a.author(), 0);
        assert_ne!(a.author(), DeviceKey::generate().author());
    }

    #[test]
    fn both_sides_read_the_same_short_code() {
        let (a, b) = (DeviceKey::generate(), DeviceKey::generate());
        let code = short_code(&a.public(), &b.public());
        assert_eq!(code, short_code(&b.public(), &a.public()));
        assert_eq!(code.len(), 7);
        assert_ne!(code, short_code(&a.public(), &DeviceKey::generate().public()));
    }

    #[test]
    fn the_key_file_is_made_once_private_and_read_back() {
        let dir = std::env::temp_dir().join(format!("vb-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("device.key");
        let a = DeviceKey::load_or_create(&file).unwrap();
        let b = DeviceKey::load_or_create(&file).unwrap();
        assert_eq!(a.public(), b.public());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_seed_key_is_the_same_key_every_time() {
        let a = DeviceKey::from_seed([7; 32]);
        assert_eq!(a.public(), DeviceKey::from_seed([7; 32]).public());
        assert!(verify(&a.public(), b"x", &a.sign(b"x")));
    }

    #[test]
    fn a_server_code_is_six_digits_and_follows_the_key() {
        let k = DeviceKey::from_seed([3; 32]).public();
        let code = server_code(&k);
        assert_eq!(code, server_code(&k));
        assert_eq!(code.len(), 7);
        assert_ne!(code, server_code(&DeviceKey::from_seed([4; 32]).public()));
    }

    #[test]
    fn spki_round_trips() {
        let k = DeviceKey::generate().public();
        assert_eq!(from_spki(&spki(&k)), Some(k));
        assert_eq!(from_spki(&[0u8; 44]), None);
    }
}
