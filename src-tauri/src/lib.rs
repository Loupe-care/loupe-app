use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use loupe_client_core::analysis::{
    analyze_local_capture as core_analyze_local, compare_captures_longitudinal,
    render_capture_frame_previews, CosmeticScores, MetricDelta,
};
use loupe_client_core::vision::{AlignmentEstimate, GuidanceTracker, ReferenceFingerprint};
use loupe_client_core::{
    current_utc_rfc3339, finalize_hardware_signed_archive, now_unix_secs, prepare_burst_manifest,
    AiFeedbackRequest, AiFeedbackResponse, BodySiteSummary, BurstDump, BurstHeader,
    CaptureResultsResponse, CaptureSummary, CaptureUploadResponse, DemosaicConfig, DemosaicContext,
    DevSigningBundle, DeviceCert, DeviceClaimRequest, DeviceConfig, DeviceEvent, DeviceSession,
    DeviceSummary, GammaMode, LoupeArchive, LoupeError, LoupeServerClient, PixelLayout,
    PreviewFrame, QueuedUpload, RspHelloAck, ServerCapabilities, Telemetry, UploadQueue,
    UserSummary, VerificationReport, DEFAULT_FACTORY_CA_PUBKEY, DEFAULT_SERVER_URL,
    DEFAULT_WIFI_ADDR, DEV_LOCAL_CA_KEY_ID, PROV_STATUS_OK,
};
use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{mpsc, Mutex};

const LPFR_MAGIC: &[u8; 4] = b"LPFR";
const LPFR_HEADER_LEN: usize = 12;
const LPFR_ENCODING_JPEG: u8 = 0;
const LPFR_ENCODING_RGBA8: u8 = 1;
const LPFR_ENCODING_RAW8: u8 = 2;
const LPFR_ENCODING_H264: u8 = 3;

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

fn parse_gamma_mode(mode: &str) -> Result<GammaMode, String> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "sqrt" => Ok(GammaMode::Sqrt),
        "srgb" => Ok(GammaMode::Srgb),
        "linear" => Ok(GammaMode::Linear),
        other => Err(format!("unsupported gamma mode: {other}")),
    }
}

fn default_live_demosaic_config() -> DemosaicConfig {
    DemosaicConfig {
        output_layout: PixelLayout::Rgba8,
        ..DemosaicConfig::strategy_b_preview()
    }
}

/// Managed handle to the active USB-C or Wi-Fi SoftAP `DeviceSession`.
pub struct DeviceManager {
    session: Arc<Mutex<Option<DeviceSession>>>,
    preview_task: Arc<Mutex<Option<tauri::async_runtime::JoinHandle<()>>>>,
    event_task: Arc<Mutex<Option<tauri::async_runtime::JoinHandle<()>>>>,
    demosaic_in_rust: Arc<AtomicBool>,
    demosaic_config: Arc<std::sync::RwLock<DemosaicConfig>>,
    demosaic_ctx: Arc<std::sync::RwLock<Arc<DemosaicContext>>>,
}

impl Default for DeviceManager {
    fn default() -> Self {
        let cfg = default_live_demosaic_config();
        let ctx = Arc::new(DemosaicContext::new(cfg));
        Self {
            session: Arc::new(Mutex::new(None)),
            preview_task: Arc::new(Mutex::new(None)),
            event_task: Arc::new(Mutex::new(None)),
            demosaic_in_rust: Arc::new(AtomicBool::new(false)),
            demosaic_config: Arc::new(std::sync::RwLock::new(cfg)),
            demosaic_ctx: Arc::new(std::sync::RwLock::new(ctx)),
        }
    }
}

impl DeviceManager {
    fn apply_demosaic_options(
        &self,
        demosaic_in_rust: Option<bool>,
        gamma_mode: Option<&str>,
        ir_subtract_weight: Option<f32>,
    ) -> Result<(), String> {
        if let Some(in_rust) = demosaic_in_rust {
            self.demosaic_in_rust.store(in_rust, Ordering::Relaxed);
        }

        let parsed_gamma = match gamma_mode {
            Some(mode) => Some(parse_gamma_mode(mode)?),
            None => None,
        };

        if parsed_gamma.is_some() || ir_subtract_weight.is_some() {
            let updated_cfg = {
                let mut cfg = self
                    .demosaic_config
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(gamma) = parsed_gamma {
                    cfg.gamma = gamma;
                }
                if let Some(weight) = ir_subtract_weight {
                    cfg.ir_subtract_weight = if weight.is_finite() {
                        weight.clamp(0.0, 1.0)
                    } else {
                        return Err("ir_subtract_weight must be finite".to_string());
                    };
                }
                *cfg
            };
            let new_ctx = Arc::new(DemosaicContext::new(updated_cfg));
            let mut ctx_guard = self
                .demosaic_ctx
                .write()
                .unwrap_or_else(|e| e.into_inner());
            *ctx_guard = new_ctx;
        }
        Ok(())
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

/// Serialized summary of an offline 12-frame cosmetic skin analysis.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalAnalysisSummary {
    pub analysis_id: String,
    pub source_path: String,
    pub width: usize,
    pub height: usize,
    pub frame_count: usize,
    pub metrics: BTreeMap<String, f64>,
    pub flags: BTreeMap<String, bool>,
    pub scores: CosmeticScores,
    pub map_names: Vec<String>,
    pub elapsed_ms: f64,
}

/// Serialized summary of an SE(2)-aligned longitudinal comparison.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LongitudinalComparisonView {
    pub comparison_id: String,
    pub alignment: AlignmentEstimate,
    pub width: usize,
    pub height: usize,
    pub deltas: Vec<MetricDelta>,
}

/// Serialized summary of a single frame inside a local burst preview gallery.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureFramePreviewInfo {
    pub index: usize,
    pub name: String,
    pub width: usize,
    pub height: usize,
}

/// Serialized summary returned by `inspect_local_capture_frames`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureFrameGallerySummary {
    pub gallery_id: String,
    pub source_path: String,
    pub width: usize,
    pub height: usize,
    pub frames: Vec<CaptureFramePreviewInfo>,
    pub elapsed_ms: f64,
}

/// Managed cache of PNG maps generated by offline analysis and longitudinal comparison.
pub struct LocalAnalysisManager {
    next_id: AtomicU64,
    maps: Mutex<HashMap<String, BTreeMap<String, Vec<u8>>>>,
}

impl Default for LocalAnalysisManager {
    fn default() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            maps: Mutex::new(HashMap::new()),
        }
    }
}

#[tauri::command]
async fn analyze_local_capture(
    path: String,
    analysis_mgr: State<'_, LocalAnalysisManager>,
) -> Result<LocalAnalysisSummary, String> {
    let p = path.trim().to_string();
    let p_clone = p.clone();
    let report = tokio::task::spawn_blocking(move || core_analyze_local(&p_clone))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;

    let id = format!("local-{}", analysis_mgr.next_id.fetch_add(1, Ordering::Relaxed));
    let map_names: Vec<String> = report.maps.keys().cloned().collect();
    analysis_mgr.maps.lock().await.insert(id.clone(), report.maps);

    Ok(LocalAnalysisSummary {
        analysis_id: id,
        source_path: p,
        width: report.width,
        height: report.height,
        frame_count: report.frame_count,
        metrics: report.metrics,
        flags: report.flags,
        scores: report.scores,
        map_names,
        elapsed_ms: report.elapsed_ms,
    })
}

#[tauri::command]
async fn inspect_local_capture_frames(
    path: String,
    mgr: State<'_, LocalAnalysisManager>,
) -> Result<CaptureFrameGallerySummary, String> {
    let source = path.trim().to_string();
    let src_clone = source.clone();
    let gallery = tokio::task::spawn_blocking(move || render_capture_frame_previews(&src_clone))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;

    let id = format!("gal_{}", mgr.next_id.fetch_add(1, Ordering::Relaxed));
    let mut frames_meta = Vec::with_capacity(gallery.frames.len());
    let mut map_cache = BTreeMap::new();
    for f in gallery.frames {
        frames_meta.push(CaptureFramePreviewInfo {
            index: f.index,
            name: f.name.clone(),
            width: f.width,
            height: f.height,
        });
        map_cache.insert(f.name, f.png_bytes);
    }
    mgr.maps.lock().await.insert(id.clone(), map_cache);

    Ok(CaptureFrameGallerySummary {
        gallery_id: id,
        source_path: source,
        width: gallery.width,
        height: gallery.height,
        frames: frames_meta,
        elapsed_ms: gallery.elapsed_ms,
    })
}

#[tauri::command]
async fn get_local_analysis_map(
    analysis_id: String,
    map_name: String,
    analysis_mgr: State<'_, LocalAnalysisManager>,
) -> Result<Response, String> {
    let guard = analysis_mgr.maps.lock().await;
    let map = guard
        .get(&analysis_id)
        .and_then(|m| m.get(&map_name))
        .ok_or_else(|| format!("analysis map {analysis_id}/{map_name} not found"))?;
    Ok(Response::new(map.clone()))
}

#[tauri::command]
async fn compare_local_captures(
    baseline_path: String,
    followup_path: String,
    analysis_mgr: State<'_, LocalAnalysisManager>,
) -> Result<LongitudinalComparisonView, String> {
    let bp = baseline_path.trim().to_string();
    let fp = followup_path.trim().to_string();
    let cmp = tokio::task::spawn_blocking(move || {
        let r1 = core_analyze_local(&bp)?;
        let r2 = core_analyze_local(&fp)?;
        compare_captures_longitudinal(&r1, &r2)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    let id = format!("cmp-{}", analysis_mgr.next_id.fetch_add(1, Ordering::Relaxed));
    let mut entry = BTreeMap::new();
    entry.insert("baseline_xpol".to_string(), cmp.baseline_png);
    entry.insert("followup_aligned_xpol".to_string(), cmp.followup_aligned_png);
    analysis_mgr.maps.lock().await.insert(id.clone(), entry);

    Ok(LongitudinalComparisonView {
        comparison_id: id,
        alignment: cmp.alignment,
        width: cmp.width,
        height: cmp.height,
        deltas: cmp.deltas,
    })
}

/// Summary of a previous scan eligible as a Guided Re-Scan reference.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuidanceScanCandidate {
    pub id: String,
    pub filename: String,
    pub path: String,
    /// `"loupe"` or `"burst"`
    pub kind: String,
    pub timestamp: Option<String>,
    pub size_bytes: u64,
}

/// Active guidance configuration snapshot returned to the WebView.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuidanceConfigState {
    pub enabled: bool,
    pub selected_paths: Vec<String>,
    pub loaded_count: usize,
    pub references: Vec<GuidanceScanCandidate>,
}

/// Managed real-time opt-in SE(2) guidance state.
pub struct GuidanceManager {
    enabled: Arc<AtomicBool>,
    tracker: Arc<Mutex<GuidanceTracker>>,
    ghost_rgba: Arc<Mutex<HashMap<String, (u16, u16, Vec<u8>)>>>,
    selected_paths: Mutex<Vec<String>>,
}

impl Default for GuidanceManager {
    fn default() -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(false)),
            tracker: Arc::new(Mutex::new(GuidanceTracker::new())),
            ghost_rgba: Arc::new(Mutex::new(HashMap::new())),
            selected_paths: Mutex::new(Vec::new()),
        }
    }
}

/// Cross-platform writable application data paths resolved via Tauri's
/// `app.path().app_data_dir()` (works on macOS, Windows, Linux, iOS, and Android).
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub captures_dir: PathBuf,
    pub dev_identity_dir: PathBuf,
    pub session_path: PathBuf,
    pub upload_queue_path: PathBuf,
    pub exports_dir: PathBuf,
}

impl AppPaths {
    pub fn from_root(root: PathBuf) -> Self {
        Self {
            captures_dir: root.join("captures"),
            dev_identity_dir: root.join("dev-identity"),
            session_path: root.join("session.json"),
            upload_queue_path: root.join("upload_queue.json"),
            exports_dir: root.join("exports"),
            data_dir: root,
        }
    }
}

fn resolve_app_data_root(app: &AppHandle) -> PathBuf {
    if let Ok(dir) = app.path().app_data_dir() {
        return dir;
    }
    if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        return PathBuf::from(home).join(".loupe");
    }
    PathBuf::from(".loupe")
}

fn resolve_captures_dir(raw: Option<&str>, default_dir: &Path) -> PathBuf {
    let trimmed = match raw {
        Some(s) if !s.trim().is_empty() => s.trim(),
        _ => return default_dir.to_path_buf(),
    };
    if trimmed == "~/Loupe/captures" || trimmed == "~\\Loupe\\captures" {
        return default_dir.to_path_buf();
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            return PathBuf::from(home).join(rest);
        }
        return default_dir.to_path_buf();
    }
    PathBuf::from(trimmed)
}

fn scan_guidance_candidates(
    directory: Option<&str>,
    default_dir: &Path,
) -> Vec<GuidanceScanCandidate> {
    let dir = resolve_captures_dir(directory, default_dir);
    if !dir.exists() {
        return Vec::new();
    }
    let mut items: Vec<(std::time::SystemTime, GuidanceScanCandidate)> = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let kind = if ext == "loupe" {
                "loupe"
            } else if ext == "bin" && fname.starts_with("burst_") {
                "burst"
            } else {
                continue;
            };
            let meta = entry.metadata().ok();
            let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let mtime = meta
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            let timestamp = if kind == "loupe" {
                LoupeArchive::from_file(&path)
                    .ok()
                    .map(|a| a.manifest.captured_at_utc)
            } else {
                None
            };
            let path_str = path.to_string_lossy().to_string();
            items.push((
                mtime,
                GuidanceScanCandidate {
                    id: path_str.clone(),
                    filename: fname,
                    path: path_str,
                    kind: kind.to_string(),
                    timestamp,
                    size_bytes,
                },
            ));
        }
    }
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.into_iter().map(|(_, c)| c).collect()
}

fn load_reference_fingerprint(path: &str) -> Result<ReferenceFingerprint, String> {
    let p = PathBuf::from(path);
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
    if ext == "loupe" {
        ReferenceFingerprint::from_loupe_archive(&p).map_err(|e| e.to_string())
    } else {
        ReferenceFingerprint::from_burst_file(&p).map_err(|e| e.to_string())
    }
}

#[tauri::command]
fn list_guidance_candidates(
    directory: Option<String>,
    paths: State<'_, AppPaths>,
) -> Vec<GuidanceScanCandidate> {
    scan_guidance_candidates(directory.as_deref(), &paths.captures_dir)
}

#[tauri::command]
async fn set_guidance_config(
    enabled: bool,
    reference_paths: Vec<String>,
    directory: Option<String>,
    guidance: State<'_, GuidanceManager>,
    paths: State<'_, AppPaths>,
) -> Result<GuidanceConfigState, String> {
    let candidates = scan_guidance_candidates(directory.as_deref(), &paths.captures_dir);
    if !enabled {
        guidance.enabled.store(false, Ordering::SeqCst);
        *guidance.selected_paths.lock().await = Vec::new();
        guidance.tracker.lock().await.set_references(Vec::new());
        guidance.ghost_rgba.lock().await.clear();
        return Ok(GuidanceConfigState {
            enabled: false,
            selected_paths: Vec::new(),
            loaded_count: 0,
            references: Vec::new(),
        });
    }

    // Default to the newest scan when user enables guidance without explicitly picking one
    let paths: Vec<String> = if reference_paths.is_empty() {
        candidates.first().map(|c| vec![c.path.clone()]).unwrap_or_default()
    } else {
        reference_paths
    };

    let load_paths = paths.clone();
    let loaded = tokio::task::spawn_blocking(move || {
        let mut fps = Vec::new();
        for p in &load_paths {
            if let Ok(fp) = load_reference_fingerprint(p) {
                fps.push(fp);
            }
        }
        fps
    })
    .await
    .map_err(|e| e.to_string())?;

    let mut ghosts = HashMap::new();
    let mut loaded_refs = Vec::new();
    for fp in &loaded {
        ghosts.insert(
            fp.scan_id.clone(),
            (fp.width as u16, fp.height as u16, fp.preview_rgba.clone()),
        );
        if let Some(c) = candidates.iter().find(|c| c.path == fp.scan_id) {
            loaded_refs.push(c.clone());
        } else {
            loaded_refs.push(GuidanceScanCandidate {
                id: fp.scan_id.clone(),
                filename: fp.label.clone(),
                path: fp.scan_id.clone(),
                kind: "loupe".to_string(),
                timestamp: fp.captured_at_utc.clone(),
                size_bytes: 0,
            });
        }
    }

    let loaded_count = loaded.len();
    guidance.tracker.lock().await.set_references(loaded);
    *guidance.ghost_rgba.lock().await = ghosts;
    *guidance.selected_paths.lock().await = paths.clone();
    guidance.enabled.store(loaded_count > 0, Ordering::SeqCst);

    Ok(GuidanceConfigState {
        enabled: loaded_count > 0,
        selected_paths: paths,
        loaded_count,
        references: loaded_refs,
    })
}

#[tauri::command]
async fn get_guidance_ghost_preview(
    scan_id: String,
    guidance: State<'_, GuidanceManager>,
) -> Result<Response, String> {
    let map = guidance.ghost_rgba.lock().await;
    let (w, h, rgba) = map
        .get(&scan_id)
        .ok_or_else(|| format!("ghost preview not loaded for {scan_id}"))?;
    Ok(Response::new(encode_lpfr_packet(
        0,
        0,
        LPFR_ENCODING_RGBA8,
        *w,
        *h,
        rgba,
    )))
}

#[tauri::command]
async fn evaluate_guidance_rgba(
    rgba_bytes: Vec<u8>,
    width: u16,
    height: u16,
    guidance: State<'_, GuidanceManager>,
) -> Result<Option<AlignmentEstimate>, String> {
    if !guidance.enabled.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let tracker = Arc::clone(&guidance.tracker);
    let mut guard = tracker.lock().await;
    Ok(guard.update_rgba(&rgba_bytes, width as usize, height as usize))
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
    gamma_mode: Option<String>,
    ir_subtract_weight: Option<f32>,
    preview_channel: Channel<Response>,
    app: AppHandle,
    state: State<'_, DeviceManager>,
    guidance: State<'_, GuidanceManager>,
) -> Result<RspHelloAck, String> {
    state.apply_demosaic_options(
        demosaic_in_rust,
        gamma_mode.as_deref(),
        ir_subtract_weight,
    )?;

    // Close any previous session and forwarding tasks cleanly
    if let Some(h) = state.preview_task.lock().await.take() {
        h.abort();
    }
    if let Some(h) = state.event_task.lock().await.take() {
        h.abort();
    }
    if let Some(prev) = state.session.lock().await.take() {
        let _ = tokio::time::timeout(Duration::from_millis(500), prev.disconnect()).await;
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

    let demosaic_in_rust_flag = Arc::clone(&state.demosaic_in_rust);
    let demosaic_ctx_lock = Arc::clone(&state.demosaic_ctx);
    let guidance_demosaic_ctx = Arc::new(DemosaicContext::new(default_live_demosaic_config()));

    let guide_enabled = Arc::clone(&guidance.enabled);
    let guide_tracker = Arc::clone(&guidance.tracker);
    let guide_app = app.clone();
    let guide_busy = Arc::new(AtomicBool::new(false));
    let mut last_guide_at = Instant::now() - Duration::from_secs(1);

    // Forward preview frames as binary LPFR packets over Tauri Channel,
    // paced to <= 30 fps so 83 fps USB-C frames never flood WebView's IPC fetch queue.
    let mut last_ipc_sent = Instant::now() - Duration::from_secs(1);
    let preview_handle = tauri::async_runtime::spawn(async move {
        while let Some(frame) = preview_rx.recv().await {
            // Optional throttled (~10 Hz) non-blocking guidance matching — never stalls preview
            if guide_enabled.load(Ordering::Relaxed)
                && last_guide_at.elapsed() >= Duration::from_millis(100)
                && !guide_busy.swap(true, Ordering::AcqRel)
            {
                last_guide_at = Instant::now();
                let ctx = Arc::clone(&guidance_demosaic_ctx);
                let trk = Arc::clone(&guide_tracker);
                let busy = Arc::clone(&guide_busy);
                let emit_app = guide_app.clone();
                let gframe = frame.clone();
                tokio::spawn(async move {
                    let est = tokio::task::spawn_blocking(move || ctx.decode_preview_frame(&gframe))
                        .await
                        .ok()
                        .and_then(|r| r.ok());
                    if let Some(img) = est {
                        let mut guard = trk.lock().await;
                        if let Some(al) = guard.update_rgba(&img.data, img.width, img.height) {
                            let _ = emit_app.emit("guidance-update", al);
                        }
                    }
                    busy.store(false, Ordering::Release);
                });
            }

            // Pace IPC delivery up to 60 fps (~16 ms) so WebGL2 stays fluid without backing up WebKit.
            let min_interval = Duration::from_millis(16);
            if last_ipc_sent.elapsed() < min_interval {
                continue;
            }
            last_ipc_sent = Instant::now();

            let cpu_demosaic = demosaic_in_rust_flag.load(Ordering::Relaxed);
            let pkt = if cpu_demosaic && frame.is_raw_cfa() {
                let ctx = {
                    let guard = demosaic_ctx_lock
                        .read()
                        .unwrap_or_else(|e| e.into_inner());
                    Arc::clone(&*guard)
                };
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
            } else if frame.is_h264() {
                encode_lpfr_packet(
                    frame.seq,
                    frame.flags,
                    LPFR_ENCODING_H264,
                    560,
                    672,
                    &frame.jpeg,
                )
            } else if frame.is_raw8_lossless() {
                match loupe_client_core::demosaic::decode_lossless_raw8(&frame.jpeg) {
                    Ok((w, h, raw)) => encode_lpfr_packet(
                        frame.seq,
                        frame.flags | loupe_client_core::device::PKT_FLAG_RAW8_UNCOMP,
                        LPFR_ENCODING_RAW8,
                        w as u16,
                        h as u16,
                        &raw,
                    ),
                    Err(e) => {
                        eprintln!("[loupe-app] Lossless RAW8 decode error: {e}");
                        continue;
                    }
                }
            } else if frame.is_raw8_uncompressed() {
                encode_lpfr_packet(
                    frame.seq,
                    frame.flags,
                    LPFR_ENCODING_RAW8,
                    1120,
                    1360,
                    &frame.jpeg,
                )
            } else {
                encode_lpfr_packet(frame.seq, frame.flags, LPFR_ENCODING_JPEG, 0, 0, &frame.jpeg)
            };

            if preview_channel.send(Response::new(pkt)).is_err() {
                break;
            }
        }
    });
    *state.preview_task.lock().await = Some(preview_handle);

    // Forward state, telemetry, and burst events to the frontend
    let event_handle = tauri::async_runtime::spawn(async move {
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
    *state.event_task.lock().await = Some(event_handle);

    Ok(info)
}

/// Gracefully disconnect the active Loupe device session (`CMD_BYE`).
#[tauri::command]
async fn disconnect_device(state: State<'_, DeviceManager>) -> Result<(), String> {
    if let Some(h) = state.preview_task.lock().await.take() {
        h.abort();
    }
    if let Some(h) = state.event_task.lock().await.take() {
        h.abort();
    }
    if let Some(session) = state.session.lock().await.take() {
        let _ = tokio::time::timeout(Duration::from_millis(500), session.disconnect()).await;
    }
    Ok(())
}

/// Update live Strategy B RGB-IR demosaic engine, gamma curve, or IR subtraction weight.
#[tauri::command]
fn set_demosaic_options(
    demosaic_in_rust: Option<bool>,
    gamma_mode: Option<String>,
    ir_subtract_weight: Option<f32>,
    state: State<'_, DeviceManager>,
) -> Result<(), String> {
    state.apply_demosaic_options(demosaic_in_rust, gamma_mode.as_deref(), ir_subtract_weight)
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
    paths: State<'_, AppPaths>,
) -> Result<BurstCaptureSummary, String> {
    let dump = {
        let guard = state.session.lock().await;
        let session = guard
            .as_ref()
            .ok_or_else(|| "no Loupe device connected".to_string())?;
        session.capture_burst(require_skin_seal).await?
    };

    let dir = resolve_captures_dir(out_dir.as_deref(), &paths.captures_dir);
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

/// Summary returned after packaging a local `LPB1` burst into a signed `.loupe` archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackagedArchiveSummary {
    pub archive_path: String,
    pub filename: String,
    pub size_bytes: u64,
    pub device_serial: String,
    pub capture_counter: u64,
    pub frame_count: usize,
    pub ca_key_id: String,
    pub ca_pubkey_hex: String,
    pub ca_pubkey_b64: String,
    pub verified: bool,
    /// `"hardware_production"` for MCU hardware-signed archives, or `"dev_local_fallback"` for DK/bench mode.
    pub signing_mode: String,
    pub is_dev_signed: bool,
}

fn load_dev_ca_pubkey_if_present(dev_identity_dir: &Path) -> Option<[u8; 32]> {
    let raw = fs::read_to_string(dev_identity_dir.join("dev_ca.pub")).ok()?;
    let bytes = hex::decode(raw.trim()).ok()?;
    bytes.try_into().ok()
}

/// Package an `LPB1` burst file into a signed, zstd-compressed `.loupe` archive.
///
/// Production devices ALWAYS sign on-device via `CMD_PROVISION_STATUS` + `CMD_CAPTURE_SIGN`,
/// embedding the real Factory-CA-signed `device_cert.json` and raw 64B P1363 `capture.sig`
/// verified against `DEFAULT_FACTORY_CA_PUBKEY`.
///
/// `DevSigningBundle` (`ca_key_id = "loupe-dev-local-ca"`) is strictly gated behind
/// `allow_dev_signing = Some(true)` and ONLY permitted when no provisioned production device
/// is connected (e.g. STM32N6570-DK / unprovisioned bench unit).
#[tauri::command]
async fn package_burst_to_loupe(
    burst_path: String,
    out_dir: Option<String>,
    allow_dev_signing: Option<bool>,
    device_mgr: State<'_, DeviceManager>,
    paths: State<'_, AppPaths>,
) -> Result<PackagedArchiveSummary, String> {
    let bpath = PathBuf::from(burst_path.trim());
    let dir = resolve_captures_dir(out_dir.as_deref(), &paths.captures_dir);
    let dev_identity_dir = paths.dev_identity_dir.clone();
    let allow_dev = allow_dev_signing.unwrap_or(false);

    // 1. Read & decode LPB1 burst file
    let raw = fs::read(&bpath).map_err(|e| format!("failed to read {}: {e}", bpath.display()))?;
    if raw.len() < 32 {
        return Err("burst file too short".to_string());
    }
    let hdr = BurstHeader::decode(&raw[..32]).map_err(|e| e.to_string())?;
    let burst_payload = raw[32..].to_vec();

    // 2. Check whether a live Loupe device is connected and factory-provisioned
    let live_hw_attempt: Option<Result<(loupe_client_core::RspProvisionStatus, String), String>> = {
        let guard = device_mgr.session.lock().await;
        if let Some(session) = guard.as_ref() {
            let fw_ver = session.info().fw_ver.clone();
            Some(session.provision_status().await.map(|st| (st, fw_ver)))
        } else {
            None
        }
    };

    if let Some(Ok((prov_status, fw_ver))) = live_hw_attempt {
        if prov_status.is_provisioned() {
            // Production hardware-signed path (NEVER silently falls back to DevSigningBundle)
            let burst = BurstDump {
                header: hdr,
                crc_ok: true,
                payload: burst_payload,
            };
            let telemetry = Telemetry {
                temp_led_c: hdr.led_temp_c,
                temp_sensor_c: hdr.led_temp_c,
                tof_distance_mm: hdr.tof_mm,
                hydration_pf: 0.0,
                battery_mv: 4000,
            };
            let next_counter = prov_status.auth_counter.saturating_add(1);
            let captured_at = current_utc_rfc3339();
            let fw_str = if fw_ver.is_empty() { "1.0.0" } else { fw_ver.as_str() };
            let prepared = prepare_burst_manifest(
                &burst,
                &prov_status.serial,
                &prov_status.lcal_sha256_hex(),
                fw_str,
                next_counter,
                &captured_at,
                telemetry,
            )
            .map_err(|e| e.to_string())?;

            let sign_rsp = {
                let guard = device_mgr.session.lock().await;
                let session = guard
                    .as_ref()
                    .ok_or_else(|| "Loupe device disconnected before CMD_CAPTURE_SIGN".to_string())?;
                session
                    .sign_capture_manifest(hdr.burst_id, prepared.manifest_sha256)
                    .await?
            };

            if sign_rsp.status != PROV_STATUS_OK {
                return Err(format!(
                    "device CMD_CAPTURE_SIGN failed with status {}",
                    sign_rsp.status
                ));
            }
            if !sign_rsp.is_provisioned {
                return Err("device reported unprovisioned during CMD_CAPTURE_SIGN".to_string());
            }
            let device_cert: DeviceCert = serde_json::from_str(&sign_rsp.device_cert_json)
                .map_err(|e| format!("invalid device_cert.json from hardware: {e}"))?;
            if device_cert.ca_key_id == DEV_LOCAL_CA_KEY_ID {
                return Err("refusing dev-local CA certificate on provisioned production signing path".to_string());
            }

            let archive = finalize_hardware_signed_archive(
                prepared,
                device_cert,
                sign_rsp.sig_rs,
                None,
            );
            let report = archive
                .verify_offline(&DEFAULT_FACTORY_CA_PUBKEY)
                .map_err(|e| format!("hardware-signed .loupe verification failed: {e}"))?;
            let zstd_bytes = archive.to_zstd_tar_bytes(3).map_err(|e| e.to_string())?;

            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let ts = captured_at.replace([':', '-'], "");
            let filename = format!("capture_{ts}_{:06}.loupe", report.capture_counter);
            let out_path = dir.join(&filename);
            fs::write(&out_path, &zstd_bytes).map_err(|e| e.to_string())?;
            let size_bytes = zstd_bytes.len() as u64;

            return Ok(PackagedArchiveSummary {
                archive_path: out_path.to_string_lossy().to_string(),
                filename,
                size_bytes,
                device_serial: report.device_serial,
                capture_counter: report.capture_counter,
                frame_count: report.frame_count,
                ca_key_id: report.ca_key_id,
                ca_pubkey_hex: hex::encode(DEFAULT_FACTORY_CA_PUBKEY),
                ca_pubkey_b64: BASE64_STANDARD.encode(DEFAULT_FACTORY_CA_PUBKEY),
                verified: report.verified,
                signing_mode: "hardware_production".to_string(),
                is_dev_signed: false,
            });
        } else if !allow_dev {
            return Err(format!(
                "Connected device (serial='{}') is not factory-provisioned. Production .loupe packaging requires a provisioned device, or enable explicit Dev/DK mode (allow_dev_signing=true).",
                prov_status.serial
            ));
        }
    } else if !allow_dev {
        return Err(
            "No provisioned Loupe device connected for hardware signing. Connect a provisioned device or enable explicit Dev/DK mode (allow_dev_signing=true)."
                .to_string(),
        );
    }

    // 3. Explicit Dev/DK fallback path (only reachable when allow_dev_signing == true and device is unprovisioned/offline)
    tokio::task::spawn_blocking(move || {
        let mut bundle = DevSigningBundle::load_or_create(
            dev_identity_dir,
            "LOUPE-DK-DEV",
            "STM32N6570-DK",
            hdr.width as u32,
            hdr.height as u32,
        )
        .map_err(|e| e.to_string())?;
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ts = current_utc_rfc3339().replace([':', '-'], "");
        let peek_counter = hdr.burst_id;
        let filename = format!("capture_{ts}_{peek_counter:06}_dev.loupe");
        let out_path = dir.join(&filename);
        let report = bundle
            .package_burst_file(&bpath, &out_path, "0.1.0-dev")
            .map_err(|e| e.to_string())?;
        let size_bytes = fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
        Ok(PackagedArchiveSummary {
            archive_path: out_path.to_string_lossy().to_string(),
            filename,
            size_bytes,
            device_serial: report.device_serial,
            capture_counter: report.capture_counter,
            frame_count: report.frame_count,
            ca_key_id: report.ca_key_id,
            ca_pubkey_hex: bundle.ca_pubkey_hex(),
            ca_pubkey_b64: bundle.ca_pubkey_b64(),
            verified: report.verified,
            signing_mode: "dev_local_fallback".to_string(),
            is_dev_signed: true,
        })
    })
    .await
    .map_err(|e| e.to_string())?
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
    paths: State<'_, AppPaths>,
) -> Result<Vec<LocalCaptureEntry>, String> {
    let ca_pubkey = parse_ca_pubkey(ca_pubkey_hex.as_deref())?;
    let dir = resolve_captures_dir(directory.as_deref(), &paths.captures_dir);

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
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);

        if ext == "bin" && filename.starts_with("burst_") {
            let mut frame_count = Some(12usize);
            let mut burst_id = None;
            if let Ok(raw) = fs::read(&path) {
                if raw.len() >= loupe_client_core::device::protocol::BURST_HEADER_LEN {
                    if let Ok(hdr) = loupe_client_core::BurstHeader::decode(
                        &raw[..loupe_client_core::device::protocol::BURST_HEADER_LEN],
                    ) {
                        frame_count = Some(hdr.num_frames as usize);
                        burst_id = Some(hdr.burst_id as u64);
                    }
                }
            }
            let captured_at = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| format!("LPB1 burst · {} s", d.as_secs()));
            entries.push(LocalCaptureEntry {
                filename,
                path: path.to_string_lossy().to_string(),
                size_bytes,
                device_serial: Some("Raw LPB1 Burst".to_string()),
                capture_counter: burst_id,
                captured_at_utc: captured_at,
                frame_count,
                verified: false,
                verification_error: None,
            });
            continue;
        }

        if ext != "loupe" {
            continue;
        }

        match LoupeArchive::from_file(&path) {
            Ok(archive) => {
                let verify_key = if ca_pubkey_hex.as_deref().is_none_or(|s| s.trim().is_empty())
                    && archive.device_cert.ca_key_id == DEV_LOCAL_CA_KEY_ID
                {
                    load_dev_ca_pubkey_if_present(&paths.dev_identity_dir).unwrap_or(ca_pubkey)
                } else {
                    ca_pubkey
                };
                match archive.verify_offline(&verify_key) {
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
            }
            }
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
    refresh_lock: Mutex<()>,
    session_path: PathBuf,
}

impl CloudSessionManager {
    pub fn load_from_path(session_path: PathBuf) -> Self {
        let state = fs::read_to_string(&session_path)
            .ok()
            .and_then(|s| serde_json::from_str::<CloudSessionState>(&s).ok())
            .unwrap_or_default();
        Self {
            state: Mutex::new(state),
            refresh_lock: Mutex::new(()),
            session_path,
        }
    }

    fn persist(&self, snapshot: &CloudSessionState) {
        if let Some(parent) = self.session_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(snapshot) {
            let _ = fs::write(&self.session_path, json);
        }
    }

    async fn clear_session(&self) {
        let mut guard = self.state.lock().await;
        guard.access_token = None;
        guard.refresh_token = None;
        guard.user = None;
        self.persist(&guard);
    }

    async fn authed_client_with_token(&self) -> Result<(LoupeServerClient, String), String> {
        let guard = self.state.lock().await;
        let token = guard
            .access_token
            .as_deref()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| "not signed in to a Loupe server".to_string())?
            .to_string();
        let client = LoupeServerClient::new(&guard.server_url)
            .map(|c| c.with_auth_token(token.clone()))
            .map_err(|e| e.to_string())?;
        Ok((client, token))
    }

    async fn refresh_after_unauthorized(
        &self,
        failed_token: &str,
    ) -> Result<LoupeServerClient, String> {
        let _refresh_guard = self.refresh_lock.lock().await;

        let (server_url, refresh_token) = {
            let guard = self.state.lock().await;
            // If a concurrent request already refreshed and rotated the token, reuse it.
            if let Some(current_token) = guard.access_token.as_deref().filter(|t| !t.is_empty()) {
                if current_token != failed_token {
                    return LoupeServerClient::new(&guard.server_url)
                        .map(|c| c.with_auth_token(current_token))
                        .map_err(|e| e.to_string());
                }
            }
            (guard.server_url.clone(), guard.refresh_token.clone())
        };

        let Some(rt) = refresh_token.as_deref().filter(|t| !t.is_empty()) else {
            self.clear_session().await;
            return Err("Session expired; please sign in again.".to_string());
        };

        let mut client = LoupeServerClient::new(&server_url).map_err(|e| e.to_string())?;
        match client.refresh_tokens(rt).await {
            Ok(tokens) => {
                let new_access = tokens.access_token.clone();
                {
                    let mut guard = self.state.lock().await;
                    guard.access_token = Some(tokens.access_token);
                    if tokens.refresh_token.is_some() {
                        guard.refresh_token = tokens.refresh_token;
                    }
                    if let Some(user) = tokens.user {
                        guard.user = Some(user);
                    }
                    self.persist(&guard);
                }
                LoupeServerClient::new(&server_url)
                    .map(|c| c.with_auth_token(new_access))
                    .map_err(|e| e.to_string())
            }
            Err(refresh_err) => {
                self.clear_session().await;
                Err(format!(
                    "Session expired and token refresh failed ({refresh_err}); please sign in again."
                ))
            }
        }
    }

    /// Run an authenticated API call with automatic single-retry JWT refresh on `401 Unauthorized`.
    async fn run_authed<T, F, Fut>(&self, mut op: F) -> Result<T, String>
    where
        F: FnMut(LoupeServerClient) -> Fut,
        Fut: std::future::Future<Output = Result<T, LoupeError>>,
    {
        let (client, used_token) = self.authed_client_with_token().await?;
        match op(client).await {
            Ok(val) => Ok(val),
            Err(err) if err.is_unauthorized() => {
                let refreshed = self.refresh_after_unauthorized(&used_token).await?;
                op(refreshed).await.map_err(|e| e.to_string())
            }
            Err(err) => Err(err.to_string()),
        }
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
    totp_code: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<CloudSessionView, String> {
    let mut client = LoupeServerClient::new(&server_url).map_err(|e| e.to_string())?;
    let tokens = client
        .login_with_totp(email.trim(), &password, totp_code.as_deref())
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
    let user = cloud
        .run_authed(|client| async move { client.get_me().await })
        .await?;
    let mut guard = cloud.state.lock().await;
    guard.user = Some(user.clone());
    cloud.persist(&guard);
    Ok(user)
}

#[tauri::command]
async fn list_cloud_devices(
    cloud: State<'_, CloudSessionManager>,
) -> Result<Vec<DeviceSummary>, String> {
    cloud
        .run_authed(|client| async move { client.list_devices().await })
        .await
}

#[tauri::command]
async fn unlink_cloud_device(
    device_id: String,
    password: String,
    cloud: State<'_, CloudSessionManager>,
) -> Result<DeviceSummary, String> {
    let trimmed_id = device_id.trim().to_string();
    cloud
        .run_authed(|client| {
            let id = trimmed_id.clone();
            let pw = password.clone();
            async move { client.unlink_device(&id, &pw).await }
        })
        .await
}

#[tauri::command]
async fn list_body_sites(
    cloud: State<'_, CloudSessionManager>,
) -> Result<Vec<BodySiteSummary>, String> {
    cloud
        .run_authed(|client| async move { client.list_body_sites().await })
        .await
}

#[tauri::command]
async fn create_body_site(
    label: String,
    notes: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<BodySiteSummary, String> {
    let trimmed_label = label.trim().to_string();
    let trimmed_notes = notes.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() { None } else { Some(t) }
    });
    cloud
        .run_authed(|client| {
            let lbl = trimmed_label.clone();
            let n = trimmed_notes.clone();
            async move { client.create_body_site(&lbl, n.as_deref()).await }
        })
        .await
}

#[tauri::command]
async fn upload_capture_file(
    path: String,
    body_site_id: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<CaptureUploadResponse, String> {
    let p = PathBuf::from(path.trim());
    let filename = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("capture.loupe")
        .to_string();
    let bytes = fs::read(&p).map_err(|e| format!("failed to read {}: {e}", p.display()))?;
    cloud
        .run_authed(|client| {
            let fname = filename.clone();
            let data = bytes.clone();
            let site_id = body_site_id.clone();
            async move { client.upload_capture(&fname, data, site_id.as_deref()).await }
        })
        .await
}

#[tauri::command]
async fn list_cloud_captures(
    body_site_id: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<Vec<CaptureSummary>, String> {
    cloud
        .run_authed(|client| {
            let site_id = body_site_id.clone();
            async move { client.list_captures_filtered(site_id.as_deref(), None).await }
        })
        .await
}

#[tauri::command]
async fn get_capture_results(
    capture_id: String,
    cloud: State<'_, CloudSessionManager>,
) -> Result<CaptureResultsResponse, String> {
    let cid = capture_id.trim().to_string();
    cloud
        .run_authed(|client| {
            let id = cid.clone();
            async move { client.get_capture_results(&id).await }
        })
        .await
}

#[tauri::command]
async fn get_result_artifact(
    capture_id: String,
    result_id: String,
    artifact_name: String,
    cloud: State<'_, CloudSessionManager>,
) -> Result<Response, String> {
    let cid = capture_id.trim().to_string();
    let rid = result_id.trim().to_string();
    let name = artifact_name.trim().to_string();
    let bytes = cloud
        .run_authed(|client| {
            let c = cid.clone();
            let r = rid.clone();
            let n = name.clone();
            async move { client.get_result_artifact(&c, &r, &n).await }
        })
        .await?;
    Ok(Response::new(bytes))
}

/// Managed persistent offline-first `.loupe` upload queue with exponential backoff.
pub struct UploadQueueManager {
    queue: Mutex<UploadQueue>,
}

impl UploadQueueManager {
    pub fn load_from_path(path: PathBuf) -> Self {
        Self {
            queue: Mutex::new(UploadQueue::load(path)),
        }
    }
}

#[tauri::command]
async fn enqueue_upload(
    local_path: String,
    body_site_id: Option<String>,
    queue_mgr: State<'_, UploadQueueManager>,
) -> Result<QueuedUpload, String> {
    let trimmed = local_path.trim();
    if trimmed.is_empty() {
        return Err("local_path cannot be empty".into());
    }
    let mut guard = queue_mgr.queue.lock().await;
    guard
        .enqueue(trimmed.to_string(), body_site_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_upload_queue(
    queue_mgr: State<'_, UploadQueueManager>,
) -> Result<Vec<QueuedUpload>, String> {
    let guard = queue_mgr.queue.lock().await;
    Ok(guard.list().to_vec())
}

#[tauri::command]
async fn remove_upload_queue_item(
    id: String,
    queue_mgr: State<'_, UploadQueueManager>,
) -> Result<Vec<QueuedUpload>, String> {
    let mut guard = queue_mgr.queue.lock().await;
    guard.remove(id.trim()).map_err(|e| e.to_string())?;
    Ok(guard.list().to_vec())
}

#[tauri::command]
async fn process_upload_queue(
    queue_mgr: State<'_, UploadQueueManager>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<Vec<QueuedUpload>, String> {
    // Verify we have an authenticated session before marking items uploading.
    let _ = cloud.authed_client_with_token().await?;
    let due = {
        let guard = queue_mgr.queue.lock().await;
        guard.due_items(now_unix_secs())
    };
    for item in due {
        {
            let mut guard = queue_mgr.queue.lock().await;
            let _ = guard.mark_uploading(&item.id);
        }
        let upload_res = match fs::read(&item.local_path) {
            Ok(bytes) => {
                let filename = Path::new(&item.local_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("capture.loupe")
                    .to_string();
                let site_id = item.body_site_id.clone();
                cloud
                    .run_authed(|client| {
                        let fname = filename.clone();
                        let data = bytes.clone();
                        let sid = site_id.clone();
                        async move { client.upload_capture(&fname, data, sid.as_deref()).await }
                    })
                    .await
            }
            Err(e) => Err(format!("failed to read local archive: {e}")),
        };
        let mut guard = queue_mgr.queue.lock().await;
        match upload_res {
            Ok(_) => {
                let _ = guard.mark_completed(&item.id);
            }
            Err(err) => {
                let _ = guard.mark_failed(&item.id, err, now_unix_secs());
            }
        }
    }
    let guard = queue_mgr.queue.lock().await;
    Ok(guard.list().to_vec())
}

#[tauri::command]
async fn claim_connected_device(
    nickname: Option<String>,
    device_mgr: State<'_, DeviceManager>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<DeviceSummary, String> {
    let challenge = cloud
        .run_authed(|client| async move { client.request_device_challenge().await })
        .await?;
    let nonce_vec = BASE64_STANDARD
        .decode(challenge.nonce_b64.trim())
        .map_err(|e| format!("invalid server challenge nonce base64: {e}"))?;
    if nonce_vec.len() != 32 {
        return Err(format!(
            "expected 32-byte server nonce, got {}",
            nonce_vec.len()
        ));
    }
    let mut nonce = [0u8; 32];
    nonce.copy_from_slice(&nonce_vec);

    let (rsp, fw_ver) = {
        let guard = device_mgr.session.lock().await;
        let session = guard
            .as_ref()
            .ok_or_else(|| "no Loupe device connected".to_string())?;
        let fw = Some(session.info().fw_ver.clone());
        let signed = session.sign_auth_challenge(nonce).await?;
        (signed, fw)
    };

    let device_cert: DeviceCert = serde_json::from_str(&rsp.device_cert_json)
        .map_err(|e| format!("invalid device certificate JSON from hardware: {e}"))?;
    let req = DeviceClaimRequest {
        challenge_id: challenge.challenge_id,
        device_cert,
        counter: rsp.counter,
        sig_b64: BASE64_STANDARD.encode(&rsp.sig),
        nickname: nickname.and_then(|s| {
            let trimmed = s.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }),
        firmware_version: fw_ver.filter(|s| !s.is_empty()),
    };
    cloud
        .run_authed(|client| {
            let claim_req = req.clone();
            async move { client.claim_device(&claim_req).await }
        })
        .await
}

#[tauri::command]
async fn auth_forgot_password(
    server_url: String,
    email: String,
) -> Result<String, String> {
    let client = LoupeServerClient::new(server_url.trim()).map_err(|e| e.to_string())?;
    let resp = client
        .forgot_password(email.trim())
        .await
        .map_err(|e| e.to_string())?;
    Ok(resp.detail)
}

#[tauri::command]
async fn auth_export_data(
    cloud: State<'_, CloudSessionManager>,
) -> Result<serde_json::Value, String> {
    cloud
        .run_authed(|client| async move { client.export_my_data().await })
        .await
}

#[tauri::command]
async fn auth_delete_account(
    password: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<String, String> {
    let resp = cloud
        .run_authed(|client| {
            let pw = password.clone();
            async move { client.delete_my_account(pw.as_deref()).await }
        })
        .await?;
    cloud.clear_session().await;
    Ok(resp.detail)
}

#[tauri::command]
async fn auth_mfa_status(
    cloud: State<'_, CloudSessionManager>,
) -> Result<serde_json::Value, String> {
    cloud
        .run_authed(|client| async move { client.get_mfa_status().await })
        .await
}

#[tauri::command]
async fn auth_totp_setup(
    cloud: State<'_, CloudSessionManager>,
) -> Result<serde_json::Value, String> {
    cloud
        .run_authed(|client| async move { client.totp_setup().await })
        .await
}

#[tauri::command]
async fn auth_totp_confirm(
    code: String,
    cloud: State<'_, CloudSessionManager>,
) -> Result<serde_json::Value, String> {
    cloud
        .run_authed(|client| {
            let c = code.clone();
            async move { client.totp_confirm(&c).await }
        })
        .await
}

#[tauri::command]
async fn auth_totp_disable(
    password: String,
    code: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<String, String> {
    let resp = cloud
        .run_authed(|client| {
            let pw = password.clone();
            let c = code.clone();
            async move { client.totp_disable(&pw, c.as_deref()).await }
        })
        .await?;
    Ok(resp.detail)
}

#[tauri::command]
async fn auth_delete_passkey(
    passkey_id: String,
    cloud: State<'_, CloudSessionManager>,
) -> Result<String, String> {
    let id = passkey_id.trim().to_string();
    let resp = cloud
        .run_authed(|client| {
            let pk = id.clone();
            async move { client.delete_passkey(&pk).await }
        })
        .await?;
    Ok(resp.detail)
}

#[tauri::command]
async fn request_ai_feedback(
    body_site_label: Option<String>,
    metrics: serde_json::Value,
    longitudinal_deltas: Option<serde_json::Value>,
    user_question: Option<String>,
    byo_api_key: Option<String>,
    cloud: State<'_, CloudSessionManager>,
) -> Result<AiFeedbackResponse, String> {
    let req = AiFeedbackRequest {
        body_site_label: body_site_label.and_then(|s| {
            let t = s.trim().to_string();
            if t.is_empty() { None } else { Some(t) }
        }),
        metrics,
        longitudinal_deltas,
        user_question: user_question.and_then(|s| {
            let t = s.trim().to_string();
            if t.is_empty() { None } else { Some(t) }
        }),
    };
    cloud
        .run_authed(|client| {
            let r = req.clone();
            let key = byo_api_key.clone();
            async move { client.request_ai_feedback(&r, key.as_deref()).await }
        })
        .await
}

#[tauri::command]
fn export_analysis_report(
    filename: String,
    content: String,
    paths: State<'_, AppPaths>,
) -> Result<String, String> {
    let base = Path::new(filename.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid export filename".to_string())?;
    let lower = base.to_ascii_lowercase();
    if !(lower.ends_with(".csv") || lower.ends_with(".html") || lower.ends_with(".json")) {
        return Err("export filename must end with .csv, .html, or .json".into());
    }
    fs::create_dir_all(&paths.exports_dir)
        .map_err(|e| format!("failed to create exports directory: {e}"))?;
    let out_path = paths.exports_dir.join(base);
    fs::write(&out_path, content.as_bytes())
        .map_err(|e| format!("failed to write export report: {e}"))?;
    Ok(out_path.to_string_lossy().into_owned())
}

/// Platform capability metadata exposed to the frontend (used to hide USB-C UI on iOS/iPadOS).
#[derive(Debug, Clone, Serialize)]
pub struct PlatformInfo {
    pub os: &'static str,
    pub usb_supported: bool,
}

#[tauri::command]
fn get_platform_info() -> PlatformInfo {
    PlatformInfo {
        os: std::env::consts::OS,
        usb_supported: cfg!(not(target_os = "ios")),
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_care_loupe_app_LoupeUsbBridge_nativeRegister(
    env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    bridge: jni::objects::JObject<'_>,
) {
    let _ = loupe_client_core::init_android_usb_bridge(&env, &bridge);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let paths = AppPaths::from_root(resolve_app_data_root(app.handle()));
            let cloud = CloudSessionManager::load_from_path(paths.session_path.clone());
            let upload_queue =
                UploadQueueManager::load_from_path(paths.upload_queue_path.clone());
            app.manage(paths);
            app.manage(cloud);
            app.manage(upload_queue);
            #[cfg(target_os = "ios")]
            std::thread::spawn(|| {
                // Trigger iOS's Local Network permission prompt upfront on first launch
                // instead of interrupting the first live SoftAP stream.
                if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
                    let _ = sock.send_to(&[0u8], "10.19.96.1:5050");
                    let _ = sock.send_to(&[0u8], "224.0.0.251:5353");
                }
            });
            Ok(())
        })
        .manage(DeviceManager::default())
        .manage(GuidanceManager::default())
        .manage(LocalAnalysisManager::default())
        .invoke_handler(tauri::generate_handler![
            get_platform_info,
            connect_device,
            disconnect_device,
            set_demosaic_options,
            set_device_config,
            trigger_burst_capture,
            package_burst_to_loupe,
            demosaic_preview_jpeg,
            discover_server,
            verify_loupe_archive,
            list_local_captures,
            list_guidance_candidates,
            set_guidance_config,
            get_guidance_ghost_preview,
            evaluate_guidance_rgba,
            analyze_local_capture,
            inspect_local_capture_frames,
            get_local_analysis_map,
            compare_local_captures,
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
            get_result_artifact,
            enqueue_upload,
            list_upload_queue,
            remove_upload_queue_item,
            process_upload_queue,
            claim_connected_device,
            auth_forgot_password,
            auth_export_data,
            auth_delete_account,
            auth_mfa_status,
            auth_totp_setup,
            auth_totp_confirm,
            auth_totp_disable,
            auth_delete_passkey,
            request_ai_feedback,
            export_analysis_report
        ])
        .build(tauri::generate_context!())
        .expect("error while building Loupe Tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                let state = app_handle.state::<DeviceManager>();
                tauri::async_runtime::block_on(async {
                    if let Some(h) = state.preview_task.lock().await.take() {
                        h.abort();
                    }
                    if let Some(h) = state.event_task.lock().await.take() {
                        h.abort();
                    }
                    if let Some(session) = state.session.lock().await.take() {
                        let _ = tokio::time::timeout(
                            Duration::from_millis(400),
                            session.disconnect(),
                        )
                        .await;
                    }
                });
            }
        });
}
