//! High-level `DeviceSession` managing `LUP2` handshake, keepalive, live MJPEG
//! preview frames, settings commands, and 12-frame `LPB1` burst dumps.

pub mod protocol;
pub mod transport;
pub mod usb;
pub mod wifi;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

pub use protocol::{
    BurstHeader, CmdAuthSign, CmdCaptureBurst, CmdCaptureSign, CmdHello, DeviceConfig,
    DeviceTelemetry, EvtStatus, PacketHeader, PacketType, RspAuthSign, RspBurstAck,
    RspCaptureSign, RspHelloAck, RspProvisionStatus, BURST_HEADER_LEN, CFG_MASK_EXPOSURE_US,
    CFG_MASK_GAIN_X100, CFG_MASK_JPEG_QUALITY, CFG_MASK_LIGHT_MODE, CFG_MASK_PREVIEW_ENABLED,
    CFG_MASK_PREVIEW_FPS, CFG_MASK_PREVIEW_RES, EVT_REASON_BURST_ABORTED,
    EVT_REASON_SKIN_SEAL_FAIL, EVT_REASON_THERMAL_FAULT, EVT_REASON_TRANSPORT_SWITCH,
    LOUPE_PROTO_VERSION, PKT_FLAG_CRC32, PKT_FLAG_H264, PKT_FLAG_H264_KEYFRAME,
    PKT_FLAG_RAW8_LOSSLESS, PKT_FLAG_RAW8_UNCOMP, PKT_FLAG_RAW_CFA,
    PREVIEW_RES_AUTO, PREVIEW_RES_BINNED_272, PREVIEW_RES_FULL_1120, PREVIEW_RES_RAW8_1120,
    PROV_FLAG_HAS_CERT, PROV_FLAG_HAS_KEY, PROV_FLAG_HAS_LCAL, PROV_FLAG_HUK_WRAPPED,
    PROV_FLAG_NOR_FLASH_OK, PROV_STATUS_OK,
};
pub use transport::{DeviceTransport, TransportKind};
pub use usb::{LOUPE_USB_PID, LOUPE_USB_VENDOR_IF, LOUPE_USB_VID};
pub use wifi::DEFAULT_WIFI_ADDR;

/// Live preview frame received over `DATA_PREVIEW_MJPEG` with preserved `LUP2` header metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewFrame {
    pub seq: u16,
    pub flags: u8,
    pub jpeg: Vec<u8>,
}

impl PreviewFrame {
    pub fn new(seq: u16, flags: u8, jpeg: Vec<u8>) -> Self {
        Self { seq, flags, jpeg }
    }

    /// Returns `true` for Strategy B raw-CFA frames (`PKT_FLAG_RAW_CFA`).
    pub fn is_raw_cfa(&self) -> bool {
        (self.flags & PKT_FLAG_RAW_CFA) != 0
    }

    /// Returns `true` for direct lossless uncompressed `1120x1360` RAW8 frames (`PKT_FLAG_RAW8_UNCOMP`).
    pub fn is_raw8_uncompressed(&self) -> bool {
        (self.flags & PKT_FLAG_RAW8_UNCOMP) != 0
    }

    /// Returns `true` for Annex-B H.264 Wi-Fi preview frames (`PKT_FLAG_H264`).
    pub fn is_h264(&self) -> bool {
        (self.flags & PKT_FLAG_H264) != 0
    }

    /// Returns `true` for H.264 IDR keyframes (`PKT_FLAG_H264_KEYFRAME`).
    pub fn is_h264_keyframe(&self) -> bool {
        (self.flags & PKT_FLAG_H264_KEYFRAME) != 0
    }

    /// Returns `true` for bit-exact MVE lossless-compressed `1120x1360` RAW8 frames (`PKT_FLAG_RAW8_LOSSLESS`).
    pub fn is_raw8_lossless(&self) -> bool {
        (self.flags & PKT_FLAG_RAW8_LOSSLESS) != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceSessionState {
    Disconnected,
    Handshaking,
    Connected(TransportKind),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BurstDump {
    pub header: BurstHeader,
    pub crc_ok: bool,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DeviceEvent {
    StateChanged(DeviceSessionState),
    Telemetry(DeviceTelemetry),
    ConfigUpdated(DeviceConfig),
    Status(EvtStatus),
    BurstReceived {
        burst_id: u32,
        num_frames: u16,
        width: u16,
        height: u16,
        payload_bytes: usize,
        crc_ok: bool,
    },
    Error(String),
}

enum SessionCmd {
    SetConfig {
        config: DeviceConfig,
        reply: oneshot::Sender<Result<DeviceConfig, String>>,
    },
    CaptureBurst {
        req: CmdCaptureBurst,
        reply: oneshot::Sender<Result<BurstDump, String>>,
    },
    AuthSign {
        nonce: [u8; 32],
        reply: oneshot::Sender<Result<RspAuthSign, String>>,
    },
    ProvisionStatus {
        reply: oneshot::Sender<Result<RspProvisionStatus, String>>,
    },
    CaptureSign {
        req: CmdCaptureSign,
        reply: oneshot::Sender<Result<RspCaptureSign, String>>,
    },
    Disconnect,
}

/// Handle to a running background `DeviceSession` actor.
pub struct DeviceSession {
    info: RspHelloAck,
    transport_kind: TransportKind,
    cmd_tx: mpsc::Sender<SessionCmd>,
}

impl DeviceSession {
    pub fn info(&self) -> &RspHelloAck {
        &self.info
    }

    pub fn transport_kind(&self) -> TransportKind {
        self.transport_kind
    }

    /// Connect over USB-C Vendor Bulk (`1209:A17A`, IF 2) and perform `CMD_HELLO` handshake.
    pub async fn connect_usb(
        preview_tx: mpsc::Sender<PreviewFrame>,
        event_tx: mpsc::Sender<DeviceEvent>,
    ) -> Result<Self, crate::error::LoupeError> {
        let transport = DeviceTransport::Usb(usb::UsbTransport::open_first_async().await?);
        Self::start(transport, preview_tx, event_tx).await
    }

    /// Connect over Wi-Fi SoftAP TCP (`10.19.96.1:5050` default) and perform `CMD_HELLO` handshake.
    pub async fn connect_wifi(
        addr: &str,
        preview_tx: mpsc::Sender<PreviewFrame>,
        event_tx: mpsc::Sender<DeviceEvent>,
    ) -> Result<Self, crate::error::LoupeError> {
        let transport = DeviceTransport::Wifi(wifi::WifiTransport::connect(addr).await?);
        Self::start(transport, preview_tx, event_tx).await
    }

    /// Perform `CMD_HELLO` handshake on any `DeviceTransport` and spawn the session loop.
    pub async fn start(
        mut transport: DeviceTransport,
        preview_tx: mpsc::Sender<PreviewFrame>,
        event_tx: mpsc::Sender<DeviceEvent>,
    ) -> Result<Self, crate::error::LoupeError> {
        let kind = transport.kind();
        let _ = event_tx
            .send(DeviceEvent::StateChanged(DeviceSessionState::Handshaking))
            .await;

        let hello = CmdHello::current_os().encode();
        let mut ack_opt = None;

        for attempt in 1u16..=2 {
            tokio::time::timeout(
                Duration::from_secs(2),
                transport.send_packet(PacketType::CmdHello, attempt, &hello, true),
            )
            .await
            .map_err(|_| crate::error::LoupeError::Transport("CMD_HELLO write timeout".into()))??;

            let deadline = tokio::time::Instant::now() + Duration::from_millis(1200);
            loop {
                let res = tokio::time::timeout_at(deadline, transport.recv_packet_resync()).await;
                match res {
                    Ok(Ok((hdr, payload))) => {
                        if hdr.pkt_type == PacketType::RspHelloAck {
                            ack_opt = Some(RspHelloAck::decode(&payload)?);
                            break;
                        }
                        // Skip stale packets (e.g. DATA_PREVIEW_MJPEG / RSP_PONG) left over
                    }
                    Ok(Err(e)) => return Err(e),
                    Err(_) => break, // Attempt timed out; retry CMD_HELLO once
                }
            }

            if ack_opt.is_some() {
                break;
            }
        }

        let ack = ack_opt
            .ok_or_else(|| crate::error::LoupeError::Transport("CMD_HELLO timeout".into()))?;

        let _ = event_tx
            .send(DeviceEvent::StateChanged(DeviceSessionState::Connected(
                kind,
            )))
            .await;

        let (cmd_tx, cmd_rx) = mpsc::channel(16);
        let session_info = ack.clone();

        tokio::spawn(async move {
            run_session_loop(transport, cmd_rx, preview_tx, event_tx).await;
        });

        Ok(Self {
            info: session_info,
            transport_kind: kind,
            cmd_tx,
        })
    }

    pub async fn set_config(&self, config: DeviceConfig) -> Result<DeviceConfig, String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(SessionCmd::SetConfig {
                config,
                reply: reply_tx,
            })
            .await
            .map_err(|_| "device session closed".to_string())?;
        tokio::time::timeout(Duration::from_secs(2), reply_rx)
            .await
            .map_err(|_| "device config acknowledgement timed out".to_string())?
            .map_err(|_| "device session dropped reply".to_string())?
    }

    pub async fn capture_burst(&self, require_skin_seal: bool) -> Result<BurstDump, String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(SessionCmd::CaptureBurst {
                req: CmdCaptureBurst {
                    require_skin_seal,
                    recipe_mask: 0,
                },
                reply: reply_tx,
            })
            .await
            .map_err(|_| "device session closed".to_string())?;
        tokio::time::timeout(Duration::from_secs(20), reply_rx)
            .await
            .map_err(|_| "burst capture timed out waiting for device".to_string())?
            .map_err(|_| "device session dropped reply".to_string())?
    }

    pub async fn sign_auth_challenge(&self, nonce: [u8; 32]) -> Result<RspAuthSign, String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(SessionCmd::AuthSign {
                nonce,
                reply: reply_tx,
            })
            .await
            .map_err(|_| "device session closed".to_string())?;
        tokio::time::timeout(Duration::from_secs(10), reply_rx)
            .await
            .map_err(|_| "device auth challenge signing timed out".to_string())?
            .map_err(|_| "device session dropped reply".to_string())?
    }

    /// Query the connected device's factory provisioning state (`CMD_PROVISION_STATUS`).
    pub async fn provision_status(&self) -> Result<RspProvisionStatus, String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(SessionCmd::ProvisionStatus { reply: reply_tx })
            .await
            .map_err(|_| "device session closed".to_string())?;
        tokio::time::timeout(Duration::from_secs(5), reply_rx)
            .await
            .map_err(|_| "device provision status timed out".to_string())?
            .map_err(|_| "device session dropped reply".to_string())?
    }

    /// Request on-device ECDSA P-256 hardware signing of `SHA256(manifest.json)` (`CMD_CAPTURE_SIGN`).
    pub async fn sign_capture_manifest(
        &self,
        burst_id: u32,
        manifest_sha256: [u8; 32],
    ) -> Result<RspCaptureSign, String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(SessionCmd::CaptureSign {
                req: CmdCaptureSign {
                    burst_id,
                    manifest_sha256,
                },
                reply: reply_tx,
            })
            .await
            .map_err(|_| "device session closed".to_string())?;
        tokio::time::timeout(Duration::from_secs(10), reply_rx)
            .await
            .map_err(|_| "device capture manifest signing timed out".to_string())?
            .map_err(|_| "device session dropped reply".to_string())?
    }

    pub async fn disconnect(&self) {
        let _ = self.cmd_tx.send(SessionCmd::Disconnect).await;
    }
}

async fn run_session_loop(
    transport: DeviceTransport,
    mut cmd_rx: mpsc::Receiver<SessionCmd>,
    preview_tx: mpsc::Sender<PreviewFrame>,
    event_tx: mpsc::Sender<DeviceEvent>,
) {
    let (mut reader, mut writer) = transport.into_split();
    let (pkt_tx, mut pkt_rx) =
        mpsc::channel::<Result<(PacketHeader, Vec<u8>), crate::error::LoupeError>>(16);

    // Dedicated RX task guarantees recv_packet() is never cancelled mid-frame by tokio::select!.
    let reader_task = tokio::spawn(async move {
        loop {
            let res = reader.recv_packet().await;
            let failed = res.is_err();
            if pkt_tx.send(res).await.is_err() || failed {
                break;
            }
        }
    });

    let mut seq: u16 = 2;
    let mut ping_interval = tokio::time::interval(Duration::from_secs(1));
    ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut pending_cfg: Option<oneshot::Sender<Result<DeviceConfig, String>>> = None;
    let mut pending_burst: Option<oneshot::Sender<Result<BurstDump, String>>> = None;
    let mut pending_auth: Option<oneshot::Sender<Result<RspAuthSign, String>>> = None;
    let mut pending_prov_status: Option<oneshot::Sender<Result<RspProvisionStatus, String>>> = None;
    let mut pending_capture_sign: Option<oneshot::Sender<Result<RspCaptureSign, String>>> = None;
    let mut missed_pings: u8 = 0;

    loop {
        tokio::select! {
            _ = ping_interval.tick() => {
                if pending_burst.is_some() {
                    continue;
                }
                seq = seq.wrapping_add(1);
                match tokio::time::timeout(
                    Duration::from_millis(2000),
                    writer.send_packet(PacketType::CmdPing, seq, &[], false),
                )
                .await
                {
                    Ok(Ok(())) => {
                        missed_pings = 0;
                    }
                    Ok(Err(e)) => {
                        let _ = event_tx.send(DeviceEvent::Error(e.to_string())).await;
                        break;
                    }
                    Err(_) => {
                        missed_pings = missed_pings.saturating_add(1);
                        if missed_pings >= 2 {
                            let _ = event_tx
                                .send(DeviceEvent::Error("USB ping write timed out".into()))
                                .await;
                            break;
                        }
                    }
                }
            }

            Some(cmd) = cmd_rx.recv() => {
                seq = seq.wrapping_add(1);
                match cmd {
                    SessionCmd::SetConfig { config, reply } => {
                        let raw = config.encode();
                        if let Err(e) = writer.send_packet(PacketType::CmdSetConfig, seq, &raw, true).await {
                            let _ = reply.send(Err(e.to_string()));
                            break;
                        }
                        pending_cfg = Some(reply);
                    }
                    SessionCmd::CaptureBurst { req, reply } => {
                        let raw = req.encode();
                        if let Err(e) = writer.send_packet(PacketType::CmdCaptureBurst, seq, &raw, true).await {
                            let _ = reply.send(Err(e.to_string()));
                            break;
                        }
                        pending_burst = Some(reply);
                    }
                    SessionCmd::AuthSign { nonce, reply } => {
                        let raw = CmdAuthSign { nonce }.encode();
                        if let Err(e) = writer.send_packet(PacketType::CmdAuthSign, seq, &raw, true).await {
                            let _ = reply.send(Err(e.to_string()));
                            break;
                        }
                        pending_auth = Some(reply);
                    }
                    SessionCmd::ProvisionStatus { reply } => {
                        if let Err(e) = writer.send_packet(PacketType::CmdProvisionStatus, seq, &[], false).await {
                            let _ = reply.send(Err(e.to_string()));
                            break;
                        }
                        pending_prov_status = Some(reply);
                    }
                    SessionCmd::CaptureSign { req, reply } => {
                        let raw = req.encode();
                        if let Err(e) = writer.send_packet(PacketType::CmdCaptureSign, seq, &raw, true).await {
                            let _ = reply.send(Err(e.to_string()));
                            break;
                        }
                        pending_capture_sign = Some(reply);
                    }
                    SessionCmd::Disconnect => {
                        let _ = tokio::time::timeout(
                            Duration::from_millis(300),
                            writer.send_packet(PacketType::CmdBye, seq, &[], false),
                        )
                        .await;
                        break;
                    }
                }
            }

            maybe_pkt = pkt_rx.recv() => {
                let (hdr, payload) = match maybe_pkt {
                    Some(Ok(v)) => v,
                    Some(Err(e)) => {
                        let _ = event_tx.send(DeviceEvent::Error(e.to_string())).await;
                        break;
                    }
                    None => break,
                };

                match hdr.pkt_type {
                    PacketType::RspPong => {
                        if let Ok(tel) = DeviceTelemetry::decode(&payload) {
                            let _ = event_tx.send(DeviceEvent::Telemetry(tel)).await;
                        }
                    }
                    PacketType::RspConfig => {
                        if let Ok(cfg) = DeviceConfig::decode(&payload) {
                            let _ = event_tx.send(DeviceEvent::ConfigUpdated(cfg)).await;
                            if let Some(reply) = pending_cfg.take() {
                                let _ = reply.send(Ok(cfg));
                            }
                        }
                    }
                    PacketType::RspAuthSign => {
                        let parsed = RspAuthSign::decode(&payload).map_err(|e| e.to_string());
                        if let Some(reply) = pending_auth.take() {
                            let _ = reply.send(parsed);
                        }
                    }
                    PacketType::RspProvisionStatus => {
                        let parsed = RspProvisionStatus::decode(&payload).map_err(|e| e.to_string());
                        if let Some(reply) = pending_prov_status.take() {
                            let _ = reply.send(parsed);
                        }
                    }
                    PacketType::RspCaptureSign => {
                        let parsed = RspCaptureSign::decode(&payload).map_err(|e| e.to_string());
                        if let Some(reply) = pending_capture_sign.take() {
                            let _ = reply.send(parsed);
                        }
                    }
                    PacketType::DataPreviewMjpeg => {
                        // Drop oldest if UI falls behind
                        let frame = PreviewFrame::new(hdr.seq, hdr.flags, payload);
                        let _ = preview_tx.try_send(frame);
                    }
                    PacketType::DataBurstDump => {
                        if payload.len() >= BURST_HEADER_LEN {
                            match BurstHeader::decode(&payload[..BURST_HEADER_LEN]) {
                                Ok(bh) => {
                                    let raw = payload[BURST_HEADER_LEN..].to_vec();
                                    let crc_ok = bh.verify_crc(&raw);
                                    seq = seq.wrapping_add(1);
                                    let ack = RspBurstAck {
                                        burst_id: bh.burst_id,
                                        status: if crc_ok { 0 } else { 1 },
                                    };
                                    let _ = writer.send_packet(PacketType::RspBurstAck, seq, &ack.encode(), true).await;
                                    let _ = event_tx.send(DeviceEvent::BurstReceived {
                                        burst_id: bh.burst_id,
                                        num_frames: bh.num_frames,
                                        width: bh.width,
                                        height: bh.height,
                                        payload_bytes: raw.len(),
                                        crc_ok,
                                    }).await;
                                    if let Some(reply) = pending_burst.take() {
                                        let _ = reply.send(Ok(BurstDump { header: bh, crc_ok, payload: raw }));
                                    }
                                }
                                Err(e) => {
                                    if let Some(reply) = pending_burst.take() {
                                        let _ = reply.send(Err(e.to_string()));
                                    }
                                }
                            }
                        }
                    }
                    PacketType::EvtStatus => {
                        if let Ok(evt) = EvtStatus::decode(&payload) {
                            let is_switch = evt.reason == EVT_REASON_TRANSPORT_SWITCH;
                            if let Some(reply) = match evt.reason {
                                EVT_REASON_SKIN_SEAL_FAIL => pending_burst.take().map(|tx| {
                                    (tx, "Burst blocked: skin seal not detected (uncheck ToF gate on DK).".to_string())
                                }),
                                EVT_REASON_BURST_ABORTED => pending_burst.take().map(|tx| {
                                    (tx, "Burst aborted by device.".to_string())
                                }),
                                EVT_REASON_THERMAL_FAULT => pending_burst.take().map(|tx| {
                                    (tx, "Burst blocked: thermal fault active.".to_string())
                                }),
                                _ => None,
                            } {
                                let _ = reply.0.send(Err(reply.1));
                            }
                            let _ = event_tx.send(DeviceEvent::Status(evt)).await;
                            if is_switch {
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    reader_task.abort();
    if let Some(reply) = pending_cfg.take() {
        let _ = reply.send(Err("disconnected".into()));
    }
    if let Some(reply) = pending_burst.take() {
        let _ = reply.send(Err("disconnected".into()));
    }
    if let Some(reply) = pending_auth.take() {
        let _ = reply.send(Err("disconnected".into()));
    }
    if let Some(reply) = pending_prov_status.take() {
        let _ = reply.send(Err("disconnected".into()));
    }
    if let Some(reply) = pending_capture_sign.take() {
        let _ = reply.send(Err("disconnected".into()));
    }
    let _ = event_tx
        .send(DeviceEvent::StateChanged(DeviceSessionState::Disconnected))
        .await;
}
