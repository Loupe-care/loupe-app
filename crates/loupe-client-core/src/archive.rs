use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tar::{Archive, Builder, Header};

use crate::crypto::{sha256_hex, verify_capture_signature, verify_device_cert, DeviceCert};
use crate::error::LoupeError;
use crate::lcal::parse_lcal;

/// Standard zstd frame magic bytes (`0xFD2FB528` little-endian).
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

/// Capture telemetry recorded in `manifest.json` (`02_Device_Identity_and_Loupe_Archive_Spec.md` §4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    pub temp_led_c: f32,
    pub temp_sensor_c: f32,
    pub tof_distance_mm: f32,
    pub hydration_pf: f32,
    pub battery_mv: u32,
}

/// Frame descriptor in `manifest.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameEntry {
    pub path: String,
    pub exposure_us: u32,
    pub gain: f32,
    pub sha256: String,
}

/// Signed capture manifest (`manifest.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureManifest {
    pub format_version: u32,
    pub device_serial: String,
    pub capture_counter: u64,
    pub captured_at_utc: String,
    pub firmware_version: String,
    pub lcal_sha256: String,
    pub telemetry: Telemetry,
    pub frames: Vec<FrameEntry>,
}

/// Result of offline `.loupe` cryptographic verification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerificationReport {
    pub verified: bool,
    pub device_serial: String,
    pub hw_rev: String,
    pub ca_key_id: String,
    pub capture_counter: u64,
    pub captured_at_utc: String,
    pub firmware_version: String,
    pub lcal_sha256: String,
    pub lcal_embedded_and_verified: bool,
    pub frame_count: usize,
    pub telemetry: Telemetry,
}

/// Parsed `.loupe` capture archive (uncompressed or zstd-compressed `tar`).
#[derive(Debug, Clone)]
pub struct LoupeArchive {
    pub manifest: CaptureManifest,
    pub manifest_raw: Vec<u8>,
    pub device_cert: DeviceCert,
    pub capture_sig: Vec<u8>,
    pub lcal_bin: Option<Vec<u8>>,
    pub frames: BTreeMap<String, Vec<u8>>,
}

impl LoupeArchive {
    /// Load a `.loupe` archive from a file on disk.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, LoupeError> {
        let bytes = fs::read(path)?;
        Self::from_bytes(&bytes)
    }

    /// Parse a `.loupe` archive from in-memory bytes (auto-detecting plain `tar` vs `zstd` tar).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() >= 4 && bytes[0..4] == ZSTD_MAGIC {
            let decompressed = zstd::stream::decode_all(Cursor::new(bytes))?;
            Self::from_tar_reader(Cursor::new(decompressed))
        } else {
            Self::from_tar_reader(Cursor::new(bytes))
        }
    }

    fn from_tar_reader<R: Read>(reader: R) -> Result<Self, LoupeError> {
        let mut archive = Archive::new(reader);

        let mut manifest_raw: Option<Vec<u8>> = None;
        let mut device_cert_raw: Option<Vec<u8>> = None;
        let mut capture_sig: Option<Vec<u8>> = None;
        let mut lcal_bin: Option<Vec<u8>> = None;
        let mut frames: BTreeMap<String, Vec<u8>> = BTreeMap::new();

        for entry_res in archive.entries()? {
            let mut entry = entry_res?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let raw_path = entry.path()?.to_string_lossy().replace('\\', "/");
            let norm_path = raw_path.trim_start_matches("./").to_string();

            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;

            match norm_path.as_str() {
                "manifest.json" => manifest_raw = Some(data),
                "device_cert.json" => device_cert_raw = Some(data),
                "capture.sig" => capture_sig = Some(data),
                "lcal.bin" => lcal_bin = Some(data),
                p if p.starts_with("frames/") => {
                    frames.insert(p.to_string(), data);
                }
                _ => {}
            }
        }

        let manifest_raw =
            manifest_raw.ok_or_else(|| LoupeError::MissingArchiveEntry("manifest.json".into()))?;
        let device_cert_raw = device_cert_raw
            .ok_or_else(|| LoupeError::MissingArchiveEntry("device_cert.json".into()))?;
        let capture_sig =
            capture_sig.ok_or_else(|| LoupeError::MissingArchiveEntry("capture.sig".into()))?;

        let manifest: CaptureManifest = serde_json::from_slice(&manifest_raw)?;
        let device_cert: DeviceCert = serde_json::from_slice(&device_cert_raw)?;

        Ok(Self {
            manifest,
            manifest_raw,
            device_cert,
            capture_sig,
            lcal_bin,
            frames,
        })
    }

    /// Perform the full 3-step offline cryptographic verification against `ca_pubkey`:
    /// 1. Verify `device_cert.json` Ed25519 signature against the Factory Root CA.
    /// 2. Verify `capture.sig` (ECDSA P-256) over raw `manifest.json` bytes using `device_cert.pubkey_b64`.
    /// 3. Verify `device_serial`, `lcal_sha256`, every frame's SHA-256, and optional `lcal.bin`.
    pub fn verify_offline(&self, ca_pubkey: &[u8; 32]) -> Result<VerificationReport, LoupeError> {
        // Step 1: Verify Factory CA signature on device_cert.json
        let device_vk = verify_device_cert(&self.device_cert, ca_pubkey)?;

        // Step 2: Verify ECDSA P-256 capture.sig over exact manifest.json bytes
        verify_capture_signature(&device_vk, &self.manifest_raw, &self.capture_sig)?;

        // Step 3: Verify metadata binding & frame hashes
        if self.manifest.format_version != 1 {
            return Err(LoupeError::MetadataMismatch(format!(
                "unsupported manifest format_version: {}",
                self.manifest.format_version
            )));
        }
        if self.manifest.device_serial != self.device_cert.serial {
            return Err(LoupeError::MetadataMismatch(format!(
                "manifest device_serial '{}' != cert serial '{}'",
                self.manifest.device_serial, self.device_cert.serial
            )));
        }
        if !self
            .manifest
            .lcal_sha256
            .eq_ignore_ascii_case(&self.device_cert.lcal_sha256)
        {
            return Err(LoupeError::HashMismatch {
                item: "manifest.lcal_sha256 vs device_cert.lcal_sha256".into(),
                expected: self.device_cert.lcal_sha256.clone(),
                actual: self.manifest.lcal_sha256.clone(),
            });
        }

        for frame in &self.manifest.frames {
            let norm = frame.path.trim_start_matches("./");
            let frame_bytes = self
                .frames
                .get(norm)
                .ok_or_else(|| LoupeError::MissingArchiveEntry(norm.to_string()))?;
            let actual_hash = sha256_hex(frame_bytes);
            if !actual_hash.eq_ignore_ascii_case(&frame.sha256) {
                return Err(LoupeError::HashMismatch {
                    item: norm.to_string(),
                    expected: frame.sha256.clone(),
                    actual: actual_hash,
                });
            }
        }

        let mut lcal_embedded_and_verified = false;
        if let Some(ref lcal_bytes) = self.lcal_bin {
            let parsed = parse_lcal(lcal_bytes)?;
            let lcal_digest = parsed.sha256_hex();
            if !lcal_digest.eq_ignore_ascii_case(&self.manifest.lcal_sha256) {
                return Err(LoupeError::HashMismatch {
                    item: "lcal.bin SHA-256 vs manifest.lcal_sha256".into(),
                    expected: self.manifest.lcal_sha256.clone(),
                    actual: lcal_digest,
                });
            }
            lcal_embedded_and_verified = true;
        }

        Ok(VerificationReport {
            verified: true,
            device_serial: self.manifest.device_serial.clone(),
            hw_rev: self.device_cert.hw_rev.clone(),
            ca_key_id: self.device_cert.ca_key_id.clone(),
            capture_counter: self.manifest.capture_counter,
            captured_at_utc: self.manifest.captured_at_utc.clone(),
            firmware_version: self.manifest.firmware_version.clone(),
            lcal_sha256: self.manifest.lcal_sha256.clone(),
            lcal_embedded_and_verified,
            frame_count: self.manifest.frames.len(),
            telemetry: self.manifest.telemetry.clone(),
        })
    }

    /// Package this archive into an uncompressed `tar` byte vector.
    pub fn to_tar_bytes(&self) -> Result<Vec<u8>, LoupeError> {
        let mut builder = Builder::new(Vec::new());

        append_tar_entry(&mut builder, "manifest.json", &self.manifest_raw)?;
        let cert_bytes = serde_json::to_vec_pretty(&self.device_cert)?;
        append_tar_entry(&mut builder, "device_cert.json", &cert_bytes)?;
        append_tar_entry(&mut builder, "capture.sig", &self.capture_sig)?;

        if let Some(ref lcal) = self.lcal_bin {
            append_tar_entry(&mut builder, "lcal.bin", lcal)?;
        }

        for (path, bytes) in &self.frames {
            append_tar_entry(&mut builder, path, bytes)?;
        }

        Ok(builder.into_inner()?)
    }

    /// Package this archive into a zstd-compressed `.loupe` tar byte vector.
    pub fn to_zstd_tar_bytes(&self, level: i32) -> Result<Vec<u8>, LoupeError> {
        let tar_bytes = self.to_tar_bytes()?;
        Ok(zstd::stream::encode_all(Cursor::new(tar_bytes), level)?)
    }
}

fn append_tar_entry(
    builder: &mut Builder<Vec<u8>>,
    path: &str,
    data: &[u8],
) -> Result<(), LoupeError> {
    let mut header = Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder.append_data(&mut header, path, Cursor::new(data))?;
    Ok(())
}
