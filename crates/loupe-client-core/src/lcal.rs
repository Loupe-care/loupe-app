use crc32fast::Hasher as Crc32Hasher;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::LoupeError;

/// Magic bytes at the start of every `LCAL` v1 binary calibration blob.
pub const LCAL_MAGIC: [u8; 4] = *b"LCAL";
/// Supported LCAL format version.
pub const LCAL_VERSION: u16 = 1;
/// Header size in bytes (`<4sHHIIf12s` = 32 B).
pub const LCAL_HEADER_SIZE: usize = 32;
/// Geometric intrinsics & distortion block size in bytes (`<2I11f12x` = 64 B).
pub const LCAL_INTRINSICS_SIZE: usize = 64;
/// Trailer size in bytes: `u32` CRC32 + `[u8; 32]` SHA-256 (`<I32s` = 36 B).
pub const LCAL_TRAILER_SIZE: usize = 36;

/// `LCAL` v1 32-byte header (`<4sHHIIf12s`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LcalHeader {
    pub version: u16,
    pub flags: u16,
    pub payload_size: u32,
    pub calibrated_at_unix: u32,
    pub t_cal_celsius: f32,
    pub device_id: [u8; 12],
}

/// Geometric camera intrinsics & Brown-Conrady distortion parameters (`<2I11f12x`, 64 bytes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LcalIntrinsics {
    pub width: u32,
    pub height: u32,
    pub fx: f32,
    pub fy: f32,
    pub cx: f32,
    pub cy: f32,
    pub k1: f32,
    pub k2: f32,
    pub p1: f32,
    pub p2: f32,
    pub k3: f32,
    pub um_per_px: f32,
    pub reproj_err_px: f32,
}

/// ROI, ToF, Hydration & Photometric Stereo block (`<4H4H5f12f12f`, 132 bytes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LcalRadiometricBlock {
    pub ptfe_roi: [u16; 4],
    pub fref_roi: [u16; 4],
    pub f_ref: f32,
    pub vl53l4cd_xtalk: f32,
    pub fdc1004_c_air: f32,
    pub fdc1004_c_ptfe: f32,
    pub fdc1004_c_contact_min: f32,
    pub ccm: [[f32; 4]; 3],
    pub l_vec: [[f32; 3]; 4],
}

/// One per-illumination-group lens shading mesh (`<H{w*h}H`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LscMeshGroup {
    pub group_id: u16,
    pub gains_q1_15: Vec<u16>,
}

/// Parsed and integrity-verified `LCAL` v1 factory camera calibration blob
/// (`08_Factory_Camera_Calibration_Spec.md` §3.2, byte-for-byte compatible with `factory-tools`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LcalBlob {
    pub header: LcalHeader,
    pub blc: [u16; 4],
    pub bpc_coords: Vec<(u16, u16)>,
    pub intrinsics: LcalIntrinsics,
    pub radiometric: LcalRadiometricBlock,
    pub lsc_width: u16,
    pub lsc_height: u16,
    pub lsc_meshes: Vec<LscMeshGroup>,
    pub crc32: u32,
    pub sha256: [u8; 32],
}

impl LcalBlob {
    /// Returns the lowercase hex SHA-256 digest stored in (and verified against) the trailer.
    pub fn sha256_hex(&self) -> String {
        hex::encode(self.sha256)
    }

    /// Serialize this `LCAL` v1 blob into its binary representation, recomputing
    /// `payload_size`, `crc32`, and `sha256` trailer fields.
    pub fn to_bytes(&self) -> Result<Vec<u8>, LoupeError> {
        let mut body = Vec::new();

        // Reserve 32-byte header (patched once payload_size is known).
        body.resize(LCAL_HEADER_SIZE, 0);

        // Block 2: Sensor & Defect Block (`<4HH` + `<{2N}H`)
        for &v in &self.blc {
            body.extend_from_slice(&v.to_le_bytes());
        }
        let bpc_count = u16::try_from(self.bpc_coords.len())
            .map_err(|_| LoupeError::InvalidLcal("bpc_coords exceeds u16::MAX".into()))?;
        body.extend_from_slice(&bpc_count.to_le_bytes());
        for &(x, y) in &self.bpc_coords {
            body.extend_from_slice(&x.to_le_bytes());
            body.extend_from_slice(&y.to_le_bytes());
        }

        // Block 3: Geometric Intrinsics & Distortion Block (`<2I11f12x`, 64 bytes)
        body.extend_from_slice(&self.intrinsics.width.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.height.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.fx.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.fy.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.cx.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.cy.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.k1.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.k2.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.p1.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.p2.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.k3.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.um_per_px.to_le_bytes());
        body.extend_from_slice(&self.intrinsics.reproj_err_px.to_le_bytes());
        body.extend_from_slice(&[0u8; 12]); // 12B zero padding to 64 B

        // Block 4: ROI, ToF, Hydration & Photometric Stereo Block (`<4H4H5f12f12f`, 132 bytes)
        for &v in &self.radiometric.ptfe_roi {
            body.extend_from_slice(&v.to_le_bytes());
        }
        for &v in &self.radiometric.fref_roi {
            body.extend_from_slice(&v.to_le_bytes());
        }
        body.extend_from_slice(&self.radiometric.f_ref.to_le_bytes());
        body.extend_from_slice(&self.radiometric.vl53l4cd_xtalk.to_le_bytes());
        body.extend_from_slice(&self.radiometric.fdc1004_c_air.to_le_bytes());
        body.extend_from_slice(&self.radiometric.fdc1004_c_ptfe.to_le_bytes());
        body.extend_from_slice(&self.radiometric.fdc1004_c_contact_min.to_le_bytes());
        for row in &self.radiometric.ccm {
            for &v in row {
                body.extend_from_slice(&v.to_le_bytes());
            }
        }
        for vec3 in &self.radiometric.l_vec {
            for &v in vec3 {
                body.extend_from_slice(&v.to_le_bytes());
            }
        }

        // Block 5: Lens Shading Block (`<4H` + per-group `<H{w*h}H`)
        let group_count = u16::try_from(self.lsc_meshes.len())
            .map_err(|_| LoupeError::InvalidLcal("lsc_meshes exceeds u16::MAX".into()))?;
        let expected_cells = usize::from(self.lsc_width) * usize::from(self.lsc_height);
        body.extend_from_slice(&group_count.to_le_bytes());
        body.extend_from_slice(&self.lsc_width.to_le_bytes());
        body.extend_from_slice(&self.lsc_height.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes()); // reserved
        for group in &self.lsc_meshes {
            if group.gains_q1_15.len() != expected_cells {
                return Err(LoupeError::InvalidLcal(format!(
                    "LSC mesh length {} does not match {}x{}",
                    group.gains_q1_15.len(),
                    self.lsc_width,
                    self.lsc_height
                )));
            }
            body.extend_from_slice(&group.group_id.to_le_bytes());
            for &gain in &group.gains_q1_15 {
                body.extend_from_slice(&gain.to_le_bytes());
            }
        }

        // Write 32-byte header (`<4sHHIIf12s`) with exact payload_size = len(blob) - 36
        let payload_size = u32::try_from(body.len())
            .map_err(|_| LoupeError::InvalidLcal("LCAL payload exceeds u32::MAX".into()))?;
        body[0..4].copy_from_slice(&LCAL_MAGIC);
        body[4..6].copy_from_slice(&LCAL_VERSION.to_le_bytes());
        body[6..8].copy_from_slice(&self.header.flags.to_le_bytes());
        body[8..12].copy_from_slice(&payload_size.to_le_bytes());
        body[12..16].copy_from_slice(&self.header.calibrated_at_unix.to_le_bytes());
        body[16..20].copy_from_slice(&self.header.t_cal_celsius.to_le_bytes());
        body[20..32].copy_from_slice(&self.header.device_id);

        // Trailer (`<I32s`, 36 bytes): CRC32 + SHA-256 over payload (`blob[:-36]`)
        let mut crc_hasher = Crc32Hasher::new();
        crc_hasher.update(&body);
        let crc32 = crc_hasher.finalize();

        let mut sha_hasher = Sha256::new();
        sha_hasher.update(&body);
        let sha256: [u8; 32] = sha_hasher.finalize().into();

        body.extend_from_slice(&crc32.to_le_bytes());
        body.extend_from_slice(&sha256);

        Ok(body)
    }
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], LoupeError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| LoupeError::InvalidLcal("cursor overflow".into()))?;
        if end > self.buf.len() {
            return Err(LoupeError::InvalidLcal(format!(
                "unexpected EOF at offset {} (needed {} bytes, have {})",
                self.pos,
                n,
                self.buf.len() - self.pos
            )));
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u16(&mut self) -> Result<u16, LoupeError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, LoupeError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f32(&mut self) -> Result<f32, LoupeError> {
        let b = self.take(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

/// Parse and verify an `LCAL` v1 binary calibration blob.
///
/// Validates:
/// - Magic bytes (`"LCAL"`) and version (`1`)
/// - Declared `payload_size` vs total buffer length minus 36-byte trailer
/// - Trailer IEEE `CRC32` over `blob[:-36]`
/// - Trailer `SHA-256` integrity digest over `blob[:-36]`
pub fn parse_lcal(data: &[u8]) -> Result<LcalBlob, LoupeError> {
    if data.len() < LCAL_HEADER_SIZE + LCAL_TRAILER_SIZE {
        return Err(LoupeError::InvalidLcal(format!(
            "blob too small: {} bytes",
            data.len()
        )));
    }

    let payload_end = data.len() - LCAL_TRAILER_SIZE;
    let payload = &data[..payload_end];
    let trailer = &data[payload_end..];

    // Verify trailer CRC32 & SHA-256 first
    let expected_crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    let mut crc_hasher = Crc32Hasher::new();
    crc_hasher.update(payload);
    let actual_crc = crc_hasher.finalize();
    if actual_crc != expected_crc {
        return Err(LoupeError::InvalidLcal(format!(
            "CRC32 mismatch: expected 0x{expected_crc:08x}, got 0x{actual_crc:08x}"
        )));
    }

    let mut expected_sha = [0u8; 32];
    expected_sha.copy_from_slice(&trailer[4..36]);
    let mut sha_hasher = Sha256::new();
    sha_hasher.update(payload);
    let actual_sha: [u8; 32] = sha_hasher.finalize().into();
    if actual_sha != expected_sha {
        return Err(LoupeError::HashMismatch {
            item: "lcal.bin trailer SHA-256".into(),
            expected: hex::encode(expected_sha),
            actual: hex::encode(actual_sha),
        });
    }

    // Parse 32-byte header (`<4sHHIIf12s`)
    let mut cur = Cursor::new(payload);
    let magic = cur.take(4)?;
    if magic != LCAL_MAGIC {
        return Err(LoupeError::InvalidLcal(format!(
            "invalid magic: expected LCAL, got {magic:?}"
        )));
    }
    let version = cur.read_u16()?;
    if version != LCAL_VERSION {
        return Err(LoupeError::InvalidLcal(format!(
            "unsupported LCAL version: {version}"
        )));
    }
    let flags = cur.read_u16()?;
    let payload_size = cur.read_u32()?;
    if payload_size as usize != payload.len() {
        return Err(LoupeError::InvalidLcal(format!(
            "payload_size mismatch: header declares {payload_size}, actual payload is {} bytes",
            payload.len()
        )));
    }
    let calibrated_at_unix = cur.read_u32()?;
    let t_cal_celsius = cur.read_f32()?;
    let mut device_id = [0u8; 12];
    device_id.copy_from_slice(cur.take(12)?);

    let header = LcalHeader {
        version,
        flags,
        payload_size,
        calibrated_at_unix,
        t_cal_celsius,
        device_id,
    };

    // Parse Block 2: Sensor & Defect Block
    let blc = [
        cur.read_u16()?,
        cur.read_u16()?,
        cur.read_u16()?,
        cur.read_u16()?,
    ];
    let bpc_count = usize::from(cur.read_u16()?);
    let mut bpc_coords = Vec::with_capacity(bpc_count);
    for _ in 0..bpc_count {
        let x = cur.read_u16()?;
        let y = cur.read_u16()?;
        bpc_coords.push((x, y));
    }

    // Parse Block 3: Geometric Intrinsics & Distortion Block (64 bytes)
    let intrinsics = LcalIntrinsics {
        width: cur.read_u32()?,
        height: cur.read_u32()?,
        fx: cur.read_f32()?,
        fy: cur.read_f32()?,
        cx: cur.read_f32()?,
        cy: cur.read_f32()?,
        k1: cur.read_f32()?,
        k2: cur.read_f32()?,
        p1: cur.read_f32()?,
        p2: cur.read_f32()?,
        k3: cur.read_f32()?,
        um_per_px: cur.read_f32()?,
        reproj_err_px: cur.read_f32()?,
    };
    let _reserved = cur.take(12)?;

    // Parse Block 4: ROI, ToF, Hydration & Photometric Stereo Block (132 bytes)
    let ptfe_roi = [
        cur.read_u16()?,
        cur.read_u16()?,
        cur.read_u16()?,
        cur.read_u16()?,
    ];
    let fref_roi = [
        cur.read_u16()?,
        cur.read_u16()?,
        cur.read_u16()?,
        cur.read_u16()?,
    ];
    let f_ref = cur.read_f32()?;
    let vl53l4cd_xtalk = cur.read_f32()?;
    let fdc1004_c_air = cur.read_f32()?;
    let fdc1004_c_ptfe = cur.read_f32()?;
    let fdc1004_c_contact_min = cur.read_f32()?;
    let mut ccm = [[0.0f32; 4]; 3];
    for row in &mut ccm {
        for cell in row.iter_mut() {
            *cell = cur.read_f32()?;
        }
    }
    let mut l_vec = [[0.0f32; 3]; 4];
    for vec3 in &mut l_vec {
        for comp in vec3.iter_mut() {
            *comp = cur.read_f32()?;
        }
    }
    let radiometric = LcalRadiometricBlock {
        ptfe_roi,
        fref_roi,
        f_ref,
        vl53l4cd_xtalk,
        fdc1004_c_air,
        fdc1004_c_ptfe,
        fdc1004_c_contact_min,
        ccm,
        l_vec,
    };

    // Parse Block 5: Lens Shading Block (`<4H` + per-group `<H{w*h}H`)
    let group_count = usize::from(cur.read_u16()?);
    let lsc_width = cur.read_u16()?;
    let lsc_height = cur.read_u16()?;
    let _lsc_reserved = cur.read_u16()?;
    let mesh_cells = usize::from(lsc_width) * usize::from(lsc_height);
    let mut lsc_meshes = Vec::with_capacity(group_count);
    for _ in 0..group_count {
        let group_id = cur.read_u16()?;
        let mut gains_q1_15 = Vec::with_capacity(mesh_cells);
        for _ in 0..mesh_cells {
            gains_q1_15.push(cur.read_u16()?);
        }
        lsc_meshes.push(LscMeshGroup {
            group_id,
            gains_q1_15,
        });
    }

    if cur.pos != payload.len() {
        return Err(LoupeError::InvalidLcal(format!(
            "trailing unparsed bytes in LCAL payload: {} remaining",
            payload.len() - cur.pos
        )));
    }

    Ok(LcalBlob {
        header,
        blc,
        bpc_coords,
        intrinsics,
        radiometric,
        lsc_width,
        lsc_height,
        lsc_meshes,
        crc32: actual_crc,
        sha256: actual_sha,
    })
}

/// Construct a realistic synthetic `LCAL` v1 blob for testing and offline demos.
pub fn sample_lcal_blob() -> LcalBlob {
    LcalBlob {
        header: LcalHeader {
            version: LCAL_VERSION,
            flags: 0,
            payload_size: 0,
            calibrated_at_unix: 1_798_020_000,
            t_cal_celsius: 28.5,
            device_id: *b"STM32N600142",
        },
        blc: [64, 64, 64, 62],
        bpc_coords: vec![(120, 440), (812, 910)],
        intrinsics: LcalIntrinsics {
            width: 1124,
            height: 1364,
            fx: 1412.5,
            fy: 1412.8,
            cx: 562.4,
            cy: 681.9,
            k1: -0.012,
            k2: 0.003,
            p1: 0.0001,
            p2: -0.0002,
            k3: 0.0,
            um_per_px: 30.0,
            reproj_err_px: 0.19,
        },
        radiometric: LcalRadiometricBlock {
            ptfe_roi: [1020, 620, 48, 48],
            fref_roi: [40, 620, 48, 48],
            f_ref: 412.5,
            vl53l4cd_xtalk: 1.4,
            fdc1004_c_air: 2.1,
            fdc1004_c_ptfe: 3.4,
            fdc1004_c_contact_min: 6.5,
            ccm: [
                [1.12, -0.08, -0.04, -0.05],
                [-0.06, 1.10, -0.04, -0.05],
                [-0.03, -0.07, 1.15, -0.05],
            ],
            l_vec: [
                [0.0, 0.5, 0.866],
                [0.5, 0.0, 0.866],
                [0.0, -0.5, 0.866],
                [-0.5, 0.0, 0.866],
            ],
        },
        lsc_width: 4,
        lsc_height: 4,
        lsc_meshes: vec![
            LscMeshGroup {
                group_id: 0,
                gains_q1_15: vec![32768u16; 16],
            },
            LscMeshGroup {
                group_id: 1,
                gains_q1_15: vec![32768u16; 16],
            },
        ],
        crc32: 0,
        sha256: [0u8; 32],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_and_verifies_lcal_v1() {
        let blob = sample_lcal_blob();
        let bytes = blob.to_bytes().expect("serialize lcal");
        let parsed = parse_lcal(&bytes).expect("parse lcal");

        assert_eq!(parsed.header.version, 1);
        assert_eq!(parsed.header.device_id, *b"STM32N600142");
        assert_eq!(parsed.blc, [64, 64, 64, 62]);
        assert_eq!(parsed.bpc_coords, vec![(120, 440), (812, 910)]);
        assert_eq!(parsed.intrinsics.width, 1124);
        assert_eq!(parsed.intrinsics.height, 1364);
        assert_eq!(parsed.radiometric.fdc1004_c_contact_min, 6.5);
        assert_eq!(parsed.lsc_meshes.len(), 2);
        assert_eq!(parsed.lsc_meshes[1].group_id, 1);
        assert_eq!(parsed.sha256_hex().len(), 64);
    }

    #[test]
    fn rejects_corrupted_crc32() {
        let mut bytes = sample_lcal_blob().to_bytes().unwrap();
        bytes[10] ^= 0xFF;
        let err = parse_lcal(&bytes).unwrap_err();
        assert!(matches!(err, LoupeError::InvalidLcal(_)));
    }
}
