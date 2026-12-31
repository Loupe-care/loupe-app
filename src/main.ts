import "./styles.css";
import {
  analyzeLocalCapture,
  authForgotPassword,
  authLogin,
  authLogout,
  authRegister,
  claimConnectedDevice,
  compareLocalCaptures,
  connectDevice,
  createBodySite,
  disconnectDevice,
  discoverServer,
  enqueueUpload,
  exportAnalysisReport,
  getCaptureResults,
  getCloudSession,
  getGuidanceGhostPreview,
  getLocalAnalysisMapUrl,
  getResultArtifactUrl,
  inspectLocalCaptureFrames,
  isTauriRuntime,
  listBodySites,
  listCloudCaptures,
  listCloudDevices,
  listGuidanceCandidates,
  listLocalCaptures,
  listUploadQueue,
  packageBurstToLoupe,
  processUploadQueue,
  removeUploadQueueItem,
  requestAiFeedback,
  SAMPLE_LOCAL_CAPTURES,
  setDeviceConfig,
  setGuidanceConfig,
  subscribeDeviceEvents,
  triggerBurstCapture,
  unlinkCloudDevice,
  uploadCaptureFile,
  verifyLoupeArchive,
} from "./bridge";
import {
  StrategyBDemosaicRenderer,
  type DemosaicGammaMode,
} from "./demosaic";
import {
  CFG_MASK_JPEG_QUALITY,
  CFG_MASK_LIGHT_MODE,
  CFG_MASK_PREVIEW_ENABLED,
  CFG_MASK_PREVIEW_RES,
  EVT_REASON_BURST_ABORTED,
  EVT_REASON_SKIN_SEAL_FAIL,
  EVT_REASON_THERMAL_FAULT,
  EVT_REASON_TRANSPORT_SWITCH,
  FAULT_OVP,
  FAULT_THERMAL,
  LIGHT_MODE_OFF,
  LIGHT_MODE_WHITE_ALL,
  LIGHT_MODE_WHITE_PAR,
  LIGHT_MODE_WHITE_XPOL,
  PREVIEW_RES_AUTO,
  PREVIEW_RES_BINNED_272,
  PREVIEW_RES_FULL_1120,
  WIRE_XPORT_USB,
  WIRE_XPORT_WIFI,
  type AiFeedbackResponse,
  type AlignmentEstimate,
  type AnalysisHistoryPoint,
  type AppTab,
  type BodySiteSummary,
  type BurstCaptureSummary,
  type BurstReceivedEvent,
  type CaptureFrameGallerySummary,
  type CaptureResultsResponse,
  type CloudCaptureSummary,
  type CloudDeviceSummary,
  type DeviceConfig,
  type DeviceHelloAck,
  type DeviceStatusEvent,
  type DeviceTelemetryEvent,
  type GuidanceScanCandidate,
  type LocalAnalysisSummary,
  type LocalCaptureEntry,
  type LongitudinalComparisonView,
  type PreviewFramePacket,
  type QueuedUpload,
  type ServerCapabilities,
  type ServerProfile,
  type TrendRangeDays,
  type UserSummary,
  type VerificationReport,
} from "./types";

const ANALYSIS_HISTORY_KEY = "loupe.analysisHistory";

function loadAnalysisHistory(): AnalysisHistoryPoint[] {
  try {
    const raw = localStorage.getItem(ANALYSIS_HISTORY_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (Array.isArray(parsed)) return parsed as AnalysisHistoryPoint[];
    }
  } catch {
    // ignore storage errors
  }
  return [];
}

function saveAnalysisHistory(points: AnalysisHistoryPoint[]): void {
  try {
    localStorage.setItem(ANALYSIS_HISTORY_KEY, JSON.stringify(points.slice(-60)));
  } catch {
    // ignore storage errors
  }
}

const DEFAULT_CLOUD_URL = "https://cloud.loupe.care";
const LOCAL_SELF_HOST_URL = "http://localhost:8080";
const DEFAULT_WIFI_ADDR = "10.19.96.1:5050";

interface ScanState {
  connection: "disconnected" | "connecting" | "connected";
  transportMode: "usb" | "wifi";
  wifiAddr: string;
  hello: DeviceHelloAck | null;
  isDkBoard: boolean;
  hasTofSensor: boolean | null;
  skinSealUserTouched: boolean;
  demosaicInRust: boolean;
  previewEnabled: boolean;
  lightMode: number;
  previewRes: number;
  jpegQuality: number;
  irSubtractWeight: number;
  gammaMode: DemosaicGammaMode;
  showReticle: boolean;
  requireSkinSeal: boolean;
  telemetry: DeviceTelemetryEvent | null;
  statusNote: string | null;
  statusKind: "ok" | "warn" | "err" | null;
  lastBurst: BurstCaptureSummary | null;
  lastBurstEvent: BurstReceivedEvent | null;
  burstInProgress: boolean;
  error: string | null;
  hasFrame: boolean;
  fps: number;
  frameWidth: number;
  frameHeight: number;
  frameIsRawCfa: boolean;
  frameEncoding: "jpeg" | "rgba8";
  frameBytes: number;
  totalFrames: number;
  syntheticActive: boolean;
  guidanceEnabled: boolean;
  guidanceCandidates: GuidanceScanCandidate[];
  guidanceSelectedPaths: string[];
  guidanceOpacity: number;
  guidanceShowLandmarks: boolean;
  guidanceAutoCapture: boolean;
  guidanceBusy: boolean;
  guidanceEstimate: AlignmentEstimate | null;
}

type ThemeMode = "auto" | "light" | "dark";

function isMobilePlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  return /iPhone|iPad|iPod|Android/i.test(navigator.userAgent);
}

function loadThemeMode(): ThemeMode {
  try {
    const saved = localStorage.getItem("loupe.themeMode");
    if (saved === "light" || saved === "dark" || saved === "auto") {
      return saved;
    }
  } catch {
    // ignore storage errors
  }
  return "auto";
}

function resolveTheme(mode: ThemeMode, tab: AppTab): "light" | "dark" {
  if (mode === "light" || mode === "dark") return mode;
  // Brand Guideline Section 5: Optical Obsidian dark canvas during Live Scan, Porcelain light otherwise.
  return tab === "scan" ? "dark" : "light";
}

interface AppState {
  tab: AppTab;
  themeMode: ThemeMode;
  profile: ServerProfile;
  authMode: "login" | "register" | "forgot";
  authUser: UserSummary | null;
  authError: string | null;
  authNotice: string | null;
  authBusy: boolean;
  aiQuestion: string;
  aiByoKey: string;
  aiBusy: boolean;
  aiError: string | null;
  aiFeedback: AiFeedbackResponse | null;
  capabilities: ServerCapabilities | null;
  discoveryStatus: string | null;
  discoveryError: string | null;
  cloudDevices: CloudDeviceSummary[];
  cloudDevicesError: string | null;
  cloudDevicesLoading: boolean;
  claimingDevice: boolean;
  claimNickname: string;
  claimStatus: string | null;
  uploadQueue: QueuedUpload[];
  uploadQueueBusy: boolean;
  uploadQueueError: string | null;
  analysisHistory: AnalysisHistoryPoint[];
  trendRangeDays: TrendRangeDays;
  trendSeriesEnabled: Record<string, boolean>;
  exportStatus: string | null;
  bodySites: BodySiteSummary[];
  selectedBodySiteId: string;
  cloudSiteFilterId: string;
  cloudCaptures: CloudCaptureSummary[];
  cloudCapturesError: string | null;
  cloudCapturesLoading: boolean;
  selectedResults: CaptureResultsResponse | null;
  artifactUrls: Record<string, string>;
  resultsLoading: boolean;
  uploadingPath: string | null;
  captures: LocalCaptureEntry[];
  capturesDir: string;
  selectedCapturePath: string | null;
  frameGallery: CaptureFrameGallerySummary | null;
  frameGalleryUrls: Record<string, string>;
  frameGalleryActive: string;
  frameGalleryBusy: boolean;
  frameGalleryError: string | null;
  localAnalysis: LocalAnalysisSummary | null;
  localAnalysisMaps: Record<string, string>;
  localAnalysisActiveMap: string;
  localAnalysisBusy: boolean;
  localAnalysisError: string | null;
  compareBaselinePath: string;
  compareFollowupPath: string;
  compareResult: LongitudinalComparisonView | null;
  compareBaselineUrl: string | null;
  compareFollowupUrl: string | null;
  compareSwipePct: number;
  compareBusy: boolean;
  compareError: string | null;
  verifyPathInput: string;
  verifyResult: VerificationReport | null;
  verifyError: string | null;
  statusBanner: string | null;
  scan: ScanState;
}

const state: AppState = {
  tab: "scan",
  themeMode: loadThemeMode(),
  profile: {
    serverUrl: DEFAULT_CLOUD_URL,
    email: null,
    authenticated: false,
    localOnlyMode: false,
  },
  authMode: "login",
  authUser: null,
  authError: null,
  authNotice: null,
  authBusy: false,
  aiQuestion: "",
  aiByoKey: "",
  aiBusy: false,
  aiError: null,
  aiFeedback: null,
  capabilities: null,
  discoveryStatus: null,
  discoveryError: null,
  cloudDevices: [],
  cloudDevicesError: null,
  cloudDevicesLoading: false,
  claimingDevice: false,
  claimNickname: "",
  claimStatus: null,
  uploadQueue: [],
  uploadQueueBusy: false,
  uploadQueueError: null,
  analysisHistory: loadAnalysisHistory(),
  trendRangeDays: 30,
  trendSeriesEnabled: {
    pigmentation: true,
    redness: true,
    texture_pores: true,
    fluorescence: false,
    shine: false,
  },
  exportStatus: null,
  bodySites: [],
  selectedBodySiteId: "",
  cloudSiteFilterId: "",
  cloudCaptures: [],
  cloudCapturesError: null,
  cloudCapturesLoading: false,
  selectedResults: null,
  artifactUrls: {},
  resultsLoading: false,
  uploadingPath: null,
  captures: isTauriRuntime() ? [] : [...SAMPLE_LOCAL_CAPTURES],
  capturesDir: "",
  selectedCapturePath: null,
  frameGallery: null,
  frameGalleryUrls: {},
  frameGalleryActive: "",
  frameGalleryBusy: false,
  frameGalleryError: null,
  localAnalysis: null,
  localAnalysisMaps: {},
  localAnalysisActiveMap: "xpol_rgb",
  localAnalysisBusy: false,
  localAnalysisError: null,
  compareBaselinePath: "",
  compareFollowupPath: "",
  compareResult: null,
  compareBaselineUrl: null,
  compareFollowupUrl: null,
  compareSwipePct: 50,
  compareBusy: false,
  compareError: null,
  verifyPathInput: "",
  verifyResult: null,
  verifyError: null,
  statusBanner: null,
  scan: {
    connection: "disconnected",
    transportMode: isMobilePlatform() ? "wifi" : "usb",
    wifiAddr: DEFAULT_WIFI_ADDR,
    hello: null,
    isDkBoard: false,
    hasTofSensor: null,
    skinSealUserTouched: false,
    demosaicInRust: false,
    previewEnabled: true,
    lightMode: LIGHT_MODE_WHITE_PAR,
    previewRes: PREVIEW_RES_AUTO,
    jpegQuality: 65,
    irSubtractWeight: 0.375,
    gammaMode: "sqrt",
    showReticle: true,
    requireSkinSeal: false,
    telemetry: null,
    statusNote: null,
    statusKind: null,
    lastBurst: null,
    lastBurstEvent: null,
    burstInProgress: false,
    error: null,
    hasFrame: false,
    fps: 0,
    frameWidth: 0,
    frameHeight: 0,
    frameIsRawCfa: false,
    frameEncoding: "jpeg",
    frameBytes: 0,
    totalFrames: 0,
    syntheticActive: false,
    guidanceEnabled: false,
    guidanceCandidates: [],
    guidanceSelectedPaths: [],
    guidanceOpacity: 0.25,
    guidanceShowLandmarks: true,
    guidanceAutoCapture: false,
    guidanceBusy: false,
    guidanceEstimate: null,
  },
};

let renderer: StrategyBDemosaicRenderer | null = null;
let unlistenDeviceEvents: (() => void) | null = null;
let ghostBitmapCache = new Map<string, HTMLCanvasElement>();
let autoCaptureCooldownMs = 0;
let frameBusy = false;
let fpsWindowFrames = 0;
let fpsWindowStart = performance.now();

function escapeHtml(text: string): string {
  return text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  }
  if (bytes >= 1024) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  return `${bytes} B`;
}

function lightModeLabel(mode: number): string {
  switch (mode) {
    case LIGHT_MODE_WHITE_PAR:
      return "Parallel";
    case LIGHT_MODE_WHITE_XPOL:
      return "Cross-Pol";
    case LIGHT_MODE_WHITE_ALL:
      return "All White";
    default:
      return "Off";
  }
}

function formatStatusEvent(st: DeviceStatusEvent): {
  kind: "ok" | "warn" | "err";
  text: string;
} {
  if ((st.fault_flags & FAULT_OVP) !== 0) {
    return { kind: "err", text: "USB-C OVP fault active (TCPP01)" };
  }
  if ((st.fault_flags & FAULT_THERMAL) !== 0 || st.reason === EVT_REASON_THERMAL_FAULT) {
    return { kind: "err", text: "Thermal cutoff triggered (LED ring >= 55 C)" };
  }
  switch (st.reason) {
    case EVT_REASON_SKIN_SEAL_FAIL:
      return {
        kind: "warn",
        text: "Burst blocked: skin seal not confirmed (disable gate for DK bench testing)",
      };
    case EVT_REASON_BURST_ABORTED:
      return { kind: "warn", text: "Burst capture aborted by device" };
    case EVT_REASON_TRANSPORT_SWITCH:
      return { kind: "warn", text: "Device switched active transport — reconnecting if needed" };
    default:
      return { kind: "ok", text: `Device status updated (state=${st.device_state})` };
  }
}

function mountRendererIfNeeded(): void {
  frameBusy = false;
  const canvas = document.querySelector<HTMLCanvasElement>("#preview-canvas");
  if (!canvas) {
    renderer?.dispose();
    renderer = null;
    return;
  }
  renderer?.dispose();
  renderer = new StrategyBDemosaicRenderer(canvas, {
    originX: 0,
    originY: 2,
    irSubtractWeight: state.scan.irSubtractWeight,
    gammaMode: state.scan.gammaMode,
  });
}

function updateScanHud(): void {
  const s = state.scan;
  const emptyEl = document.querySelector<HTMLDivElement>("#viewport-empty");
  if (emptyEl) {
    emptyEl.classList.toggle("hidden", s.hasFrame);
  }
  const reticleEl = document.querySelector<HTMLDivElement>("#viewport-reticle");
  if (reticleEl) {
    reticleEl.classList.toggle("hidden", !s.hasFrame || !s.showReticle);
  }

  const fpsChip = document.querySelector<HTMLSpanElement>("#hud-fps");
  if (fpsChip) {
    fpsChip.textContent = s.hasFrame ? `${s.fps.toFixed(1)} fps` : "— fps";
  }

  const modeChip = document.querySelector<HTMLSpanElement>("#hud-mode");
  if (modeChip) {
    if (!s.hasFrame) {
      modeChip.textContent = "IDLE";
      modeChip.className = "hud-chip";
    } else if (s.syntheticActive) {
      modeChip.textContent = "TEST CFA · WebGL2";
      modeChip.className = "hud-chip raw";
    } else if (s.frameIsRawCfa) {
      const eng = s.frameEncoding === "rgba8" ? "Rust CPU" : renderer?.usesWebGL2 ? "WebGL2" : "2D";
      modeChip.textContent = `RAW-CFA · ${eng}`;
      modeChip.className = "hud-chip raw";
    } else {
      modeChip.textContent = "RGB JPEG";
      modeChip.className = "hud-chip rgb";
    }
  }

  const dimsChip = document.querySelector<HTMLSpanElement>("#hud-dims");
  if (dimsChip) {
    dimsChip.textContent = s.hasFrame && s.frameWidth > 0 ? `${s.frameWidth}×${s.frameHeight}` : "—";
  }

  const bytesChip = document.querySelector<HTMLSpanElement>("#hud-bytes");
  if (bytesChip) {
    bytesChip.textContent =
      s.hasFrame && s.frameBytes > 0
        ? `${formatBytes(s.frameBytes)} · #${s.totalFrames}`
        : "0 frames";
  }
}

function updateTelemetryDom(): void {
  const t = state.scan.telemetry;
  const setTile = (id: string, text: string, cls?: string): void => {
    const el = document.querySelector<HTMLSpanElement>(id);
    if (!el) return;
    el.textContent = text;
    el.className = cls ? `v ${cls}` : "v";
  };

  if (!t) {
    setTile("#kpi-tof", "—");
    setTile("#kpi-seal", "—");
    setTile("#kpi-temp", "—");
    setTile("#kpi-batt", "—");
    setTile("#kpi-hyd", "—");
    setTile("#kpi-xport", "—");
    return;
  }

  const hasTof = t.tof_distance_mm > 0 && t.tof_distance_mm < 900;
  if (state.scan.hasTofSensor !== hasTof) {
    state.scan.hasTofSensor = hasTof;
    if (!state.scan.skinSealUserTouched) {
      state.scan.requireSkinSeal = hasTof;
      const sealChk = document.querySelector<HTMLInputElement>("#chk-skin-seal");
      if (sealChk) sealChk.checked = hasTof;
    }
    const boardBadge = document.querySelector<HTMLSpanElement>("#board-status-badge");
    if (boardBadge && state.scan.connection === "connected") {
      boardBadge.textContent = hasTof ? "ToF Active" : "Bench / No ToF";
    }
  }
  setTile("#kpi-tof", hasTof ? `${t.tof_distance_mm.toFixed(1)} mm` : "No ToF");
  setTile(
    "#kpi-seal",
    t.skin_seal ? "Sealed" : hasTof ? "Open" : "No ToF",
    t.skin_seal ? "ok" : "warn"
  );
  setTile(
    "#kpi-temp",
    `${t.temp_led_c.toFixed(1)} °C`,
    t.temp_led_c >= 50 ? "err" : t.temp_led_c >= 42 ? "warn" : undefined
  );
  setTile(
    "#kpi-batt",
    t.battery_mv > 0 ? `${t.battery_mv} mV${t.charging ? " ⚡" : ""}` : "—"
  );
  setTile("#kpi-hyd", t.hydration_pf > 0 ? `${t.hydration_pf.toFixed(1)} pF` : "—");
  const xportName =
    t.transport === WIRE_XPORT_USB
      ? "USB-C"
      : t.transport === WIRE_XPORT_WIFI
        ? "Wi-Fi"
        : "Idle";
  setTile("#kpi-xport", xportName);
}

function updateBurstDom(): void {
  const box = document.querySelector<HTMLDivElement>("#burst-status-box");
  if (!box) return;
  const s = state.scan;
  if (s.burstInProgress) {
    box.innerHTML = `<div class="alert warn">Capturing 12-frame RAW10 burst (~3 s)…</div>`;
    return;
  }
  if (s.lastBurst) {
    const b = s.lastBurst;
    box.innerHTML = `
      <div class="alert ${b.crc_ok ? "ok" : "err"}">
        <strong>Burst #${b.burst_id}</strong> · ${b.num_frames}× ${b.width}×${b.height} · ${formatBytes(b.payload_bytes)} · CRC ${b.crc_ok ? "PASS" : "FAIL"}
        <div class="mono" style="margin-top:4px;opacity:0.85;">${escapeHtml(b.saved_path)}</div>
        ${
          isTauriRuntime()
            ? `<div class="row" style="margin-top:8px;">
                <button id="btn-preview-last-burst" class="btn secondary compact" type="button">Preview Frames</button>
                <button id="btn-analyze-last-burst" class="btn secondary compact" type="button">Analyze Burst Locally</button>
                <button id="btn-package-last-burst" class="btn compact" type="button">Package as .loupe</button>
              </div>`
            : ""
        }
      </div>`;
    document.querySelector("#btn-preview-last-burst")?.addEventListener("click", () => {
      state.tab = "captures";
      void handlePreviewLocalCapture(b.saved_path);
    });
    document.querySelector("#btn-analyze-last-burst")?.addEventListener("click", () => {
      state.tab = "captures";
      void handleAnalyzeLocalPath(b.saved_path);
    });
    document.querySelector("#btn-package-last-burst")?.addEventListener("click", () => {
      void (async () => {
        try {
          const pkg = await packageBurstToLoupe(b.saved_path, state.capturesDir);
          state.statusBanner = `Packaged ${pkg.filename} (${pkg.frame_count}f, counter #${pkg.capture_counter}, ${pkg.ca_key_id}) — verified offline!`;
          state.tab = "captures";
          await handleRefreshCaptures();
        } catch (err) {
          state.scan.error = err instanceof Error ? err.message : "Packaging failed.";
          updateStatusDom();
        }
      })();
    });
    return;
  }
  if (s.lastBurstEvent) {
    const b = s.lastBurstEvent;
    box.innerHTML = `
      <div class="alert ${b.crc_ok ? "ok" : "err"}">
        <strong>Burst #${b.burst_id}</strong> · ${b.num_frames}× ${b.width}×${b.height} · ${formatBytes(b.payload_bytes)} · CRC ${b.crc_ok ? "PASS" : "FAIL"}
      </div>`;
    return;
  }
  box.innerHTML = "";
}

function updateStatusDom(): void {
  const box = document.querySelector<HTMLDivElement>("#scan-alert-box");
  if (!box) return;
  const s = state.scan;
  if (s.error) {
    box.innerHTML = `<div class="alert err">${escapeHtml(s.error)}</div>`;
  } else if (s.statusNote && s.statusKind) {
    box.innerHTML = `<div class="alert ${s.statusKind}">${escapeHtml(s.statusNote)}</div>`;
  } else {
    box.innerHTML = "";
  }
}

async function handleIncomingPreviewFrame(frame: PreviewFramePacket): Promise<void> {
  if (!renderer || frameBusy) {
    return;
  }
  frameBusy = true;
  try {
    state.scan.syntheticActive = false;
    await renderer.renderFrame(frame);

    const canvas = document.querySelector<HTMLCanvasElement>("#preview-canvas");
    state.scan.hasFrame = true;
    state.scan.frameIsRawCfa = frame.isRawCfa;
    state.scan.frameEncoding = frame.encoding;
    state.scan.frameBytes = frame.payload.byteLength;
    state.scan.frameWidth = frame.width || canvas?.width || 0;
    state.scan.frameHeight = frame.height || canvas?.height || 0;
    state.scan.totalFrames += 1;

    fpsWindowFrames += 1;
    const now = performance.now();
    const dt = now - fpsWindowStart;
    if (dt >= 500) {
      state.scan.fps = (fpsWindowFrames * 1000) / dt;
      fpsWindowFrames = 0;
      fpsWindowStart = now;
    }
    updateScanHud();
  } catch (err) {
    state.scan.error = err instanceof Error ? err.message : "Failed to render preview frame.";
    updateStatusDom();
  } finally {
    frameBusy = false;
  }
}

async function ensureEventSubscription(): Promise<void> {
  if (unlistenDeviceEvents) {
    unlistenDeviceEvents();
    unlistenDeviceEvents = null;
  }
  unlistenDeviceEvents = await subscribeDeviceEvents({
    onStateChanged: (st) => {
      if (st === "Disconnected" && state.scan.connection === "connected") {
        state.scan.connection = "disconnected";
        state.scan.hello = null;
        state.scan.statusNote = "Device disconnected.";
        state.scan.statusKind = "warn";
        if (state.tab === "scan") render();
      }
    },
    onTelemetry: (tel) => {
      state.scan.telemetry = tel;
      updateTelemetryDom();
    },
    onConfigUpdated: (cfg) => {
      state.scan.previewEnabled = cfg.preview_enabled !== 0;
      state.scan.lightMode = cfg.light_mode;
      state.scan.jpegQuality = cfg.jpeg_quality;
      if (cfg.preview_res !== undefined) {
        state.scan.previewRes = cfg.preview_res;
      }
    },
    onStatus: (st) => {
      const formatted = formatStatusEvent(st);
      state.scan.statusKind = formatted.kind;
      state.scan.statusNote = formatted.text;
      updateStatusDom();
    },
    onBurstReceived: (burst) => {
      state.scan.lastBurstEvent = burst;
      updateBurstDom();
    },
    onGuidanceUpdate: (est) => {
      state.scan.guidanceEstimate = est;
      updateGuidanceHud();
      if (
        state.scan.guidanceEnabled &&
        state.scan.guidanceAutoCapture &&
        est.state === "locked" &&
        state.scan.connection === "connected" &&
        !state.scan.burstInProgress &&
        performance.now() > autoCaptureCooldownMs
      ) {
        autoCaptureCooldownMs = performance.now() + 8000;
        void handleCaptureBurst();
      }
    },
    onError: (msg) => {
      state.scan.error = msg;
      updateStatusDom();
    },
  });
}

async function handleConnectDevice(): Promise<void> {
  state.scan.error = null;
  state.scan.statusNote = null;
  state.scan.connection = "connecting";
  fpsWindowFrames = 0;
  fpsWindowStart = performance.now();
  state.scan.totalFrames = 0;
  state.scan.fps = 0;
  state.scan.hasFrame = false;
  render();

  try {
    await ensureEventSubscription();
    const ack = await connectDevice(
      state.scan.transportMode,
      (frame) => {
        void handleIncomingPreviewFrame(frame);
      },
      {
        wifiAddr: state.scan.wifiAddr,
        demosaicInRust: state.scan.demosaicInRust,
      }
    );

    const ser = ack.serial.toUpperCase();
    const isBenchSerial = ser.startsWith("LOUPE-DK") || ser.startsWith("LOUPE-REVD");
    state.scan.connection = "connected";
    state.scan.hello = ack;
    state.scan.isDkBoard = isBenchSerial;
    state.scan.hasTofSensor = null;
    state.scan.skinSealUserTouched = false;
    // Auto-default skin-seal gate; telemetry refines this once ToF presence is reported.
    state.scan.requireSkinSeal = !isBenchSerial;
    state.scan.statusKind = "ok";
    state.scan.statusNote = isBenchSerial
      ? `Connected (${ack.serial}, fw ${ack.fw_ver}). Skin-seal gate defaulted OFF until ToF is confirmed.`
      : `Connected to Loupe Mainboard (${ack.serial}, fw ${ack.fw_ver}).`;
  } catch (err) {
    state.scan.connection = "disconnected";
    state.scan.hello = null;
    state.scan.error =
      err instanceof Error ? err.message : "Failed to connect to Loupe device.";
  }
  render();
}

async function handleDisconnectDevice(): Promise<void> {
  if (unlistenDeviceEvents) {
    unlistenDeviceEvents();
    unlistenDeviceEvents = null;
  }
  state.scan.connection = "disconnected";
  state.scan.hello = null;
  state.scan.hasTofSensor = null;
  state.scan.skinSealUserTouched = false;
  state.scan.telemetry = null;
  state.scan.fps = 0;
  state.scan.hasFrame = false;
  state.scan.statusKind = "warn";
  state.scan.statusNote = "Disconnected cleanly (CMD_BYE).";
  frameBusy = false;
  render();

  try {
    await Promise.race([
      disconnectDevice(),
      new Promise<void>((resolve) => window.setTimeout(resolve, 1500)),
    ]);
  } catch {
    // Ignore close errors during cleanup
  }
}

async function pushDeviceConfig(mask: number, partial: Partial<DeviceConfig>): Promise<void> {
  if (state.scan.connection !== "connected") {
    return;
  }
  const cfg: DeviceConfig = {
    mask,
    preview_enabled: state.scan.previewEnabled ? 1 : 0,
    light_mode: state.scan.lightMode,
    preview_fps: 30,
    jpeg_quality: state.scan.jpegQuality,
    exposure_us: 0,
    gain_x100: 100,
    preview_res: state.scan.previewRes,
    reserved: 0,
    ...partial,
  };
  try {
    const applied = await setDeviceConfig(cfg);
    state.scan.previewEnabled = applied.preview_enabled !== 0;
    state.scan.lightMode = applied.light_mode;
    state.scan.jpegQuality = applied.jpeg_quality;
    if (applied.preview_res !== undefined) {
      state.scan.previewRes = applied.preview_res;
    }
    state.scan.error = null;
    updateStatusDom();
  } catch (err) {
    state.scan.error =
      err instanceof Error ? err.message : "Failed to apply device config.";
    updateStatusDom();
  }
}

async function handleCaptureBurst(): Promise<void> {
  if (state.scan.connection !== "connected" || state.scan.burstInProgress) {
    return;
  }
  state.scan.burstInProgress = true;
  state.scan.error = null;
  updateBurstDom();
  updateStatusDom();

  const btn = document.querySelector<HTMLButtonElement>("#btn-capture-burst");
  if (btn) btn.disabled = true;

  try {
    const summary = await triggerBurstCapture(
      state.scan.requireSkinSeal,
      state.capturesDir
    );
    state.scan.lastBurst = summary;
    await handleRefreshCaptures();
  } catch (err) {
    state.scan.error =
      err instanceof Error ? err.message : "Burst capture failed.";
  } finally {
    state.scan.burstInProgress = false;
    if (btn) btn.disabled = state.scan.connection !== "connected";
    updateBurstDom();
    updateStatusDom();
  }
}

async function loadSyntheticStrategyBPattern(): Promise<void> {
  if (!renderer) return;
  const w = 560;
  const h = 680;
  const rgba = new Uint8ClampedArray(w * h * 4);
  const bars: Array<[number, number, number, number]> = [
    [220, 210, 200, 30], // Porcelain skin-tone neutral
    [215, 165, 130, 42], // Warm skin patch
    [195, 85, 75, 25], // Erythema red
    [70, 175, 110, 20], // Green
    [60, 120, 215, 18], // Spectral cobalt blue
    [150, 145, 140, 60], // Gray + IR
  ];

  // Fill with VD16GZ_VENC_PREVIEW (y_offset = 2) 4x4 CFA mosaic
  for (let y = 0; y < h; y++) {
    const sy = (y + 2) & 3;
    for (let x = 0; x < w; x++) {
      const sx = x & 3;
      const barIdx = Math.min(bars.length - 1, Math.floor((x * bars.length) / w));
      const [r, g, b, ir] = bars[barIdx];
      let val = g;
      if ((sy & 1) === 0 && (sx & 1) === 1) {
        val = ir;
      } else if ((sy & 1) === 1 && (sx & 1) === 0) {
        val = (sy ^ sx) === 3 ? r : b;
      }
      // Subtle vertical vignette for realistic optical gradient
      const vign = 0.65 + 0.35 * Math.sin((y / h) * Math.PI);
      const luma = Math.max(0, Math.min(255, Math.round(val * vign)));
      const off = (y * w + x) * 4;
      rgba[off] = luma;
      rgba[off + 1] = luma;
      rgba[off + 2] = luma;
      rgba[off + 3] = 255;
    }
  }

  const bitmap = await createImageBitmap(new ImageData(rgba, w, h), {
    colorSpaceConversion: "none",
    premultiplyAlpha: "none",
  });
  try {
    renderer.renderBitmap(bitmap, true);
  } finally {
    bitmap.close();
  }
  state.scan.hasFrame = true;
  state.scan.syntheticActive = true;
  state.scan.frameIsRawCfa = true;
  state.scan.frameEncoding = "jpeg";
  state.scan.frameWidth = w;
  state.scan.frameHeight = h;
  state.scan.frameBytes = w * h;
  state.scan.totalFrames += 1;
  state.scan.fps = 60;
  updateScanHud();
}

async function handleRefreshGuidanceCandidates(): Promise<void> {
  try {
    state.scan.guidanceCandidates = await listGuidanceCandidates(state.capturesDir);
    if (
      state.scan.guidanceSelectedPaths.length === 0 &&
      state.scan.guidanceCandidates.length > 0
    ) {
      state.scan.guidanceSelectedPaths = [state.scan.guidanceCandidates[0].path];
    }
  } catch {
    // ignore scan listing errors
  }
}

async function loadGhostCanvas(scanId: string): Promise<void> {
  if (ghostBitmapCache.has(scanId)) return;
  try {
    const pkt = await getGuidanceGhostPreview(scanId);
    if (pkt.encoding !== "rgba8" || pkt.width <= 0 || pkt.height <= 0) return;
    const c = document.createElement("canvas");
    c.width = pkt.width;
    c.height = pkt.height;
    const ctx = c.getContext("2d");
    if (!ctx) return;
    const img = ctx.createImageData(pkt.width, pkt.height);
    img.data.set(pkt.payload.subarray(0, pkt.width * pkt.height * 4));
    ctx.putImageData(img, 0, 0);
    ghostBitmapCache.set(scanId, c);
  } catch {
    // ignore ghost preview fetch error
  }
}

async function handleSetGuidanceEnabled(enabled: boolean): Promise<void> {
  state.scan.guidanceBusy = true;
  state.scan.guidanceEstimate = null;
  render();
  try {
    if (enabled) {
      await handleRefreshGuidanceCandidates();
      const paths =
        state.scan.guidanceSelectedPaths.length > 0
          ? state.scan.guidanceSelectedPaths
          : state.scan.guidanceCandidates.slice(0, 1).map((c) => c.path);
      const cfg = await setGuidanceConfig(true, paths, state.capturesDir);
      state.scan.guidanceEnabled = cfg.enabled;
      state.scan.guidanceSelectedPaths = cfg.selected_paths;
      for (const p of cfg.selected_paths) {
        await loadGhostCanvas(p);
      }
      if (!cfg.enabled) {
        state.scan.statusKind = "warn";
        state.scan.statusNote = "No previous .loupe or burst_*.bin scans found for guidance.";
      }
    } else {
      await setGuidanceConfig(false, [], state.capturesDir);
      state.scan.guidanceEnabled = false;
      state.scan.guidanceEstimate = null;
      ghostBitmapCache.clear();
    }
  } catch (err) {
    state.scan.guidanceEnabled = false;
    state.scan.error = err instanceof Error ? err.message : "Failed to update guidance.";
  } finally {
    state.scan.guidanceBusy = false;
    render();
    updateGuidanceHud();
  }
}

function formatMoveCue(dxMm: number, dyMm: number, dthetaDeg: number): string {
  const parts: string[] = [];
  if (Math.abs(dxMm) >= 0.35) {
    parts.push(dxMm > 0 ? "Right" : "Left");
  }
  if (Math.abs(dyMm) >= 0.35) {
    parts.push(dyMm > 0 ? "Down" : "Up");
  }
  const distMm = Math.hypot(dxMm, dyMm);
  if (parts.length > 0) {
    return `Move ${parts.join(" & ")} · ${distMm.toFixed(1)} mm`;
  }
  if (Math.abs(dthetaDeg) >= 2.0) {
    return `Rotate ${dthetaDeg > 0 ? "CW" : "CCW"} ${Math.abs(dthetaDeg).toFixed(0)}°`;
  }
  return "Fine-tuning alignment…";
}

function renderGuidanceVectorSvg(
  svg: SVGSVGElement,
  est: AlignmentEstimate | null,
  enabled: boolean,
  showLandmarks: boolean
): void {
  if (!enabled || !est || est.state === "searching") {
    svg.classList.add("hidden");
    svg.innerHTML = "";
    return;
  }

  svg.classList.remove("hidden");
  const W = 272;
  const H = 336;
  const cx = W * 0.5;
  const cy = H * 0.5;
  const distMm = Math.hypot(est.dx_mm, est.dy_mm);
  const parts: string[] = [];

  // Layer 1 (Optional): Color-coded top-24 skin landmark constellation & tether lines
  if (showLandmarks && est.landmarks && est.landmarks.length > 0) {
    const lmLines: string[] = [];
    const lmDots: string[] = [];
    for (const lm of est.landmarks) {
      const rx = lm.ref_x * W;
      const ry = lm.ref_y * H;
      const lx = lm.live_x * W;
      const ly = lm.live_y * H;
      const resid = Math.hypot(lx - rx, ly - ry);
      const aligned = est.state === "locked" || resid < 4.5;
      const dotColor = aligned ? "#34d399" : lm.matched ? "#f59e0b" : "#94a3b8";

      if (resid >= 1.5) {
        lmLines.push(
          `<line x1="${lx.toFixed(1)}" y1="${ly.toFixed(1)}" x2="${rx.toFixed(1)}" y2="${ry.toFixed(1)}" stroke="${dotColor}" stroke-opacity="0.6" stroke-width="1.2" stroke-dasharray="${lm.matched ? "" : "2 2"}" />`
        );
      }
      // Target reference ring (cyan) + live landmark dot (amber -> emerald on lock)
      lmDots.push(
        `<circle cx="${rx.toFixed(1)}" cy="${ry.toFixed(1)}" r="3.4" fill="none" stroke="#38bdf8" stroke-opacity="0.85" stroke-width="1.2" />` +
          `<circle cx="${lx.toFixed(1)}" cy="${ly.toFixed(1)}" r="2.6" fill="${dotColor}" stroke="rgba(0,0,0,0.65)" stroke-width="0.9" />`
      );
    }
    parts.push(`<g class="gv-landmarks">${lmLines.join("")}${lmDots.join("")}</g>`);
  }

  if (est.state === "locked") {
    parts.push(`
      <g transform="translate(${cx}, ${cy})">
        <circle cx="0" cy="0" r="42" fill="none" stroke="rgba(0,0,0,0.55)" stroke-width="5.5" />
        <circle cx="0" cy="0" r="42" fill="none" stroke="#34d399" stroke-width="2.8" />
        <path d="M -13 1 L -4 10 L 15 -9" fill="none" stroke="rgba(0,0,0,0.6)" stroke-width="5.5" stroke-linecap="round" stroke-linejoin="round" />
        <path d="M -13 1 L -4 10 L 15 -9" fill="none" stroke="#34d399" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" />
        <rect x="-72" y="106" width="144" height="24" rx="12" fill="rgba(16, 24, 20, 0.84)" stroke="#34d399" stroke-width="1.1" />
        <text x="0" y="122" text-anchor="middle" fill="#a7f3d0" font-size="10.5" font-weight="600" font-family="system-ui, sans-serif">Aligned · Hold steady</text>
      </g>
    `);
    svg.innerHTML = parts.join("");
    return;
  }

  const color = est.state === "aligning" ? "#38bdf8" : "#f59e0b";
  const textFill = est.state === "aligning" ? "#e0f2fe" : "#fef3c7";

  // Layer 2: Floating Docking Target Brackets offset by (dx_px, dy_px, dtheta_deg)
  const dockX = Math.max(-72, Math.min(72, est.dx_px));
  const dockY = Math.max(-88, Math.min(88, est.dy_px));
  const b = 34;
  const t = 11;
  parts.push(`
    <g transform="translate(${(cx + dockX).toFixed(1)}, ${(cy + dockY).toFixed(1)}) rotate(${est.dtheta_deg.toFixed(1)})" opacity="0.88">
      <path d="M ${-b} ${-b + t} L ${-b} ${-b} L ${-b + t} ${-b} M ${b - t} ${-b} L ${b} ${-b} L ${b} ${-b + t} M ${b} ${b - t} L ${b} ${b} L ${b - t} ${b} M ${-b + t} ${b} L ${-b} ${b} L ${-b} ${b - t}"
            fill="none" stroke="rgba(0,0,0,0.55)" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round" />
      <path d="M ${-b} ${-b + t} L ${-b} ${-b} L ${-b + t} ${-b} M ${b - t} ${-b} L ${b} ${-b} L ${b} ${-b + t} M ${b} ${b - t} L ${b} ${b} L ${b - t} ${b} M ${-b + t} ${b} L ${-b} ${b} L ${-b} ${b - t}"
            fill="none" stroke="${color}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" />
      <circle cx="0" cy="0" r="3" fill="${color}" />
    </g>
  `);

  // Layer 3: Fixed Center Origin Reticle + Directional Arrow + Rotation Arc + Cue Pill
  const centerParts: string[] = [];
  centerParts.push(
    `<circle cx="0" cy="0" r="9" fill="rgba(0,0,0,0.35)" stroke="${color}" stroke-width="1.8" stroke-dasharray="3 2" />`
  );

  if (distMm >= 0.25) {
    const angleDeg = (Math.atan2(est.dy_mm, est.dx_mm) * 180) / Math.PI;
    const len = Math.max(24, Math.min(92, distMm * 22));
    const shaftEnd = len - 12;
    centerParts.push(`
      <g transform="rotate(${angleDeg.toFixed(1)})">
        <line x1="11" y1="0" x2="${shaftEnd.toFixed(1)}" y2="0" stroke="rgba(0,0,0,0.65)" stroke-width="6.5" stroke-linecap="round" />
        <polygon points="${len.toFixed(1)},0 ${(shaftEnd - 3).toFixed(1)},-9 ${(shaftEnd - 3).toFixed(1)},9" fill="rgba(0,0,0,0.65)" />
        <line x1="11" y1="0" x2="${shaftEnd.toFixed(1)}" y2="0" stroke="${color}" stroke-width="3.4" stroke-linecap="round" />
        <polygon points="${len.toFixed(1)},0 ${(shaftEnd - 1).toFixed(1)},-7 ${(shaftEnd - 1).toFixed(1)},7" fill="${color}" />
      </g>
    `);
  }

  if (Math.abs(est.dtheta_deg) >= 2.0) {
    const cw = est.dtheta_deg > 0;
    const arcPath = cw
      ? "M -38 -52 A 64 64 0 0 1 38 -52"
      : "M 38 -52 A 64 64 0 0 0 -38 -52";
    const tipX = cw ? 38 : -38;
    const headPts = cw
      ? `${tipX + 5},-48 ${tipX - 5},-58 ${tipX - 3},-45`
      : `${tipX - 5},-48 ${tipX + 5},-58 ${tipX + 3},-45`;
    centerParts.push(`
      <path d="${arcPath}" fill="none" stroke="rgba(0,0,0,0.6)" stroke-width="5" stroke-linecap="round" />
      <path d="${arcPath}" fill="none" stroke="${color}" stroke-width="2.5" stroke-linecap="round" />
      <polygon points="${headPts}" fill="${color}" />
      <rect x="-32" y="-88" width="64" height="19" rx="9.5" fill="rgba(15, 23, 42, 0.84)" stroke="${color}" stroke-width="1" />
      <text x="0" y="-75" text-anchor="middle" fill="${textFill}" font-size="10" font-weight="600" font-family="system-ui, sans-serif">${cw ? "↻" : "↺"} ${Math.abs(est.dtheta_deg).toFixed(0)}°</text>
    `);
  }

  const cue = formatMoveCue(est.dx_mm, est.dy_mm, est.dtheta_deg);
  centerParts.push(`
    <rect x="-102" y="108" width="204" height="24" rx="12" fill="rgba(15, 23, 42, 0.86)" stroke="${color}" stroke-width="1.1" />
    <text x="0" y="124" text-anchor="middle" fill="${textFill}" font-size="10.5" font-weight="600" font-family="system-ui, sans-serif">${escapeHtml(cue)}</text>
  `);

  parts.push(`<g transform="translate(${cx}, ${cy})">${centerParts.join("")}</g>`);
  svg.innerHTML = parts.join("");
}

function updateGuidanceHud(): void {
  const ghost = document.querySelector<HTMLCanvasElement>("#ghost-canvas");
  const hud = document.querySelector<HTMLDivElement>("#guidance-hud");
  const vecSvg = document.querySelector<SVGSVGElement>("#guidance-vector-overlay");
  const s = state.scan;
  if (!ghost || !hud) return;

  if (!s.guidanceEnabled) {
    ghost.classList.add("hidden");
    hud.classList.add("hidden");
    if (vecSvg) renderGuidanceVectorSvg(vecSvg, null, false, s.guidanceShowLandmarks);
    return;
  }

  const est = s.guidanceEstimate;
  hud.classList.remove("hidden");
  if (vecSvg) renderGuidanceVectorSvg(vecSvg, est, true, s.guidanceShowLandmarks);

  if (!est) {
    ghost.classList.add("hidden");
    hud.dataset.state = "searching";
    hud.innerHTML = `<span class="guide-ring"></span><span>Searching reference…</span>`;
    return;
  }

  hud.dataset.state = est.state;
  const distMm = Math.hypot(est.dx_mm, est.dy_mm);
  const hArrow = est.dx_mm > 0.3 ? "→" : est.dx_mm < -0.3 ? "←" : "•";
  const vArrow = est.dy_mm > 0.3 ? "↓" : est.dy_mm < -0.3 ? "↑" : "•";
  const rArrow = est.dtheta_deg > 1.0 ? "↻" : est.dtheta_deg < -1.0 ? "↺" : "•";
  const title =
    est.state === "locked"
      ? "LOCKED"
      : est.state === "aligning"
        ? "ALIGNING"
        : est.state === "near"
          ? "NEAR"
          : "SEARCHING";

  hud.innerHTML = `
    <span class="guide-ring"></span>
    <span class="guide-state">${title}</span>
    <span class="guide-vec">${hArrow} ${Math.abs(est.dx_mm).toFixed(1)} mm · ${vArrow} ${Math.abs(est.dy_mm).toFixed(1)} mm · ${rArrow} ${Math.abs(est.dtheta_deg).toFixed(0)}°</span>
    <span class="guide-meta">${escapeHtml(est.matched_label)} · NCC ${est.ncc.toFixed(2)} · Δ${distMm.toFixed(1)} mm</span>
  `;

  // Render warped reference ghost onto overlay canvas
  const refCanvas = ghostBitmapCache.get(est.matched_scan_id);
  const ctx = ghost.getContext("2d");
  if (refCanvas && ctx && est.state !== "searching") {
    ghost.classList.remove("hidden");
    ghost.style.opacity = String(s.guidanceOpacity);
    ctx.clearRect(0, 0, ghost.width, ghost.height);
    const sx = ghost.width / refCanvas.width;
    const sy = ghost.height / refCanvas.height;
    const cx = ghost.width * 0.5;
    const cy = ghost.height * 0.5;
    ctx.save();
    ctx.translate(cx + est.dx_px * sx, cy + est.dy_px * sy);
    ctx.rotate((est.dtheta_deg * Math.PI) / 180);
    ctx.translate(-cx, -cy);
    ctx.drawImage(refCanvas, 0, 0, ghost.width, ghost.height);
    ctx.restore();
  } else {
    ghost.classList.add("hidden");
  }
}

async function handleDiscoverServer(url: string): Promise<void> {
  state.profile.serverUrl = url.trim();
  state.discoveryError = null;
  state.discoveryStatus = `Querying ${state.profile.serverUrl}/api/v1/capabilities...`;
  render();

  try {
    const caps = await discoverServer(state.profile.serverUrl);
    state.capabilities = caps;
    state.discoveryStatus = `Connected to loupe-server v${caps.server_version} (${caps.storage_mode})`;
  } catch (err) {
    state.discoveryStatus = null;
    state.discoveryError =
      err instanceof Error ? err.message : "Failed to discover server capabilities.";
  }
  render();
}

function revokeLocalAnalysisUrls(): void {
  for (const url of Object.values(state.localAnalysisMaps)) {
    try {
      URL.revokeObjectURL(url);
    } catch {
      // ignore
    }
  }
  state.localAnalysisMaps = {};
}

function revokeCompareUrls(): void {
  if (state.compareBaselineUrl) {
    try {
      URL.revokeObjectURL(state.compareBaselineUrl);
    } catch {
      // ignore
    }
    state.compareBaselineUrl = null;
  }
  if (state.compareFollowupUrl) {
    try {
      URL.revokeObjectURL(state.compareFollowupUrl);
    } catch {
      // ignore
    }
    state.compareFollowupUrl = null;
  }
}

function revokeFrameGalleryUrls(): void {
  for (const url of Object.values(state.frameGalleryUrls)) {
    if (!url.startsWith("blob:")) continue;
    try {
      URL.revokeObjectURL(url);
    } catch {
      // ignore
    }
  }
  state.frameGalleryUrls = {};
}

async function handlePreviewLocalCapture(path: string): Promise<void> {
  revokeFrameGalleryUrls();
  state.selectedCapturePath = path;
  state.frameGallery = null;
  state.frameGalleryActive = "";
  state.frameGalleryBusy = true;
  state.frameGalleryError = null;
  render();
  try {
    const gallery = await inspectLocalCaptureFrames(path);
    state.frameGallery = gallery;
    const preferred =
      gallery.frames.find((f) => f.name === "05_CROSS_POL") ??
      gallery.frames.find((f) => f.name === "01_WHITE_N") ??
      gallery.frames[0];
    state.frameGalleryActive = preferred ? preferred.name : "";
    const urls: Record<string, string> = {};
    await Promise.all(
      gallery.frames.map((f) =>
        getLocalAnalysisMapUrl(gallery.gallery_id, f.name)
          .then((u) => {
            urls[f.name] = u;
          })
          .catch(() => {})
      )
    );
    state.frameGalleryUrls = urls;
  } catch (err) {
    state.frameGalleryError =
      err instanceof Error ? err.message : "Failed to load burst frame previews.";
  } finally {
    state.frameGalleryBusy = false;
    render();
  }
}

async function handleAnalyzeLocalPath(path: string): Promise<void> {
  revokeLocalAnalysisUrls();
  state.localAnalysisBusy = true;
  state.localAnalysisError = null;
  render();
  try {
    const summary = await analyzeLocalCapture(path);
    state.localAnalysis = summary;
    state.localAnalysisActiveMap = summary.map_names.includes("xpol_rgb")
      ? "xpol_rgb"
      : summary.map_names[0] || "";
    const urls: Record<string, string> = {};
    await Promise.all(
      summary.map_names.map((name) =>
        getLocalAnalysisMapUrl(summary.analysis_id, name)
          .then((u) => {
            urls[name] = u;
          })
          .catch(() => {})
      )
    );
    state.localAnalysisMaps = urls;
    recordLocalAnalysisHistory(summary);
    state.statusBanner = `Analyzed ${summary.frame_count} frames locally in ${summary.elapsed_ms.toFixed(0)} ms.`;
  } catch (err) {
    state.localAnalysisError = err instanceof Error ? err.message : "Local analysis failed.";
  } finally {
    state.localAnalysisBusy = false;
    render();
  }
}

async function handleCompareLocalScans(): Promise<void> {
  if (!state.compareBaselinePath || !state.compareFollowupPath) return;
  revokeCompareUrls();
  state.compareBusy = true;
  state.compareError = null;
  render();
  try {
    const res = await compareLocalCaptures(
      state.compareBaselinePath,
      state.compareFollowupPath
    );
    state.compareResult = res;
    const [bUrl, fUrl] = await Promise.all([
      getLocalAnalysisMapUrl(res.comparison_id, "baseline_xpol"),
      getLocalAnalysisMapUrl(res.comparison_id, "followup_aligned_xpol"),
    ]);
    state.compareBaselineUrl = bUrl;
    state.compareFollowupUrl = fUrl;
    state.compareSwipePct = 50;
  } catch (err) {
    state.compareError = err instanceof Error ? err.message : "Comparison failed.";
  } finally {
    state.compareBusy = false;
    render();
  }
}

function localMapLabel(name: string): string {
  switch (name) {
    case "xpol_rgb":
      return "Cross-Pol";
    case "melanin_map":
      return "Melanin";
    case "erythema_map":
      return "Redness";
    case "fluorescence_405nm":
      return "Porphyrin";
    case "normal_map":
      return "Normals";
    case "relief_map":
      return "3D Relief";
    case "specular":
      return "Shine";
    default:
      return name.replaceAll("_", " ");
  }
}

async function handleRefreshCaptures(): Promise<void> {
  try {
    state.captures = await listLocalCaptures(state.capturesDir);
    await handleRefreshGuidanceCandidates();
    if (!state.compareBaselinePath && state.scan.guidanceCandidates.length > 0) {
      state.compareBaselinePath =
        state.scan.guidanceCandidates[Math.min(1, state.scan.guidanceCandidates.length - 1)].path;
    }
    if (!state.compareFollowupPath && state.scan.guidanceCandidates.length > 0) {
      state.compareFollowupPath = state.scan.guidanceCandidates[0].path;
    }
    state.statusBanner = `Loaded ${state.captures.length} local .loupe archive(s).`;
  } catch (err) {
    state.statusBanner =
      err instanceof Error ? err.message : "Failed to scan local captures.";
  }
  render();
}

async function handleVerifyArchivePath(path: string): Promise<void> {
  state.verifyPathInput = path;
  state.verifyResult = null;
  state.verifyError = null;
  render();

  try {
    state.verifyResult = await verifyLoupeArchive(path);
  } catch (err) {
    state.verifyError =
      err instanceof Error ? err.message : "Verification failed.";
  }
  render();
}

async function refreshCloudData(): Promise<void> {
  if (!state.profile.authenticated || state.profile.localOnlyMode) return;
  await Promise.all([
    handleRefreshCloudDevices(),
    handleRefreshBodySites(),
    handleRefreshCloudCaptures(),
    handleRefreshUploadQueue(),
  ]);
}

async function handleRefreshUploadQueue(): Promise<void> {
  try {
    state.uploadQueue = await listUploadQueue();
  } catch (err) {
    state.uploadQueueError =
      err instanceof Error ? err.message : "Failed to load upload queue.";
  }
  render();
}

async function handleEnqueueUpload(path: string): Promise<void> {
  state.uploadQueueError = null;
  try {
    await enqueueUpload(path, state.selectedBodySiteId || undefined);
    state.uploadQueue = await listUploadQueue();
    state.statusBanner = "Added archive to offline sync queue.";
  } catch (err) {
    state.uploadQueueError =
      err instanceof Error ? err.message : "Failed to enqueue archive.";
  }
  render();
}

async function handleProcessUploadQueue(): Promise<void> {
  state.uploadQueueBusy = true;
  state.uploadQueueError = null;
  render();
  try {
    state.uploadQueue = await processUploadQueue();
    await handleRefreshCloudCaptures();
    const pendingCount = state.uploadQueue.filter((i) => i.status !== "completed").length;
    state.statusBanner =
      pendingCount === 0
        ? "Offline sync queue cleared."
        : `Sync finished (${pendingCount} item(s) remaining).`;
  } catch (err) {
    state.uploadQueueError =
      err instanceof Error ? err.message : "Offline queue sync failed.";
  } finally {
    state.uploadQueueBusy = false;
    render();
  }
}

async function handleRemoveQueueItem(id: string): Promise<void> {
  try {
    state.uploadQueue = await removeUploadQueueItem(id);
  } catch (err) {
    state.uploadQueueError =
      err instanceof Error ? err.message : "Failed to remove queued item.";
  }
  render();
}

async function handleClaimConnectedDevice(): Promise<void> {
  state.claimingDevice = true;
  state.claimStatus = null;
  state.cloudDevicesError = null;
  render();
  try {
    const claimed = await claimConnectedDevice(state.claimNickname || undefined);
    state.claimStatus = `Claimed ${claimed.nickname ?? claimed.serial_number} (counter #${claimed.last_counter}).`;
    state.claimNickname = "";
    await handleRefreshCloudDevices();
  } catch (err) {
    state.cloudDevicesError =
      err instanceof Error ? err.message : "Device claiming failed.";
  } finally {
    state.claimingDevice = false;
    render();
  }
}

function recordLocalAnalysisHistory(summary: LocalAnalysisSummary): void {
  const sourceName = summary.source_path.split(/[\\/]/).pop() ?? summary.source_path;
  const site = state.bodySites.find((s) => s.id === state.selectedBodySiteId)?.label ?? null;
  const next: AnalysisHistoryPoint = {
    id: summary.analysis_id,
    timestamp_utc: new Date().toISOString(),
    source_name: sourceName,
    body_site_label: site,
    scores: { ...summary.scores },
  };
  const filtered = state.analysisHistory.filter((p) => p.id !== next.id);
  state.analysisHistory = [...filtered, next].slice(-60);
  saveAnalysisHistory(state.analysisHistory);
}

async function handleExportCsv(): Promise<void> {
  const rows: string[] = [
    "timestamp_utc,source,body_site,pigmentation,redness,texture_pores,fluorescence,shine,hydration",
  ];
  for (const pt of state.analysisHistory) {
    const s = pt.scores;
    rows.push(
      [
        pt.timestamp_utc,
        `"${pt.source_name.replaceAll('"', '""')}"`,
        `"${(pt.body_site_label ?? "").replaceAll('"', '""')}"`,
        s.pigmentation.toFixed(1),
        s.redness.toFixed(1),
        s.texture_pores.toFixed(1),
        s.fluorescence.toFixed(1),
        s.shine.toFixed(1),
        s.hydration !== null ? s.hydration.toFixed(1) : "",
      ].join(",")
    );
  }
  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  try {
    const saved = await exportAnalysisReport(`loupe-cosmetic-trends-${stamp}.csv`, rows.join("\n"));
    state.exportStatus = `Exported CSV: ${saved}`;
  } catch (err) {
    state.exportStatus = err instanceof Error ? err.message : "CSV export failed.";
  }
  render();
}

async function handleExportHtmlReport(): Promise<void> {
  const latest = state.localAnalysis;
  const rowsHtml = state.analysisHistory
    .slice()
    .reverse()
    .map(
      (pt) => `
      <tr>
        <td>${escapeHtml(pt.timestamp_utc.slice(0, 19).replace("T", " "))}</td>
        <td>${escapeHtml(pt.source_name)}</td>
        <td>${pt.scores.pigmentation.toFixed(0)}</td>
        <td>${pt.scores.redness.toFixed(0)}</td>
        <td>${pt.scores.texture_pores.toFixed(0)}</td>
        <td>${pt.scores.fluorescence.toFixed(0)}</td>
        <td>${pt.scores.shine.toFixed(0)}</td>
      </tr>`
    )
    .join("");
  const htmlDoc = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<title>Loupe Cosmetic Appearance Report</title>
<style>
  body { font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; margin: 32px; color: #191918; }
  h1 { font-size: 22px; margin-bottom: 4px; }
  .sub { color: #666; font-size: 13px; margin-bottom: 24px; }
  table { border-collapse: collapse; width: 100%; margin-top: 12px; font-size: 13px; }
  th, td { border-bottom: 1px solid #ddd; padding: 8px 10px; text-align: left; }
  .note { margin-top: 24px; font-size: 12px; color: #555; padding: 10px; border: 1px solid #ddd; border-radius: 6px; }
</style>
</head>
<body>
  <h1>Loupe Cosmetic Appearance Report</h1>
  <div class="sub">Generated ${escapeHtml(new Date().toISOString())} · Strictly cosmetic appearance metrics</div>
  ${
    latest
      ? `<p><strong>Latest scan:</strong> ${escapeHtml(latest.source_path)} (${latest.width}×${latest.height}, ${latest.frame_count} frames)</p>`
      : ""
  }
  <table>
    <thead>
      <tr><th>Timestamp (UTC)</th><th>Source</th><th>Pigmentation</th><th>Redness</th><th>Texture &amp; Pores</th><th>Fluorescence</th><th>Shine</th></tr>
    </thead>
    <tbody>${rowsHtml || '<tr><td colspan="7">No local analysis entries recorded yet.</td></tr>'}</tbody>
  </table>
  <div class="note">Cosmetic appearance insights only — not a medical evaluation, diagnosis, or treatment recommendation.</div>
</body>
</html>`;
  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  try {
    const saved = await exportAnalysisReport(`loupe-cosmetic-report-${stamp}.html`, htmlDoc);
    state.exportStatus = `Exported printable HTML report: ${saved}`;
  } catch (err) {
    state.exportStatus = err instanceof Error ? err.message : "Report export failed.";
  }
  render();
}

async function hydrateCloudSession(): Promise<void> {
  try {
    const sess = await getCloudSession();
    if (sess.server_url) {
      state.profile.serverUrl = sess.server_url;
    }
    state.profile.authenticated = sess.authenticated;
    state.authUser = sess.user;
    state.profile.email = sess.user?.email ?? null;
    if (sess.authenticated) {
      await refreshCloudData();
    }
    render();
  } catch {
    // ignore initial hydration errors
  }
}

async function handleRequestAiFeedback(): Promise<void> {
  const local = state.localAnalysis;
  const cloudRes = state.selectedResults?.results.find(
    (r) => Object.keys(r.metrics_json ?? {}).length > 0
  );
  const metrics = local
    ? { ...local.scores, ...local.metrics }
    : cloudRes
      ? cloudRes.metrics_json
      : {};
  if (Object.keys(metrics).length === 0) {
    state.aiError = "Run a local analysis or open a processed cloud capture first.";
    render();
    return;
  }
  const siteLabel =
    state.bodySites.find((s) => s.id === state.selectedBodySiteId)?.label ?? undefined;
  state.aiBusy = true;
  state.aiError = null;
  state.aiFeedback = null;
  render();
  try {
    state.aiFeedback = await requestAiFeedback({
      bodySiteLabel: siteLabel,
      metrics,
      userQuestion: state.aiQuestion || undefined,
      byoApiKey: state.aiByoKey || undefined,
    });
  } catch (err) {
    state.aiError = err instanceof Error ? err.message : "AI feedback request failed.";
  } finally {
    state.aiBusy = false;
    render();
  }
}

async function handleAuthSubmit(
  email: string,
  password: string,
  displayName?: string
): Promise<void> {
  state.authBusy = true;
  state.authError = null;
  state.authNotice = null;
  state.statusBanner = null;
  render();

  try {
    if (state.authMode === "forgot") {
      state.authNotice = await authForgotPassword(state.profile.serverUrl, email);
      return;
    }
    const sess =
      state.authMode === "register"
        ? await authRegister(state.profile.serverUrl, email, password, displayName)
        : await authLogin(state.profile.serverUrl, email, password);
    state.profile.serverUrl = sess.server_url;
    state.profile.authenticated = sess.authenticated;
    state.authUser = sess.user;
    state.profile.email = sess.user?.email ?? email;
    state.statusBanner =
      state.authMode === "register"
        ? `Account created and signed in as ${state.profile.email}.`
        : `Signed in as ${state.profile.email}.`;
    await refreshCloudData();
  } catch (err) {
    state.authError = err instanceof Error ? err.message : "Authentication failed.";
  } finally {
    state.authBusy = false;
    render();
  }
}

function revokeArtifactUrls(): void {
  for (const url of Object.values(state.artifactUrls)) {
    try {
      URL.revokeObjectURL(url);
    } catch {
      // ignore
    }
  }
  state.artifactUrls = {};
}

function artifactLabel(name: string): string {
  switch (name) {
    case "xpol_rgb":
      return "Cross-Polarized RGB";
    case "ppol_rgb":
      return "Parallel-Polarized RGB";
    case "specular":
      return "Specular Map";
    case "nir":
      return "NIR (850 nm)";
    case "fluorescence_405nm":
      return "Fluorescence (405 nm)";
    case "normal_map":
      return "Surface Normals (PS)";
    default:
      return name.replaceAll("_", " ");
  }
}

async function handleAuthLogout(): Promise<void> {
  try {
    await authLogout();
  } catch {
    // ignore
  }
  revokeArtifactUrls();
  state.profile.authenticated = false;
  state.authUser = null;
  state.cloudDevices = [];
  state.bodySites = [];
  state.cloudSiteFilterId = "";
  state.cloudCaptures = [];
  state.selectedResults = null;
  state.statusBanner = "Signed out.";
  render();
}

async function handleRefreshCloudDevices(): Promise<void> {
  if (!state.profile.authenticated) return;
  state.cloudDevicesLoading = true;
  state.cloudDevicesError = null;
  render();
  try {
    state.cloudDevices = await listCloudDevices();
  } catch (err) {
    state.cloudDevicesError =
      err instanceof Error ? err.message : "Failed to load devices.";
  } finally {
    state.cloudDevicesLoading = false;
    render();
  }
}

async function handleUnlinkCloudDevice(deviceId: string): Promise<void> {
  const password = window.prompt("Confirm your account password to unlink this instrument:");
  if (!password) return;
  try {
    const dev = await unlinkCloudDevice(deviceId, password);
    state.statusBanner = `Unlinked ${dev.serial_number} from your account.`;
    await handleRefreshCloudDevices();
  } catch (err) {
    state.cloudDevicesError =
      err instanceof Error ? err.message : "Failed to unlink device.";
    render();
  }
}

async function handleRefreshBodySites(): Promise<void> {
  if (!state.profile.authenticated) return;
  try {
    state.bodySites = await listBodySites();
    if (
      state.selectedBodySiteId &&
      !state.bodySites.some((s) => s.id === state.selectedBodySiteId)
    ) {
      state.selectedBodySiteId = "";
    }
  } catch {
    // ignore non-critical refresh error
  }
}

async function handleCreateBodySite(label: string, notes?: string): Promise<void> {
  const trimmed = label.trim();
  if (!trimmed) return;
  try {
    const created = await createBodySite(trimmed, notes);
    state.bodySites = [created, ...state.bodySites];
    state.selectedBodySiteId = created.id;
    state.statusBanner = `Created body site "${created.label}".`;
  } catch (err) {
    state.cloudCapturesError =
      err instanceof Error ? err.message : "Failed to create body site.";
  }
  render();
}

async function handleRefreshCloudCaptures(): Promise<void> {
  if (!state.profile.authenticated) return;
  state.cloudCapturesLoading = true;
  state.cloudCapturesError = null;
  render();
  try {
    state.cloudCaptures = await listCloudCaptures(state.cloudSiteFilterId || undefined);
  } catch (err) {
    state.cloudCapturesError =
      err instanceof Error ? err.message : "Failed to load cloud captures.";
  } finally {
    state.cloudCapturesLoading = false;
    render();
  }
}

async function handleUploadLocalCapture(path: string): Promise<void> {
  state.uploadingPath = path;
  state.cloudCapturesError = null;
  render();
  try {
    const resp = await uploadCaptureFile(path, state.selectedBodySiteId || undefined);
    state.statusBanner = `Uploaded capture #${resp.capture.capture_counter} (job #${resp.job_id} queued).`;
    await handleRefreshCloudCaptures();
    await handleViewCaptureResults(resp.capture.id);
  } catch (err) {
    const msg = err instanceof Error ? err.message : "Upload failed.";
    if (isTauriRuntime()) {
      try {
        await enqueueUpload(path, state.selectedBodySiteId || undefined);
        state.uploadQueue = await listUploadQueue();
        state.cloudCapturesError = `${msg} — queued for offline retry.`;
      } catch {
        state.cloudCapturesError = msg;
      }
    } else {
      state.cloudCapturesError = msg;
    }
  } finally {
    state.uploadingPath = null;
    render();
  }
}

async function handleViewCaptureResults(captureId: string): Promise<void> {
  revokeArtifactUrls();
  state.resultsLoading = true;
  state.cloudCapturesError = null;
  render();
  try {
    const resp = await getCaptureResults(captureId);
    state.selectedResults = resp;

    const urls: Record<string, string> = {};
    const fetches: Promise<void>[] = [];
    for (const r of resp.results) {
      const names = Object.keys(r.artifacts_json ?? {});
      for (const name of names) {
        const key = `${r.id}:${name}`;
        fetches.push(
          getResultArtifactUrl(resp.capture.id, r.id, name)
            .then((u) => {
              urls[key] = u;
            })
            .catch(() => {
              // ignore individual artifact load errors
            })
        );
      }
    }
    if (fetches.length > 0) {
      await Promise.all(fetches);
      state.artifactUrls = urls;
    }
  } catch (err) {
    state.cloudCapturesError =
      err instanceof Error ? err.message : "Failed to fetch analysis results.";
  } finally {
    state.resultsLoading = false;
    render();
  }
}

function renderThemeIcon(theme: "light" | "dark"): string {
  if (theme === "dark") {
    return `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/></svg>`;
  }
  return `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/></svg>`;
}

function renderTopbar(activeTheme: "light" | "dark"): string {
  const s = state.scan;
  const statusClass =
    s.connection === "connected"
      ? "ok"
      : s.connection === "connecting"
        ? "warn"
        : "";
  const statusText =
    s.connection === "connected"
      ? escapeHtml(s.hello?.serial || "CONNECTED")
      : s.connection === "connecting"
        ? "LINKING"
        : "STANDBY";

  const themeLabel =
    state.themeMode === "auto"
      ? activeTheme === "dark"
        ? "Obsidian"
        : "Porcelain"
      : state.themeMode === "dark"
        ? "Dark"
        : "Light";

  return `
    <header class="topbar">
      <div class="brand">
        <span class="brand-mark" aria-hidden="true">
          <svg viewBox="0 0 512 512" width="21" height="21">
            <g fill="none" stroke="currentColor" stroke-width="18" stroke-linecap="round" stroke-linejoin="round">
              <circle cx="256" cy="256" r="240.00"/>
              <circle cx="256" cy="256" r="45.71"/>
              <path d="M 256.00 102.49 C 327.85 102.49, 391.24 147.55, 413.13 190.91 C 344.78 203.93, 332.03 138.75, 256.00 138.75 C 179.97 138.75, 167.22 203.93, 98.87 190.91 C 120.76 147.55, 184.15 102.49, 256.00 102.49 Z"/>
              <path d="M 256.00 409.51 C 327.85 409.51, 391.24 364.45, 413.13 321.09 C 344.78 308.07, 332.03 373.25, 256.00 373.25 C 179.97 373.25, 167.22 308.07, 98.87 321.09 C 120.76 364.45, 184.15 409.51, 256.00 409.51 Z"/>
            </g>
          </svg>
        </span>
        <span>loupe</span>
      </div>
      <div class="topbar-meta">
        <span class="status-inline ${statusClass}">
          <span class="status-dot"></span>
          <span>${statusText}</span>
        </span>
        <span class="topbar-divider" aria-hidden="true"></span>
        <button id="btn-theme-toggle" class="theme-toggle" type="button" title="Switch Light / Dark Theme">
          ${renderThemeIcon(activeTheme)}
          <span>${themeLabel}</span>
        </button>
      </div>
    </header>
  `;
}

function renderNav(): string {
  const tabs: Array<{ id: AppTab; label: string; count?: number; icon: string }> = [
    {
      id: "scan",
      label: "Scan",
      icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="2.5"/><path d="M12 3v2M12 19v2M3 12h2M19 12h2"/></svg>`,
    },
    {
      id: "captures",
      label: "Captures",
      count: state.captures.length,
      icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="1.5"/><path d="M3 10h18M9 10v10"/></svg>`,
    },
    {
      id: "devices",
      label: "Devices",
      count: state.cloudDevices.length + (state.scan.connection === "connected" ? 1 : 0),
      icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="3" width="14" height="18" rx="2"/><circle cx="12" cy="11" r="3"/><path d="M10 17h4"/></svg>`,
    },
    {
      id: "auth",
      label: "Server",
      icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="6" rx="1"/><rect x="3" y="14" width="18" height="6" rx="1"/><path d="M7 7h.01M7 17h.01"/></svg>`,
    },
    {
      id: "settings",
      label: "Settings",
      icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M4 17h16"/><circle cx="9" cy="7" r="2" fill="var(--bg)"/><circle cx="15" cy="17" r="2" fill="var(--bg)"/></svg>`,
    },
  ];
  return `
    <nav class="nav" aria-label="Primary navigation">
      ${tabs
        .map(
          (t) =>
            `<button data-tab="${t.id}" class="${state.tab === t.id ? "active" : ""}" type="button">
              ${t.icon}
              <span>${t.label}</span>
              ${t.count !== undefined ? `<span class="nav-count">${t.count}</span>` : ""}
            </button>`
        )
        .join("")}
    </nav>
  `;
}

function renderScanView(): string {
  const s = state.scan;
  const connected = s.connection === "connected";
  const connecting = s.connection === "connecting";
  const tauri = isTauriRuntime();

  return `
    <div id="scan-alert-box">
      ${s.error ? `<div class="alert err">${escapeHtml(s.error)}</div>` : ""}
      ${!s.error && s.statusNote && s.statusKind ? `<div class="alert ${s.statusKind}">${escapeHtml(s.statusNote)}</div>` : ""}
    </div>

    <div class="scan-layout">
      <!-- Optical Viewport -->
      <section class="viewport-card">
        <div class="viewport-toolbar">
          <div class="row">
            <span class="status-inline ${connected ? "ok" : ""}">
              <span class="status-dot"></span>
              <span>${connected ? "LIVE FEED" : "OPTICAL STANDBY"}</span>
            </span>
            ${
              connected
                ? `<span id="board-status-badge" class="tag ${s.hasTofSensor ? "cobalt" : "warn"}">${
                    s.hasTofSensor === true
                      ? "ToF Active"
                      : s.hasTofSensor === false
                        ? "Bench / No ToF"
                        : s.isDkBoard
                          ? "Bench / DK"
                          : "Probing ToF"
                  }</span>`
                : ""
            }
            ${
              s.hello
                ? `<span class="viewport-spec">LUP2 v${s.hello.proto_ver} · fw ${escapeHtml(s.hello.fw_ver)} · ${s.hello.burst_frames}f</span>`
                : `<span class="viewport-spec">VD16GZ · 1.53 MP RGB-IR</span>`
            }
          </div>
          <div class="row">
            <button id="btn-synthetic-pattern" class="btn secondary compact" type="button">
              Test CFA
            </button>
            <button id="btn-toggle-reticle" class="btn secondary compact" type="button">
              Reticle: ${s.showReticle ? "ON" : "OFF"}
            </button>
          </div>
        </div>

        <div class="viewport-stage">
          <canvas id="preview-canvas" width="560" height="680"></canvas>
          <canvas id="ghost-canvas" class="ghost-canvas ${s.guidanceEnabled ? "" : "hidden"}" width="272" height="336"></canvas>
          <svg id="guidance-vector-overlay" class="guidance-vector hidden" viewBox="0 0 272 336" preserveAspectRatio="xMidYMid meet" aria-hidden="true"></svg>

          <div id="guidance-hud" class="guidance-hud ${s.guidanceEnabled ? "" : "hidden"}" data-state="searching"></div>

          <div id="viewport-reticle" class="viewport-reticle ${s.hasFrame && s.showReticle ? "" : "hidden"}">
            <div class="reticle-ring"></div>
          </div>

          <div id="viewport-empty" class="viewport-empty ${s.hasFrame ? "hidden" : ""}">
            <svg viewBox="0 0 512 512" width="54" height="54" aria-hidden="true">
              <g fill="none" stroke="currentColor" stroke-width="14" stroke-linecap="round" stroke-linejoin="round">
                <circle cx="256" cy="256" r="240.00"/>
                <circle cx="256" cy="256" r="45.71"/>
                <path d="M 256.00 102.49 C 327.85 102.49, 391.24 147.55, 413.13 190.91 C 344.78 203.93, 332.03 138.75, 256.00 138.75 C 179.97 138.75, 167.22 203.93, 98.87 190.91 C 120.76 147.55, 184.15 102.49, 256.00 102.49 Z"/>
                <path d="M 256.00 409.51 C 327.85 409.51, 391.24 364.45, 413.13 321.09 C 344.78 308.07, 332.03 373.25, 256.00 373.25 C 179.97 373.25, 167.22 308.07, 98.87 321.09 C 120.76 364.45, 184.15 409.51, 256.00 409.51 Z"/>
              </g>
            </svg>
            <span class="empty-title">No Optical Signal</span>
            <p>
              ${
                tauri
                  ? isMobilePlatform()
                    ? "Join the Loupe Wi-Fi SoftAP and connect to stream live RGB-IR preview."
                    : "Connect Loupe over USB-C or Wi-Fi SoftAP to stream live optical preview."
                  : "Web Preview mode. Click Test CFA to inspect the WebGL2 RGB-IR demosaic shader."
              }
            </p>
          </div>

          <div class="viewport-hud-top">
            <span id="hud-mode" class="hud-chip">IDLE</span>
            <span id="hud-fps" class="hud-chip">— fps</span>
          </div>
          <div class="viewport-hud-bottom">
            <span id="hud-dims" class="hud-chip">—</span>
            <span id="hud-bytes" class="hud-chip">0 frames</span>
          </div>
        </div>
      </section>

      <!-- Control & Telemetry Sidebar -->
      <aside class="scan-sidebar">
        <!-- Connection -->
        <section class="card stack-sm">
          <h3>Connection</h3>
          <div class="segmented">
            <button data-transport="usb" class="${s.transportMode === "usb" ? "active" : ""}" ${connected || connecting ? "disabled" : ""}>USB-C</button>
            <button data-transport="wifi" class="${s.transportMode === "wifi" ? "active" : ""}" ${connected || connecting ? "disabled" : ""}>Wi-Fi SoftAP</button>
          </div>

          ${
            s.transportMode === "wifi"
              ? `
            <div class="field" style="margin-bottom:0;">
              <label for="wifi-addr-input">Device Address</label>
              <input id="wifi-addr-input" type="text" value="${escapeHtml(s.wifiAddr)}" ${connected || connecting ? "disabled" : ""} />
            </div>`
              : ""
          }

          ${
            connected
              ? `<button id="btn-disconnect" class="btn secondary full">Disconnect</button>`
              : `<button id="btn-connect" class="btn full" ${!tauri || connecting ? "disabled" : ""}>${connecting ? "Connecting…" : `Connect ${s.transportMode === "usb" ? "USB-C" : "Wi-Fi"}`}</button>`
          }
        </section>

        <!-- Burst Capture -->
        <section class="card stack-sm">
          <h3>Multispectral Burst</h3>
          <label class="checkbox-row">
            <span>Require skin seal (ToF gate)</span>
            <input id="chk-skin-seal" type="checkbox" ${s.requireSkinSeal ? "checked" : ""} />
          </label>
          <button id="btn-capture-burst" class="btn full" ${!connected || s.burstInProgress ? "disabled" : ""}>
            Capture 12-Frame RAW10 Burst
          </button>
          <div id="burst-status-box"></div>
        </section>

        <!-- Opt-In Guided Re-Scan -->
        <section class="card stack-sm">
          <h3>Guided Re-Scan</h3>
          <label class="checkbox-row">
            <span>Compare with previous scan(s)</span>
            <input id="chk-guidance-en" type="checkbox" ${s.guidanceEnabled ? "checked" : ""} ${!tauri || s.guidanceBusy ? "disabled" : ""} />
          </label>
          ${
            s.guidanceEnabled
              ? `
            <div class="guidance-ref-list">
              ${
                s.guidanceCandidates.length === 0
                  ? `<div class="muted">No saved scans found in ${escapeHtml(state.capturesDir)}.</div>`
                  : s.guidanceCandidates
                      .slice(0, 8)
                      .map(
                        (c, idx) => `
                <label class="checkbox-row guidance-ref-item">
                  <span class="mono">${escapeHtml(c.filename)}${idx === 0 ? " (latest)" : ""}</span>
                  <input type="checkbox" data-guide-ref="${escapeHtml(c.path)}" ${s.guidanceSelectedPaths.includes(c.path) ? "checked" : ""} />
                </label>
              `
                      )
                      .join("")
              }
            </div>
            <div class="slider-row">
              <div class="slider-head">
                <label for="slider-ghost-opacity">Ghost Opacity</label>
                <span id="val-ghost-opacity" class="val">${Math.round(s.guidanceOpacity * 100)}%</span>
              </div>
              <input id="slider-ghost-opacity" type="range" min="0" max="0.6" step="0.05" value="${s.guidanceOpacity}" />
            </div>
            <label class="checkbox-row">
              <span>Show landmark point cloud</span>
              <input id="chk-guidance-landmarks" type="checkbox" ${s.guidanceShowLandmarks ? "checked" : ""} />
            </label>
            <label class="checkbox-row">
              <span>Auto-capture when locked</span>
              <input id="chk-guidance-autocap" type="checkbox" ${s.guidanceAutoCapture ? "checked" : ""} />
            </label>
          `
              : `<div class="muted">${tauri ? "Opt-in SE(2) area matcher (defaults to latest scan)." : "Available in Tauri desktop/mobile runtime."}</div>`
          }
        </section>

        <!-- Live Optics Config -->
        <section class="card stack-sm">
          <h3>Optics &amp; Stream</h3>
          <label class="checkbox-row">
            <span>Stream live preview</span>
            <input id="chk-preview-en" type="checkbox" ${s.previewEnabled ? "checked" : ""} ${!connected ? "disabled" : ""} />
          </label>

          <div>
            <div class="muted" style="margin-bottom:4px;font-family:var(--mono);font-size:10px;text-transform:uppercase;letter-spacing:0.06em;">Resolution</div>
            <div class="segmented">
              <button data-res="${PREVIEW_RES_AUTO}" class="${s.previewRes === PREVIEW_RES_AUTO ? "active" : ""}" ${!connected ? "disabled" : ""}>Auto</button>
              <button data-res="${PREVIEW_RES_FULL_1120}" class="${s.previewRes === PREVIEW_RES_FULL_1120 ? "active" : ""}" ${!connected ? "disabled" : ""}>1120</button>
              <button data-res="${PREVIEW_RES_BINNED_272}" class="${s.previewRes === PREVIEW_RES_BINNED_272 ? "active" : ""}" ${!connected ? "disabled" : ""}>272</button>
            </div>
          </div>

          <div>
            <div class="muted" style="margin-bottom:4px;font-family:var(--mono);font-size:10px;text-transform:uppercase;letter-spacing:0.06em;">Illumination (${lightModeLabel(s.lightMode)})</div>
            <div class="segmented">
              <button data-light="${LIGHT_MODE_WHITE_PAR}" class="${s.lightMode === LIGHT_MODE_WHITE_PAR ? "active" : ""}" ${!connected ? "disabled" : ""}>Par</button>
              <button data-light="${LIGHT_MODE_WHITE_XPOL}" class="${s.lightMode === LIGHT_MODE_WHITE_XPOL ? "active" : ""}" ${!connected ? "disabled" : ""}>X-Pol</button>
              <button data-light="${LIGHT_MODE_WHITE_ALL}" class="${s.lightMode === LIGHT_MODE_WHITE_ALL ? "active" : ""}" ${!connected ? "disabled" : ""}>All</button>
              <button data-light="${LIGHT_MODE_OFF}" class="${s.lightMode === LIGHT_MODE_OFF ? "active" : ""}" ${!connected ? "disabled" : ""}>Off</button>
            </div>
          </div>

          <div class="slider-row">
            <div class="slider-head">
              <label for="slider-quality">JPEG Quality</label>
              <span id="val-quality" class="val">${s.jpegQuality}</span>
            </div>
            <input id="slider-quality" type="range" min="40" max="90" step="5" value="${s.jpegQuality}" ${!connected ? "disabled" : ""} />
          </div>
        </section>

        <!-- Strategy B Demosaic -->
        <section class="card stack-sm">
          <h3>RGB-IR Demosaic</h3>
          <div>
            <div class="muted" style="margin-bottom:4px;font-family:var(--mono);font-size:10px;text-transform:uppercase;letter-spacing:0.06em;">Engine</div>
            <div class="segmented">
              <button data-engine="gpu" class="${!s.demosaicInRust ? "active" : ""}" ${connected || connecting ? "disabled" : ""}>WebGL2 GPU</button>
              <button data-engine="rust" class="${s.demosaicInRust ? "active" : ""}" ${connected || connecting ? "disabled" : ""}>Rust CPU</button>
            </div>
          </div>

          <div>
            <div class="muted" style="margin-bottom:4px;font-family:var(--mono);font-size:10px;text-transform:uppercase;letter-spacing:0.06em;">Gamma Curve</div>
            <div class="segmented">
              <button data-gamma="sqrt" class="${s.gammaMode === "sqrt" ? "active" : ""}">Sqrt</button>
              <button data-gamma="srgb" class="${s.gammaMode === "srgb" ? "active" : ""}">sRGB</button>
              <button data-gamma="linear" class="${s.gammaMode === "linear" ? "active" : ""}">Linear</button>
            </div>
          </div>

          <div class="slider-row">
            <div class="slider-head">
              <label for="slider-ir">IR Subtraction</label>
              <span id="val-ir" class="val">${s.irSubtractWeight.toFixed(3)}</span>
            </div>
            <input id="slider-ir" type="range" min="0" max="0.75" step="0.025" value="${s.irSubtractWeight}" />
          </div>
        </section>

        <!-- Telemetry -->
        <section class="card stack-sm">
          <h3>Instrument Telemetry</h3>
          <div class="telemetry-grid">
            <div class="kpi-tile" data-spec="tof"><span class="k">ToF Distance</span><span id="kpi-tof" class="v">—</span></div>
            <div class="kpi-tile" data-spec="seal"><span class="k">Skin Seal</span><span id="kpi-seal" class="v">—</span></div>
            <div class="kpi-tile" data-spec="thermal"><span class="k">LED Temp</span><span id="kpi-temp" class="v">—</span></div>
            <div class="kpi-tile"><span class="k">Battery</span><span id="kpi-batt" class="v">—</span></div>
            <div class="kpi-tile" data-spec="hydration"><span class="k">Hydration</span><span id="kpi-hyd" class="v">—</span></div>
            <div class="kpi-tile"><span class="k">Transport</span><span id="kpi-xport" class="v">—</span></div>
          </div>
        </section>
      </aside>
    </div>
  `;
}

function renderAuthView(): string {
  const caps = state.capabilities;
  return `
    <div class="grid-2">
      <section class="card">
        <h2>Server Connection</h2>
        <p class="subtitle">
          Connect to Loupe Cloud, point to your own self-hosted <code>loupe-server</code>, or stay 100% offline.
        </p>

        <div class="toggle-box" style="margin-bottom: 14px;">
          <div>
            <strong>Offline / Local-Only Mode</strong>
            <div class="muted">Desktop only — capture, verify, and process locally with zero server.</div>
          </div>
          <input id="offline-toggle" type="checkbox" ${state.profile.localOnlyMode ? "checked" : ""} />
        </div>

        <div class="field">
          <label for="server-url-input">Server URL</label>
          <input
            id="server-url-input"
            type="url"
            value="${escapeHtml(state.profile.serverUrl)}"
            placeholder="https://cloud.loupe.care"
            ${state.profile.localOnlyMode ? "disabled" : ""}
          />
        </div>

        <div class="row" style="margin-bottom: 12px;">
          <button id="discover-btn" class="btn" ${state.profile.localOnlyMode ? "disabled" : ""}>
            Discover Capabilities
          </button>
          <button id="preset-cloud" class="btn secondary" ${state.profile.localOnlyMode ? "disabled" : ""}>
            Loupe Cloud
          </button>
          <button id="preset-local" class="btn secondary" ${state.profile.localOnlyMode ? "disabled" : ""}>
            Self-Hosted Local
          </button>
        </div>

        ${state.discoveryStatus ? `<div class="alert ok">${escapeHtml(state.discoveryStatus)}</div>` : ""}
        ${state.discoveryError ? `<div class="alert err">${escapeHtml(state.discoveryError)}</div>` : ""}

        ${
          caps && !state.profile.localOnlyMode
            ? `
          <div class="kv-grid" style="margin-top: 14px;">
            <div><span class="k">Server Version</span><span class="v">${escapeHtml(caps.server_version)}</span></div>
            <div><span class="k">loupe-core</span><span class="v">${escapeHtml(caps.loupe_core_version)}</span></div>
            <div><span class="k">Storage Mode</span><span class="v">${escapeHtml(caps.storage_mode)}</span></div>
            <div><span class="k">AI Feedback</span><span class="v">${caps.ai_feedback_enabled ? "Enabled" : "Disabled"}</span></div>
            <div><span class="k">Registration</span><span class="v">${caps.registration_open ? "Open" : "Invite Only"}</span></div>
          </div>
        `
            : ""
        }
      </section>

      <section class="card">
        <h2>${
          state.authMode === "register"
            ? "Create Account"
            : state.authMode === "forgot"
              ? "Reset Password"
              : "Account Sign In"
        }</h2>
        <p class="subtitle">
          ${
            state.profile.localOnlyMode
              ? "Offline Local-Only Mode is active. No account is required."
              : state.authMode === "forgot"
                ? `Enter your account email and ${escapeHtml(state.profile.serverUrl)} will send a single-use reset link.`
                : `Authenticating against ${escapeHtml(state.profile.serverUrl)}`
          }
        </p>

        ${
          !state.profile.authenticated && !state.profile.localOnlyMode
            ? `
          <div class="row" style="margin-bottom: 12px; flex-wrap: wrap;">
            <button type="button" id="auth-mode-login" class="btn compact ${state.authMode === "login" ? "" : "secondary"}">Sign In</button>
            <button type="button" id="auth-mode-register" class="btn compact ${state.authMode === "register" ? "" : "secondary"}">Create Account</button>
            <button type="button" id="auth-mode-forgot" class="btn compact ${state.authMode === "forgot" ? "" : "secondary"}">Forgot Password?</button>
          </div>
        `
            : ""
        }

        <form id="login-form">
          ${
            state.authMode === "register" && !state.profile.authenticated
              ? `
            <div class="field">
              <label for="display-name-input">Display Name (optional)</label>
              <input
                id="display-name-input"
                type="text"
                placeholder="Dr. Ada Lovelace"
                ${state.profile.localOnlyMode || state.authBusy ? "disabled" : ""}
              />
            </div>
          `
              : ""
          }
          <div class="field">
            <label for="email-input">Email</label>
            <input
              id="email-input"
              type="email"
              value="${escapeHtml(state.profile.email ?? "")}"
              placeholder="researcher@example.com"
              ${state.profile.localOnlyMode || state.authBusy ? "disabled" : ""}
              required
            />
          </div>
          ${
            state.authMode !== "forgot"
              ? `
          <div class="field">
            <label for="password-input">Password</label>
            <input
              id="password-input"
              type="password"
              placeholder="••••••••••••"
              minlength="8"
              ${state.profile.localOnlyMode || state.authBusy ? "disabled" : ""}
              required
            />
          </div>
          `
              : ""
          }
          <div class="row">
            <button type="submit" class="btn" ${state.profile.localOnlyMode || state.authBusy ? "disabled" : ""}>
              ${
                state.authBusy
                  ? "Working..."
                  : state.authMode === "forgot"
                    ? "Send Reset Link"
                    : state.authMode === "register"
                      ? "Create Account"
                      : state.profile.authenticated
                        ? "Re-Authenticate"
                        : "Sign In"
              }
            </button>
            ${
              state.profile.authenticated
                ? `<button type="button" id="signout-btn" class="btn secondary">Sign Out</button>`
                : ""
            }
          </div>
        </form>

        ${state.authNotice ? `<div class="alert ok" style="margin-top: 12px;">${escapeHtml(state.authNotice)}</div>` : ""}
        ${state.authError ? `<div class="alert err" style="margin-top: 12px;">${escapeHtml(state.authError)}</div>` : ""}
        ${
          state.profile.authenticated
            ? `<div class="alert ok" style="margin-top: 12px;">
                Signed in as <strong>${escapeHtml(state.authUser?.email ?? state.profile.email ?? "")}</strong>
                ${state.authUser ? ` · ${escapeHtml(state.authUser.role)} (${escapeHtml(state.authUser.subscription_tier)})` : ""}
              </div>`
            : ""
        }
      </section>
    </div>
  `;
}

function renderDevicesView(): string {
  const localConnected = state.scan.connection === "connected" && state.scan.hello;
  return `
    <div class="section-head">
      <div>
        <span class="eyebrow">Hardware Registry · PKA Challenge-Response</span>
        <h1>Linked Instruments</h1>
      </div>
      <div class="row">
        <span class="tag cobalt">1:N Account Binding</span>
        ${
          state.profile.authenticated && !state.profile.localOnlyMode
            ? `<button id="refresh-cloud-devices-btn" class="btn secondary compact" type="button" ${state.cloudDevicesLoading ? "disabled" : ""}>
                ${state.cloudDevicesLoading ? "Refreshing..." : "Refresh"}
              </button>`
            : ""
        }
      </div>
    </div>

    ${
      localConnected
        ? `
      <section class="card" style="margin-bottom: 14px;">
        <div class="item-header">
          <div>
            <strong>Connected Local Instrument</strong>
            <div class="mono muted">${escapeHtml(localConnected.serial)} · fw v${escapeHtml(localConnected.fw_ver)}</div>
          </div>
          <span class="tag ok">${state.scan.transportMode === "usb" ? "USB-C" : "Wi-Fi"} Live</span>
        </div>
        ${
          state.profile.authenticated && !state.profile.localOnlyMode
            ? `
          <div class="row" style="margin-top: 12px; flex-wrap: wrap;">
            <input id="claim-nickname-input" type="text" placeholder="Optional nickname (e.g. Home Loupe)" value="${escapeHtml(state.claimNickname)}" style="flex: 1; min-width: 180px;" />
            <button id="claim-connected-device-btn" class="btn primary compact" type="button" ${state.claimingDevice ? "disabled" : ""}>
              ${state.claimingDevice ? "Claiming..." : "Claim Connected Loupe"}
            </button>
          </div>
          ${state.claimStatus ? `<div class="alert ok" style="margin-top: 10px;">${escapeHtml(state.claimStatus)}</div>` : ""}
        `
            : `<p class="muted" style="margin-top: 10px;">Sign in on the <strong>Server</strong> tab to claim this instrument via live <code>LOUPE_AUTH_V1</code> challenge-response.</p>`
        }
      </section>
    `
        : ""
    }

    <section class="card">
      <h3>Cloud-Claimed Instruments</h3>
      ${state.cloudDevicesError ? `<div class="alert err" style="margin-bottom: 12px;">${escapeHtml(state.cloudDevicesError)}</div>` : ""}
      ${
        !state.profile.authenticated || state.profile.localOnlyMode
          ? `<p class="muted">Sign in on the <strong>Server</strong> tab to list and manage devices linked to your Loupe server.</p>`
          : state.cloudDevices.length === 0
            ? `<p class="muted">${state.cloudDevicesLoading ? "Loading devices..." : "No devices are currently claimed to this account."}</p>`
            : `
        <div class="ledger">
          ${state.cloudDevices
            .map((d) => {
              return `
                <div class="ledger-row">
                  <div class="item-header">
                    <div>
                      <strong>${escapeHtml(d.nickname ?? d.serial_number)}</strong>
                      <div class="mono muted">${escapeHtml(d.serial_number)}</div>
                    </div>
                    <div class="row">
                      <span class="tag ${d.qc_passed ? "ok" : "warn"}">${escapeHtml(d.lifecycle_status)}</span>
                    </div>
                  </div>

                  <div class="kv-grid">
                    <div><span class="k">Hardware Rev</span><span class="v">${escapeHtml(d.hw_rev)}</span></div>
                    <div><span class="k">Firmware</span><span class="v">${escapeHtml(d.firmware_version ?? "—")}</span></div>
                    <div><span class="k">LCAL SHA-256</span><span class="v">${escapeHtml(d.lcal_sha256.slice(0, 16))}…</span></div>
                    <div><span class="k">Counter</span><span class="v">#${d.last_counter}</span></div>
                  </div>

                  <div class="row">
                    <button class="btn danger compact" data-unlink-cloud-device="${escapeHtml(d.id)}">Unlink Instrument</button>
                  </div>
                </div>
              `;
            })
            .join("")}
        </div>
      `
      }
    </section>
  `;
}

function renderTrendAndExportsCard(): string {
  const seriesMeta: Array<{ key: keyof AnalysisHistoryPoint["scores"]; label: string; color: string }> = [
    { key: "pigmentation", label: "Pigmentation", color: "#c26d3a" },
    { key: "redness", label: "Redness", color: "#d14b4b" },
    { key: "texture_pores", label: "Texture & Pores", color: "#3d7a80" },
    { key: "fluorescence", label: "Fluorescence", color: "#6d59c9" },
    { key: "shine", label: "Shine", color: "#b58b1f" },
  ];

  const nowMs = Date.now();
  const cutoffMs =
    state.trendRangeDays > 0 ? nowMs - state.trendRangeDays * 86_400_000 : 0;
  const pts = state.analysisHistory
    .filter((p) => {
      const t = Date.parse(p.timestamp_utc);
      return Number.isNaN(t) ? true : t >= cutoffMs;
    })
    .sort((a, b) => Date.parse(a.timestamp_utc) - Date.parse(b.timestamp_utc));

  const w = 640;
  const h = 180;
  const padL = 34;
  const padR = 14;
  const padT = 14;
  const padB = 26;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;

  const gridLines = [0, 25, 50, 75, 100]
    .map((val) => {
      const y = padT + plotH - (val / 100) * plotH;
      return `
        <line x1="${padL}" y1="${y.toFixed(1)}" x2="${w - padR}" y2="${y.toFixed(1)}" stroke="currentColor" stroke-opacity="0.12" />
        <text x="${padL - 6}" y="${(y + 3).toFixed(1)}" text-anchor="end" font-size="10" fill="currentColor" fill-opacity="0.55">${val}</text>
      `;
    })
    .join("");

  const polylines =
    pts.length === 0
      ? ""
      : seriesMeta
          .filter((s) => state.trendSeriesEnabled[s.key])
          .map((s) => {
            const coords = pts.map((pt, idx) => {
              const x =
                pts.length === 1
                  ? padL + plotW / 2
                  : padL + (idx / (pts.length - 1)) * plotW;
              const v = Number(pt.scores[s.key] ?? 0);
              const clamped = Math.max(0, Math.min(100, v));
              const y = padT + plotH - (clamped / 100) * plotH;
              return { x, y, v };
            });
            const d = coords
              .map((c, idx) => `${idx === 0 ? "M" : "L"}${c.x.toFixed(1)},${c.y.toFixed(1)}`)
              .join(" ");
            const dots = coords
              .map(
                (c) =>
                  `<circle cx="${c.x.toFixed(1)}" cy="${c.y.toFixed(1)}" r="3.2" fill="${s.color}" />`
              )
              .join("");
            return `<path d="${d}" fill="none" stroke="${s.color}" stroke-width="2" />${dots}`;
          })
          .join("");

  const ranges: Array<{ days: TrendRangeDays; label: string }> = [
    { days: 30, label: "30d" },
    { days: 60, label: "60d" },
    { days: 90, label: "90d" },
    { days: 0, label: "All" },
  ];

  return `
    <section class="card" style="margin-bottom: 14px;">
      <div class="item-header" style="margin-bottom: 10px; flex-wrap: wrap; gap: 8px;">
        <div>
          <h3>Longitudinal Appearance Trends</h3>
          <div class="muted" style="font-size: 12px;">Cosmetic appearance scores (0–100) across local analyses</div>
        </div>
        <div class="row" style="flex-wrap: wrap;">
          <div class="segmented" role="tablist" aria-label="Trend time range">
            ${ranges
              .map(
                (r) =>
                  `<button type="button" data-trend-range="${r.days}" class="${
                    state.trendRangeDays === r.days ? "active" : ""
                  }">${r.label}</button>`
              )
              .join("")}
          </div>
          <button id="export-csv-btn" class="btn secondary compact" type="button">Export CSV</button>
          <button id="export-html-btn" class="btn secondary compact" type="button">Export Report</button>
        </div>
      </div>

      ${state.exportStatus ? `<div class="alert ok" style="margin-bottom: 10px;">${escapeHtml(state.exportStatus)}</div>` : ""}

      <div class="trend-chart-wrap">
        ${
          pts.length === 0
            ? `<p class="muted" style="padding: 18px 0; text-align: center;">Run one or more local 12-frame analyses to populate cosmetic trend points.</p>`
            : `<svg class="trend-svg" viewBox="0 0 ${w} ${h}" role="img" aria-label="Cosmetic appearance score trends">
                ${gridLines}
                ${polylines}
                <text x="${padL}" y="${h - 6}" font-size="10" fill="currentColor" fill-opacity="0.55">${escapeHtml(pts[0].timestamp_utc.slice(0, 10))}</text>
                <text x="${w - padR}" y="${h - 6}" text-anchor="end" font-size="10" fill="currentColor" fill-opacity="0.55">${escapeHtml(pts[pts.length - 1].timestamp_utc.slice(0, 10))}</text>
              </svg>`
        }
      </div>

      <div class="trend-legend">
        ${seriesMeta
          .map(
            (s) => `
          <label>
            <input type="checkbox" data-trend-series="${s.key}" ${
              state.trendSeriesEnabled[s.key] ? "checked" : ""
            } />
            <span class="trend-swatch" style="background: ${s.color};"></span>
            <span>${escapeHtml(s.label)}</span>
          </label>
        `
          )
          .join("")}
      </div>
    </section>
  `;
}

function renderAiInsightsCard(): string {
  return `
    <section class="card" style="margin-bottom: 14px;">
      <div class="item-header" style="margin-bottom: 8px;">
        <div>
          <h3>Cosmetic AI Insights (Stateless)</h3>
          <div class="muted" style="font-size: 12px;">Sends numeric metrics only — never raw images. Cosmetic appearance guidance only.</div>
        </div>
        <button id="ai-feedback-btn" class="btn secondary compact" type="button" ${state.aiBusy ? "disabled" : ""}>
          ${state.aiBusy ? "Generating..." : "Generate Insights"}
        </button>
      </div>
      <div class="row" style="gap: 8px; flex-wrap: wrap;">
        <input id="ai-question-input" type="text" placeholder="Optional question (e.g. Focus on evenness & redness)" value="${escapeHtml(state.aiQuestion)}" style="flex: 2; min-width: 220px;" />
        <input id="ai-byo-key-input" type="password" placeholder="Optional BYO X-AI-Api-Key (session only)" value="${escapeHtml(state.aiByoKey)}" style="flex: 1; min-width: 180px;" />
      </div>
      ${state.aiError ? `<div class="alert err" style="margin-top: 10px;">${escapeHtml(state.aiError)}</div>` : ""}
      ${
        state.aiFeedback
          ? `<div class="alert ok" style="margin-top: 10px;">
              <div style="white-space: pre-wrap;">${escapeHtml(state.aiFeedback.summary)}</div>
              <div class="muted" style="margin-top: 6px; font-size: 11.5px;">${escapeHtml(state.aiFeedback.model)} · ${escapeHtml(state.aiFeedback.disclaimer)}</div>
            </div>`
          : ""
      }
    </section>
  `;
}

function renderUploadQueueCard(): string {
  const pendingCount = state.uploadQueue.filter((i) => i.status !== "completed").length;
  return `
    <section class="card" style="margin-bottom: 14px;">
      <div class="item-header" style="margin-bottom: 8px;">
        <div>
          <h3>Offline Upload Queue</h3>
          <div class="muted" style="font-size: 12px;">Persistent retry queue with exponential backoff for queued <code>.loupe</code> archives</div>
        </div>
        <div class="row">
          <span class="tag ${pendingCount > 0 ? "warn" : "ok"}">${pendingCount} pending</span>
          <button id="sync-queue-btn" class="btn secondary compact" type="button" ${
            state.uploadQueueBusy || !state.profile.authenticated || state.profile.localOnlyMode
              ? "disabled"
              : ""
          }>${state.uploadQueueBusy ? "Syncing..." : "Sync Now"}</button>
        </div>
      </div>
      ${state.uploadQueueError ? `<div class="alert err" style="margin-bottom: 8px;">${escapeHtml(state.uploadQueueError)}</div>` : ""}
      ${
        state.uploadQueue.length === 0
          ? `<p class="muted">No archives queued. Failed uploads in desktop/mobile mode are added automatically.</p>`
          : `
        <div class="ledger">
          ${state.uploadQueue
            .map(
              (item) => `
            <div class="ledger-row">
              <div class="item-header">
                <div>
                  <strong class="mono">${escapeHtml(item.local_path.split(/[\\/]/).pop() ?? item.local_path)}</strong>
                  <div class="muted">Attempts: ${item.attempts}${item.last_error ? ` · ${escapeHtml(item.last_error)}` : ""}</div>
                </div>
                <div class="row">
                  <span class="tag ${
                    item.status === "completed"
                      ? "ok"
                      : item.status === "failed"
                        ? "err"
                        : "warn"
                  }">${escapeHtml(item.status)}</span>
                  <button class="btn secondary compact" type="button" data-remove-queue-item="${escapeHtml(item.id)}">Remove</button>
                </div>
              </div>
            </div>
          `
            )
            .join("")}
        </div>
      `
      }
    </section>
  `;
}

function renderCapturesView(): string {
  const canCloud = state.profile.authenticated && !state.profile.localOnlyMode;
  return `
    <div class="section-head">
      <div>
        <span class="eyebrow">Proof-of-Skincare · Cryptographic Provenance</span>
        <h1>Capture Archive</h1>
      </div>
      <div class="row">
        <button id="refresh-captures-btn" class="btn secondary compact" type="button">Rescan Local</button>
        ${
          canCloud
            ? `<button id="refresh-cloud-captures-btn" class="btn secondary compact" type="button" ${state.cloudCapturesLoading ? "disabled" : ""}>Refresh Cloud</button>`
            : ""
        }
      </div>
    </div>

    <section class="card">
      <h3>Offline .loupe Verification</h3>
      <p class="subtitle">
        Runs 3-step cryptographic verification locally in Rust (<code>loupe-client-core</code>) with zero cloud calls.
      </p>

      <div class="row" style="margin-bottom: 10px;">
        <input
          id="verify-path-input"
          type="text"
          style="flex: 1; min-width: 220px;"
          value="${escapeHtml(state.verifyPathInput)}"
          placeholder="/path/to/capture_20261223T101500Z_000042.loupe"
        />
        <button id="verify-archive-btn" class="btn" type="button">Verify</button>
      </div>

      ${
        state.verifyResult
          ? `<div class="alert ok">
              Verified <strong>${escapeHtml(state.verifyResult.device_serial)}</strong>
              (counter #${state.verifyResult.capture_counter}, ${state.verifyResult.frame_count} frames, CA: ${escapeHtml(
                state.verifyResult.ca_key_id
              )})
            </div>`
          : ""
      }
      ${state.verifyError ? `<div class="alert err">${escapeHtml(state.verifyError)}</div>` : ""}
    </section>

    ${
      canCloud
        ? `
      <section class="card">
        <h3>Body Site Tagging</h3>
        <div class="row" style="margin-bottom: 10px;">
          <select id="body-site-select" style="flex: 1; min-width: 180px;">
            <option value="">No body site selected</option>
            ${state.bodySites
              .map(
                (s) =>
                  `<option value="${escapeHtml(s.id)}" ${s.id === state.selectedBodySiteId ? "selected" : ""}>${escapeHtml(s.label)}</option>`
              )
              .join("")}
          </select>
          <input id="new-body-site-input" type="text" style="flex: 1; min-width: 160px;" placeholder="New body site (e.g. Left Cheek)" />
          <button id="create-body-site-btn" class="btn secondary compact" type="button">Add Site</button>
        </div>
        ${state.cloudCapturesError ? `<div class="alert err">${escapeHtml(state.cloudCapturesError)}</div>` : ""}
      </section>
    `
        : ""
    }

    <section class="card burst-preview-card">
      <div class="item-header" style="margin-bottom: 10px;">
        <div>
          <h3>Burst Frame Preview</h3>
          <div class="muted">Click any burst capture below to inspect all individual spectral frames.</div>
        </div>
        ${
          state.frameGallery
            ? `<div class="row">
                <span class="tag ok">${state.frameGallery.frames.length}f · ${state.frameGallery.width}×${state.frameGallery.height} · ${state.frameGallery.elapsed_ms.toFixed(0)} ms</span>
                <button class="btn secondary compact" type="button" data-analyze-local="${escapeHtml(state.frameGallery.source_path)}" ${state.localAnalysisBusy ? "disabled" : ""}>Analyze Locally</button>
              </div>`
            : ""
        }
      </div>

      ${state.frameGalleryError ? `<div class="alert err">${escapeHtml(state.frameGalleryError)}</div>` : ""}
      ${
        state.frameGalleryBusy
          ? `<p class="muted">Unpacking RAW10 burst frames &amp; rendering previews…</p>`
          : !state.frameGallery
            ? `<p class="muted">${isTauriRuntime() ? "Select a capture in the Local Archive Ledger below to preview its images." : "Frame previews require the Tauri desktop/mobile runtime."}</p>`
            : (() => {
                const gal = state.frameGallery;
                const activeFrame =
                  gal.frames.find((f) => f.name === state.frameGalleryActive) ?? gal.frames[0];
                const activeUrl = activeFrame ? state.frameGalleryUrls[activeFrame.name] : undefined;
                return `
                  <div class="burst-preview-stage">
                    ${
                      activeUrl
                        ? `<img class="burst-preview-main" src="${activeUrl}" alt="${escapeHtml(activeFrame?.name ?? "Burst frame")}" />`
                        : `<div class="muted">Preview image unavailable.</div>`
                    }
                    ${
                      activeFrame
                        ? `<div class="burst-preview-caption mono">#${String(activeFrame.index).padStart(2, "0")} · ${escapeHtml(activeFrame.name)} · ${activeFrame.width}×${activeFrame.height}</div>`
                        : ""
                    }
                  </div>
                  <div class="burst-thumb-strip">
                    ${gal.frames
                      .map((f) => {
                        const u = state.frameGalleryUrls[f.name];
                        const isActive = f.name === state.frameGalleryActive;
                        return `
                          <button class="burst-thumb ${isActive ? "active" : ""}" type="button" data-gallery-frame="${escapeHtml(f.name)}">
                            ${u ? `<img src="${u}" alt="${escapeHtml(f.name)}" />` : `<div class="burst-thumb-ph"></div>`}
                            <span class="mono">${escapeHtml(f.name.replace(/^\d+_/, ""))}</span>
                          </button>
                        `;
                      })
                      .join("")}
                  </div>
                `;
              })()
      }
    </section>

    <section class="card">
      <h3>Local Archive Ledger</h3>
      <div class="ledger">
        ${state.captures
          .map((c) => {
            const isRawBurst = c.filename.toLowerCase().endsWith(".bin");
            const isSelected = state.selectedCapturePath === c.path;
            const status = isRawBurst
              ? `<span class="tag">Raw LPB1 Burst</span>`
              : c.verified
                ? `<span class="status-inline ok"><span class="status-dot"></span><span>Verified</span></span>`
                : `<span class="status-inline err"><span class="status-dot"></span><span>Failed</span></span>`;
            const isUploading = state.uploadingPath === c.path;
            return `
              <div class="ledger-row selectable ${isSelected ? "selected" : ""}" data-preview-capture="${escapeHtml(c.path)}">
                <div class="item-header">
                  <div>
                    <strong class="mono">${escapeHtml(c.filename)}</strong>
                    <div class="muted">${escapeHtml(c.captured_at_utc ?? "Unknown timestamp")} · ${formatBytes(c.size_bytes)} · ${c.frame_count ?? 12}f</div>
                  </div>
                  <div class="row">
                    ${status}
                    ${
                      isTauriRuntime()
                        ? `<button class="btn secondary compact" type="button" data-preview-capture-btn="${escapeHtml(c.path)}" ${state.frameGalleryBusy ? "disabled" : ""}>Preview Frames</button>`
                        : ""
                    }
                    ${
                      isTauriRuntime() && isRawBurst
                        ? `<button class="btn secondary compact" type="button" data-package-burst="${escapeHtml(c.path)}">Package .loupe</button>`
                        : ""
                    }
                    ${
                      isTauriRuntime()
                        ? `<button class="btn secondary compact" type="button" data-analyze-local="${escapeHtml(c.path)}" ${state.localAnalysisBusy ? "disabled" : ""}>Analyze Locally</button>`
                        : ""
                    }
                    ${
                      canCloud && c.verified
                        ? `<button class="btn compact" type="button" data-upload-capture="${escapeHtml(c.path)}" ${isUploading ? "disabled" : ""}>
                            ${isUploading ? "Uploading..." : "Upload to Server"}
                          </button>`
                        : ""
                    }
                  </div>
                </div>

                <div class="verify-chain">
                  <span class="verify-step ${c.verified ? "ok" : ""}">01 Ed25519 CA (${escapeHtml(c.ca_key_id ?? "loupe-factory-ca-v1")})</span>
                  <span>·</span>
                  <span class="verify-step ${c.verified ? "ok" : ""}">02 ECDSA P-256</span>
                  <span>·</span>
                  <span class="verify-step ${c.verified ? "ok" : "err"}">03 ${c.frame_count ?? 0}f SHA-256 + LCAL</span>
                </div>

                ${
                  c.verification_error
                    ? `<div class="alert err">${escapeHtml(c.verification_error)}</div>`
                    : ""
                }

                ${
                  c.telemetry
                    ? `
                  <div class="kv-grid">
                    <div><span class="k">Serial</span><span class="v">${escapeHtml(c.device_serial ?? "—")}</span></div>
                    <div><span class="k">Counter</span><span class="v">#${c.capture_counter ?? "—"}</span></div>
                    <div><span class="k">ToF Distance</span><span class="v">${c.telemetry.tof_distance_mm.toFixed(1)} mm</span></div>
                    <div><span class="k">Hydration</span><span class="v">${c.telemetry.hydration_pf.toFixed(1)} pF</span></div>
                    <div><span class="k">LED / Sensor</span><span class="v">${c.telemetry.temp_led_c.toFixed(1)}°C / ${c.telemetry.temp_sensor_c.toFixed(1)}°C</span></div>
                    <div><span class="k">Battery</span><span class="v">${c.telemetry.battery_mv} mV</span></div>
                  </div>
                `
                    : ""
                }
              </div>
            `;
          })
          .join("")}
      </div>
    </section>

    <section class="card burst-preview-card">
      <div class="item-header" style="margin-bottom: 10px;">
        <div>
          <h3>Offline Cosmetic Skin Analysis</h3>
          <div class="muted">12-frame radiometric engine (Mexameter 850/660, 525/590/660 unmixing, 405 nm fluorescence, near-field PS &amp; relief) running locally in Rust.</div>
        </div>
        ${
          state.localAnalysis
            ? `<span class="tag ok">${state.localAnalysis.frame_count}f · ${state.localAnalysis.elapsed_ms.toFixed(0)} ms</span>`
            : `<span class="tag">Zero Cloud</span>`
        }
      </div>

      ${state.localAnalysisError ? `<div class="alert err">${escapeHtml(state.localAnalysisError)}</div>` : ""}
      ${
        state.localAnalysisBusy
          ? `<p class="muted">Running 12-frame reconstruction &amp; FFT Poisson height map…</p>`
          : !state.localAnalysis
            ? `<p class="muted">Click <strong>Analyze Locally</strong> on any saved <code>.loupe</code> or <code>LPB1</code> burst file.</p>`
            : (() => {
                const a = state.localAnalysis;
                const activeUrl = state.localAnalysisMaps[state.localAnalysisActiveMap];
                const scoreRows: Array<[string, number | null]> = [
                  ["Pigmentation", a.scores.pigmentation],
                  ["Redness", a.scores.redness],
                  ["Texture & Pores", a.scores.texture_pores],
                  ["Fluorescence", a.scores.fluorescence],
                  ["Shine Control", a.scores.shine],
                  ["Hydration", a.scores.hydration],
                ];
                return `
                  <div class="analysis-layout">
                    <div>
                      <div class="row" style="margin-bottom: 8px;">
                        ${a.map_names
                          .map(
                            (mn) =>
                              `<button type="button" class="btn compact ${mn === state.localAnalysisActiveMap ? "" : "secondary"}" data-local-map="${escapeHtml(mn)}">${escapeHtml(localMapLabel(mn))}</button>`
                          )
                          .join("")}
                      </div>
                      <div class="analysis-viewport">
                        ${
                          activeUrl
                            ? `<img src="${escapeHtml(activeUrl)}" alt="${escapeHtml(localMapLabel(state.localAnalysisActiveMap))}" />`
                            : `<div class="muted">Select a map…</div>`
                        }
                      </div>
                    </div>
                    <div class="stack-sm">
                      <div class="score-list">
                        ${scoreRows
                          .filter(([, v]) => v !== null)
                          .map(
                            ([lbl, val]) => `
                          <div class="score-row">
                            <div class="score-head"><span>${escapeHtml(lbl)}</span><span class="mono">${(val ?? 0).toFixed(0)} / 100</span></div>
                            <div class="score-bar"><div class="score-fill" style="width:${Math.max(0, Math.min(100, val ?? 0)).toFixed(1)}%"></div></div>
                          </div>
                        `
                          )
                          .join("")}
                      </div>
                      <div class="row">
                        ${Object.entries(a.flags)
                          .map(
                            ([k, v]) =>
                              `<span class="tag ${
                                k === "dark_seal_ok" ? (v ? "ok" : "err") : v ? "warn" : "ok"
                              }">${escapeHtml(k.replaceAll("_", " "))}: ${v ? "YES" : "NO"}</span>`
                          )
                          .join("")}
                      </div>
                      <div class="kv-grid">
                        ${Object.entries(a.metrics)
                          .map(
                            ([k, v]) =>
                              `<div><span class="k">${escapeHtml(k)}</span><span class="v">${Number.isFinite(v) ? v.toFixed(3) : String(v)}</span></div>`
                          )
                          .join("")}
                      </div>
                    </div>
                  </div>
                `;
              })()
      }
    </section>

    <section class="card">
      <h3>Longitudinal Compare (Swipe Curtain)</h3>
      <p class="subtitle">Aligns a follow-up scan onto a baseline scan with SE(2) registration and reports cosmetic appearance deltas.</p>
      ${
        state.scan.guidanceCandidates.length < 2
          ? `<p class="muted">${isTauriRuntime() ? "Save at least 2 local .loupe or burst_*.bin scans to compare side-by-side." : "Available in the Tauri desktop/mobile runtime."}</p>`
          : `
        <div class="row" style="margin-bottom: 10px;">
          <select id="cmp-baseline-select" style="flex:1;min-width:180px;">
            ${state.scan.guidanceCandidates
              .map(
                (c) =>
                  `<option value="${escapeHtml(c.path)}" ${c.path === state.compareBaselinePath ? "selected" : ""}>Baseline: ${escapeHtml(c.filename)}</option>`
              )
              .join("")}
          </select>
          <select id="cmp-followup-select" style="flex:1;min-width:180px;">
            ${state.scan.guidanceCandidates
              .map(
                (c) =>
                  `<option value="${escapeHtml(c.path)}" ${c.path === state.compareFollowupPath ? "selected" : ""}>Follow-Up: ${escapeHtml(c.filename)}</option>`
              )
              .join("")}
          </select>
          <button id="btn-compare-local" class="btn compact" type="button" ${state.compareBusy ? "disabled" : ""}>
            ${state.compareBusy ? "Aligning…" : "Compare Aligned"}
          </button>
        </div>
      `
      }
      ${state.compareError ? `<div class="alert err">${escapeHtml(state.compareError)}</div>` : ""}
      ${
        state.compareResult && state.compareBaselineUrl && state.compareFollowupUrl
          ? `
        <div class="row" style="margin-bottom: 10px;">
          <span class="tag ${state.compareResult.alignment.state === "locked" ? "ok" : "warn"}">${escapeHtml(state.compareResult.alignment.state.toUpperCase())}</span>
          <span class="mono muted">Δx ${state.compareResult.alignment.dx_mm.toFixed(2)} mm · Δy ${state.compareResult.alignment.dy_mm.toFixed(2)} mm · Δθ ${state.compareResult.alignment.dtheta_deg.toFixed(1)}° · NCC ${state.compareResult.alignment.ncc.toFixed(2)} · Overlap ${state.compareResult.alignment.overlap_pct.toFixed(0)}%</span>
        </div>
        <div class="swipe-stage">
          <img class="swipe-img" src="${escapeHtml(state.compareBaselineUrl)}" alt="Baseline aligned" />
          <img id="swipe-followup-img" class="swipe-img swipe-top" src="${escapeHtml(state.compareFollowupUrl)}" alt="Follow-up aligned" style="clip-path: inset(0 ${100 - state.compareSwipePct}% 0 0);" />
          <div id="swipe-divider" class="swipe-divider" style="left:${state.compareSwipePct}%"></div>
          <span class="swipe-label left">Follow-Up</span>
          <span class="swipe-label right">Baseline</span>
        </div>
        <input id="swipe-slider" type="range" min="0" max="100" value="${state.compareSwipePct}" style="width:100%;margin-top:8px;" />
        <div class="kv-grid" style="margin-top: 12px;">
          ${state.compareResult.deltas
            .map(
              (d) =>
                `<div><span class="k">Δ ${escapeHtml(d.key)}</span><span class="v">${d.delta >= 0 ? "+" : ""}${d.delta.toFixed(3)}${
                  d.delta_pct !== null ? ` (${d.delta_pct >= 0 ? "+" : ""}${d.delta_pct.toFixed(1)}%)` : ""
                }</span></div>`
            )
            .join("")}
        </div>
      `
          : ""
      }
    </section>

    ${renderTrendAndExportsCard()}
    ${renderUploadQueueCard()}
    ${canCloud ? renderAiInsightsCard() : ""}
    ${
      canCloud
        ? `
      <section class="card">
        <div class="item-header" style="margin-bottom: 10px;">
          <h3>Cloud Captures</h3>
          <div class="row" style="max-width: 240px; width: 100%;">
            <select id="cloud-site-filter" aria-label="Filter cloud captures by body site">
              <option value="">All body sites</option>
              ${state.bodySites
                .map(
                  (s) =>
                    `<option value="${escapeHtml(s.id)}" ${s.id === state.cloudSiteFilterId ? "selected" : ""}>${escapeHtml(s.label)}</option>`
                )
                .join("")}
            </select>
          </div>
        </div>
        ${
          state.cloudCaptures.length === 0
            ? `<p class="muted">${state.cloudCapturesLoading ? "Loading cloud captures..." : "No captures uploaded to this server yet."}</p>`
            : `
          <div class="ledger">
            ${state.cloudCaptures
              .map(
                (cc) => `
              <div class="ledger-row">
                <div class="item-header">
                  <div>
                    <strong class="mono">Counter #${cc.capture_counter}</strong>
                    <div class="muted">${escapeHtml(cc.captured_at_utc)} · ${formatBytes(cc.archive_size_bytes)}</div>
                  </div>
                  <div class="row">
                    <span class="tag ${cc.signature_verified ? "ok" : "err"}">${cc.signature_verified ? "Verified" : "Unverified"}</span>
                    <button class="btn secondary compact" type="button" data-view-results="${escapeHtml(cc.id)}">View Results</button>
                  </div>
                </div>
              </div>
            `
              )
              .join("")}
          </div>
        `
        }
        ${
          state.resultsLoading
            ? `<p class="muted" style="margin-top: 10px;">Loading analysis results...</p>`
            : state.selectedResults
              ? `
            <div style="margin-top: 14px; padding-top: 12px; border-top: 1px solid var(--border);">
              <h4>Analysis Results · Capture #${state.selectedResults.capture.capture_counter}</h4>
              ${
                state.selectedResults.results.length === 0
                  ? `<p class="muted">No analysis results recorded yet.</p>`
                  : state.selectedResults.results
                      .map((r) => {
                        const metricEntries = Object.entries(r.metrics_json ?? {});
                        return `
                          <div style="margin-top: 10px;">
                            <div class="row" style="margin-bottom: 6px;">
                              <span class="tag ${r.status === "succeeded" || r.status === "completed" ? "ok" : r.status === "failed" ? "err" : "warn"}">${escapeHtml(r.status)}</span>
                              <span class="mono muted">${escapeHtml(r.pipeline_kind)} v${escapeHtml(r.pipeline_version)}</span>
                            </div>
                            ${r.error_message ? `<div class="alert err">${escapeHtml(r.error_message)}</div>` : ""}
                            ${(() => {
                              const artNames = Object.keys(r.artifacts_json ?? {});
                              if (artNames.length === 0) return "";
                              return `
                                <div class="artifact-grid">
                                  ${artNames
                                    .map((name) => {
                                      const url = state.artifactUrls[`${r.id}:${name}`];
                                      return `
                                        <figure class="artifact-card">
                                          ${
                                            url
                                              ? `<img src="${escapeHtml(url)}" alt="${escapeHtml(artifactLabel(name))}" loading="lazy" />`
                                              : `<div class="artifact-placeholder muted">Loading…</div>`
                                          }
                                          <figcaption>${escapeHtml(artifactLabel(name))}</figcaption>
                                        </figure>
                                      `;
                                    })
                                    .join("")}
                                </div>
                              `;
                            })()}
                            ${
                              metricEntries.length > 0
                                ? `<div class="kv-grid">${metricEntries
                                    .map(
                                      ([k, v]) =>
                                        `<div><span class="k">${escapeHtml(k)}</span><span class="v">${escapeHtml(
                                          typeof v === "object" ? JSON.stringify(v) : String(v)
                                        )}</span></div>`
                                    )
                                    .join("")}</div>`
                                : `<p class="muted">Metrics pending worker completion.</p>`
                            }
                            ${
                              r.ai_feedback_md
                                ? `<div class="alert ok" style="margin-top: 8px;">${escapeHtml(r.ai_feedback_md)}</div>`
                                : ""
                            }
                          </div>
                        `;
                      })
                      .join("")
              }
            </div>
          `
              : ""
        }
      </section>
    `
        : ""
    }
  `;
}

function renderSettingsView(): string {
  return `
    <div class="section-head">
      <div>
        <span class="eyebrow">Client Configuration · Warm Precision</span>
        <h1>Settings</h1>
      </div>
      <span class="tag">${isTauriRuntime() ? "Tauri Native" : "Web Preview"}</span>
    </div>

    <div class="grid-2">
      <section class="card stack-sm">
        <h3>Appearance</h3>
        <p class="subtitle" style="margin-bottom:4px;">
          Auto follows Loupe Brand Guidelines: Optical Obsidian during Live Scan, Ceramic Porcelain in workspace views.
        </p>
        <div class="segmented">
          <button data-theme-mode="auto" class="${state.themeMode === "auto" ? "active" : ""}" type="button">Auto</button>
          <button data-theme-mode="light" class="${state.themeMode === "light" ? "active" : ""}" type="button">Porcelain</button>
          <button data-theme-mode="dark" class="${state.themeMode === "dark" ? "active" : ""}" type="button">Obsidian</button>
        </div>

        <h3 style="margin-top:10px;">Server Endpoint</h3>
        <div class="field" style="margin-bottom:4px;">
          <label for="settings-server-url">Active Server URL</label>
          <input
            id="settings-server-url"
            type="url"
            value="${escapeHtml(state.profile.serverUrl)}"
          />
        </div>

        <div class="row">
          <button id="settings-save-url" class="btn" type="button">Save &amp; Discover</button>
          <button id="settings-reset-cloud" class="btn secondary" type="button">Loupe Cloud</button>
        </div>
      </section>

      <section class="card">
        <h3>Local Archive &amp; Trust Anchor</h3>
        <p class="subtitle">
          Configure local <code>.loupe</code> archive folder and review embedded Factory CA trust settings.
        </p>

        <div class="field">
          <label for="settings-captures-dir">Local Captures Directory</label>
          <input
            id="settings-captures-dir"
            type="text"
            value="${escapeHtml(state.capturesDir)}"
          />
        </div>

        <div class="kv-grid">
          <div><span class="k">Factory Root CA</span><span class="v">loupe-factory-ca-v1</span></div>
          <div><span class="k">Verifier</span><span class="v">loupe-client-core</span></div>
          <div><span class="k">Hardware</span><span class="v">STM32N6570-DK / Rev E</span></div>
          <div><span class="k">Server</span><span class="v">${escapeHtml(state.profile.serverUrl.replace(/^https?:\/\//, ""))}</span></div>
        </div>
      </section>
    </div>
  `;
}

function render(): void {
  const root = document.querySelector<HTMLDivElement>("#app");
  if (!root) return;

  let content = "";
  switch (state.tab) {
    case "scan":
      content = renderScanView();
      break;
    case "auth":
      content = renderAuthView();
      break;
    case "devices":
      content = renderDevicesView();
      break;
    case "captures":
      content = renderCapturesView();
      break;
    case "settings":
      content = renderSettingsView();
      break;
  }

  const theme = resolveTheme(state.themeMode, state.tab);
  document.documentElement.dataset.theme = theme;
  const themeMeta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
  if (themeMeta) {
    themeMeta.content = theme === "dark" ? "#161615" : "#F5F4F0";
  }
  const androidBridge = (
    window as Window & {
      LoupeAndroid?: { setSystemBarTheme?: (isDark: boolean) => void };
    }
  ).LoupeAndroid;
  androidBridge?.setSystemBarTheme?.(theme === "dark");

  root.innerHTML = `
    <div class="shell" data-theme="${theme}">
      ${renderTopbar(theme)}
      ${renderNav()}
      <main class="main">
        ${state.statusBanner ? `<div class="alert ok">${escapeHtml(state.statusBanner)}</div>` : ""}
        ${content}
      </main>
    </div>
  `;

  if (state.tab === "scan") {
    mountRendererIfNeeded();
    updateScanHud();
    updateTelemetryDom();
    updateBurstDom();
    updateGuidanceHud();
  } else {
    renderer?.dispose();
    renderer = null;
  }

  bindEvents();
}

function setThemeMode(mode: ThemeMode): void {
  state.themeMode = mode;
  try {
    localStorage.setItem("loupe.themeMode", mode);
  } catch {
    // ignore storage errors
  }
  render();
}

function bindEvents(): void {
  document.querySelector("#btn-theme-toggle")?.addEventListener("click", () => {
    const active = resolveTheme(state.themeMode, state.tab);
    setThemeMode(active === "dark" ? "light" : "dark");
  });

  document.querySelectorAll<HTMLButtonElement>("[data-theme-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.dataset.themeMode as ThemeMode;
      if (mode === "auto" || mode === "light" || mode === "dark") {
        setThemeMode(mode);
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const next = btn.dataset.tab as AppTab;
      if (next === state.tab) return;
      state.tab = next;
      state.statusBanner = null;
      render();
      if (next === "captures" && isTauriRuntime()) {
        void handleRefreshCaptures();
      }
    });
  });

  // Live Scan controls
  if (state.tab === "scan") {
    document.querySelectorAll<HTMLButtonElement>("[data-transport]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const mode = btn.dataset.transport as "usb" | "wifi";
        if (mode === state.scan.transportMode) return;
        state.scan.transportMode = mode;
        render();
      });
    });

    const wifiInput = document.querySelector<HTMLInputElement>("#wifi-addr-input");
    wifiInput?.addEventListener("change", () => {
      state.scan.wifiAddr = wifiInput.value.trim() || DEFAULT_WIFI_ADDR;
    });

    document.querySelector("#btn-connect")?.addEventListener("click", () => {
      void handleConnectDevice();
    });

    document.querySelector("#btn-disconnect")?.addEventListener("click", () => {
      void handleDisconnectDevice();
    });

    document.querySelector("#btn-capture-burst")?.addEventListener("click", () => {
      void handleCaptureBurst();
    });

    document.querySelector("#btn-synthetic-pattern")?.addEventListener("click", () => {
      void loadSyntheticStrategyBPattern();
    });

    document.querySelector("#btn-toggle-reticle")?.addEventListener("click", () => {
      state.scan.showReticle = !state.scan.showReticle;
      document
        .querySelector("#viewport-reticle")
        ?.classList.toggle("hidden", !state.scan.hasFrame || !state.scan.showReticle);
      const btn = document.querySelector<HTMLButtonElement>("#btn-toggle-reticle");
      if (btn) btn.textContent = `Reticle: ${state.scan.showReticle ? "ON" : "OFF"}`;
    });

    const skinSealChk = document.querySelector<HTMLInputElement>("#chk-skin-seal");
    skinSealChk?.addEventListener("change", () => {
      state.scan.skinSealUserTouched = true;
      state.scan.requireSkinSeal = skinSealChk.checked;
    });

    const guideChk = document.querySelector<HTMLInputElement>("#chk-guidance-en");
    guideChk?.addEventListener("change", () => {
      void handleSetGuidanceEnabled(guideChk.checked);
    });

    document.querySelectorAll<HTMLInputElement>("[data-guide-ref]").forEach((chk) => {
      chk.addEventListener("change", () => {
        const selected = Array.from(
          document.querySelectorAll<HTMLInputElement>("[data-guide-ref]:checked")
        ).map((el) => el.dataset.guideRef || "");
        state.scan.guidanceSelectedPaths = selected.filter(Boolean);
        void handleSetGuidanceEnabled(state.scan.guidanceSelectedPaths.length > 0);
      });
    });

    const ghostSlider = document.querySelector<HTMLInputElement>("#slider-ghost-opacity");
    ghostSlider?.addEventListener("input", () => {
      const v = Number(ghostSlider.value);
      state.scan.guidanceOpacity = v;
      const lbl = document.querySelector<HTMLSpanElement>("#val-ghost-opacity");
      if (lbl) lbl.textContent = `${Math.round(v * 100)}%`;
      updateGuidanceHud();
    });

    const landmarksChk = document.querySelector<HTMLInputElement>("#chk-guidance-landmarks");
    landmarksChk?.addEventListener("change", () => {
      state.scan.guidanceShowLandmarks = landmarksChk.checked;
      updateGuidanceHud();
    });

    const autoCapChk = document.querySelector<HTMLInputElement>("#chk-guidance-autocap");
    autoCapChk?.addEventListener("change", () => {
      state.scan.guidanceAutoCapture = autoCapChk.checked;
    });

    const prevEnChk = document.querySelector<HTMLInputElement>("#chk-preview-en");
    prevEnChk?.addEventListener("change", () => {
      state.scan.previewEnabled = prevEnChk.checked;
      void pushDeviceConfig(CFG_MASK_PREVIEW_ENABLED, {
        preview_enabled: prevEnChk.checked ? 1 : 0,
      });
    });

    document.querySelectorAll<HTMLButtonElement>("[data-res]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const res = Number(btn.dataset.res);
        state.scan.previewRes = res;
        document
          .querySelectorAll("[data-res]")
          .forEach((b) => b.classList.toggle("active", b === btn));
        void pushDeviceConfig(CFG_MASK_PREVIEW_RES, { preview_res: res });
      });
    });

    document.querySelectorAll<HTMLButtonElement>("[data-light]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const mode = Number(btn.dataset.light);
        state.scan.lightMode = mode;
        document
          .querySelectorAll("[data-light]")
          .forEach((b) => b.classList.toggle("active", b === btn));
        void pushDeviceConfig(CFG_MASK_LIGHT_MODE, { light_mode: mode });
      });
    });

    const qualitySlider = document.querySelector<HTMLInputElement>("#slider-quality");
    qualitySlider?.addEventListener("input", () => {
      const q = Number(qualitySlider.value);
      state.scan.jpegQuality = q;
      const lbl = document.querySelector<HTMLSpanElement>("#val-quality");
      if (lbl) lbl.textContent = String(q);
    });
    qualitySlider?.addEventListener("change", () => {
      void pushDeviceConfig(CFG_MASK_JPEG_QUALITY, {
        jpeg_quality: Number(qualitySlider.value),
      });
    });

    document.querySelectorAll<HTMLButtonElement>("[data-engine]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const engine = btn.dataset.engine;
        state.scan.demosaicInRust = engine === "rust";
        document
          .querySelectorAll("[data-engine]")
          .forEach((b) => b.classList.toggle("active", b === btn));
      });
    });

    document.querySelectorAll<HTMLButtonElement>("[data-gamma]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const gamma = btn.dataset.gamma as DemosaicGammaMode;
        state.scan.gammaMode = gamma;
        renderer?.setOptions({ gammaMode: gamma });
        document
          .querySelectorAll("[data-gamma]")
          .forEach((b) => b.classList.toggle("active", b === btn));
        if (state.scan.syntheticActive) {
          void loadSyntheticStrategyBPattern();
        }
      });
    });

    const irSlider = document.querySelector<HTMLInputElement>("#slider-ir");
    irSlider?.addEventListener("input", () => {
      const w = Number(irSlider.value);
      state.scan.irSubtractWeight = w;
      renderer?.setOptions({ irSubtractWeight: w });
      const lbl = document.querySelector<HTMLSpanElement>("#val-ir");
      if (lbl) lbl.textContent = w.toFixed(3);
      if (state.scan.syntheticActive) {
        void loadSyntheticStrategyBPattern();
      }
    });
  }

  // Auth / Devices / Captures / Settings
  const offlineToggle = document.querySelector<HTMLInputElement>("#offline-toggle");
  offlineToggle?.addEventListener("change", () => {
    state.profile.localOnlyMode = offlineToggle.checked;
    state.statusBanner = offlineToggle.checked
      ? "Switched to Offline / Local-Only Mode."
      : `Connected mode enabled (${state.profile.serverUrl}).`;
    render();
  });

  const discoverBtn = document.querySelector<HTMLButtonElement>("#discover-btn");
  discoverBtn?.addEventListener("click", () => {
    const input = document.querySelector<HTMLInputElement>("#server-url-input");
    if (input) void handleDiscoverServer(input.value);
  });

  document.querySelector("#preset-cloud")?.addEventListener("click", () => {
    void handleDiscoverServer(DEFAULT_CLOUD_URL);
  });

  document.querySelector("#preset-local")?.addEventListener("click", () => {
    void handleDiscoverServer(LOCAL_SELF_HOST_URL);
  });

  document.querySelector("#auth-mode-login")?.addEventListener("click", () => {
    state.authMode = "login";
    state.authError = null;
    state.authNotice = null;
    render();
  });

  document.querySelector("#auth-mode-register")?.addEventListener("click", () => {
    state.authMode = "register";
    state.authError = null;
    state.authNotice = null;
    render();
  });

  document.querySelector("#auth-mode-forgot")?.addEventListener("click", () => {
    state.authMode = "forgot";
    state.authError = null;
    state.authNotice = null;
    render();
  });

  document.querySelector("#ai-question-input")?.addEventListener("input", (ev) => {
    state.aiQuestion = (ev.target as HTMLInputElement).value;
  });

  document.querySelector("#ai-byo-key-input")?.addEventListener("input", (ev) => {
    state.aiByoKey = (ev.target as HTMLInputElement).value;
  });

  document.querySelector("#ai-feedback-btn")?.addEventListener("click", () => {
    void handleRequestAiFeedback();
  });

  const loginForm = document.querySelector<HTMLFormElement>("#login-form");
  loginForm?.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const email = document.querySelector<HTMLInputElement>("#email-input")?.value.trim();
    const password = document.querySelector<HTMLInputElement>("#password-input")?.value ?? "";
    const displayName = document.querySelector<HTMLInputElement>("#display-name-input")?.value;
    if (!email || (state.authMode !== "forgot" && !password)) return;
    const urlInput = document.querySelector<HTMLInputElement>("#server-url-input");
    if (urlInput && urlInput.value.trim()) {
      state.profile.serverUrl = urlInput.value.trim();
    }
    void handleAuthSubmit(email, password, displayName);
  });

  document.querySelector("#signout-btn")?.addEventListener("click", () => {
    void handleAuthLogout();
  });

  document.querySelector("#refresh-cloud-devices-btn")?.addEventListener("click", () => {
    void handleRefreshCloudDevices();
  });

  document.querySelectorAll<HTMLButtonElement>("[data-unlink-cloud-device]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.unlinkCloudDevice;
      if (id) void handleUnlinkCloudDevice(id);
    });
  });

  document.querySelector("#claim-nickname-input")?.addEventListener("input", (ev) => {
    state.claimNickname = (ev.target as HTMLInputElement).value;
  });

  document.querySelector("#claim-connected-device-btn")?.addEventListener("click", () => {
    void handleClaimConnectedDevice();
  });

  document.querySelector("#sync-queue-btn")?.addEventListener("click", () => {
    void handleProcessUploadQueue();
  });

  document.querySelectorAll<HTMLButtonElement>("[data-remove-queue-item]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.removeQueueItem;
      if (id) void handleRemoveQueueItem(id);
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-enqueue-capture]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const path = btn.dataset.enqueueCapture;
      if (path) void handleEnqueueUpload(path);
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-trend-range]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const raw = Number(btn.dataset.trendRange);
      if (raw === 0 || raw === 30 || raw === 60 || raw === 90) {
        state.trendRangeDays = raw;
        render();
      }
    });
  });

  document.querySelectorAll<HTMLInputElement>("[data-trend-series]").forEach((chk) => {
    chk.addEventListener("change", () => {
      const key = chk.dataset.trendSeries;
      if (key) {
        state.trendSeriesEnabled[key] = chk.checked;
        render();
      }
    });
  });

  document.querySelector("#export-csv-btn")?.addEventListener("click", () => {
    void handleExportCsv();
  });

  document.querySelector("#export-html-btn")?.addEventListener("click", () => {
    void handleExportHtmlReport();
  });

  document.querySelector("#refresh-captures-btn")?.addEventListener("click", () => {
    void handleRefreshCaptures();
  });

  document.querySelector("#refresh-cloud-captures-btn")?.addEventListener("click", () => {
    void handleRefreshCloudCaptures();
  });

  document.querySelector("#body-site-select")?.addEventListener("change", (ev) => {
    state.selectedBodySiteId = (ev.target as HTMLSelectElement).value;
  });

  document.querySelector("#cloud-site-filter")?.addEventListener("change", (ev) => {
    state.cloudSiteFilterId = (ev.target as HTMLSelectElement).value;
    void handleRefreshCloudCaptures();
  });

  document.querySelector("#create-body-site-btn")?.addEventListener("click", () => {
    const input = document.querySelector<HTMLInputElement>("#new-body-site-input");
    if (input && input.value.trim()) {
      void handleCreateBodySite(input.value);
    }
  });

  document.querySelectorAll<HTMLElement>("[data-preview-capture]").forEach((row) => {
    row.addEventListener("click", (ev) => {
      if ((ev.target as HTMLElement).closest("button")) return;
      const path = row.dataset.previewCapture;
      if (path && isTauriRuntime()) void handlePreviewLocalCapture(path);
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-preview-capture-btn]").forEach((btn) => {
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      const path = btn.dataset.previewCaptureBtn;
      if (path) void handlePreviewLocalCapture(path);
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-package-burst]").forEach((btn) => {
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      const path = btn.dataset.packageBurst;
      if (!path) return;
      void (async () => {
        try {
          const pkg = await packageBurstToLoupe(path, state.capturesDir);
          state.statusBanner = `Packaged ${pkg.filename} (${pkg.frame_count}f, counter #${pkg.capture_counter}) — verified offline!`;
          await handleRefreshCaptures();
        } catch (err) {
          state.frameGalleryError = err instanceof Error ? err.message : "Packaging failed.";
          render();
        }
      })();
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-gallery-frame]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const name = btn.dataset.galleryFrame;
      if (name) {
        state.frameGalleryActive = name;
        render();
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-upload-capture]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const path = btn.dataset.uploadCapture;
      if (path) void handleUploadLocalCapture(path);
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-analyze-local]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const path = btn.dataset.analyzeLocal;
      if (path) void handleAnalyzeLocalPath(path);
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-local-map]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mn = btn.dataset.localMap;
      if (mn) {
        state.localAnalysisActiveMap = mn;
        render();
      }
    });
  });

  document.querySelector("#cmp-baseline-select")?.addEventListener("change", (ev) => {
    state.compareBaselinePath = (ev.target as HTMLSelectElement).value;
  });

  document.querySelector("#cmp-followup-select")?.addEventListener("change", (ev) => {
    state.compareFollowupPath = (ev.target as HTMLSelectElement).value;
  });

  document.querySelector("#btn-compare-local")?.addEventListener("click", () => {
    void handleCompareLocalScans();
  });

  const swipeSlider = document.querySelector<HTMLInputElement>("#swipe-slider");
  swipeSlider?.addEventListener("input", () => {
    const pct = Number(swipeSlider.value);
    state.compareSwipePct = pct;
    const topImg = document.querySelector<HTMLImageElement>("#swipe-followup-img");
    const div = document.querySelector<HTMLDivElement>("#swipe-divider");
    if (topImg) topImg.style.clipPath = `inset(0 ${100 - pct}% 0 0)`;
    if (div) div.style.left = `${pct}%`;
  });

  document.querySelectorAll<HTMLButtonElement>("[data-view-results]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.viewResults;
      if (id) void handleViewCaptureResults(id);
    });
  });

  document.querySelector("#verify-archive-btn")?.addEventListener("click", () => {
    const input = document.querySelector<HTMLInputElement>("#verify-path-input");
    if (input) void handleVerifyArchivePath(input.value);
  });

  document.querySelector("#settings-save-url")?.addEventListener("click", () => {
    const input = document.querySelector<HTMLInputElement>("#settings-server-url");
    if (input) {
      state.profile.localOnlyMode = false;
      void handleDiscoverServer(input.value);
    }
  });

  document.querySelector("#settings-reset-cloud")?.addEventListener("click", () => {
    state.profile.localOnlyMode = false;
    void handleDiscoverServer(DEFAULT_CLOUD_URL);
  });

  const dirInput = document.querySelector<HTMLInputElement>("#settings-captures-dir");
  dirInput?.addEventListener("change", () => {
    state.capturesDir = dirInput.value.trim();
  });
}

function dismissLaunchSplash(): void {
  const splash = document.querySelector<HTMLDivElement>("#loupe-splash");
  if (!splash) return;
  requestAnimationFrame(() => {
    window.setTimeout(() => {
      splash.classList.add("is-hiding");
      window.setTimeout(() => splash.remove(), 260);
    }, 180);
  });
}

window.addEventListener("beforeunload", () => {
  if (state.scan.connection === "connected") {
    void disconnectDevice();
  }
});

render();
dismissLaunchSplash();
void hydrateCloudSession();
