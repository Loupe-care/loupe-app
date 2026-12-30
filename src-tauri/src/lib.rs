use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use loupe_client_core::{
    BodySiteSummary, CaptureResultsResponse, CaptureSummary, CaptureUploadResponse, DemosaicConfig,
    DemosaicContext, DeviceConfig, DeviceEvent, DeviceSession, DeviceSummary, LoupeArchive,
    LoupeServerClient, PixelLayout, PreviewFrame, RspHelloAck, ServerCapabilities, UserSummary,
    VerificationReport, DEFAULT_FACTORY_CA_PUBKEY, DEFAULT_SERVER_URL, DEFAULT_WIFI_ADDR,
};
use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::{mpsc, Mutex};

const LPFR_MAGIC: &[u8; 4] = b"LPFR";
const LPFR_HEADER_LEN: usize = 12;
const LPFR_ENCODING_JPEG: u8 = 0;
const LPFR_ENCODING_RGBA8: u8 = 1;

/// Pack a preview frame with a 12-byte little-endian `LPFR` header for raw binary IPC:
/// `[0..4] "LPFR", [4..6] seq, [6] flags, [7] encoding, [8..10] width, [10..12] height, [12..] payload`.
fn encode_lpfr_packet(
    seq: u16,
    flags: u8,
    encoding: u8,
    width: u16,
    height: u16,
    payload: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(LPFR_HEADER_LEN + payload.len());
    out.extend_from_slice(LPFR_MAGIC);
    out.extend_from_slice(&seq.to_le_bytes());
    out.push(flags);
    out.push(encoding);
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Managed handle to the active USB-C or Wi-Fi SoftAP `DeviceSession`.
pub struct DeviceManager {
    session: Arc<Mutex<Option<DeviceSession>>>,
}

impl Default for DeviceManager {
    fn default() -> Self {
        Self {
            session: Arc::new(Mutex::new(None)),
        }
    }
}

/// Summary returned after saving a received 12-frame `LPB1` burst dump.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BurstCaptureSummary {
    pub burst_id: u32,
    pub num_frames: u16,
    pub width: u16,
    pub height: u16,
    pub payload_bytes: usize,
    pub crc_ok: bool,
    pub saved_path: String,
}

/// Local `.loupe` capture summary returned by `list_local_captures`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalCaptureEntry {
    pub filename: String,
    pub path: String,
    pub size_bytes: u64,
    pub device_serial: Option<String>,
    pub capture_counter: Option<u64>,
    pub captured_at_utc: Option<String>,
    pub frame_count: Option<usize>,
    pub verified: bool,
    pub verification_error: Option<String>,
}

/// Connect to a Loupe device over `"usb"` (Vendor Bulk EP2) or `"wifi"` (SoftAP TCP :5050).
///
/// Preview frames are streamed as binary `LPFR` packets over `preview_channel`:
/// - By default (`demosaic_in_rust = false`), raw-CFA JPEGs are forwarded untouched with
///   `PKT_FLAG_RAW_CFA` preserved so the WebView can demosaic on GPU (WebGL2) at 80+ fps.
/// - When `demosaic_in_rust = true`, Strategy B raw-CFA frames are demosaiced to `RGBA8`
///   in Rust via `loupe-client-core::DemosaicContext`.
#[tauri::command]
async fn connect_device(
    mode: String,
    wifi_addr: Option<String>,
    demosaic_in_rust: Option<bool>,
    preview_channel: Channel<Response>,
    app: AppHandle,
    state: State<'_, DeviceManager>,
) -> Result<RspHelloAck, String> {
    // Close any previous session cleanly
    if let Some(prev) = state.session.lock().await.take() {
        prev.disconnect().await;
    }

    let (preview_tx, mut preview_rx) = mpsc::channel::<PreviewFrame>(4);
    let (event_tx, mut event_rx) = mpsc::channel::<DeviceEvent>(32);

    let session = match mode.to_lowercase().as_str() {
        "usb" | "usb-c" => DeviceSession::connect_usb(preview_tx, event_tx)
            .await
            .map_err(|e| e.to_string())?,
        "wifi" | "wi-fi" => {
            let addr = wifi_addr
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_WIFI_ADDR);
            DeviceSession::connect_wifi(addr, preview_tx, event_tx)
                .await
                .map_err(|e| e.to_string())?
        }
        other => return Err(format!("unsupported transport mode: {other}")),
    };

    let info = session.info().clone();
    *state.session.lock().await = Some(session);

    let cpu_demosaic = demosaic_in_rust.unwrap_or(false);
    let demosaic_ctx = Arc::new(DemosaicContext::new(DemosaicConfig {
        output_layout: PixelLayout::Rgba8,
        ..DemosaicConfig::strategy_b_preview()
    }));

    // Forward preview frames as binary LPFR packets over Tauri Channel
    tauri::async_runtime::spawn(async move {
        while let Some(frame) = preview_rx.recv().await {
            let pkt = if cpu_demosaic && frame.is_raw_cfa() {
                let ctx = Arc::clone(&demosaic_ctx);
                let seq = frame.seq;
                let flags = frame.flags;
                match tokio::task::spawn_blocking(move || ctx.decode_preview_frame(&frame)).await {
                    Ok(Ok(img)) => encode_lpfr_packet(
                        seq,
                        flags,
                        LPFR_ENCODING_RGBA8,
                        img.width as u16,
                        img.height as u16,
                        &img.data,
                    ),
                    Ok(Err(e)) => {
                        eprintln!("[loupe-app] Strategy B Rust demosaic error: {e}");
                        continue;
                    }
                    Err(e) => {
                        eprintln!("[loupe-app] Strategy B demosaic task join error: {e}");
                        continue;
                    }
                }
            } else {
                encode_lpfr_packet(frame.seq, frame.flags, LPFR_ENCODING_JPEG, 0, 0, &frame.jpeg)
            };

            if preview_channel.send(Response::new(pkt)).is_err() {
                break;
            }
        }
    });

    // Forward state, telemetry, and burst events to the frontend
    tauri::async_runtime::spawn(async move {
        while let Some(evt) = event_rx.recv().await {
            match evt {
                DeviceEvent::StateChanged(s) => {
                    let _ = app.emit("device-state-changed", s);
                }
                DeviceEvent::Telemetry(t) => {
                    let _ = app.emit("device-telemetry", t);
                }
                DeviceEvent::ConfigUpdated(c) => {
                    let _ = app.emit("device-config-updated", c);
                }
                DeviceEvent::Status(st) => {
                    let _ = app.emit("device-status", st);
                }
                DeviceEvent::BurstReceived {
                    burst_id,
                    num_frames,
                    width,
                    height,
                    payload_bytes,
                    crc_ok,
                } => {
                    let _ = app.emit(
                        "burst-received",
                        serde_json::json!({
                            "burst_id": burst_id,
                            "num_frames": num_frames,
                            "width": width,
                            "height": height,
                            "payload_bytes": payload_bytes,
                            "crc_ok": crc_ok,
                        }),
                    );
                }
                DeviceEvent::Error(msg) => {
                    let _ = app.emit("device-error", msg);
                }
            }
        }
    });

    Ok(info)
}

/// Gracefully disconnect the active Loupe device session (`CMD_BYE`).
#[tauri::command]
async fn disconnect_device(state: State<'_, DeviceManager>) -> Result<(), String> {
    if let Some(session) = state.session.lock().await.take() {
        session.disconnect().await;
    }
    Ok(())
}

/// Push updated preview/illumination/exposure settings to the connected Loupe.
#[tauri::command]
async fn set_device_config(
    config: DeviceConfig,
    state: State<'_, DeviceManager>,
) -> Result<DeviceConfig, String> {
    let guard = state.session.lock().await;
    let session = guard
        .as_ref()
        .ok_or_else(|| "no Loupe device connected".to_string())?;
    session.set_config(config).await
}

/// Trigger a 12-frame RAW10 burst capture and persist the `LPB1` burst dump locally.
#[tauri::command]
async fn trigger_burst_capture(
    require_skin_seal: bool,
    out_dir: Option<String>,
    state: State<'_, DeviceManager>,
) -> Result<BurstCaptureSummary, String> {
    let dump = {
        let guard = state.session.lock().await;
        let session = guard
            .as_ref()
            .ok_or_else(|| "no Loupe device connected".to_string())?;
        session.capture_burst(require_skin_seal).await?
    };

    let dir = match out_dir {
        Some(d) if !d.trim().is_empty() => PathBuf::from(d),
        _ => default_captures_dir(),
    };
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let filename = format!(
        "burst_{:04}_{}x{}x{}_raw{}.bin",
        dump.header.burst_id,
        dump.header.num_frames,
        dump.header.width,
        dump.header.height,
        dump.header.bpp_code
    );
    let path = dir.join(filename);
    let mut bytes = Vec::with_capacity(32 + dump.payload.len());
    bytes.extend_from_slice(&dump.header.encode());
    bytes.extend_from_slice(&dump.payload);
    fs::write(&path, bytes).map_err(|e| e.to_string())?;

    Ok(BurstCaptureSummary {
        burst_id: dump.header.burst_id,
        num_frames: dump.header.num_frames,
        width: dump.header.width,
        height: dump.header.height,
        payload_bytes: dump.payload.len(),
        crc_ok: dump.crc_ok,
        saved_path: path.to_string_lossy().to_string(),
    })
}

/// Discover server capabilities from any Loupe Cloud or self-hosted `loupe-server` URL.
#[tauri::command]
async fn discover_server(server_url: String) -> Result<ServerCapabilities, String> {
    let client = LoupeServerClient::new(&server_url).map_err(|e| e.to_string())?;
    client
        .discover_capabilities()
        .await
        .map_err(|e| e.to_string())
}

/// Verify a `.loupe` archive completely offline using Ed25519 Factory CA + ECDSA P-256 + SHA-256.
#[tauri::command]
fn verify_loupe_archive(
    path: String,
    ca_pubkey_hex: Option<String>,
) -> Result<VerificationReport, String> {
    let ca_pubkey = parse_ca_pubkey(ca_pubkey_hex.as_deref())?;
    let archive = LoupeArchive::from_file(&path).map_err(|e| e.to_string())?;
    archive
        .verify_offline(&ca_pubkey)
        .map_err(|e| e.to_string())
}

/// Scan a local directory for `.loupe` archives and inspect/verify each one offline.
#[tauri::command]
fn list_local_captures(
    directory: Option<String>,
    ca_pubkey_hex: Option<String>,
) -> Result<Vec<LocalCaptureEntry>, String> {
    let ca_pubkey = parse_ca_pubkey(ca_pubkey_hex.as_deref())?;
    let dir = match directory {
        Some(d) if !d.trim().is_empty() => PathBuf::from(d),
        _ => default_captures_dir(),
    };

    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    let read_dir = fs::read_dir(&dir).map_err(|e| e.to_string())?;

    for item in read_dir {
        let entry = match item {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("loupe") {
            continue;
        }
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown.loupe")
            .to_string();
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);

        match LoupeArchive::from_file(&path) {
            Ok(archive) => match archive.verify_offline(&ca_pubkey) {
                Ok(report) => entries.push(LocalCaptureEntry {
                    filename,
                    path: path.to_string_lossy().to_string(),
                    size_bytes,
                    device_serial: Some(report.device_serial),
                    capture_counter: Some(report.capture_counter),
                    captured_at_utc: Some(report.captured_at_utc),
                    frame_count: Some(report.frame_count),
                    verified: true,
                    verification_error: None,
                }),
                Err(err) => entries.push(LocalCaptureEntry {
                    filename,
                    path: path.to_string_lossy().to_string(),
                    size_bytes,
                    device_serial: Some(archive.manifest.device_serial),
                    capture_counter: Some(archive.manifest.capture_counter),
                    captured_at_utc: Some(archive.manifest.captured_at_utc),
                    frame_count: Some(archive.manifest.frames.len()),
                    verified: false,
                    verification_error: Some(err.to_string()),
                }),
            },
            Err(err) => entries.push(LocalCaptureEntry {
                filename,
                path: path.to_string_lossy().to_string(),
                size_bytes,
                device_serial: None,
                capture_counter: None,
                captured_at_utc: None,
                frame_count: None,
                verified: false,
                verification_error: Some(err.to_string()),
            }),
        }
    }

    entries.sort_by(|a, b| b.captured_at_utc.cmp(&a.captured_at_utc));
    Ok(entries)
}

fn parse_ca_pubkey(ca_pubkey_hex: Option<&str>) -> Result<[u8; 32], String> {
    match ca_pubkey_hex {
        Some(raw) if !raw.trim().is_empty() => {
            let bytes =
                hex::decode(raw.trim()).map_err(|e| format!("invalid CA pubkey hex: {e}"))?;
            let arr: [u8; 32] = bytes
                .try_into()
                .map_err(|_| "Factory CA Ed25519 public key must be exactly 32 bytes".to_string())?;
            Ok(arr)
        }
        _ => Ok(DEFAULT_FACTORY_CA_PUBKEY),
    }
}

fn default_captures_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join("Loupe").join("captures")
    } else {
        PathBuf::from("./captures")
    }
}

/// Decode a single preview JPEG in Rust (with Strategy B RGB-IR demosaic when `is_raw_cfa` is `true`),
/// returning a binary `LPFR` packet containing `RGBA8` pixels.
#[tauri::command]
async fn demosaic_preview_jpeg(
    jpeg_bytes: Vec<u8>,
    is_raw_cfa: bool,
    ir_subtract_weight: Option<f32>,
) -> Result<Response, String> {
    let mut cfg = DemosaicConfig {
        output_layout: PixelLayout::Rgba8,
        ..DemosaicConfig::strategy_b_preview()
    };
    if let Some(w) = ir_subtract_weight {
        cfg.ir_subtract_weight = w;
    }

    let pkt = tokio::task::spawn_blocking(move || {
        let ctx = DemosaicContext::new(cfg);
        let img = ctx
            .decode_preview_jpeg(&jpeg_bytes, is_raw_cfa)
            .map_err(|e| e.to_string())?;
        let flags = if is_raw_cfa {
            loupe_client_core::PKT_FLAG_RAW_CFA
        } else {
            0
        };
        Ok::<Vec<u8>, String>(encode_lpfr_packet(
            0,
            flags,
            LPFR_ENCODING_RGBA8,
            img.width as u16,
            img.height as u16,
            &img.data,
        ))
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(Response::new(pkt))
}

/// Persisted non-secret cloud session state (never stores passwords).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudSessionState {
    pub server_url: String,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub user: Option<UserSummary>,
}

impl Default for CloudSessionState {
    fn default() -> Self {
        Self {
            server_url: DEFAULT_SERVER_URL.to_string(),
            access_token: None,
            refresh_token: None,
            user: None,
        }
    }
}

/// Public snapshot returned to the WebView (omits raw bearer tokens from unnecessary exposure).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudSessionView {
    pub server_url: String,
    pub authenticated: bool,
    pub user: Option<UserSummary>,
}

pub struct CloudSessionManager {
    state: Mutex<CloudSessionState>,
    session_path: PathBuf,
}

impl Default for CloudSessionManager {
    fn default() -> Self {
        let session_path = default_session_path();
        let state = fs::read_to_string(&session_path)
            .ok()
            .and_then(|s| serde_json::from_str::<CloudSessionState>(&s).ok())
            .unwrap_or_default();
        Self {
            state: Mutex::new(state),
            session_path,
        }
    }
}

impl CloudSessionManager {
    fn persist(&self, snapshot: &CloudSessionState) {
        if let Some(parent) = self.session_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(snapshot) {
            let _ = fs::write(&self.session_path, json);
        }
    }

    async fn authed_client(&self) -> Result<LoupeServerClient, String> {
        let guard = self.state.lock().await;
        let token = guard
            .access_token
            .as_deref()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| "not signed in to a Loupe server".to_string())?;
        LoupeServerClient::new(&guard.server_url)
            .map(|c| c.with_auth_token(token))
            .map_err(|e| e.to_string())
    }
}

fn default_session_path() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".loupe").join("session.json")
    } else {
        PathBuf::from("./loupe-session.json")
    }
}

fn session_view(st: &CloudSessionState) -> CloudSessionView {
    CloudSessionView {
        server_url: st.server_url.clone(),
        authenticated: st.access_token.as_deref().is_some_and(|t| !t.is_empty()),
        user: st.user.clone(),
    }
}

#[tauri::command]
async fn get_cloud_session(
    cloud: State<'_, CloudSessionManager>,
) -> Result<CloudSessionView, String> {
    let guard = cloud.state.lock().await;
    Ok(session_view(&guard))
}

#[tauri::command]
async fn auth_register(
    server_url: String,
    email: String,
    password: String,
    display_name: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<CloudSessionView, String> {
    let mut client = LoupeServerClient::new(&server_url).map_err(|e| e.to_string())?;
    let tokens = client
        .register(
            email.trim(),
            &password,
            display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        )
        .await
        .map_err(|e| e.to_string())?;
    let user = match tokens.user {
        Some(u) => Some(u),
        None => client.get_me().await.ok(),
    };
    let mut guard = cloud.state.lock().await;
    guard.server_url = server_url.trim().trim_end_matches('/').to_string();
    guard.access_token = Some(tokens.access_token);
    guard.refresh_token = tokens.refresh_token;
    guard.user = user;
    cloud.persist(&guard);
    Ok(session_view(&guard))
}

#[tauri::command]
async fn auth_login(
    server_url: String,
    email: String,
    password: String,
    cloud: State<'_, CloudSessionManager>,
) -> Result<CloudSessionView, String> {
    let mut client = LoupeServerClient::new(&server_url).map_err(|e| e.to_string())?;
    let tokens = client
        .login(email.trim(), &password)
        .await
        .map_err(|e| e.to_string())?;
    let user = match tokens.user {
        Some(u) => Some(u),
        None => client.get_me().await.ok(),
    };
    let mut guard = cloud.state.lock().await;
    guard.server_url = server_url.trim().trim_end_matches('/').to_string();
    guard.access_token = Some(tokens.access_token);
    guard.refresh_token = tokens.refresh_token;
    guard.user = user;
    cloud.persist(&guard);
    Ok(session_view(&guard))
}

#[tauri::command]
async fn auth_logout(cloud: State<'_, CloudSessionManager>) -> Result<CloudSessionView, String> {
    let mut guard = cloud.state.lock().await;
    guard.access_token = None;
    guard.refresh_token = None;
    guard.user = None;
    cloud.persist(&guard);
    Ok(session_view(&guard))
}

#[tauri::command]
async fn auth_me(cloud: State<'_, CloudSessionManager>) -> Result<UserSummary, String> {
    let client = cloud.authed_client().await?;
    let user = client.get_me().await.map_err(|e| e.to_string())?;
    let mut guard = cloud.state.lock().await;
    guard.user = Some(user.clone());
    cloud.persist(&guard);
    Ok(user)
}

#[tauri::command]
async fn list_cloud_devices(
    cloud: State<'_, CloudSessionManager>,
) -> Result<Vec<DeviceSummary>, String> {
    let client = cloud.authed_client().await?;
    client.list_devices().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn unlink_cloud_device(
    device_id: String,
    password: String,
    cloud: State<'_, CloudSessionManager>,
) -> Result<DeviceSummary, String> {
    let client = cloud.authed_client().await?;
    client
        .unlink_device(device_id.trim(), &password)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_body_sites(
    cloud: State<'_, CloudSessionManager>,
) -> Result<Vec<BodySiteSummary>, String> {
    let client = cloud.authed_client().await?;
    client.list_body_sites().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn create_body_site(
    label: String,
    notes: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<BodySiteSummary, String> {
    let client = cloud.authed_client().await?;
    client
        .create_body_site(
            label.trim(),
            notes.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn upload_capture_file(
    path: String,
    body_site_id: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<CaptureUploadResponse, String> {
    let client = cloud.authed_client().await?;
    let p = PathBuf::from(path.trim());
    let filename = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("capture.loupe")
        .to_string();
    let bytes = fs::read(&p).map_err(|e| format!("failed to read {}: {e}", p.display()))?;
    client
        .upload_capture(&filename, bytes, body_site_id.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_cloud_captures(
    body_site_id: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<Vec<CaptureSummary>, String> {
    let client = cloud.authed_client().await?;
    client
        .list_captures_filtered(body_site_id.as_deref(), None)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_capture_results(
    capture_id: String,
    cloud: State<'_, CloudSessionManager>,
) -> Result<CaptureResultsResponse, String> {
    let client = cloud.authed_client().await?;
    client
        .get_capture_results(capture_id.trim())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_result_artifact(
    capture_id: String,
    result_id: String,
    artifact_name: String,
    cloud: State<'_, CloudSessionManager>,
) -> Result<Response, String> {
    let client = cloud.authed_client().await?;
    let bytes = client
        .get_result_artifact(capture_id.trim(), result_id.trim(), artifact_name.trim())
        .await
        .map_err(|e| e.to_string())?;
    Ok(Response::new(bytes))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(DeviceManager::default())
        .manage(CloudSessionManager::default())
        .invoke_handler(tauri::generate_handler![
            connect_device,
            disconnect_device,
            set_device_config,
            trigger_burst_capture,
            demosaic_preview_jpeg,
            discover_server,
            verify_loupe_archive,
            list_local_captures,
            get_cloud_session,
            auth_register,
            auth_login,
            auth_logout,
            auth_me,
            list_cloud_devices,
            unlink_cloud_device,
            list_body_sites,
            create_body_site,
            upload_capture_file,
            list_cloud_captures,
            get_capture_results,
            get_result_artifact
        ])
        .run(tauri::generate_context!())
        .expect("error while running Loupe Tauri application");
}
