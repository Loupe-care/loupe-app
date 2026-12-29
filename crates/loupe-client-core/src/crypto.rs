use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature as Ed25519Signature, VerifyingKey as Ed25519VerifyingKey};
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature as P256Signature, VerifyingKey as P256VerifyingKey};
use p256::pkcs8::DecodePublicKey as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::LoupeError;

/// Default Factory Root CA key identifier referenced in `device_cert.json`.
pub const DEFAULT_FACTORY_CA_KEY_ID: &str = "loupe-factory-ca-v1";

/// Development/placeholder Factory Root CA Ed25519 public key (32 bytes).
///
/// In production releases, replace this constant with the real offline
/// `loupe-factory-ca-v1.pub` key bytes.
pub const DEFAULT_FACTORY_CA_PUBKEY: [u8; 32] = [
    0x3b, 0x6a, 0x27, 0xbc, 0xce, 0xb6, 0xa4, 0x2d,
    0x62, 0xa3, 0xa8, 0xd0, 0x2a, 0x6f, 0x0d, 0x73,
    0x65, 0x32, 0x15, 0x77, 0x1d, 0xe2, 0x43, 0xa6,
    0x3a, 0xc0, 0x48, 0xa1, 0x8b, 0x59, 0xda, 0x29,
];

/// Factory-signed device certificate (`device_cert.json`), aligned with
/// `02_Device_Identity_and_Loupe_Archive_Spec.md` §2.2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCert {
    pub version: u32,
    pub serial: String,
    pub hw_rev: String,
    pub mcu_uid_sha256: String,
    pub pubkey_alg: String,
    pub pubkey_b64: String,
    pub lcal_version: u32,
    pub lcal_sha256: String,
    pub provisioned_at: String,
    pub ca_key_id: String,
    pub ca_sig_b64: String,
}

/// Canonical subset of `DeviceCert` fields signed by the Loupe Factory Root CA.
///
/// Fields are serialized in fixed alphabetical key order with compact JSON
/// (no extra whitespace), ensuring cross-language determinism between Rust,
/// Python (`json.dumps(..., sort_keys=True, separators=(",", ":"))`), and firmware tools.
#[derive(Serialize)]
struct CanonicalDeviceCertPayload<'a> {
    ca_key_id: &'a str,
    hw_rev: &'a str,
    lcal_sha256: &'a str,
    lcal_version: u32,
    mcu_uid_sha256: &'a str,
    provisioned_at: &'a str,
    pubkey_alg: &'a str,
    pubkey_b64: &'a str,
    serial: &'a str,
    version: u32,
}

/// Compute the deterministic canonical bytes signed by the Factory CA for `cert`.
pub fn canonical_cert_payload(cert: &DeviceCert) -> Result<Vec<u8>, LoupeError> {
    let payload = CanonicalDeviceCertPayload {
        ca_key_id: &cert.ca_key_id,
        hw_rev: &cert.hw_rev,
        lcal_sha256: &cert.lcal_sha256,
        lcal_version: cert.lcal_version,
        mcu_uid_sha256: &cert.mcu_uid_sha256,
        provisioned_at: &cert.provisioned_at,
        pubkey_alg: &cert.pubkey_alg,
        pubkey_b64: &cert.pubkey_b64,
        serial: &cert.serial,
        version: cert.version,
    };
    Ok(serde_json::to_vec(&payload)?)
}

/// Compute lowercase hex-encoded SHA-256 digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Parse an ECDSA P-256 verifying key from base64-encoded SPKI DER or raw SEC1 bytes.
pub fn parse_p256_pubkey_b64(pubkey_b64: &str) -> Result<P256VerifyingKey, LoupeError> {
    let key_bytes = BASE64.decode(pubkey_b64.trim())?;

    if let Ok(pk) = p256::PublicKey::from_public_key_der(&key_bytes) {
        return Ok(P256VerifyingKey::from(&pk));
    }

    P256VerifyingKey::from_sec1_bytes(&key_bytes).map_err(|e| {
        LoupeError::InvalidDeviceCert(format!("invalid P-256 public key (SPKI/SEC1): {e}"))
    })
}

/// Verify a `DeviceCert` against the Ed25519 Factory CA public key and return
/// the device's ECDSA P-256 verifying key on success.
pub fn verify_device_cert(
    cert: &DeviceCert,
    ca_pubkey: &[u8; 32],
) -> Result<P256VerifyingKey, LoupeError> {
    if cert.version != 1 {
        return Err(LoupeError::InvalidDeviceCert(format!(
            "unsupported certificate version: {}",
            cert.version
        )));
    }
    if cert.pubkey_alg != "ES256" {
        return Err(LoupeError::InvalidDeviceCert(format!(
            "unsupported pubkey_alg: {}",
            cert.pubkey_alg
        )));
    }

    let ca_vk = Ed25519VerifyingKey::from_bytes(ca_pubkey)
        .map_err(|e| LoupeError::InvalidDeviceCert(format!("invalid Factory CA public key: {e}")))?;

    let sig_bytes = BASE64.decode(cert.ca_sig_b64.trim())?;
    let sig = Ed25519Signature::from_slice(&sig_bytes).map_err(|e| {
        LoupeError::InvalidSignature(format!("malformed Ed25519 CA signature: {e}"))
    })?;

    let payload = canonical_cert_payload(cert)?;
    ca_vk.verify_strict(&payload, &sig).map_err(|e| {
        LoupeError::InvalidSignature(format!("Factory CA signature verification failed: {e}"))
    })?;

    parse_p256_pubkey_b64(&cert.pubkey_b64)
}

/// Verify an ECDSA P-256 signature (`capture.sig`) over `manifest_bytes`.
///
/// Supports ASN.1 DER signatures, fixed-width 64-byte `r || s` signatures,
/// and base64-encoded DER or `r || s` signatures.
pub fn verify_capture_signature(
    device_pubkey: &P256VerifyingKey,
    manifest_bytes: &[u8],
    sig_bytes: &[u8],
) -> Result<(), LoupeError> {
    let sig = P256Signature::from_der(sig_bytes)
        .or_else(|_| P256Signature::from_slice(sig_bytes))
        .or_else(|_| {
            let trimmed = std::str::from_utf8(sig_bytes)
                .map_err(|_| p256::ecdsa::Error::new())?
                .trim();
            let decoded = BASE64
                .decode(trimmed)
                .map_err(|_| p256::ecdsa::Error::new())?;
            P256Signature::from_der(&decoded).or_else(|_| P256Signature::from_slice(&decoded))
        })
        .map_err(|e| {
            LoupeError::InvalidSignature(format!("malformed ECDSA P-256 signature: {e}"))
        })?;

    device_pubkey.verify(manifest_bytes, &sig).map_err(|e| {
        LoupeError::InvalidSignature(format!("capture.sig verification failed: {e}"))
    })
}

/// Build the live device authentication challenge message:
/// `"LOUPE_AUTH_V1" || nonce || monotonic_counter (u64 big-endian)`.
///
/// The STM32N657 signs this message using ECDSA P-256 (which hashes with SHA-256).
pub fn build_auth_challenge_message(nonce: &[u8], monotonic_counter: u64) -> Vec<u8> {
    let mut msg = Vec::with_capacity(13 + nonce.len() + 8);
    msg.extend_from_slice(b"LOUPE_AUTH_V1");
    msg.extend_from_slice(nonce);
    msg.extend_from_slice(&monotonic_counter.to_be_bytes());
    msg
}

/// Verify a live device challenge signature returned during claiming/handshake.
pub fn verify_auth_challenge_signature(
    device_pubkey: &P256VerifyingKey,
    nonce: &[u8],
    monotonic_counter: u64,
    sig_bytes: &[u8],
) -> Result<(), LoupeError> {
    let msg = build_auth_challenge_message(nonce, monotonic_counter);
    verify_capture_signature(device_pubkey, &msg, sig_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer as EdSigner, SigningKey as EdSigningKey};
    use p256::ecdsa::signature::Signer as P256Signer;
    use p256::ecdsa::SigningKey as P256SigningKey;
    use p256::pkcs8::EncodePublicKey;

    fn sample_signed_cert() -> ([u8; 32], P256SigningKey, DeviceCert) {
        let ca_sk = EdSigningKey::from_bytes(&[7u8; 32]);
        let ca_pk = ca_sk.verifying_key().to_bytes();

        let dev_sk = P256SigningKey::from_slice(&[9u8; 32]).unwrap();
        let dev_spki = p256::PublicKey::from(dev_sk.verifying_key())
            .to_public_key_der()
            .unwrap();

        let mut cert = DeviceCert {
            version: 1,
            serial: "LOUPE-D2-000142".into(),
            hw_rev: "Loupe-Main-RevD.2".into(),
            mcu_uid_sha256: sha256_hex(b"mock-stm32n6-uid"),
            pubkey_alg: "ES256".into(),
            pubkey_b64: BASE64.encode(dev_spki.as_bytes()),
            lcal_version: 1,
            lcal_sha256: sha256_hex(b"mock-lcal-blob"),
            provisioned_at: "2026-12-23T10:00:00Z".into(),
            ca_key_id: DEFAULT_FACTORY_CA_KEY_ID.into(),
            ca_sig_b64: String::new(),
        };

        let payload = canonical_cert_payload(&cert).unwrap();
        let ca_sig = ca_sk.sign(&payload);
        cert.ca_sig_b64 = BASE64.encode(ca_sig.to_bytes());

        (ca_pk, dev_sk, cert)
    }

    #[test]
    fn verifies_valid_cert_and_auth_challenge() {
        let (ca_pk, dev_sk, cert) = sample_signed_cert();
        let dev_vk = verify_device_cert(&cert, &ca_pk).expect("cert should verify");

        let nonce = [0xABu8; 32];
        let counter = 17u64;
        let msg = build_auth_challenge_message(&nonce, counter);
        let sig: P256Signature = dev_sk.sign(&msg);

        verify_auth_challenge_signature(&dev_vk, &nonce, counter, sig.to_der().as_bytes())
            .expect("DER challenge sig should verify");
        verify_auth_challenge_signature(&dev_vk, &nonce, counter, &sig.to_bytes())
            .expect("raw r||s challenge sig should verify");
    }

    #[test]
    fn rejects_tampered_cert_serial() {
        let (ca_pk, _dev_sk, mut cert) = sample_signed_cert();
        cert.serial = "LOUPE-D2-999999".into();
        let err = verify_device_cert(&cert, &ca_pk).unwrap_err();
        assert!(matches!(err, LoupeError::InvalidSignature(_)));
    }
}
