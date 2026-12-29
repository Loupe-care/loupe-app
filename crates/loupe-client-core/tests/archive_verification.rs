use std::collections::BTreeMap;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signer as EdSigner, SigningKey as EdSigningKey};
use p256::ecdsa::signature::Signer as P256Signer;
use p256::ecdsa::{Signature as P256Signature, SigningKey as P256SigningKey};
use p256::pkcs8::EncodePublicKey;

use loupe_client_core::{
    canonical_cert_payload, parse_lcal, sample_lcal_blob, sha256_hex, CaptureManifest, DeviceCert,
    FrameEntry, LoupeArchive, LoupeError, Telemetry, DEFAULT_FACTORY_CA_KEY_ID,
};

fn build_signed_in_memory_archive() -> ([u8; 32], LoupeArchive) {
    // 1. Offline Loupe Factory Root CA keypair (Ed25519)
    let ca_sk = EdSigningKey::from_bytes(&[0x11u8; 32]);
    let ca_pk = ca_sk.verifying_key().to_bytes();

    // 2. Per-device STM32N657 PKA keypair (ECDSA P-256)
    let dev_sk = P256SigningKey::from_slice(&[0x22u8; 32]).unwrap();
    let dev_spki = p256::PublicKey::from(dev_sk.verifying_key())
        .to_public_key_der()
        .unwrap();

    // 3. Factory LCAL v1 binary blob
    let lcal_bytes = sample_lcal_blob().to_bytes().unwrap();
    let parsed_lcal = parse_lcal(&lcal_bytes).unwrap();
    let lcal_sha256 = parsed_lcal.sha256_hex();

    // 4. Sign device_cert.json with Factory Root CA
    let mut device_cert = DeviceCert {
        version: 1,
        serial: "LOUPE-D2-000142".into(),
        hw_rev: "Loupe-Main-RevD.2".into(),
        mcu_uid_sha256: sha256_hex(b"stm32n657-uid-000142"),
        pubkey_alg: "ES256".into(),
        pubkey_b64: BASE64.encode(dev_spki.as_bytes()),
        lcal_version: 1,
        lcal_sha256: lcal_sha256.clone(),
        provisioned_at: "2026-12-23T10:00:00Z".into(),
        ca_key_id: DEFAULT_FACTORY_CA_KEY_ID.into(),
        ca_sig_b64: String::new(),
    };
    let cert_payload = canonical_cert_payload(&device_cert).unwrap();
    let ca_sig = ca_sk.sign(&cert_payload);
    device_cert.ca_sig_b64 = BASE64.encode(ca_sig.to_bytes());

    // 5. Synthetic RAW10 frames
    let frame_dark = vec![0x40u8; 256];
    let frame_xpol = vec![0x88u8; 256];

    let manifest = CaptureManifest {
        format_version: 1,
        device_serial: "LOUPE-D2-000142".into(),
        capture_counter: 42,
        captured_at_utc: "2026-12-23T10:15:00Z".into(),
        firmware_version: "1.0.0".into(),
        lcal_sha256,
        telemetry: Telemetry {
            temp_led_c: 29.4,
            temp_sensor_c: 31.1,
            tof_distance_mm: 38.2,
            hydration_pf: 14.8,
            battery_mv: 3980,
        },
        frames: vec![
            FrameEntry {
                path: "frames/frame_00_dark.raw10".into(),
                exposure_us: 5000,
                gain: 1.0,
                sha256: sha256_hex(&frame_dark),
            },
            FrameEntry {
                path: "frames/frame_01_xpol_white.raw10".into(),
                exposure_us: 4200,
                gain: 1.0,
                sha256: sha256_hex(&frame_xpol),
            },
        ],
    };

    let manifest_raw = serde_json::to_vec_pretty(&manifest).unwrap();
    let capture_sig: P256Signature = dev_sk.sign(&manifest_raw);

    let mut frames = BTreeMap::new();
    frames.insert("frames/frame_00_dark.raw10".into(), frame_dark);
    frames.insert("frames/frame_01_xpol_white.raw10".into(), frame_xpol);

    let archive = LoupeArchive {
        manifest,
        manifest_raw,
        device_cert,
        capture_sig: capture_sig.to_der().as_bytes().to_vec(),
        lcal_bin: Some(lcal_bytes),
        frames,
    };

    (ca_pk, archive)
}

#[test]
fn verifies_uncompressed_and_zstd_signed_loupe_archives() {
    let (ca_pk, archive) = build_signed_in_memory_archive();

    // Uncompressed tar roundtrip
    let tar_bytes = archive.to_tar_bytes().unwrap();
    let loaded_tar = LoupeArchive::from_bytes(&tar_bytes).unwrap();
    let report = loaded_tar.verify_offline(&ca_pk).unwrap();
    assert!(report.verified);
    assert_eq!(report.device_serial, "LOUPE-D2-000142");
    assert_eq!(report.capture_counter, 42);
    assert_eq!(report.frame_count, 2);
    assert!(report.lcal_embedded_and_verified);

    // Zstd-compressed tar roundtrip
    let zstd_bytes = archive.to_zstd_tar_bytes(3).unwrap();
    let loaded_zstd = LoupeArchive::from_bytes(&zstd_bytes).unwrap();
    let report_zstd = loaded_zstd.verify_offline(&ca_pk).unwrap();
    assert_eq!(report_zstd, report);
}

#[test]
fn detects_tampered_frame_data() {
    let (ca_pk, mut archive) = build_signed_in_memory_archive();
    archive
        .frames
        .get_mut("frames/frame_01_xpol_white.raw10")
        .unwrap()[0] ^= 0x01;

    let tar_bytes = archive.to_tar_bytes().unwrap();
    let loaded = LoupeArchive::from_bytes(&tar_bytes).unwrap();
    let err = loaded.verify_offline(&ca_pk).unwrap_err();
    assert!(matches!(err, LoupeError::HashMismatch { .. }));
}

#[test]
fn detects_tampered_manifest_bytes() {
    let (ca_pk, mut archive) = build_signed_in_memory_archive();
    archive.manifest_raw.push(b' ');

    let tar_bytes = archive.to_tar_bytes().unwrap();
    let loaded = LoupeArchive::from_bytes(&tar_bytes).unwrap();
    let err = loaded.verify_offline(&ca_pk).unwrap_err();
    assert!(matches!(err, LoupeError::InvalidSignature(_)));
}

#[test]
fn detects_untrusted_factory_ca() {
    let (_ca_pk, archive) = build_signed_in_memory_archive();
    let wrong_ca_pk = EdSigningKey::from_bytes(&[0x99u8; 32])
        .verifying_key()
        .to_bytes();

    let tar_bytes = archive.to_tar_bytes().unwrap();
    let loaded = LoupeArchive::from_bytes(&tar_bytes).unwrap();
    let err = loaded.verify_offline(&wrong_ca_pk).unwrap_err();
    assert!(matches!(err, LoupeError::InvalidSignature(_)));
}
