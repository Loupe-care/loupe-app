//! `loupe-client-core`: Shared headless Rust library for Loupe Desktop & Mobile clients.
//!
//! Zero UI dependencies. Provides:
//! - Offline cryptographic verification of `.loupe` capture archives (Ed25519 Factory CA + ECDSA P-256 + SHA-256).
//! - `LCAL` v1 factory camera calibration binary parser with CRC32 & SHA-256 verification.
//! - Bitwarden-style `LoupeServerClient` HTTP client supporting custom self-hosted Server URLs.
//! - Dual-transport (`Wi-Fi SoftAP TCP :5050` + `USB-C Vendor Bulk EP2`) `LUP2` device session.

pub mod analysis;
pub mod archive;
pub mod client;
pub mod crypto;
pub mod demosaic;
pub mod device;
pub mod error;
pub mod lcal;
pub mod sync_queue;
pub mod vision;

pub use archive::{
    current_utc_rfc3339, pack_burst_to_loupe, CaptureManifest, DevSigningBundle, FrameEntry,
    LoupeArchive, Telemetry, VerificationReport, DEV_LOCAL_CA_KEY_ID, FIRMWARE_FRAME_SPECS,
};
pub use client::{
    AiFeedbackRequest, AiFeedbackResponse, AnalysisResultSummary, AuthTokens, BodySiteSummary,
    CaptureResultsResponse, CaptureSummary, CaptureUploadResponse, DeviceChallenge,
    DeviceClaimRequest, DeviceSummary, LoupeServerClient, ServerCapabilities, ServerProfile,
    StatusMessageResponse, UserSummary, DEFAULT_SERVER_URL,
};
pub use crypto::{
    build_auth_challenge_message, canonical_cert_payload, sha256_hex,
    verify_auth_challenge_signature, verify_capture_signature, verify_device_cert, DeviceCert,
    DEFAULT_FACTORY_CA_KEY_ID, DEFAULT_FACTORY_CA_PUBKEY,
};
pub use demosaic::{
    decode_preview_frame, decode_preview_jpeg, demosaic_raw_cfa_binned, demosaic_raw_cfa_to_rgb,
    demosaic_raw_cfa_to_rgba, demosaic_raw_cfa_to_rgbir, CfaChannel, CfaOrigin, DemosaicConfig,
    DemosaicContext, DemosaicedImage, GammaMode, PixelLayout, DEFAULT_IR_SUBTRACT_WEIGHT,
};
pub use device::{
    BurstDump, BurstHeader, CmdAuthSign, CmdCaptureBurst, CmdHello, DeviceConfig, DeviceEvent,
    DeviceSession, DeviceSessionState, DeviceTelemetry, DeviceTransport, EvtStatus, PacketHeader,
    PacketType, PreviewFrame, RspAuthSign, RspBurstAck, RspHelloAck, TransportKind,
    CFG_MASK_PREVIEW_RES, DEFAULT_WIFI_ADDR, LOUPE_PROTO_VERSION, LOUPE_USB_PID,
    LOUPE_USB_VENDOR_IF, LOUPE_USB_VID, PKT_FLAG_CRC32, PKT_FLAG_RAW_CFA, PREVIEW_RES_AUTO,
    PREVIEW_RES_BINNED_272, PREVIEW_RES_FULL_1120,
};
#[cfg(target_os = "android")]
pub use device::usb::init_android_usb_bridge;
pub use error::LoupeError;
pub use lcal::{
    parse_lcal, sample_lcal_blob, LcalBlob, LcalHeader, LcalIntrinsics, LcalRadiometricBlock,
    LscMeshGroup, LCAL_MAGIC, LCAL_VERSION,
};
pub use sync_queue::{now_unix_secs, QueuedUpload, UploadQueue, UploadStatus};
