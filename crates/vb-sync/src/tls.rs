//! TLS 1.3 with raw public keys on both sides (RFC 7250): each end shows
//! its device key, no certificate authority is involved (board
//! ServerSecure 02 · 1). The same configs serve QUIC and the TCP fallback.
//!
//! * The server accepts any Ed25519 key and remembers which one the
//!   connection proved; the author id of that key is the only one the
//!   connection may write as.
//! * The client pins the server's key when it knows it (from pairing, or
//!   from the first visit), and refuses a server that shows another one.

use std::sync::{Arc, Mutex};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, ring as provider};
use rustls::pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer,
    UnixTime,
};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::sign::CertifiedKey;
use rustls::{DigitallySignedStruct, DistinguishedName, Error, SignatureScheme};

use crate::identity::{self, DeviceKey, PublicKey};

/// What both ends say they speak (ALPN).
pub const ALPN: &[u8] = b"voxelbase/5";

fn crypto() -> Arc<CryptoProvider> {
    Arc::new(provider::default_provider())
}

fn algorithms() -> WebPkiSupportedAlgorithms {
    provider::default_provider().signature_verification_algorithms
}

fn certified(key: &DeviceKey, provider: &CryptoProvider) -> Result<Arc<CertifiedKey>, Error> {
    let der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.pkcs8().to_vec()));
    let signer = provider.key_provider.load_private_key(der)?;
    Ok(Arc::new(CertifiedKey::new(
        vec![CertificateDer::from(identity::spki(&key.public()))],
        signer,
    )))
}

fn check_raw(cert: &CertificateDer<'_>) -> Result<PublicKey, Error> {
    identity::from_spki(cert.as_ref())
        .ok_or_else(|| Error::General("not an Ed25519 device key".into()))
}

fn tls13(
    msg: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
) -> Result<HandshakeSignatureValid, Error> {
    rustls::crypto::verify_tls13_signature_with_raw_key(
        msg,
        &SubjectPublicKeyInfoDer::from(cert.as_ref()),
        dss,
        &algorithms(),
    )
}

/// The server's view of clients: any device key, proved by the handshake.
#[derive(Debug)]
struct AnyDevice;

impl ClientCertVerifier for AnyDevice {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        check_raw(end_entity)?;
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General("TLS 1.3 only".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        tls13(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// The client's view of the server: the pinned key, or (first visit) any
/// key, which is then reported so it can be pinned.
#[derive(Debug)]
struct Pinned {
    expect: Option<PublicKey>,
    seen: Arc<Mutex<Option<PublicKey>>>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let key = check_raw(end_entity)?;
        // Kept even when refused: the caller shows the key that was offered.
        *self.seen.lock().unwrap() = Some(key);
        if self.expect.is_some_and(|k| k != key) {
            return Err(Error::General(format!(
                "the server shows another key ({}) than the one this device knows",
                identity::fingerprint(&key)
            )));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General("TLS 1.3 only".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        tls13(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// The server's TLS config: its own key, client keys required.
pub fn server_config(key: &DeviceKey) -> Result<rustls::ServerConfig, Error> {
    let p = crypto();
    let ck = certified(key, &p)?;
    let mut cfg = rustls::ServerConfig::builder_with_provider(p)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(AnyDevice))
        .with_cert_resolver(Arc::new(
            rustls::server::AlwaysResolvesServerRawPublicKeys::new(ck),
        ));
    cfg.alpn_protocols = vec![ALPN.to_vec()];
    Ok(cfg)
}

/// A client's TLS config: its own key; the server's pinned to `expect`
/// if known. `seen` receives the key the server proved.
pub fn client_config(
    key: &DeviceKey,
    expect: Option<PublicKey>,
    seen: Arc<Mutex<Option<PublicKey>>>,
) -> Result<rustls::ClientConfig, Error> {
    let p = crypto();
    let ck = certified(key, &p)?;
    let mut cfg = rustls::ClientConfig::builder_with_provider(p)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { expect, seen }))
        .with_client_cert_resolver(Arc::new(
            rustls::client::AlwaysResolvesClientRawPublicKeys::new(ck),
        ));
    cfg.alpn_protocols = vec![ALPN.to_vec()];
    Ok(cfg)
}

/// The device key a peer proved, from its presented "certificates".
pub fn peer_key(certs: &[CertificateDer<'_>]) -> Option<PublicKey> {
    certs.first().and_then(|c| identity::from_spki(c.as_ref()))
}
