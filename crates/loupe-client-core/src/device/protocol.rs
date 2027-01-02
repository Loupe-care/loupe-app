//! Exact Rust mirror of `firmware/Loupe-Mainboard/app/Inc/loupe_protocol.h` (`LUP2` + `LPB1`).

use serde::{Deserialize, Serialize};

use crate::error::LoupeError;

pub const LUP2_MAGIC: [u8; 4] = *b"LUP2";
pub const LPB1_MAGIC: [u8; 4] = *b"LPB1";
pub const LOUPE_PROTO_VERSION: u16 = 2;
pub const PKT_HEADER_LEN: usize = 16;
pub const BURST_HEADER_LEN: usize = 32;
pub const PKT_FLAG_CRC32: u8 = 1 << 0;
/// Strategy B raw-CFA preview: payload is a grayscale-Y JPEG (flat 0x80 chroma)
/// encoding the 4x4 VD16GZ RGB-IR CFA mosaic (`1120x1360`, `y_offset = 2`).
pub const PKT_FLAG_RAW_CFA: u8 = 1 << 1;
/// Payload is an uncompressed bit-exact `1120x1360` 8-bit VD16GZ RGB-IR CFA mosaic.
pub const PKT_FLAG_RAW8_UNCOMP: u8 = 1 << 2;
/// Payload is an Annex-B H.264 access unit (`272x336` Wi-Fi preview via VENC).
pub const PKT_FLAG_H264: u8 = 1 << 3;
/// Marks an H.264 IDR keyframe carrying inline SPS/PPS headers.
pub const PKT_FLAG_H264_KEYFRAME: u8 = 1 << 4;
/// Payload is a bit-exact MVE lossless-compressed `1120x1360` 8-bit VD16GZ RGB-IR CFA mosaic.
pub const PKT_FLAG_RAW8_LOSSLESS: u8 = 1 << 5;

pub const CFG_MASK_PREVIEW_ENABLED: u32 = 1 << 0;
pub const CFG_MASK_LIGHT_MODE: u32 = 1 << 1;
pub const CFG_MASK_PREVIEW_FPS: u32 = 1 << 2;
pub const CFG_MASK_JPEG_QUALITY: u32 = 1 << 3;
pub const CFG_MASK_EXPOSURE_US: u32 = 1 << 4;
pub const CFG_MASK_GAIN_X100: u32 = 1 << 5;
pub const CFG_MASK_PREVIEW_RES: u32 = 1 << 6;

pub const PREVIEW_RES_AUTO: u8 = 0;
pub const PREVIEW_RES_BINNED_272: u8 = 1;
pub const PREVIEW_RES_FULL_1120: u8 = 2;
pub const PREVIEW_RES_RAW8_1120: u8 = 3;

pub const WIRE_XPORT_NONE: u8 = 0;
pub const WIRE_XPORT_WIFI: u8 = 1;
pub const WIRE_XPORT_USB: u8 = 2;

pub const EVT_REASON_NONE: u8 = 0;
pub const EVT_REASON_STATE_CHANGE: u8 = 1;
pub const EVT_REASON_TRANSPORT_SWITCH: u8 = 2;
pub const EVT_REASON_BUTTON_SHORT: u8 = 3;
pub const EVT_REASON_THERMAL_FAULT: u8 = 4;
pub const EVT_REASON_OVP_FAULT: u8 = 5;
pub const EVT_REASON_SKIN_SEAL_FAIL: u8 = 6;
pub const EVT_REASON_BURST_ABORTED: u8 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum PacketType {
    CmdHello = 0x01,
    RspHelloAck = 0x02,
    CmdPing = 0x03,
    RspPong = 0x04,
    CmdBye = 0x05,
    CmdSetConfig = 0x10,
    RspConfig = 0x11,
    CmdGetConfig = 0x12,
    CmdCaptureBurst = 0x20,
    CmdAuthSign = 0x24,
    RspAuthSign = 0x25,
    CmdCaptureSign = 0x26,
    RspCaptureSign = 0x27,
    DataPreviewMjpeg = 0x30,
    DataBurstDump = 0x31,
    RspBurstAck = 0x32,
    EvtStatus = 0x40,
    CmdProvisionStatus = 0x50,
    RspProvisionStatus = 0x51,
    CmdProvisionKeygen = 0x52,
    RspProvisionKeygen = 0x53,
    CmdProvisionWriteCert = 0x54,
    RspProvisionWriteCert = 0x55,
    CmdProvisionWriteLcal = 0x56,
    RspProvisionWriteLcal = 0x57,
}

impl PacketType {
    pub fn from_u8(v: u8) -> Result<Self, LoupeError> {
        match v {
            0x01 => Ok(Self::CmdHello),
            0x02 => Ok(Self::RspHelloAck),
            0x03 => Ok(Self::CmdPing),
            0x04 => Ok(Self::RspPong),
            0x05 => Ok(Self::CmdBye),
            0x10 => Ok(Self::CmdSetConfig),
            0x11 => Ok(Self::RspConfig),
            0x12 => Ok(Self::CmdGetConfig),
            0x20 => Ok(Self::CmdCaptureBurst),
            0x24 => Ok(Self::CmdAuthSign),
            0x25 => Ok(Self::RspAuthSign),
            0x26 => Ok(Self::CmdCaptureSign),
            0x27 => Ok(Self::RspCaptureSign),
            0x30 => Ok(Self::DataPreviewMjpeg),
            0x31 => Ok(Self::DataBurstDump),
            0x32 => Ok(Self::RspBurstAck),
            0x40 => Ok(Self::EvtStatus),
            0x50 => Ok(Self::CmdProvisionStatus),
            0x51 => Ok(Self::RspProvisionStatus),
            0x52 => Ok(Self::CmdProvisionKeygen),
            0x53 => Ok(Self::RspProvisionKeygen),
            0x54 => Ok(Self::CmdProvisionWriteCert),
            0x55 => Ok(Self::RspProvisionWriteCert),
            0x56 => Ok(Self::CmdProvisionWriteLcal),
            0x57 => Ok(Self::RspProvisionWriteLcal),
            other => Err(LoupeError::Protocol(format!(
                "unknown LUP2 packet type: 0x{other:02X}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketHeader {
    pub pkt_type: PacketType,
    pub flags: u8,
    pub seq: u16,
    pub payload_len: u32,
    pub crc32: u32,
}

impl PacketHeader {
    pub fn new(pkt_type: PacketType, seq: u16, payload: &[u8], with_crc: bool) -> Self {
        Self::with_flags(pkt_type, 0, seq, payload, with_crc)
    }

    pub fn with_flags(
        pkt_type: PacketType,
        extra_flags: u8,
        seq: u16,
        payload: &[u8],
        with_crc: bool,
    ) -> Self {
        let crc_enabled = with_crc && !payload.is_empty();
        let crc32 = if crc_enabled {
            crc32fast::hash(payload)
        } else {
            0
        };
        let mut flags = extra_flags & !PKT_FLAG_CRC32;
        if crc_enabled {
            flags |= PKT_FLAG_CRC32;
        }
        Self {
            pkt_type,
            flags,
            seq,
            payload_len: payload.len() as u32,
            crc32,
        }
    }

    pub fn is_raw_cfa(&self) -> bool {
        (self.flags & PKT_FLAG_RAW_CFA) != 0
    }

    pub fn is_raw8_uncompressed(&self) -> bool {
        (self.flags & PKT_FLAG_RAW8_UNCOMP) != 0
    }

    pub fn is_h264(&self) -> bool {
        (self.flags & PKT_FLAG_H264) != 0
    }

    pub fn is_h264_keyframe(&self) -> bool {
        (self.flags & PKT_FLAG_H264_KEYFRAME) != 0
    }

    pub fn is_raw8_lossless(&self) -> bool {
        (self.flags & PKT_FLAG_RAW8_LOSSLESS) != 0
    }

    pub fn encode(&self) -> [u8; PKT_HEADER_LEN] {
        let mut buf = [0u8; PKT_HEADER_LEN];
        buf[0..4].copy_from_slice(&LUP2_MAGIC);
        buf[4] = self.pkt_type as u8;
        buf[5] = self.flags;
        buf[6..8].copy_from_slice(&self.seq.to_le_bytes());
        buf[8..12].copy_from_slice(&self.payload_len.to_le_bytes());
        buf[12..16].copy_from_slice(&self.crc32.to_le_bytes());
        buf
    }

    pub fn decode(buf: &[u8; PKT_HEADER_LEN]) -> Result<Self, LoupeError> {
        if buf[0..4] != LUP2_MAGIC {
            return Err(LoupeError::Protocol(format!(
                "invalid LUP2 magic: {:?}",
                &buf[0..4]
            )));
        }
        Ok(Self {
            pkt_type: PacketType::from_u8(buf[4])?,
            flags: buf[5],
            seq: u16::from_le_bytes([buf[6], buf[7]]),
            payload_len: u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]),
            crc32: u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]),
        })
    }

    pub fn verify_payload_crc(&self, payload: &[u8]) -> Result<(), LoupeError> {
        if (self.flags & PKT_FLAG_CRC32) != 0 && !payload.is_empty() {
            let actual = crc32fast::hash(payload);
            if actual != self.crc32 {
                return Err(LoupeError::Protocol(format!(
                    "LUP2 CRC32 mismatch: expected 0x{:08X}, got 0x{:08X}",
                    self.crc32, actual
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmdHello {
    pub proto_ver: u16,
    pub client_os: u8,
    pub capabilities: u8,
}

impl CmdHello {
    pub fn current_os() -> Self {
        let client_os = if cfg!(target_os = "macos") {
            1
        } else if cfg!(target_os = "windows") {
            2
        } else if cfg!(target_os = "linux") {
            3
        } else if cfg!(target_os = "ios") {
            4
        } else if cfg!(target_os = "android") {
            5
        } else {
            0
        };
        Self {
            proto_ver: LOUPE_PROTO_VERSION,
            client_os,
            capabilities: 0,
        }
    }

    pub fn encode(&self) -> [u8; 4] {
        let mut out = [0u8; 4];
        out[0..2].copy_from_slice(&self.proto_ver.to_le_bytes());
        out[2] = self.client_os;
        out[3] = self.capabilities;
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < 4 {
            return Err(LoupeError::Protocol("CMD_HELLO payload too short".into()));
        }
        Ok(Self {
            proto_ver: u16::from_le_bytes([bytes[0], bytes[1]]),
            client_os: bytes[2],
            capabilities: bytes[3],
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RspHelloAck {
    pub proto_ver: u16,
    pub active_transport: u8,
    pub burst_frames: u8,
    pub preview_w: u16,
    pub preview_h: u16,
    pub cam_w: u16,
    pub cam_h: u16,
    pub fw_ver: String,
    pub serial: String,
}

impl RspHelloAck {
    pub const LEN: usize = 52;

    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        out[0..2].copy_from_slice(&self.proto_ver.to_le_bytes());
        out[2] = self.active_transport;
        out[3] = self.burst_frames;
        out[4..6].copy_from_slice(&self.preview_w.to_le_bytes());
        out[6..8].copy_from_slice(&self.preview_h.to_le_bytes());
        out[8..10].copy_from_slice(&self.cam_w.to_le_bytes());
        out[10..12].copy_from_slice(&self.cam_h.to_le_bytes());
        copy_cstr(&mut out[12..28], &self.fw_ver);
        copy_cstr(&mut out[28..52], &self.serial);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < Self::LEN {
            return Err(LoupeError::Protocol(
                "RSP_HELLO_ACK payload too short".into(),
            ));
        }
        Ok(Self {
            proto_ver: u16::from_le_bytes([bytes[0], bytes[1]]),
            active_transport: bytes[2],
            burst_frames: bytes[3],
            preview_w: u16::from_le_bytes([bytes[4], bytes[5]]),
            preview_h: u16::from_le_bytes([bytes[6], bytes[7]]),
            cam_w: u16::from_le_bytes([bytes[8], bytes[9]]),
            cam_h: u16::from_le_bytes([bytes[10], bytes[11]]),
            fw_ver: read_cstr(&bytes[12..28]),
            serial: read_cstr(&bytes[28..52]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DeviceTelemetry {
    pub temp_led_c: f32,
    pub temp_sensor_c: f32,
    pub tof_distance_mm: f32,
    pub hydration_pf: f32,
    pub battery_mv: u32,
    pub charging: bool,
    pub skin_seal: bool,
    pub transport: u8,
    pub device_state: u8,
}

impl DeviceTelemetry {
    pub const LEN: usize = 24;

    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        out[0..4].copy_from_slice(&self.temp_led_c.to_le_bytes());
        out[4..8].copy_from_slice(&self.temp_sensor_c.to_le_bytes());
        out[8..12].copy_from_slice(&self.tof_distance_mm.to_le_bytes());
        out[12..16].copy_from_slice(&self.hydration_pf.to_le_bytes());
        out[16..20].copy_from_slice(&self.battery_mv.to_le_bytes());
        out[20] = u8::from(self.charging);
        out[21] = u8::from(self.skin_seal);
        out[22] = self.transport;
        out[23] = self.device_state;
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < Self::LEN {
            return Err(LoupeError::Protocol("RSP_PONG payload too short".into()));
        }
        Ok(Self {
            temp_led_c: read_f32(&bytes[0..4]),
            temp_sensor_c: read_f32(&bytes[4..8]),
            tof_distance_mm: read_f32(&bytes[8..12]),
            hydration_pf: read_f32(&bytes[12..16]),
            battery_mv: read_u32(&bytes[16..20]),
            charging: bytes[20] != 0,
            skin_seal: bytes[21] != 0,
            transport: bytes[22],
            device_state: bytes[23],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceConfig {
    pub mask: u32,
    pub preview_enabled: u8,
    pub light_mode: u8,
    pub preview_fps: u8,
    pub jpeg_quality: u8,
    pub exposure_us: u32,
    pub gain_x100: u16,
    pub preview_res: u8,
    pub reserved: u8,
}

impl DeviceConfig {
    pub const LEN: usize = 16;

    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        out[0..4].copy_from_slice(&self.mask.to_le_bytes());
        out[4] = self.preview_enabled;
        out[5] = self.light_mode;
        out[6] = self.preview_fps;
        out[7] = self.jpeg_quality;
        out[8..12].copy_from_slice(&self.exposure_us.to_le_bytes());
        out[12..14].copy_from_slice(&self.gain_x100.to_le_bytes());
        out[14] = self.preview_res;
        out[15] = self.reserved;
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < Self::LEN {
            return Err(LoupeError::Protocol("DeviceConfig payload too short".into()));
        }
        Ok(Self {
            mask: read_u32(&bytes[0..4]),
            preview_enabled: bytes[4],
            light_mode: bytes[5],
            preview_fps: bytes[6],
            jpeg_quality: bytes[7],
            exposure_us: read_u32(&bytes[8..12]),
            gain_x100: u16::from_le_bytes([bytes[12], bytes[13]]),
            preview_res: bytes[14],
            reserved: bytes[15],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmdCaptureBurst {
    pub require_skin_seal: bool,
    pub recipe_mask: u16,
}

impl CmdCaptureBurst {
    pub fn encode(&self) -> [u8; 4] {
        let mut out = [0u8; 4];
        out[0] = u8::from(self.require_skin_seal);
        out[1] = 0;
        out[2..4].copy_from_slice(&self.recipe_mask.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < 4 {
            return Err(LoupeError::Protocol(
                "CMD_CAPTURE_BURST payload too short".into(),
            ));
        }
        Ok(Self {
            require_skin_seal: bytes[0] != 0,
            recipe_mask: u16::from_le_bytes([bytes[2], bytes[3]]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RspBurstAck {
    pub burst_id: u32,
    pub status: u8,
}

impl RspBurstAck {
    pub fn encode(&self) -> [u8; 8] {
        let mut out = [0u8; 8];
        out[0..4].copy_from_slice(&self.burst_id.to_le_bytes());
        out[4] = self.status;
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < 8 {
            return Err(LoupeError::Protocol("RSP_BURST_ACK payload too short".into()));
        }
        Ok(Self {
            burst_id: read_u32(&bytes[0..4]),
            status: bytes[4],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvtStatus {
    pub device_state: u8,
    pub active_transport: u8,
    pub fault_flags: u8,
    pub reason: u8,
}

impl EvtStatus {
    pub fn encode(&self) -> [u8; 4] {
        [
            self.device_state,
            self.active_transport,
            self.fault_flags,
            self.reason,
        ]
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < 4 {
            return Err(LoupeError::Protocol("EVT_STATUS payload too short".into()));
        }
        Ok(Self {
            device_state: bytes[0],
            active_transport: bytes[1],
            fault_flags: bytes[2],
            reason: bytes[3],
        })
    }
}

/// 32-byte `LPB1` burst header nested inside `DATA_BURST_DUMP`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BurstHeader {
    pub burst_id: u32,
    pub num_frames: u16,
    pub width: u16,
    pub height: u16,
    pub bpp_code: u16,
    pub payload_sz: u32,
    pub led_temp_c: f32,
    pub tof_mm: f32,
    pub crc32: u32,
}

impl BurstHeader {
    pub fn encode(&self) -> [u8; BURST_HEADER_LEN] {
        let mut out = [0u8; BURST_HEADER_LEN];
        out[0..4].copy_from_slice(&LPB1_MAGIC);
        out[4..8].copy_from_slice(&self.burst_id.to_le_bytes());
        out[8..10].copy_from_slice(&self.num_frames.to_le_bytes());
        out[10..12].copy_from_slice(&self.width.to_le_bytes());
        out[12..14].copy_from_slice(&self.height.to_le_bytes());
        out[14..16].copy_from_slice(&self.bpp_code.to_le_bytes());
        out[16..20].copy_from_slice(&self.payload_sz.to_le_bytes());
        out[20..24].copy_from_slice(&self.led_temp_c.to_le_bytes());
        out[24..28].copy_from_slice(&self.tof_mm.to_le_bytes());
        out[28..32].copy_from_slice(&self.crc32.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < BURST_HEADER_LEN {
            return Err(LoupeError::Protocol("LPB1 burst header too short".into()));
        }
        if bytes[0..4] != LPB1_MAGIC {
            return Err(LoupeError::Protocol(format!(
                "invalid LPB1 magic: {:?}",
                &bytes[0..4]
            )));
        }
        Ok(Self {
            burst_id: read_u32(&bytes[4..8]),
            num_frames: u16::from_le_bytes([bytes[8], bytes[9]]),
            width: u16::from_le_bytes([bytes[10], bytes[11]]),
            height: u16::from_le_bytes([bytes[12], bytes[13]]),
            bpp_code: u16::from_le_bytes([bytes[14], bytes[15]]),
            payload_sz: read_u32(&bytes[16..20]),
            led_temp_c: read_f32(&bytes[20..24]),
            tof_mm: read_f32(&bytes[24..28]),
            crc32: read_u32(&bytes[28..32]),
        })
    }

    pub fn verify_crc(&self, payload: &[u8]) -> bool {
        if self.crc32 == 0 {
            return true;
        }
        crc32fast::hash(payload) == self.crc32
    }
}

/// `CMD_AUTH_SIGN` (`0x24`): 32-byte server challenge nonce for `LOUPE_AUTH_V1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmdAuthSign {
    pub nonce: [u8; 32],
}

impl CmdAuthSign {
    pub fn encode(&self) -> [u8; 32] {
        self.nonce
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() != 32 {
            return Err(LoupeError::Protocol(format!(
                "CMD_AUTH_SIGN expects 32-byte nonce, got {}",
                bytes.len()
            )));
        }
        let mut nonce = [0u8; 32];
        nonce.copy_from_slice(bytes);
        Ok(Self { nonce })
    }
}

/// `RSP_AUTH_SIGN` (`0x25`): `[counter: u64 LE][sig_rs: 64B][cert_len: u16 LE][cert_json: UTF-8]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RspAuthSign {
    pub counter: u64,
    pub sig: Vec<u8>,
    pub device_cert_json: String,
}

impl RspAuthSign {
    pub const MIN_LEN: usize = 8 + 64 + 2;

    pub fn encode(&self) -> Result<Vec<u8>, LoupeError> {
        if self.sig.len() != 64 {
            return Err(LoupeError::Protocol(format!(
                "RSP_AUTH_SIGN signature must be 64 bytes (r||s), got {}",
                self.sig.len()
            )));
        }
        let cert_bytes = self.device_cert_json.as_bytes();
        let cert_len = u16::try_from(cert_bytes.len()).map_err(|_| {
            LoupeError::Protocol("RSP_AUTH_SIGN device_cert_json exceeds 65535 bytes".into())
        })?;
        let mut out = Vec::with_capacity(Self::MIN_LEN + cert_bytes.len());
        out.extend_from_slice(&self.counter.to_le_bytes());
        out.extend_from_slice(&self.sig);
        out.extend_from_slice(&cert_len.to_le_bytes());
        out.extend_from_slice(cert_bytes);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < Self::MIN_LEN {
            return Err(LoupeError::Protocol("RSP_AUTH_SIGN payload too short".into()));
        }
        let counter = u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]);
        let sig = bytes[8..72].to_vec();
        let cert_len = u16::from_le_bytes([bytes[72], bytes[73]]) as usize;
        if bytes.len() < Self::MIN_LEN + cert_len {
            return Err(LoupeError::Protocol(
                "RSP_AUTH_SIGN truncated device_cert_json".into(),
            ));
        }
        let device_cert_json =
            String::from_utf8(bytes[Self::MIN_LEN..Self::MIN_LEN + cert_len].to_vec()).map_err(
                |e| LoupeError::Protocol(format!("RSP_AUTH_SIGN invalid UTF-8 cert JSON: {e}")),
            )?;
        Ok(Self {
            counter,
            sig,
            device_cert_json,
        })
    }
}

/// Shared provisioning / hardware-signing status codes (matches `loupe_protocol.h`).
pub const PROV_STATUS_OK: u8 = 0;
pub const PROV_STATUS_ERR_PARAM: u8 = 1;
pub const PROV_STATUS_ERR_OVERFLOW: u8 = 2;
pub const PROV_STATUS_ERR_FLASH: u8 = 3;
pub const PROV_STATUS_ERR_CRYPTO: u8 = 4;
pub const PROV_STATUS_ERR_NOT_PROVISIONED: u8 = 5;
pub const PROV_STATUS_ERR_STATE: u8 = 6;

/// `RSP_PROVISION_STATUS` flag bits.
pub const PROV_FLAG_HAS_KEY: u8 = 1 << 0;
pub const PROV_FLAG_HAS_CERT: u8 = 1 << 1;
pub const PROV_FLAG_HAS_LCAL: u8 = 1 << 2;
pub const PROV_FLAG_HUK_WRAPPED: u8 = 1 << 3;
pub const PROV_FLAG_NOR_FLASH_OK: u8 = 1 << 4;

/// `RSP_PROVISION_STATUS` (`0x51`): 124-byte packed little-endian status payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RspProvisionStatus {
    pub status: u8,
    pub flags: u8,
    pub cert_len: u16,
    pub lcal_len: u32,
    pub auth_counter: u64,
    pub mcu_uid: [u8; 12],
    pub mcu_uid_sha256: [u8; 32],
    pub lcal_sha256: [u8; 32],
    pub serial: String,
}

impl RspProvisionStatus {
    pub const LEN: usize = 124;

    pub fn has_key(&self) -> bool {
        (self.flags & PROV_FLAG_HAS_KEY) != 0
    }

    pub fn has_cert(&self) -> bool {
        (self.flags & PROV_FLAG_HAS_CERT) != 0
    }

    pub fn has_lcal(&self) -> bool {
        (self.flags & PROV_FLAG_HAS_LCAL) != 0
    }

    pub fn is_provisioned(&self) -> bool {
        self.status == PROV_STATUS_OK && self.has_key() && self.has_cert() && self.has_lcal()
    }

    pub fn lcal_sha256_hex(&self) -> String {
        hex::encode(self.lcal_sha256)
    }

    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        out[0] = self.status;
        out[1] = self.flags;
        out[2..4].copy_from_slice(&self.cert_len.to_le_bytes());
        out[4..8].copy_from_slice(&self.lcal_len.to_le_bytes());
        out[8..16].copy_from_slice(&self.auth_counter.to_le_bytes());
        out[16..28].copy_from_slice(&self.mcu_uid);
        out[28..60].copy_from_slice(&self.mcu_uid_sha256);
        out[60..92].copy_from_slice(&self.lcal_sha256);
        copy_cstr(&mut out[92..116], &self.serial);
        // out[116..124] reserved zeros
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < Self::LEN {
            return Err(LoupeError::Protocol(format!(
                "RSP_PROVISION_STATUS payload too short: {} < {}",
                bytes.len(),
                Self::LEN
            )));
        }
        let mut mcu_uid = [0u8; 12];
        mcu_uid.copy_from_slice(&bytes[16..28]);
        let mut mcu_uid_sha256 = [0u8; 32];
        mcu_uid_sha256.copy_from_slice(&bytes[28..60]);
        let mut lcal_sha256 = [0u8; 32];
        lcal_sha256.copy_from_slice(&bytes[60..92]);

        Ok(Self {
            status: bytes[0],
            flags: bytes[1],
            cert_len: u16::from_le_bytes([bytes[2], bytes[3]]),
            lcal_len: read_u32(&bytes[4..8]),
            auth_counter: u64::from_le_bytes([
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
                bytes[15],
            ]),
            mcu_uid,
            mcu_uid_sha256,
            lcal_sha256,
            serial: read_cstr(&bytes[92..116]),
        })
    }
}

/// `CMD_CAPTURE_SIGN` (`0x26`): `[burst_id: u32 LE][manifest_sha256: 32B]` (36 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmdCaptureSign {
    pub burst_id: u32,
    pub manifest_sha256: [u8; 32],
}

impl CmdCaptureSign {
    pub const LEN: usize = 36;

    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        out[0..4].copy_from_slice(&self.burst_id.to_le_bytes());
        out[4..36].copy_from_slice(&self.manifest_sha256);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() != Self::LEN {
            return Err(LoupeError::Protocol(format!(
                "CMD_CAPTURE_SIGN expects {} bytes, got {}",
                Self::LEN,
                bytes.len()
            )));
        }
        let mut manifest_sha256 = [0u8; 32];
        manifest_sha256.copy_from_slice(&bytes[4..36]);
        Ok(Self {
            burst_id: read_u32(&bytes[0..4]),
            manifest_sha256,
        })
    }
}

/// `RSP_CAPTURE_SIGN` (`0x27`):
/// `[status: u8][is_provisioned: u8][cert_len: u16 LE][capture_counter: u64 LE][sig_rs: 64B][cert_json: cert_len B]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RspCaptureSign {
    pub status: u8,
    pub is_provisioned: bool,
    pub capture_counter: u64,
    pub sig_rs: Vec<u8>,
    pub device_cert_json: String,
}

impl RspCaptureSign {
    pub const MIN_LEN: usize = 76;

    pub fn encode(&self) -> Result<Vec<u8>, LoupeError> {
        if self.sig_rs.len() != 64 {
            return Err(LoupeError::Protocol(format!(
                "RSP_CAPTURE_SIGN sig_rs must be 64 bytes (r||s), got {}",
                self.sig_rs.len()
            )));
        }
        let cert_bytes = self.device_cert_json.as_bytes();
        let cert_len = u16::try_from(cert_bytes.len()).map_err(|_| {
            LoupeError::Protocol("RSP_CAPTURE_SIGN device_cert_json exceeds 65535 bytes".into())
        })?;
        let mut out = Vec::with_capacity(Self::MIN_LEN + cert_bytes.len());
        out.push(self.status);
        out.push(u8::from(self.is_provisioned));
        out.extend_from_slice(&cert_len.to_le_bytes());
        out.extend_from_slice(&self.capture_counter.to_le_bytes());
        out.extend_from_slice(&self.sig_rs);
        out.extend_from_slice(cert_bytes);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LoupeError> {
        if bytes.len() < Self::MIN_LEN {
            return Err(LoupeError::Protocol(format!(
                "RSP_CAPTURE_SIGN payload too short: {} < {}",
                bytes.len(),
                Self::MIN_LEN
            )));
        }
        let status = bytes[0];
        let is_provisioned = bytes[1] != 0;
        let cert_len = u16::from_le_bytes([bytes[2], bytes[3]]) as usize;
        let capture_counter = u64::from_le_bytes([
            bytes[4], bytes[5], bytes[6], bytes[7], bytes[8], bytes[9], bytes[10], bytes[11],
        ]);
        let sig_rs = bytes[12..76].to_vec();
        if bytes.len() < Self::MIN_LEN + cert_len {
            return Err(LoupeError::Protocol(
                "RSP_CAPTURE_SIGN truncated device_cert_json".into(),
            ));
        }
        let device_cert_json =
            String::from_utf8(bytes[Self::MIN_LEN..Self::MIN_LEN + cert_len].to_vec()).map_err(
                |e| LoupeError::Protocol(format!("RSP_CAPTURE_SIGN invalid UTF-8 cert JSON: {e}")),
            )?;
        Ok(Self {
            status,
            is_provisioned,
            capture_counter,
            sig_rs,
            device_cert_json,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provision_status_and_capture_sign_roundtrip() {
        let st = RspProvisionStatus {
            status: PROV_STATUS_OK,
            flags: PROV_FLAG_HAS_KEY | PROV_FLAG_HAS_CERT | PROV_FLAG_HAS_LCAL | PROV_FLAG_NOR_FLASH_OK,
            cert_len: 512,
            lcal_len: 10240,
            auth_counter: 41,
            mcu_uid: [0x11; 12],
            mcu_uid_sha256: [0x22; 32],
            lcal_sha256: [0x33; 32],
            serial: "LOUPE-E3-000042".to_string(),
        };
        let encoded = st.encode();
        assert_eq!(encoded.len(), 124);
        let decoded = RspProvisionStatus::decode(&encoded).unwrap();
        assert_eq!(decoded, st);
        assert!(decoded.is_provisioned());

        let cmd = CmdCaptureSign {
            burst_id: 9,
            manifest_sha256: [0xAB; 32],
        };
        let cmd_bytes = cmd.encode();
        assert_eq!(cmd_bytes.len(), 36);
        assert_eq!(CmdCaptureSign::decode(&cmd_bytes).unwrap(), cmd);

        let rsp = RspCaptureSign {
            status: PROV_STATUS_OK,
            is_provisioned: true,
            capture_counter: 42,
            sig_rs: vec![0xCD; 64],
            device_cert_json: r#"{"serial":"LOUPE-E3-000042"}"#.to_string(),
        };
        let rsp_bytes = rsp.encode().unwrap();
        assert_eq!(rsp_bytes.len(), 76 + rsp.device_cert_json.len());
        assert_eq!(RspCaptureSign::decode(&rsp_bytes).unwrap(), rsp);
    }
}

fn read_u32(slice: &[u8]) -> u32 {
    u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
}

fn read_f32(slice: &[u8]) -> f32 {
    f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
}

fn copy_cstr(dst: &mut [u8], s: &str) {
    let bytes = s.as_bytes();
    let n = bytes.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&bytes[..n]);
}

fn read_cstr(src: &[u8]) -> String {
    let end = src.iter().position(|&b| b == 0).unwrap_or(src.len());
    String::from_utf8_lossy(&src[..end]).into_owned()
}
