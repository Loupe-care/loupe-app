use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signer as EdSigner, SigningKey as EdSigningKey};
use p256::ecdsa::{Signature as P256Signature, SigningKey as P256SigningKey};
use p256::pkcs8::EncodePublicKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tar::{Archive, Builder, Header};

use crate::crypto::{
    canonical_cert_payload, sha256_hex, verify_capture_signature, verify_device_cert, DeviceCert,
};
use crate::device::protocol::{BurstHeader, BURST_HEADER_LEN};
use crate::device::BurstDump;
use crate::error::LoupeError;
use crate::lcal::{parse_lcal, sample_lcal_blob};

/// Standard zstd frame magic bytes (`0xFD2FB528` little-endian).
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

/// Key ID reserved strictly for locally packaged DK/bench archives (never production CA).
pub const DEV_LOCAL_CA_KEY_ID: &str = "loupe-dev-local-ca";

/// Canonical 12-frame firmware acquisition recipe matching `firmware/Loupe-Mainboard/app/Src/loupe_capture.c`.
pub const FIRMWARE_FRAME_SPECS: [(&str, u32); 12] = [
    ("frames/00_DARK_REF.raw10", 2000),
    ("frames/01_WHITE_N.raw10", 8000),
    ("frames/02_WHITE_E.raw10", 8000),
    ("frames/03_WHITE_S.raw10", 8000),
    ("frames/04_WHITE_W.raw10", 8000),
    ("frames/05_CROSS_POL.raw10", 10000),
    ("frames/06_UV_405NM.raw10", 18000),
    ("frames/07_BLUE_450NM.raw10", 10000),
    ("frames/08_GREEN_525NM.raw10", 10000),
    ("frames/09_DEEP_RED_660NM.raw10", 10000),
    ("frames/10_NIR_850NM.raw10", 12000),
    ("frames/11_AMBER_590NM.raw10", 12000),
];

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

/// Prepared unsigned `manifest.json` + extracted frames ready for hardware `CMD_CAPTURE_SIGN`.
#[derive(Debug, Clone)]
pub struct PreparedBurstManifest {
    pub manifest: CaptureManifest,
    pub manifest_raw: Vec<u8>,
    pub manifest_sha256: [u8; 32],
    pub frames: BTreeMap<String, Vec<u8>>,
}

/// Extract frames from an `LPB1` `BurstDump` and build the canonical `manifest.json` bytes + SHA-256
/// digest for on-device hardware ECDSA P-256 signing (`CMD_CAPTURE_SIGN`).
#[allow(clippy::too_many_arguments)]
pub fn prepare_burst_manifest(
    burst: &BurstDump,
    device_serial: &str,
    lcal_sha256: &str,
    firmware_version: &str,
    capture_counter: u64,
    captured_at_utc: &str,
    telemetry: Telemetry,
) -> Result<PreparedBurstManifest, LoupeError> {
    let w = burst.header.width as usize;
    let h = burst.header.height as usize;
    let nf = burst.header.num_frames as usize;
    if w == 0 || h == 0 || nf == 0 {
        return Err(LoupeError::Protocol("invalid burst dimensions for .loupe packaging".into()));
    }
    let frame_bytes = (w * h * 5) / 4;
    if burst.payload.len() < frame_bytes * nf {
        return Err(LoupeError::Protocol(format!(
            "burst payload truncated: got {} bytes, need {}",
            burst.payload.len(),
            frame_bytes * nf
        )));
    }

    let mut frame_entries = Vec::with_capacity(nf);
    let mut frames = BTreeMap::new();
    for i in 0..nf {
        let start = i * frame_bytes;
        let data = burst.payload[start..start + frame_bytes].to_vec();
        let (path_str, exposure_us) = if i < FIRMWARE_FRAME_SPECS.len() {
            (FIRMWARE_FRAME_SPECS[i].0.to_string(), FIRMWARE_FRAME_SPECS[i].1)
        } else {
            (format!("frames/frame_{i:02}.raw10"), 8000)
        };
        let digest = sha256_hex(&data);
        frame_entries.push(FrameEntry {
            path: path_str.clone(),
            exposure_us,
            gain: 1.0,
            sha256: digest,
        });
        frames.insert(path_str, data);
    }

    let manifest = CaptureManifest {
        format_version: 1,
        device_serial: device_serial.to_string(),
        capture_counter,
        captured_at_utc: captured_at_utc.to_string(),
        firmware_version: firmware_version.to_string(),
        lcal_sha256: lcal_sha256.to_string(),
        telemetry,
        frames: frame_entries,
    };
    let manifest_raw = serde_json::to_vec_pretty(&manifest)?;
    let mut hasher = Sha256::new();
    hasher.update(&manifest_raw);
    let digest = hasher.finalize();
    let mut manifest_sha256 = [0u8; 32];
    manifest_sha256.copy_from_slice(&digest);

    Ok(PreparedBurstManifest {
        manifest,
        manifest_raw,
        manifest_sha256,
        frames,
    })
}

/// Assemble a `LoupeArchive` from a `PreparedBurstManifest` and a hardware-signed `capture.sig` + `DeviceCert`.
pub fn finalize_hardware_signed_archive(
    prepared: PreparedBurstManifest,
    device_cert: DeviceCert,
    capture_sig: Vec<u8>,
    lcal_bin: Option<Vec<u8>>,
) -> LoupeArchive {
    LoupeArchive {
        manifest: prepared.manifest,
        manifest_raw: prepared.manifest_raw,
        device_cert,
        capture_sig,
        lcal_bin,
        frames: prepared.frames,
    }
}

/// Package a received `LPB1` 12-frame `BurstDump` into a signed `.loupe` `LoupeArchive`.
#[allow(clippy::too_many_arguments)]
pub fn pack_burst_to_loupe<F>(
    burst: &BurstDump,
    device_cert: DeviceCert,
    lcal_bin: Vec<u8>,
    firmware_version: &str,
    capture_counter: u64,
    captured_at_utc: &str,
    telemetry: Telemetry,
    sign_manifest: F,
) -> Result<LoupeArchive, LoupeError>
where
    F: FnOnce(&[u8]) -> Result<Vec<u8>, LoupeError>,
{
    let prepared = prepare_burst_manifest(
        burst,
        &device_cert.serial,
        &device_cert.lcal_sha256,
        firmware_version,
        capture_counter,
        captured_at_utc,
        telemetry,
    )?;
    let capture_sig = sign_manifest(&prepared.manifest_raw)?;
    Ok(finalize_hardware_signed_archive(
        prepared,
        device_cert,
        capture_sig,
        Some(lcal_bin),
    ))
}

/// Read 32 OS-random bytes (falling back to hashed timestamp+PID if `/dev/urandom` is unavailable).
fn random_bytes_32(domain: &[u8]) -> [u8; 32] {
    let mut buf = [0u8; 32];
    if let Ok(mut f) = fs::File::open("/dev/urandom") {
        if f.read_exact(&mut buf).is_ok() {
            return buf;
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut h = Sha256::new();
    h.update(domain);
    h.update(now.to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    let digest = h.finalize();
    buf.copy_from_slice(&digest);
    buf
}

/// Format current UTC time as RFC 3339 `YYYY-MM-DDTHH:MM:SSZ` (zero extra deps).
pub fn current_utc_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;

    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if m <= 2 { y + 1 } else { y };
    format!("{yr:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// Local development signing bundle for packaging bench/DK `LPB1` bursts into verifiable
/// `.loupe` archives (`ca_key_id = "loupe-dev-local-ca"`). Never used as a production CA.
pub struct DevSigningBundle {
    dir: std::path::PathBuf,
    ca_pubkey: [u8; 32],
    device_sk: P256SigningKey,
    pub device_cert: DeviceCert,
    pub lcal_bin: Vec<u8>,
    counter: u64,
}

impl DevSigningBundle {
    /// Load an existing dev identity from `dir`, or generate and persist a fresh one.
    pub fn load_or_create(
        dir: impl AsRef<Path>,
        serial: &str,
        hw_rev: &str,
        width: u32,
        height: u32,
    ) -> Result<Self, LoupeError> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;

        let ca_key_path = dir.join("dev_ca.key");
        let ca_pub_path = dir.join("dev_ca.pub");
        let dev_key_path = dir.join("dev_device.key");
        let cert_path = dir.join("device_cert.json");
        let lcal_path = dir.join("lcal.bin");
        let counter_path = dir.join("counter.txt");

        let counter: u64 = fs::read_to_string(&counter_path)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);

        if ca_key_path.exists()
            && ca_pub_path.exists()
            && dev_key_path.exists()
            && cert_path.exists()
            && lcal_path.exists()
        {
            let ca_pub_bytes = hex::decode(fs::read_to_string(&ca_pub_path)?.trim())?;
            let ca_pubkey: [u8; 32] = ca_pub_bytes
                .try_into()
                .map_err(|_| LoupeError::InvalidDeviceCert("dev_ca.pub must be 32 bytes".into()))?;
            let dev_sk_bytes = hex::decode(fs::read_to_string(&dev_key_path)?.trim())?;
            let device_sk = P256SigningKey::from_slice(&dev_sk_bytes)
                .map_err(|e| LoupeError::InvalidDeviceCert(format!("dev_device.key: {e}")))?;
            let device_cert: DeviceCert = serde_json::from_slice(&fs::read(&cert_path)?)?;
            let lcal_bin = fs::read(&lcal_path)?;

            if verify_device_cert(&device_cert, &ca_pubkey).is_ok() {
                // Regenerate lcal + cert if dimensions changed
                if let Ok(parsed) = parse_lcal(&lcal_bin) {
                    if parsed.intrinsics.width == width && parsed.intrinsics.height == height {
                        return Ok(Self {
                            dir,
                            ca_pubkey,
                            device_sk,
                            device_cert,
                            lcal_bin,
                            counter,
                        });
                    }
                }
            }
        }

        // Generate fresh dev Ed25519 CA + ECDSA P-256 device keypair
        let ca_seed = random_bytes_32(b"loupe-dev-ca-seed");
        let ca_sk = EdSigningKey::from_bytes(&ca_seed);
        let ca_pubkey = ca_sk.verifying_key().to_bytes();

        let dev_seed = random_bytes_32(b"loupe-dev-device-seed");
        let device_sk = P256SigningKey::from_slice(&dev_seed)
            .map_err(|e| LoupeError::InvalidDeviceCert(format!("P-256 keygen failed: {e}")))?;
        let dev_spki = p256::PublicKey::from(device_sk.verifying_key())
            .to_public_key_der()
            .map_err(|e| LoupeError::InvalidDeviceCert(format!("SPKI encode failed: {e}")))?;

        let mut lcal_blob = sample_lcal_blob();
        lcal_blob.intrinsics.width = width;
        lcal_blob.intrinsics.height = height;
        lcal_blob.intrinsics.cx = (width as f32) * 0.5;
        lcal_blob.intrinsics.cy = (height as f32) * 0.5;
        let lcal_bin = lcal_blob.to_bytes()?;
        let parsed_lcal = parse_lcal(&lcal_bin)?;
        let lcal_sha256 = parsed_lcal.sha256_hex();

        let mut device_cert = DeviceCert {
            version: 1,
            serial: serial.to_string(),
            hw_rev: hw_rev.to_string(),
            mcu_uid_sha256: sha256_hex(serial.as_bytes()),
            pubkey_alg: "ES256".to_string(),
            pubkey_b64: BASE64.encode(dev_spki.as_bytes()),
            lcal_version: 1,
            lcal_sha256,
            provisioned_at: current_utc_rfc3339(),
            ca_key_id: DEV_LOCAL_CA_KEY_ID.to_string(),
            ca_sig_b64: String::new(),
        };
        let canonical = canonical_cert_payload(&device_cert)?;
        device_cert.ca_sig_b64 = BASE64.encode(ca_sk.sign(&canonical).to_bytes());

        fs::write(&ca_key_path, hex::encode(ca_seed))?;
        fs::write(&ca_pub_path, hex::encode(ca_pubkey))?;
        fs::write(&dev_key_path, hex::encode(dev_seed))?;
        fs::write(&lcal_path, &lcal_bin)?;
        fs::write(&cert_path, serde_json::to_vec_pretty(&device_cert)?)?;
        if !counter_path.exists() {
            fs::write(&counter_path, counter.to_string())?;
        }

        Ok(Self {
            dir,
            ca_pubkey,
            device_sk,
            device_cert,
            lcal_bin,
            counter,
        })
    }

    pub fn ca_pubkey(&self) -> [u8; 32] {
        self.ca_pubkey
    }

    pub fn ca_pubkey_hex(&self) -> String {
        hex::encode(self.ca_pubkey)
    }

    pub fn ca_pubkey_b64(&self) -> String {
        BASE64.encode(self.ca_pubkey)
    }

    pub fn next_counter(&mut self) -> Result<u64, LoupeError> {
        self.counter += 1;
        fs::write(self.dir.join("counter.txt"), self.counter.to_string())?;
        Ok(self.counter)
    }

    /// Sign raw `manifest.json` bytes with the dev ECDSA P-256 key (DER format).
    pub fn sign_manifest(&self, manifest_raw: &[u8]) -> Result<Vec<u8>, LoupeError> {
        use p256::ecdsa::signature::Signer as _;
        let sig: P256Signature = self.device_sk.sign(manifest_raw);
        Ok(sig.to_der().as_bytes().to_vec())
    }

    /// Package an `LPB1` raw burst file into a zstd-compressed, signed & self-verified `.loupe` file.
    pub fn package_burst_file(
        &mut self,
        burst_path: impl AsRef<Path>,
        out_path: impl AsRef<Path>,
        firmware_version: &str,
    ) -> Result<VerificationReport, LoupeError> {
        let bytes = fs::read(burst_path)?;
        if bytes.len() < BURST_HEADER_LEN {
            return Err(LoupeError::Protocol("burst file too short".into()));
        }
        let header = BurstHeader::decode(&bytes[..BURST_HEADER_LEN])?;
        let payload = bytes[BURST_HEADER_LEN..].to_vec();
        let burst = BurstDump {
            header: header.clone(),
            payload,
            crc_ok: true,
        };
        let telemetry = Telemetry {
            temp_led_c: header.led_temp_c,
            temp_sensor_c: header.led_temp_c,
            tof_distance_mm: header.tof_mm,
            hydration_pf: 0.0,
            battery_mv: 4000,
        };
        let counter = self.next_counter()?;
        let captured_at = current_utc_rfc3339();
        let archive = pack_burst_to_loupe(
            &burst,
            self.device_cert.clone(),
            self.lcal_bin.clone(),
            firmware_version,
            counter,
            &captured_at,
            telemetry,
            |raw| self.sign_manifest(raw),
        )?;
        let report = archive.verify_offline(&self.ca_pubkey)?;
        let zstd_bytes = archive.to_zstd_tar_bytes(3)?;
        if let Some(parent) = out_path.as_ref().parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(out_path, zstd_bytes)?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::hazmat::PrehashSigner as _;

    #[test]
    fn hardware_signed_production_archive_verifies_offline() {
        let ca_sk = EdSigningKey::from_bytes(&[0x42u8; 32]);
        let ca_pk = ca_sk.verifying_key().to_bytes();

        let dev_sk = P256SigningKey::from_slice(&[0x24u8; 32]).unwrap();
        let dev_sec1 = dev_sk.verifying_key().to_encoded_point(false);
        let lcal_sha = sha256_hex(b"factory-lcal-v1");

        let mut cert = DeviceCert {
            version: 1,
            serial: "LOUPE-E3-000042".into(),
            hw_rev: "Loupe-Main-RevE.3".into(),
            mcu_uid_sha256: sha256_hex(b"stm32n657-uid-12b"),
            pubkey_alg: "ES256".into(),
            pubkey_b64: BASE64.encode(dev_sec1.as_bytes()),
            lcal_version: 1,
            lcal_sha256: lcal_sha.clone(),
            provisioned_at: "2027-01-02T06:00:00Z".into(),
            ca_key_id: "loupe-factory-ca-v1".into(),
            ca_sig_b64: String::new(),
        };
        let canonical = canonical_cert_payload(&cert).unwrap();
        cert.ca_sig_b64 = BASE64.encode(ca_sk.sign(&canonical).to_bytes());

        // Minimal 2-frame 4x4 RAW10 burst (frame_bytes = 4*4*5/4 = 20)
        let burst = BurstDump {
            header: BurstHeader {
                burst_id: 7,
                num_frames: 2,
                width: 4,
                height: 4,
                bpp_code: 10,
                payload_sz: 40,
                led_temp_c: 29.5,
                tof_mm: 6.2,
                crc32: 0,
            },
            crc_ok: true,
            payload: vec![0x55u8; 40],
        };
        let telemetry = Telemetry {
            temp_led_c: 29.5,
            temp_sensor_c: 30.0,
            tof_distance_mm: 6.2,
            hydration_pf: 12.4,
            battery_mv: 4050,
        };

        let prepared = prepare_burst_manifest(
            &burst,
            &cert.serial,
            &lcal_sha,
            "1.0.0",
            15,
            "2027-01-02T06:10:00Z",
            telemetry,
        )
        .unwrap();

        // Simulate MCU CMD_CAPTURE_SIGN: sign manifest_sha256 prehash -> raw 64B P1363 r||s
        let sig: P256Signature = dev_sk.sign_prehash(&prepared.manifest_sha256).unwrap();
        let sig_rs = sig.to_bytes().to_vec();
        assert_eq!(sig_rs.len(), 64);

        let archive = finalize_hardware_signed_archive(prepared, cert, sig_rs, None);
        let zstd_bytes = archive.to_zstd_tar_bytes(3).unwrap();
        let reloaded = LoupeArchive::from_bytes(&zstd_bytes).unwrap();
        let report = reloaded.verify_offline(&ca_pk).unwrap();

        assert!(report.verified);
        assert_eq!(report.device_serial, "LOUPE-E3-000042");
        assert_eq!(report.ca_key_id, "loupe-factory-ca-v1");
        assert_eq!(report.capture_counter, 15);
        assert_eq!(report.frame_count, 2);
    }
}
