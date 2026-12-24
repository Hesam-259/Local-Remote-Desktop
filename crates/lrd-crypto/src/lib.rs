//! Device identity, password hashing, pairing codes and the rustls
//! configuration used by the QUIC transport.
//!
//! Identity model
//! --------------
//! Each installation owns one Ed25519 key pair. The private key is stored as a
//! 32-byte seed in a file with owner-only permissions (on Windows the file is
//! protected with DPAPI, see `lrd-core::secrets`). The device ID is the
//! lowercase hex SHA-256 of the SubjectPublicKeyInfo (SPKI) DER encoding of
//! the public key. The same key signs the self-signed TLS certificate that the
//! device presents in the QUIC/TLS 1.3 handshake, so proving possession of the
//! TLS key proves possession of the device identity.
//!
//! Trust model
//! -----------
//! Certificates are self-signed. Peers are verified by pinning the device ID
//! derived from the peer certificate. The first contact is trust-on-first-use
//! (TOFU): the ID is recorded and later connections with a different ID for
//! the same address are rejected. Pairing and password approval add explicit
//! user consent on top of the cryptographic identity.

use argon2::password_hash::rand_core::OsRng as PwOsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand_core::RngCore;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, Error as TlsError, SignatureScheme};
use sha2::{Digest, Sha256};
use std::fmt;
use std::sync::Arc;
use thiserror::Error;

/// PKCS#8 v2 prefix for an Ed25519 private key (RFC 8410). Followed by the
/// 32-byte seed.
const PKCS8_ED25519_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];
/// SubjectPublicKeyInfo prefix for an Ed25519 public key. Followed by the
/// 32-byte raw public key.
pub const SPKI_ED25519_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("invalid identity key material")]
    InvalidKey,
    #[error("invalid device id")]
    InvalidDeviceId,
    #[error("signature verification failed")]
    BadSignature,
    #[error("password hashing failed: {0}")]
    Hash(String),
    #[error("TLS configuration error: {0}")]
    Tls(String),
}

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Identity {
    signing: SigningKey,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity")
            .field("device_id", &self.device_id())
            .finish()
    }
}

impl Identity {
    /// Generate a new random identity.
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        rand_core::OsRng.fill_bytes(&mut seed);
        Self {
            signing: SigningKey::from_bytes(&seed),
        }
    }

    /// Restore an identity from its 32-byte seed.
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            signing: SigningKey::from_bytes(&seed),
        }
    }

    pub fn seed(&self) -> [u8; 32] {
        self.signing.to_bytes()
    }

    pub fn verifying_key(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    /// SPKI DER encoding of the public key (44 bytes).
    pub fn spki_der(&self) -> Vec<u8> {
        spki_der(&self.verifying_key())
    }

    /// Device ID: lowercase hex SHA-256 of the SPKI DER.
    pub fn device_id(&self) -> String {
        device_id_from_spki(&self.spki_der())
    }

    /// PKCS#8 DER encoding of the private key (48 bytes).
    pub fn pkcs8_der(&self) -> Vec<u8> {
        let seed = self.seed();
        let mut out = Vec::with_capacity(48);
        out.extend_from_slice(&PKCS8_ED25519_PREFIX);
        out.extend_from_slice(&seed);
        out
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.signing.sign(msg).to_bytes()
    }

    /// Build a self-signed X.509 certificate for this identity, valid for ten
    /// years, and return `(certificate_der, private_key_der)`.
    pub fn certificate(&self) -> Result<(Vec<u8>, Vec<u8>), CryptoError> {
        use rcgen::{CertificateParams, DnType, IsCa, KeyPair};
        let key_pair = KeyPair::from_der_and_sign_algo(
            &PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.pkcs8_der())),
            &rcgen::PKCS_ED25519,
        )
        .map_err(|e| CryptoError::Tls(format!("rcgen key: {e}")))?;
        let mut params = CertificateParams::new(Vec::<String>::new())
            .map_err(|e| CryptoError::Tls(format!("rcgen params: {e}")))?;
        params.is_ca = IsCa::NoCa;
        params
            .distinguished_name
            .push(DnType::CommonName, format!("LRD {}", self.device_id()));
        // Fixed serial derived from the identity keeps certificates stable.
        let mut h = Sha256::new();
        h.update(b"lrd-cert-serial");
        h.update(self.verifying_key());
        let digest = h.finalize();
        params.serial_number = Some(rcgen::SerialNumber::from_slice(&digest[..16]));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(1_700_000_000);
        let offset = rcgen::date_time_ymd(1970, 1, 1);
        let _ = offset;
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        // 2036 is safely within the range accepted by common TLS stacks.
        params.not_after = rcgen::date_time_ymd(2036, 1, 1);
        let _ = now;
        let cert = params
            .self_signed(&key_pair)
            .map_err(|e| CryptoError::Tls(format!("rcgen sign: {e}")))?;
        Ok((cert.der().to_vec(), key_pair.serialize_der()))
    }
}

pub fn spki_der(raw_pubkey: &[u8; 32]) -> Vec<u8> {
    let mut v = Vec::with_capacity(44);
    v.extend_from_slice(&SPKI_ED25519_PREFIX);
    v.extend_from_slice(raw_pubkey);
    v
}

pub fn device_id_from_spki(spki: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(spki);
    hex::encode(h.finalize())
}

/// Extract the device ID from a DER-encoded peer certificate by locating its
/// Ed25519 SubjectPublicKeyInfo.
pub fn device_id_from_cert(cert_der: &[u8]) -> Option<String> {
    let window = SPKI_ED25519_PREFIX;
    cert_der
        .windows(window.len() + 32)
        .find(|w| w[..window.len()] == window[..])
        .map(|w| device_id_from_spki(&w[..window.len() + 32]))
}

pub fn verify_signature(raw_pubkey: &[u8; 32], msg: &[u8], sig: &[u8; 64]) -> bool {
    let Ok(vk) = VerifyingKey::from_bytes(raw_pubkey) else {
        return false;
    };
    let s = Signature::from_bytes(sig);
    vk.verify_strict(msg, &s).is_ok()
}

pub fn parse_public_key(hex_str: &str) -> Option<[u8; 32]> {
    let bytes = hex::decode(hex_str).ok()?;
    let arr: [u8; 32] = bytes.try_into().ok()?;
    VerifyingKey::from_bytes(&arr).ok()?;
    Some(arr)
}

/// Check that `device_id` equals the hash of the SPKI built from `raw_pubkey`.
pub fn device_id_matches_pubkey(device_id: &str, raw_pubkey: &[u8; 32]) -> bool {
    device_id == device_id_from_spki(&spki_der(raw_pubkey))
}

// ---------------------------------------------------------------------------
// Password hashing (Argon2id)
// ---------------------------------------------------------------------------

fn argon2id() -> Argon2<'static> {
    // 19 MiB memory, 2 iterations, 1 lane: OWASP-recommended minimum for
    // Argon2id. Verification reads parameters from the stored PHC string.
    let params = Params::new(19 * 1024, 2, 1, None).expect("valid argon2 params");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Hash a password into a PHC string with a random salt.
pub fn hash_password(password: &str) -> Result<String, CryptoError> {
    let salt = SaltString::generate(&mut PwOsRng);
    argon2id()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| CryptoError::Hash(e.to_string()))
}

/// Verify a password against a stored PHC string.
pub fn verify_password(password: &str, phc: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc) else {
        return false;
    };
    // Reject hashes that are not Argon2id.
    if parsed.algorithm.as_str() != "argon2id" {
        return false;
    }
    argon2id()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

// ---------------------------------------------------------------------------
// Pairing codes
// ---------------------------------------------------------------------------

/// Deterministic 6-digit pairing code derived from both device IDs. Both
/// devices show the same code; the user on the host must see the same code on
/// the controller before approving. It is bound to the TLS-authenticated
/// identities, so a device that cannot prove the identity cannot produce a
/// matching code.
pub fn pairing_code(id_a: &str, id_b: &str) -> String {
    let (first, second) = if id_a <= id_b {
        (id_a, id_b)
    } else {
        (id_b, id_a)
    };
    let mut h = Sha256::new();
    h.update(b"lrd-pairing-code-v1|");
    h.update(first.as_bytes());
    h.update(b"|");
    h.update(second.as_bytes());
    let digest = h.finalize();
    let n = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000;
    format!("{n:06}")
}

/// Constant-time byte comparison.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

// ---------------------------------------------------------------------------
// TLS configuration
// ---------------------------------------------------------------------------

#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Server certificate verifier that pins the peer's device ID.
#[derive(Debug)]
pub struct PinnedVerifier {
    /// Expected device ID, or `None` for trust-on-first-use.
    pub expected: Option<String>,
    /// When set, the observed device ID is stored here after verification.
    pub observed: Arc<std::sync::Mutex<Option<String>>>,
    provider: Arc<CryptoProvider>,
}

impl PinnedVerifier {
    pub fn new(expected: Option<String>) -> Self {
        PinnedVerifier {
            expected,
            observed: Arc::new(std::sync::Mutex::new(None)),
            provider: provider(),
        }
    }
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let id = device_id_from_cert(end_entity)
            .ok_or_else(|| TlsError::General("peer certificate has no Ed25519 SPKI".into()))?;
        if let Some(expected) = &self.expected {
            if !constant_time_eq(expected.as_bytes(), id.as_bytes()) {
                return Err(TlsError::General(format!(
                    "peer identity mismatch: expected {expected}, got {id}"
                )));
            }
        }
        if let Ok(mut slot) = self.observed.lock() {
            *slot = Some(id);
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Client certificate verifier for the host side. The TLS layer accepts any
/// self-signed Ed25519 client certificate and records its device ID; the
/// application then applies its trust policy (blocked / trusted / approval).
#[derive(Debug)]
pub struct ClientIdentityVerifier {
    pub observed: Arc<std::sync::Mutex<Option<String>>>,
    provider: Arc<CryptoProvider>,
}

impl ClientIdentityVerifier {
    pub fn new() -> Self {
        ClientIdentityVerifier {
            observed: Arc::new(std::sync::Mutex::new(None)),
            provider: provider(),
        }
    }
}

impl Default for ClientIdentityVerifier {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientCertVerifier for ClientIdentityVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, TlsError> {
        let id = device_id_from_cert(end_entity)
            .ok_or_else(|| TlsError::General("client certificate has no Ed25519 SPKI".into()))?;
        if let Ok(mut slot) = self.observed.lock() {
            *slot = Some(id);
        }
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }

    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }
}

/// Build a rustls server config that requires client certificates.
pub fn server_tls_config(identity: &Identity) -> Result<rustls::ServerConfig, CryptoError> {
    let (cert, key) = identity.certificate()?;
    let builder = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| CryptoError::Tls(e.to_string()))?
        .with_client_cert_verifier(Arc::new(ClientIdentityVerifier::new()))
        .with_single_cert(
            vec![CertificateDer::from(cert)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
        )
        .map_err(|e| CryptoError::Tls(e.to_string()))?;
    Ok(builder)
}

/// Build a rustls client config that presents the device certificate and pins
/// the expected peer device ID (or uses TOFU when `expected` is `None`).
/// Returns the config and a handle to the observed peer device ID.
#[allow(clippy::type_complexity)]
pub fn client_tls_config(
    identity: &Identity,
    expected: Option<String>,
) -> Result<(rustls::ClientConfig, Arc<std::sync::Mutex<Option<String>>>), CryptoError> {
    let (cert, key) = identity.certificate()?;
    let verifier = PinnedVerifier::new(expected);
    let observed = verifier.observed.clone();
    let builder = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| CryptoError::Tls(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_client_auth_cert(
            vec![CertificateDer::from(cert)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
        )
        .map_err(|e| CryptoError::Tls(e.to_string()))?;
    Ok((builder, observed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_deterministic_and_signs() {
        let id = Identity::from_seed([7u8; 32]);
        assert_eq!(id.device_id(), Identity::from_seed([7u8; 32]).device_id());
        assert_ne!(id.device_id(), Identity::generate().device_id());
        assert_eq!(id.device_id().len(), 64);
        let sig = id.sign(b"hello");
        assert!(verify_signature(&id.verifying_key(), b"hello", &sig));
        assert!(!verify_signature(&id.verifying_key(), b"hello!", &sig));
        assert!(device_id_matches_pubkey(
            &id.device_id(),
            &id.verifying_key()
        ));
        assert!(!device_id_matches_pubkey(
            &id.device_id(),
            &Identity::generate().verifying_key()
        ));
    }

    #[test]
    fn certificate_binds_identity() {
        let id = Identity::generate();
        let (cert, key) = id.certificate().unwrap();
        assert_eq!(device_id_from_cert(&cert).unwrap(), id.device_id());
        assert!(!key.is_empty());
        assert!(device_id_from_cert(b"not a cert").is_none());
    }

    #[test]
    fn password_hash_and_verify() {
        let phc = hash_password("correct horse").unwrap();
        assert!(phc.starts_with("$argon2id$"));
        assert!(!phc.contains("correct horse"));
        assert!(verify_password("correct horse", &phc));
        assert!(!verify_password("wrong", &phc));
        assert!(!verify_password("correct horse", "garbage"));
        let phc2 = hash_password("correct horse").unwrap();
        assert_ne!(phc, phc2, "salts must differ");
    }

    #[test]
    fn pairing_code_is_symmetric_and_six_digits() {
        let a = Identity::generate().device_id();
        let b = Identity::generate().device_id();
        let c1 = pairing_code(&a, &b);
        let c2 = pairing_code(&b, &a);
        assert_eq!(c1, c2);
        assert_eq!(c1.len(), 6);
        assert!(c1.chars().all(|c| c.is_ascii_digit()));
        assert_ne!(pairing_code(&a, &a), pairing_code(&a, &b));
    }
}
