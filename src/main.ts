import "@fontsource/inter-tight/400.css";
import "@fontsource/inter-tight/500.css";
import "@fontsource/inter-tight/600.css";
import "@fontsource/inter/400.css";
import "@fontsource/inter/500.css";
import "@fontsource/inter/600.css";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import "./styles.css";
import { icon } from "./icons";
import {
  captureAppError,
  getTelemetryPrefs,
  initTelemetry,
  setAnalyticsOptIn,
  setCrashReportingOptIn,
  trackEvent,
  trackScreen,
} from "./telemetry";
import {
  analyzeLocalCapture,
  authDeleteAccount,
  authDeletePasskey,
  authExportData,
  authForgotPassword,
  authLogin,
  authLogout,
  authMfaStatus,
  authRegister,
  authTotpConfirm,
  authTotpDisable,
  authTotpSetup,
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
  getPlatformInfo,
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
  setDemosaicOptions,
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
  PREVIEW_RES_RAW8_1120,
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
  type MfaStatusResponse,
  type PreviewFramePacket,
  type QueuedUpload,
  type ServerCapabilities,
  type ServerProfile,
  type TotpSetupResponse,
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
  frameIsRaw8Lossless: boolean;
  frameEncoding: "jpeg" | "rgba8" | "raw8" | "h264";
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

type ThemeMode = "light" | "dark";
type CapturesSubTab = "archive" | "analysis" | "trends";

function isIosOrIpadOs(): boolean {
  if (state.platformOs === "ios") return true;
  if (typeof navigator === "undefined") return false;
  return (
    /iPhone|iPad|iPod/i.test(navigator.userAgent) ||
    (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)
  );
}

function isUsbSupported(): boolean {
  if (state.usbSupported === false) return false;
  return !isIosOrIpadOs();
}

function detectInitialIos(): boolean {
  if (typeof navigator === "undefined") return false;
  return (
    /iPhone|iPad|iPod/i.test(navigator.userAgent) ||
    (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)
  );
}

function detectInitialMobile(): boolean {
  if (typeof navigator === "undefined") return false;
  return /iPhone|iPad|iPod|Android/i.test(navigator.userAgent) || detectInitialIos();
}

function loadThemeMode(): ThemeMode {
  try {
    const saved = localStorage.getItem("loupe.themeMode");
    if (saved === "dark") {
      return "dark";
    }
  } catch {
    // ignore storage errors
  }
  return "light";
}

function resolveTheme(mode: ThemeMode): "light" | "dark" {
  return mode;
}

interface AppState {
  tab: AppTab;
  capturesSubTab: CapturesSubTab;
  themeMode: ThemeMode;
  platformOs: string | null;
  usbSupported: boolean;
  profile: ServerProfile;
  authMode: "login" | "register" | "forgot";
  authUser: UserSummary | null;
  authError: string | null;
  authNotice: string | null;
  authBusy: boolean;
  authMfaRequired: boolean;
  authTotpCode: string;
  mfaStatus: MfaStatusResponse | null;
  mfaLoading: boolean;
  mfaBusy: boolean;
  mfaError: string | null;
  mfaNotice: string | null;
  totpSetup: TotpSetupResponse | null;
  totpConfirmCode: string;
  totpBackupCodes: string[] | null;
  totpDisablePassword: string;
  totpDisableCode: string;
  gdprExportBusy: boolean;
  gdprNotice: string | null;
  gdprError: string | null;
  deleteAccountConfirm: boolean;
  deleteAccountPassword: string;
  deleteAccountBusy: boolean;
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
  capturesSubTab: "archive",
  themeMode: loadThemeMode(),
  platformOs: null,
  usbSupported: !detectInitialIos(),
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
  authMfaRequired: false,
  authTotpCode: "",
  mfaStatus: null,
  mfaLoading: false,
  mfaBusy: false,
  mfaError: null,
  mfaNotice: null,
  totpSetup: null,
  totpConfirmCode: "",
  totpBackupCodes: null,
  totpDisablePassword: "",
  totpDisableCode: "",
  gdprExportBusy: false,
  gdprNotice: null,
  gdprError: null,
  deleteAccountConfirm: false,
  deleteAccountPassword: "",
  deleteAccountBusy: false,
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
    transportMode: detectInitialMobile() ? "wifi" : "usb",
    wifiAddr: DEFAULT_WIFI_ADDR,
    hello: null,
    isDkBoard: false,
    hasTofSensor: null,
    skinSealUserTouched: false,
    demosaicInRust: false,
    previewEnabled: true,
    lightMode: LIGHT_MODE_WHITE_PAR,
    previewRes: PREVIEW_RES_AUTO,
    jpegQuality: 90,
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
    frameIsRaw8Lossless: false,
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
let lastRawCfaFrame: PreviewFramePacket | null = null;
let fpsWindowFrames = 0;
let fpsWindowStart = performance.now();

function escapeHtml(text: string): string {
  return text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

const reportedErrorCache = new Map<string, number>();

function extractJsonErrorDetail(rawBody: string): string {
  const trimmed = rawBody.trim();
  if (!trimmed) return "";
  if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
    try {
      const parsed = JSON.parse(trimmed) as Record<string, unknown>;
      if (typeof parsed.detail === "string" && parsed.detail.trim()) {
        return parsed.detail.trim();
      }
      if (Array.isArray(parsed.detail) && parsed.detail.length > 0) {
        const msgs = parsed.detail
          .map((item) => {
            if (typeof item === "string") return item;
            if (item && typeof item === "object" && "msg" in item) {
              return String((item as { msg: unknown }).msg);
            }
            return "";
          })
          .filter(Boolean);
        if (msgs.length > 0) return msgs.join("; ");
      }
      if (typeof parsed.message === "string" && parsed.message.trim()) {
        return parsed.message.trim();
      }
      if (typeof parsed.error === "string" && parsed.error.trim()) {
        return parsed.error.trim();
      }
    } catch {
      // Fall through to raw text
    }
  }
  return trimmed;
}

function isUserInputOrExpectedError(status: number | null, message: string): boolean {
  const lower = message.toLowerCase();
  if (status !== null) {
    if (status >= 500) return false; // Always report server-side 5xx
    if (status === 401 || status === 422 || status === 429) return true;
    // 4xx that clearly stems from user form input or normal auth flow
    if (
      /invalid (email|password|credentials|otp|totp|code|mfa)|already (exists|registered|in use)|password.*(short|weak|match|required)|missing required|field required|not found/i.test(
        lower
      )
    ) {
      return true;
    }
    return false;
  }
  // Non-HTTP expected/user-action errors (device unplugged, user validation, offline)
  return /not connected|no loupe|disconnected|skin seal|please enter|cannot be empty|offline|cancelled|canceled|timeout|timed out|failed to fetch|networkerror/i.test(
    lower
  );
}

function reportBugIfUnexpected(
  status: number | null,
  friendlyMsg: string,
  originalErr: unknown
): void {
  if (isUserInputOrExpectedError(status, friendlyMsg)) {
    return;
  }
  const now = Date.now();
  const prev = reportedErrorCache.get(friendlyMsg) ?? 0;
  if (now - prev < 30_000) {
    return;
  }
  reportedErrorCache.set(friendlyMsg, now);
  if (reportedErrorCache.size > 64) {
    reportedErrorCache.clear();
  }
  const errObj =
    originalErr instanceof Error ? originalErr : new Error(friendlyMsg);
  const area =
    status !== null && status >= 500
      ? `http_${status}_server`
      : status !== null
        ? `http_${status}_unexpected`
        : "ui_unexpected";
  captureAppError(errObj, area);
}

function errorMessage(err: unknown, fallback: string): string {
  let raw = "";
  if (err instanceof Error && err.message) {
    raw = err.message;
  } else if (typeof err === "string" && err.trim()) {
    raw = err.trim();
  } else {
    return fallback;
  }

  let status: number | null = null;
  let friendly = raw;

  // Match "Server returned HTTP 400: {...}" or "HTTP 500: ..." or "HTTP 400 from <url>"
  const httpMatch = raw.match(
    /^(?:Server returned\s+)?HTTP\s+(\d{3})(?:\s+from\s+\S+)?(?:\s*:\s*([\s\S]*))?$/i
  );
  if (httpMatch) {
    status = Number(httpMatch[1]);
    const detail = extractJsonErrorDetail(httpMatch[2] ?? "");
    friendly = detail ? `Error ${status}: ${detail}` : `Error ${status}`;
  } else {
    const detail = extractJsonErrorDetail(raw);
    if (detail && detail !== raw) {
      friendly = detail;
    }
  }

  reportBugIfUnexpected(status, friendly, err);
  return friendly;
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
      const eng =
        s.frameEncoding === "rgba8"
          ? "Rust CPU"
          : s.frameEncoding === "h264"
            ? "WebCodecs H.264"
            : renderer?.usesWebGL2
              ? "WebGL2"
              : "2D";
      const prefix = s.frameIsRaw8Lossless ? "RAW8 LOSSLESS" : "RAW-CFA";
      modeChip.textContent = `${prefix} · ${eng}`;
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

  const streamResEl = document.querySelector<HTMLDivElement>("#stream-res-status");
  if (streamResEl) {
    if (s.connection !== "connected") {
      streamResEl.textContent = "Connect a device to configure stream optics.";
    } else if (!s.hasFrame || s.frameWidth <= 0) {
      streamResEl.textContent = s.previewEnabled
        ? "Waiting for preview frames…"
        : "Preview streaming paused.";
    } else if (
      (s.previewRes === PREVIEW_RES_FULL_1120 ||
        s.previewRes === PREVIEW_RES_RAW8_1120 ||
        (s.previewRes === PREVIEW_RES_AUTO && s.transportMode === "usb")) &&
      !s.frameIsRawCfa &&
      s.frameWidth <= 320
    ) {
      streamResEl.textContent = `Streaming ${s.frameWidth}×${s.frameHeight} binned RGB (fallback from 1120×1360 — check PSRAM/VENC status or lower JPEG quality).`;
    } else {
      const modeLabel = s.frameIsRaw8Lossless
        ? "RAW8 lossless"
        : s.frameIsRawCfa
          ? "RAW-CFA"
          : "RGB JPEG";
      streamResEl.textContent = `Streaming ${s.frameWidth}×${s.frameHeight} ${modeLabel}`;
    }
  }

  const demosaicNoteEl = document.querySelector<HTMLDivElement>("#demosaic-status-note");
  if (demosaicNoteEl) {
    const engineLabel = s.demosaicInRust
      ? "Rust CPU"
      : renderer?.usesWebGL2
        ? "WebGL2 GPU"
        : "Canvas 2D";
    if (!s.hasFrame) {
      demosaicNoteEl.textContent = `Idle · ${engineLabel} · ${s.gammaMode} · IR ${s.irSubtractWeight.toFixed(3)}`;
    } else if (s.syntheticActive || s.frameIsRawCfa) {
      const srcLabel = s.frameIsRaw8Lossless ? "RAW8 lossless" : "RAW-CFA";
      demosaicNoteEl.textContent = `Active on ${srcLabel} · ${engineLabel} · ${s.gammaMode} · IR ${s.irSubtractWeight.toFixed(3)}`;
    } else {
      demosaicNoteEl.textContent = `Bypassed — incoming ${s.frameWidth}×${s.frameHeight} RGB JPEG is already demosaiced on-device; switch to 1120 RAW-CFA, RAW8, or Test CFA.`;
    }
  }
}

function formatQualityLabel(q: number): string {
  return q >= 100 ? "100 (Lossless RAW8)" : String(q);
}

function syncOpticsControlsDom(): void {
  const s = state.scan;
  const prevEnChk = document.querySelector<HTMLInputElement>("#chk-preview-en");
  if (prevEnChk) {
    prevEnChk.checked = s.previewEnabled;
  }
  document.querySelectorAll<HTMLButtonElement>("[data-res]").forEach((btn) => {
    btn.classList.toggle("active", Number(btn.dataset.res) === s.previewRes);
  });
  document.querySelectorAll<HTMLButtonElement>("[data-light]").forEach((btn) => {
    btn.classList.toggle("active", Number(btn.dataset.light) === s.lightMode);
  });
  const lightLabel = document.querySelector<HTMLSpanElement>("#label-light-mode");
  if (lightLabel) {
    lightLabel.textContent = `Illumination · ${lightModeLabel(s.lightMode)}`;
  }
  const qualitySlider = document.querySelector<HTMLInputElement>("#slider-quality");
  if (qualitySlider) {
    qualitySlider.value = String(Math.max(80, Math.min(100, s.jpegQuality)));
  }
  const qualityVal = document.querySelector<HTMLSpanElement>("#val-quality");
  if (qualityVal) {
    qualityVal.textContent = formatQualityLabel(s.jpegQuality);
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
  const battEl = document.querySelector<HTMLSpanElement>("#kpi-batt");
  if (battEl) {
    battEl.className = "v";
    if (t.battery_mv > 0) {
      battEl.innerHTML = t.charging
        ? `${t.battery_mv} mV ${icon("charging", 14)}`
        : `${t.battery_mv} mV`;
    } else {
      battEl.textContent = "—";
    }
  }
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
        <div class="mono mt-sm">${escapeHtml(b.saved_path)}</div>
        ${
          isTauriRuntime()
            ? `<div class="row mt-sm">
                <button id="btn-preview-last-burst" class="btn secondary compact" type="button">${icon("preview", 14)}<span>Preview frames</span></button>
                <button id="btn-analyze-last-burst" class="btn secondary compact" type="button">${icon("activity", 14)}<span>Analyze locally</span></button>
                <button id="btn-package-last-burst" class="btn compact" type="button">${icon("package", 14)}<span>Package .loupe</span></button>
              </div>`
            : ""
        }
      </div>`;
    document.querySelector("#btn-preview-last-burst")?.addEventListener("click", () => {
      state.tab = "captures";
      state.capturesSubTab = "archive";
      void handlePreviewLocalCapture(b.saved_path);
    });
    document.querySelector("#btn-analyze-last-burst")?.addEventListener("click", () => {
      state.tab = "captures";
      state.capturesSubTab = "analysis";
      void handleAnalyzeLocalPath(b.saved_path);
    });
    document.querySelector("#btn-package-last-burst")?.addEventListener("click", () => {
      void (async () => {
        try {
          const pkg = await packageBurstToLoupe(b.saved_path, state.capturesDir);
          state.statusBanner = `Packaged ${pkg.filename} (${pkg.frame_count}f, counter #${pkg.capture_counter}, ${pkg.ca_key_id}) — verified offline`;
          state.tab = "captures";
          state.capturesSubTab = "archive";
          await handleRefreshCaptures();
        } catch (err) {
          state.scan.error = errorMessage(err, "Packaging failed.");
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
    lastRawCfaFrame =
      frame.encoding === "raw8" || (frame.isRawCfa && frame.encoding === "jpeg")
        ? frame
        : null;
    await renderer.renderFrame(frame);

    const canvas = document.querySelector<HTMLCanvasElement>("#preview-canvas");
    state.scan.hasFrame = true;
    state.scan.frameIsRawCfa = frame.isRawCfa;
    state.scan.frameIsRaw8Lossless = frame.isRaw8Uncompressed;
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
    state.scan.error = errorMessage(err, "Failed to render preview frame.");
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
      syncOpticsControlsDom();
      updateScanHud();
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
  if (!isUsbSupported()) {
    state.scan.transportMode = "wifi";
  }
  if (state.scan.transportMode === "wifi") {
    state.scan.previewRes = PREVIEW_RES_AUTO;
  }
  fpsWindowFrames = 0;
  fpsWindowStart = performance.now();
  state.scan.totalFrames = 0;
  state.scan.fps = 0;
  state.scan.hasFrame = false;
  state.scan.frameIsRaw8Lossless = false;
  lastRawCfaFrame = null;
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
        gammaMode: state.scan.gammaMode,
        irSubtractWeight: state.scan.irSubtractWeight,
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
      errorMessage(err, "Failed to connect to Loupe device.");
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
  state.scan.frameIsRaw8Lossless = false;
  state.scan.statusKind = "warn";
  state.scan.statusNote = "Disconnected cleanly (CMD_BYE).";
  frameBusy = false;
  lastRawCfaFrame = null;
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
    syncOpticsControlsDom();
    updateScanHud();
    state.scan.error = null;
    updateStatusDom();
  } catch (err) {
    state.scan.error =
      errorMessage(err, "Failed to apply device config.");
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
      errorMessage(err, "Burst capture failed.");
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
  lastRawCfaFrame = null;
  state.scan.frameIsRawCfa = true;
  state.scan.frameIsRaw8Lossless = false;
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
    const topCandidates = state.scan.guidanceCandidates.slice(0, 10);
    const current = state.scan.guidanceSelectedPaths.slice(0, 1);
    if (
      current.length === 1 &&
      topCandidates.some((c) => c.path === current[0])
    ) {
      state.scan.guidanceSelectedPaths = current;
    } else if (topCandidates.length > 0) {
      state.scan.guidanceSelectedPaths = [topCandidates[0].path];
    } else {
      state.scan.guidanceSelectedPaths = [];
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
      const paths = (
        state.scan.guidanceSelectedPaths.length > 0
          ? state.scan.guidanceSelectedPaths
          : state.scan.guidanceCandidates.slice(0, 1).map((c) => c.path)
      ).slice(0, 1);
      const cfg = await setGuidanceConfig(true, paths, state.capturesDir);
      state.scan.guidanceEnabled = cfg.enabled;
      state.scan.guidanceSelectedPaths = cfg.selected_paths.slice(0, 1);
      for (const p of state.scan.guidanceSelectedPaths) {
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
    state.scan.error = errorMessage(err, "Failed to update guidance.");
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
      const dotColor = aligned ? "#5ec294" : lm.matched ? "#dfa95a" : "#94928b";

      if (resid >= 1.5) {
        lmLines.push(
          `<line x1="${lx.toFixed(1)}" y1="${ly.toFixed(1)}" x2="${rx.toFixed(1)}" y2="${ry.toFixed(1)}" stroke="${dotColor}" stroke-opacity="0.6" stroke-width="1.2" stroke-dasharray="${lm.matched ? "" : "2 2"}" />`
        );
      }
      // Target reference ring (cobalt) + live landmark dot (amber -> positive on lock)
      lmDots.push(
        `<circle cx="${rx.toFixed(1)}" cy="${ry.toFixed(1)}" r="3.4" fill="none" stroke="#7da5db" stroke-opacity="0.85" stroke-width="1.2" />` +
          `<circle cx="${lx.toFixed(1)}" cy="${ly.toFixed(1)}" r="2.6" fill="${dotColor}" stroke="rgba(22,22,21,0.7)" stroke-width="0.9" />`
      );
    }
    parts.push(`<g class="gv-landmarks">${lmLines.join("")}${lmDots.join("")}</g>`);
  }

  if (est.state === "locked") {
    parts.push(`
      <g transform="translate(${cx}, ${cy})">
        <circle cx="0" cy="0" r="42" fill="none" stroke="rgba(22,22,21,0.6)" stroke-width="5" />
        <circle cx="0" cy="0" r="42" fill="none" stroke="#5ec294" stroke-width="2.5" />
        <path d="M -13 1 L -4 10 L 15 -9" fill="none" stroke="rgba(22,22,21,0.65)" stroke-width="5" stroke-linecap="round" stroke-linejoin="round" />
        <path d="M -13 1 L -4 10 L 15 -9" fill="none" stroke="#5ec294" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" />
        <rect x="-76" y="108" width="152" height="24" rx="3" fill="rgba(22, 22, 21, 0.90)" stroke="#5ec294" stroke-width="1" />
        <text x="0" y="124" text-anchor="middle" fill="#9de0bf" font-size="11" font-weight="500" font-family="IBM Plex Mono, monospace">Aligned · Hold steady</text>
      </g>
    `);
    svg.innerHTML = parts.join("");
    return;
  }

  const color = est.state === "aligning" ? "#7da5db" : "#dfa95a";
  const textFill = est.state === "aligning" ? "#f5f4f0" : "#f5f4f0";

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
      <rect x="-34" y="-88" width="68" height="20" rx="3" fill="rgba(22, 22, 21, 0.88)" stroke="${color}" stroke-width="1" />
      <text x="0" y="-74" text-anchor="middle" fill="${textFill}" font-size="11" font-weight="500" font-family="IBM Plex Mono, monospace">${cw ? "CW" : "CCW"} ${Math.abs(est.dtheta_deg).toFixed(0)}°</text>
    `);
  }

  const cue = formatMoveCue(est.dx_mm, est.dy_mm, est.dtheta_deg);
  centerParts.push(`
    <rect x="-104" y="108" width="208" height="24" rx="3" fill="rgba(22, 22, 21, 0.90)" stroke="${color}" stroke-width="1" />
    <text x="0" y="124" text-anchor="middle" fill="${textFill}" font-size="11" font-weight="500" font-family="IBM Plex Mono, monospace">${escapeHtml(cue)}</text>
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
  const dxStr = `${est.dx_mm >= 0 ? "+" : ""}${est.dx_mm.toFixed(1)}`;
  const dyStr = `${est.dy_mm >= 0 ? "+" : ""}${est.dy_mm.toFixed(1)}`;
  const dtStr = `${est.dtheta_deg >= 0 ? "+" : ""}${est.dtheta_deg.toFixed(0)}°`;
  const title =
    est.state === "locked"
      ? "Locked"
      : est.state === "aligning"
        ? "Aligning"
        : est.state === "near"
          ? "Near"
          : "Searching";

  hud.innerHTML = `
    <span class="guide-ring"></span>
    <span class="guide-state">${title}</span>
    <span class="guide-vec">dx ${dxStr} · dy ${dyStr} mm · ${dtStr}</span>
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
      errorMessage(err, "Failed to discover server capabilities.");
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
      errorMessage(err, "Failed to load burst frame previews.");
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
    state.localAnalysisError = errorMessage(err, "Local analysis failed.");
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
    state.compareError = errorMessage(err, "Comparison failed.");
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
      errorMessage(err, "Failed to scan local captures.");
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
      errorMessage(err, "Verification failed.");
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
    handleRefreshMfaStatus(),
  ]);
}

async function handleRefreshUploadQueue(): Promise<void> {
  try {
    state.uploadQueue = await listUploadQueue();
  } catch (err) {
    state.uploadQueueError =
      errorMessage(err, "Failed to load upload queue.");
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
      errorMessage(err, "Failed to enqueue archive.");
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
      errorMessage(err, "Offline queue sync failed.");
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
      errorMessage(err, "Failed to remove queued item.");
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
      errorMessage(err, "Device claiming failed.");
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
    state.exportStatus = errorMessage(err, "CSV export failed.");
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
    state.exportStatus = errorMessage(err, "Report export failed.");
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
    state.aiError = errorMessage(err, "AI feedback request failed.");
  } finally {
    state.aiBusy = false;
    render();
  }
}

async function handleAuthSubmit(
  email: string,
  password: string,
  displayName?: string,
  totpCode?: string
): Promise<void> {
  state.authBusy = true;
  state.authError = null;
  state.authNotice = null;
  state.statusBanner = null;
  state.profile.email = email;
  render();

  try {
    if (state.authMode === "forgot") {
      state.authNotice = await authForgotPassword(state.profile.serverUrl, email);
      return;
    }
    const sess =
      state.authMode === "register"
        ? await authRegister(state.profile.serverUrl, email, password, displayName)
        : await authLogin(state.profile.serverUrl, email, password, totpCode);
    state.profile.serverUrl = sess.server_url;
    state.profile.authenticated = sess.authenticated;
    state.authUser = sess.user;
    state.profile.email = sess.user?.email ?? email;
    state.authMfaRequired = false;
    state.authTotpCode = "";
    state.statusBanner =
      state.authMode === "register"
        ? `Account created and signed in as ${state.profile.email}.`
        : `Signed in as ${state.profile.email}.`;
    await refreshCloudData();
  } catch (err) {
    const msg = errorMessage(err, "Authentication failed.");
    if (
      state.authMode === "login" &&
      /mfa code required|authenticator or backup code/i.test(msg)
    ) {
      state.authMfaRequired = true;
    }
    state.authError = msg;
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

function clearSignedInState(): void {
  revokeArtifactUrls();
  state.profile.authenticated = false;
  state.authUser = null;
  state.authMfaRequired = false;
  state.authTotpCode = "";
  state.cloudDevices = [];
  state.bodySites = [];
  state.cloudSiteFilterId = "";
  state.cloudCaptures = [];
  state.selectedResults = null;
  state.mfaStatus = null;
  state.mfaError = null;
  state.mfaNotice = null;
  state.totpSetup = null;
  state.totpConfirmCode = "";
  state.totpBackupCodes = null;
  state.totpDisablePassword = "";
  state.totpDisableCode = "";
  state.gdprError = null;
  state.gdprNotice = null;
  state.deleteAccountConfirm = false;
  state.deleteAccountPassword = "";
}

async function handleAuthLogout(): Promise<void> {
  try {
    await authLogout();
  } catch {
    // ignore
  }
  clearSignedInState();
  state.statusBanner = "Signed out.";
  render();
}

async function handleRefreshMfaStatus(): Promise<void> {
  if (!state.profile.authenticated || state.profile.localOnlyMode) return;
  state.mfaLoading = true;
  state.mfaError = null;
  render();
  try {
    state.mfaStatus = await authMfaStatus();
  } catch (err) {
    state.mfaError = errorMessage(err, "Failed to load MFA status.");
  } finally {
    state.mfaLoading = false;
    render();
  }
}

async function handleStartTotpSetup(): Promise<void> {
  state.mfaBusy = true;
  state.mfaError = null;
  state.mfaNotice = null;
  state.totpBackupCodes = null;
  render();
  try {
    state.totpSetup = await authTotpSetup();
    state.totpConfirmCode = "";
  } catch (err) {
    state.mfaError = errorMessage(err, "Failed to start TOTP setup.");
  } finally {
    state.mfaBusy = false;
    render();
  }
}

function handleCancelTotpSetup(): void {
  state.totpSetup = null;
  state.totpConfirmCode = "";
  state.mfaError = null;
  render();
}

async function handleConfirmTotpSetup(code: string): Promise<void> {
  const trimmed = code.trim();
  if (!trimmed) {
    state.mfaError = "Enter the 6-digit code from your authenticator app.";
    render();
    return;
  }
  state.mfaBusy = true;
  state.mfaError = null;
  state.mfaNotice = null;
  render();
  try {
    const res = await authTotpConfirm(trimmed);
    state.totpSetup = null;
    state.totpConfirmCode = "";
    state.totpBackupCodes = Array.isArray(res.backup_codes) ? res.backup_codes : [];
    state.mfaNotice = "Authenticator app (TOTP) is now enabled. Save your backup codes below.";
    await handleRefreshMfaStatus();
  } catch (err) {
    state.mfaError = errorMessage(err, "Failed to confirm TOTP setup.");
  } finally {
    state.mfaBusy = false;
    render();
  }
}

async function handleDisableTotp(password: string, code: string): Promise<void> {
  if (!password) {
    state.mfaError = "Enter your account password to disable TOTP.";
    render();
    return;
  }
  if (!code.trim()) {
    state.mfaError = "Enter a current 6-digit TOTP code or backup code to disable TOTP.";
    render();
    return;
  }
  state.mfaBusy = true;
  state.mfaError = null;
  state.mfaNotice = null;
  render();
  try {
    const detail = await authTotpDisable(password, code.trim());
    state.totpDisablePassword = "";
    state.totpDisableCode = "";
    state.totpBackupCodes = null;
    state.mfaNotice = detail || "Authenticator OTP disabled.";
    await handleRefreshMfaStatus();
  } catch (err) {
    state.mfaError = errorMessage(err, "Failed to disable TOTP.");
  } finally {
    state.mfaBusy = false;
    render();
  }
}

async function handleRevokePasskey(passkeyId: string, label: string): Promise<void> {
  const confirmed = window.confirm(
    `Revoke passkey "${label}"? You will no longer be able to sign in with it.`
  );
  if (!confirmed) return;
  state.mfaBusy = true;
  state.mfaError = null;
  state.mfaNotice = null;
  render();
  try {
    const detail = await authDeletePasskey(passkeyId);
    state.mfaNotice = detail || `Revoked passkey "${label}".`;
    await handleRefreshMfaStatus();
  } catch (err) {
    state.mfaError = errorMessage(err, "Failed to revoke passkey.");
  } finally {
    state.mfaBusy = false;
    render();
  }
}

async function handleExportMyData(): Promise<void> {
  state.gdprExportBusy = true;
  state.gdprError = null;
  state.gdprNotice = null;
  render();
  try {
    const data = await authExportData();
    const stamp = new Date().toISOString().replace(/[:.]/g, "-");
    const filename = `loupe-account-export-${stamp}.json`;
    const saved = await exportAnalysisReport(filename, JSON.stringify(data, null, 2));
    state.gdprNotice = `Account data exported to ${saved}`;
  } catch (err) {
    state.gdprError = errorMessage(err, "Failed to export account data.");
  } finally {
    state.gdprExportBusy = false;
    render();
  }
}

async function handleDeleteMyAccount(password: string): Promise<void> {
  if (!state.deleteAccountConfirm) {
    state.gdprError = "Check the confirmation box before permanently deleting your account.";
    render();
    return;
  }
  if (!password) {
    state.gdprError = "Enter your account password to confirm permanent deletion.";
    render();
    return;
  }
  const confirmed = window.confirm(
    "Permanently delete your Loupe account, captures, body sites, and passkeys? This cannot be undone."
  );
  if (!confirmed) return;

  state.deleteAccountBusy = true;
  state.gdprError = null;
  state.gdprNotice = null;
  render();
  try {
    const detail = await authDeleteAccount(password);
    clearSignedInState();
    state.profile.email = null;
    state.statusBanner = detail || "Account and associated captures have been permanently deleted.";
  } catch (err) {
    state.gdprError = errorMessage(err, "Failed to delete account.");
  } finally {
    state.deleteAccountBusy = false;
    render();
  }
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
      errorMessage(err, "Failed to load devices.");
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
      errorMessage(err, "Failed to unlink device.");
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
      errorMessage(err, "Failed to create body site.");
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
      errorMessage(err, "Failed to load cloud captures.");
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
    const msg = errorMessage(err, "Upload failed.");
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
      errorMessage(err, "Failed to fetch analysis results.");
  } finally {
    state.resultsLoading = false;
    render();
  }
}

function renderTopbar(): string {
  const s = state.scan;
  const statusClass =
    s.connection === "connected"
      ? "ok"
      : s.connection === "connecting"
        ? "warn"
        : "";
  const statusText =
    s.connection === "connected"
      ? escapeHtml(s.hello?.serial || "Connected")
      : s.connection === "connecting"
        ? "Linking"
        : "Standby";

  return `
    <header class="topbar">
      <div class="brand">
        <span class="brand-mark" aria-hidden="true">
          <svg viewBox="0 0 512 512" width="22" height="22">
            <g fill="none" stroke="currentColor" stroke-width="18" stroke-linecap="round" stroke-linejoin="round">
              <circle cx="256" cy="256" r="240.00"/>
              <circle cx="256" cy="256" r="45.71"/>
              <path d="M 256.00 102.49 C 327.85 102.49, 391.24 147.55, 413.13 190.91 C 344.78 203.93, 332.03 138.75, 256.00 138.75 C 179.97 138.75, 167.22 203.93, 98.87 190.91 C 120.76 147.55, 184.15 102.49, 256.00 102.49 Z"/>
              <path d="M 256.00 409.51 C 327.85 409.51, 391.24 364.45, 413.13 321.09 C 344.78 308.07, 332.03 373.25, 256.00 373.25 C 179.97 373.25, 167.22 308.07, 98.87 321.09 C 120.76 364.45, 184.15 409.51, 256.00 409.51 Z"/>
            </g>
          </svg>
        </span>
        <span>Loupe</span>
      </div>
      <div class="topbar-meta">
        <span class="status-inline ${statusClass}">
          <span class="status-dot"></span>
          <span>${statusText}</span>
        </span>
      </div>
    </header>
  `;
}

function renderNav(): string {
  const tabs: Array<{ id: AppTab; label: string; count?: number; iconHtml: string }> = [
    { id: "scan", label: "Scan", iconHtml: icon("scan", 16) },
    { id: "captures", label: "Captures", count: state.captures.length, iconHtml: icon("archive", 16) },
    {
      id: "devices",
      label: "Devices",
      count: state.cloudDevices.length + (state.scan.connection === "connected" ? 1 : 0),
      iconHtml: icon("device", 16),
    },
    { id: "auth", label: "Server", iconHtml: icon("server", 16) },
    { id: "settings", label: "Settings", iconHtml: icon("settings", 16) },
  ];
  return `
    <nav class="nav" aria-label="Primary navigation">
      ${tabs
        .map(
          (t) =>
            `<button data-tab="${t.id}" class="${state.tab === t.id ? "active" : ""}" type="button">
              ${t.iconHtml}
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
              <span>${connected ? "Live feed" : "Optical standby"}</span>
            </span>
            ${
              connected
                ? `<span id="board-status-badge" class="tag ${s.hasTofSensor ? "cobalt" : "warn"}">${
                    s.hasTofSensor === true
                      ? "ToF active"
                      : s.hasTofSensor === false
                        ? "Bench · no ToF"
                        : s.isDkBoard
                          ? "Bench · DK"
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
              ${icon("play", 14)}<span>Test CFA</span>
            </button>
            <button id="btn-toggle-reticle" class="btn secondary compact" type="button">
              ${icon("reticle", 14)}<span>Reticle: ${s.showReticle ? "On" : "Off"}</span>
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
            <svg viewBox="0 0 512 512" width="52" height="52" aria-hidden="true">
              <g fill="none" stroke="currentColor" stroke-width="14" stroke-linecap="round" stroke-linejoin="round">
                <circle cx="256" cy="256" r="240.00"/>
                <circle cx="256" cy="256" r="45.71"/>
                <path d="M 256.00 102.49 C 327.85 102.49, 391.24 147.55, 413.13 190.91 C 344.78 203.93, 332.03 138.75, 256.00 138.75 C 179.97 138.75, 167.22 203.93, 98.87 190.91 C 120.76 147.55, 184.15 102.49, 256.00 102.49 Z"/>
                <path d="M 256.00 409.51 C 327.85 409.51, 391.24 364.45, 413.13 321.09 C 344.78 308.07, 332.03 373.25, 256.00 373.25 C 179.97 373.25, 167.22 308.07, 98.87 321.09 C 120.76 364.45, 184.15 409.51, 256.00 409.51 Z"/>
              </g>
            </svg>
            <span class="empty-title">No optical signal</span>
            <p>
              ${
                tauri
                  ? !isUsbSupported()
                    ? "Join the Loupe Wi-Fi SoftAP and connect to stream live RGB-IR preview"
                    : "Connect Loupe over USB-C or Wi-Fi SoftAP to stream live optical preview"
                  : "Web preview mode — click Test CFA to inspect the WebGL2 RGB-IR demosaic shader"
              }
            </p>
          </div>

          <div class="viewport-hud-top">
            <span id="hud-mode" class="hud-chip">Idle</span>
            <span id="hud-fps" class="hud-chip">— fps</span>
          </div>
          <div class="viewport-hud-bottom">
            <span id="hud-dims" class="hud-chip">—</span>
            <span id="hud-bytes" class="hud-chip">0 frames</span>
          </div>
        </div>
      </section>

      <!-- Flattened Instrument Inspector (single hairline-divided panel) -->
      <aside class="panel-stack">
        <!-- Connection -->
        <section class="panel-section">
          <h3>Connection</h3>
          ${
            isUsbSupported()
              ? `
          <div class="segmented">
            <button data-transport="usb" class="${s.transportMode === "usb" ? "active" : ""}" ${connected || connecting ? "disabled" : ""}>USB-C</button>
            <button data-transport="wifi" class="${s.transportMode === "wifi" ? "active" : ""}" ${connected || connecting ? "disabled" : ""}>Wi-Fi SoftAP</button>
          </div>`
              : ""
          }

          ${
            !isUsbSupported() || s.transportMode === "wifi"
              ? `
            <div class="field compact-field">
              <label for="wifi-addr-input">Device address</label>
              <input id="wifi-addr-input" type="text" value="${escapeHtml(s.wifiAddr)}" ${connected || connecting ? "disabled" : ""} />
            </div>`
              : ""
          }

          ${
            connected
              ? `<button id="btn-disconnect" class="btn secondary full">${icon("unlink", 16)}<span>Disconnect</span></button>`
              : `<button id="btn-connect" class="btn full" ${!tauri || connecting ? "disabled" : ""}>${icon("link", 16)}<span>${connecting ? "Connecting…" : `Connect ${isUsbSupported() && s.transportMode === "usb" ? "USB-C" : "Wi-Fi"}`}</span></button>`
          }
        </section>

        <!-- Burst Capture -->
        <section class="panel-section">
          <h3>Multispectral burst</h3>
          <label class="checkbox-row">
            <span>Require skin seal (ToF gate)</span>
            <input id="chk-skin-seal" type="checkbox" ${s.requireSkinSeal ? "checked" : ""} />
          </label>
          <button id="btn-capture-burst" class="btn full" ${!connected || s.burstInProgress ? "disabled" : ""}>
            ${icon("scan", 16)}<span>Capture 12-frame RAW10 burst</span>
          </button>
          <div id="burst-status-box"></div>
        </section>

        <!-- Telemetry (promoted above advanced optics folds) -->
        <section class="panel-section">
          <h3>Instrument telemetry</h3>
          <div class="telemetry-grid">
            <div class="kpi-tile" data-spec="tof"><span class="k">ToF distance</span><span id="kpi-tof" class="v">—</span></div>
            <div class="kpi-tile" data-spec="seal"><span class="k">Skin seal</span><span id="kpi-seal" class="v">—</span></div>
            <div class="kpi-tile" data-spec="thermal"><span class="k">LED temp</span><span id="kpi-temp" class="v">—</span></div>
            <div class="kpi-tile"><span class="k">Battery</span><span id="kpi-batt" class="v">—</span></div>
            <div class="kpi-tile" data-spec="hydration"><span class="k">Hydration</span><span id="kpi-hyd" class="v">—</span></div>
            <div class="kpi-tile"><span class="k">Transport</span><span id="kpi-xport" class="v">—</span></div>
          </div>
        </section>

        <!-- Collapsible: Guided Re-Scan -->
        <details class="inspector-fold" ${s.guidanceEnabled ? "open" : ""}>
          <summary>
            <span>Guided re-scan</span>
            <span class="fold-chevron">${icon("chevronDown", 16)}</span>
          </summary>
          <div class="fold-body">
            <label class="checkbox-row">
              <span>Compare with previous scan</span>
              <input id="chk-guidance-en" type="checkbox" ${s.guidanceEnabled ? "checked" : ""} ${!tauri || s.guidanceBusy ? "disabled" : ""} />
            </label>
            ${
              s.guidanceEnabled
                ? `
              <div class="guidance-ref-list">
                ${
                  s.guidanceCandidates.length === 0
                    ? `<div class="muted-sm">No saved scans in ${escapeHtml(state.capturesDir)}</div>`
                    : s.guidanceCandidates
                        .slice(0, 10)
                        .map(
                          (c, idx) => `
                  <label class="checkbox-row guidance-ref-item">
                    <span class="mono">${escapeHtml(c.filename)}${idx === 0 ? " (latest)" : ""}</span>
                    <input type="radio" name="guidance-ref" data-guide-ref="${escapeHtml(c.path)}" ${s.guidanceSelectedPaths[0] === c.path ? "checked" : ""} />
                  </label>
                `
                        )
                        .join("")
                }
              </div>
              <div class="slider-row">
                <div class="slider-head">
                  <label for="slider-ghost-opacity">Ghost opacity</label>
                  <span id="val-ghost-opacity" class="val">${Math.round(s.guidanceOpacity * 100)}%</span>
                </div>
                <input id="slider-ghost-opacity" type="range" min="0" max="0.6" step="0.05" value="${s.guidanceOpacity}" />
              </div>
              <label class="checkbox-row">
                <span>Landmark point cloud</span>
                <input id="chk-guidance-landmarks" type="checkbox" ${s.guidanceShowLandmarks ? "checked" : ""} />
              </label>
              <label class="checkbox-row">
                <span>Auto-capture when locked</span>
                <input id="chk-guidance-autocap" type="checkbox" ${s.guidanceAutoCapture ? "checked" : ""} />
              </label>
            `
                : `<div class="muted-sm">${tauri ? "SE(2) area matcher aligned to your latest scan" : "Available in Tauri desktop and mobile"}</div>`
            }
          </div>
        </details>

        <!-- Collapsible: Optics & Stream -->
        <details class="inspector-fold">
          <summary>
            <span>Optics &amp; stream</span>
            <span class="fold-chevron">${icon("chevronDown", 16)}</span>
          </summary>
          <div class="fold-body">
            <label class="checkbox-row">
              <span>Stream live preview</span>
              <input id="chk-preview-en" type="checkbox" ${s.previewEnabled ? "checked" : ""} ${!connected ? "disabled" : ""} />
            </label>

            ${
              s.transportMode !== "usb"
                ? `
            <div class="control-group">
              <span class="micro-label">Resolution</span>
              <div class="segmented">
                <button data-res="${PREVIEW_RES_AUTO}" class="${s.previewRes === PREVIEW_RES_AUTO ? "active" : ""}" ${!connected ? "disabled" : ""}>Auto</button>
                <button data-res="${PREVIEW_RES_RAW8_1120}" class="${s.previewRes === PREVIEW_RES_RAW8_1120 ? "active" : ""}" ${!connected ? "disabled" : ""}>RAW8</button>
                <button data-res="${PREVIEW_RES_FULL_1120}" class="${s.previewRes === PREVIEW_RES_FULL_1120 ? "active" : ""}" ${!connected ? "disabled" : ""}>1120</button>
                <button data-res="${PREVIEW_RES_BINNED_272}" class="${s.previewRes === PREVIEW_RES_BINNED_272 ? "active" : ""}" ${!connected ? "disabled" : ""}>272</button>
              </div>
            </div>
            `
                : ""
            }

            <div class="control-group">
              <span id="label-light-mode" class="micro-label">Illumination · ${lightModeLabel(s.lightMode)}</span>
              <div class="segmented">
                <button data-light="${LIGHT_MODE_WHITE_PAR}" class="${s.lightMode === LIGHT_MODE_WHITE_PAR ? "active" : ""}" ${!connected ? "disabled" : ""}>Par</button>
                <button data-light="${LIGHT_MODE_WHITE_XPOL}" class="${s.lightMode === LIGHT_MODE_WHITE_XPOL ? "active" : ""}" ${!connected ? "disabled" : ""}>X-Pol</button>
                <button data-light="${LIGHT_MODE_WHITE_ALL}" class="${s.lightMode === LIGHT_MODE_WHITE_ALL ? "active" : ""}" ${!connected ? "disabled" : ""}>All</button>
                <button data-light="${LIGHT_MODE_OFF}" class="${s.lightMode === LIGHT_MODE_OFF ? "active" : ""}" ${!connected ? "disabled" : ""}>Off</button>
              </div>
              ${
                connected && (s.isDkBoard || s.hasTofSensor === false)
                  ? `<div class="muted-sm">DK bring-up kit has no optical LED ring (applies on Loupe Mainboard).</div>`
                  : ""
              }
            </div>

            ${
              s.transportMode !== "usb"
                ? `
            <div class="slider-row">
              <div class="slider-head">
                <label for="slider-quality">Stream quality</label>
                <span id="val-quality" class="val">${formatQualityLabel(s.jpegQuality)}</span>
              </div>
              <input id="slider-quality" type="range" min="80" max="95" step="1" value="${Math.max(80, Math.min(95, s.jpegQuality))}" ${!connected ? "disabled" : ""} />
            </div>
            `
                : ""
            }

            <div id="stream-res-status" class="muted-sm"></div>
          </div>
        </details>

        <!-- Collapsible: Strategy B Demosaic -->
        <details class="inspector-fold">
          <summary>
            <span>RGB-IR demosaic</span>
            <span class="fold-chevron">${icon("chevronDown", 16)}</span>
          </summary>
          <div class="fold-body">
            <div class="control-group">
              <span class="micro-label">Engine</span>
              <div class="segmented">
                <button data-engine="gpu" class="${!s.demosaicInRust ? "active" : ""}" ${!tauri || connecting ? "disabled" : ""}>WebGL2 GPU</button>
                <button data-engine="rust" class="${s.demosaicInRust ? "active" : ""}" ${!tauri || connecting ? "disabled" : ""}>Rust CPU</button>
              </div>
            </div>

            <div class="control-group">
              <span class="micro-label">Gamma curve</span>
              <div class="segmented">
                <button data-gamma="sqrt" class="${s.gammaMode === "sqrt" ? "active" : ""}">Sqrt</button>
                <button data-gamma="srgb" class="${s.gammaMode === "srgb" ? "active" : ""}">sRGB</button>
                <button data-gamma="linear" class="${s.gammaMode === "linear" ? "active" : ""}">Linear</button>
              </div>
            </div>

            <div class="slider-row">
              <div class="slider-head">
                <label for="slider-ir">IR subtraction</label>
                <span id="val-ir" class="val">${s.irSubtractWeight.toFixed(3)}</span>
              </div>
              <input id="slider-ir" type="range" min="0" max="0.75" step="0.025" value="${s.irSubtractWeight}" />
            </div>

            <div id="demosaic-status-note" class="muted-sm"></div>
          </div>
        </details>
      </aside>
    </div>
  `;
}

function renderAccountSecurityAndGdprSection(): string {
  if (!state.profile.authenticated || state.profile.localOnlyMode) {
    return "";
  }
  const mfa = state.mfaStatus;
  const totpEnabled = Boolean(mfa?.totp_enabled);
  const passkeys = mfa?.passkeys ?? [];

  return `
    <div class="grid-2 mt-lg">
      <section class="card">
        <div class="row" style="justify-content:space-between;align-items:center;">
          <div>
            <h2>Two-factor authentication &amp; passkeys</h2>
            <p class="subtitle">Protect your Loupe account with an authenticator app (TOTP) or WebAuthn passkeys.</p>
          </div>
          <button id="mfa-refresh-btn" class="btn secondary compact" type="button" ${state.mfaLoading || state.mfaBusy ? "disabled" : ""}>
            ${icon("refresh", 14)}<span>${state.mfaLoading ? "Loading…" : "Refresh"}</span>
          </button>
        </div>

        <div class="kv-grid mt-md">
          <div>
            <span class="k">Authenticator (TOTP)</span>
            <span class="v">
              <span class="tag ${totpEnabled ? "ok" : ""}">${totpEnabled ? "Enabled" : "Disabled"}</span>
            </span>
          </div>
          <div>
            <span class="k">Backup codes left</span>
            <span class="v">${totpEnabled ? String(mfa?.backup_codes_remaining ?? 0) : "—"}</span>
          </div>
          <div>
            <span class="k">Passkeys</span>
            <span class="v">${passkeys.length}</span>
          </div>
        </div>

        ${state.mfaNotice ? `<div class="alert ok mt-md">${escapeHtml(state.mfaNotice)}</div>` : ""}
        ${state.mfaError ? `<div class="alert err mt-md">${escapeHtml(state.mfaError)}</div>` : ""}

        ${
          state.totpBackupCodes && state.totpBackupCodes.length > 0
            ? `
          <div class="alert warn mt-md">
            <strong>Save your one-time backup codes</strong>
            <div class="muted-sm mt-sm">Each code can be used once if you lose access to your authenticator app.</div>
            <pre class="mono mt-sm" style="white-space:pre-wrap;word-break:break-all;margin:8px 0;">${escapeHtml(state.totpBackupCodes.join("  "))}</pre>
            <div class="row mt-sm">
              <button id="totp-copy-backup-btn" class="btn secondary compact" type="button">Copy backup codes</button>
              <button id="totp-dismiss-backup-btn" class="btn secondary compact" type="button">I saved them</button>
            </div>
          </div>
        `
            : ""
        }

        ${
          !totpEnabled
            ? state.totpSetup
              ? `
            <div class="mt-md" style="padding:12px;border:1px solid var(--border);border-radius:10px;">
              <strong>Step 1: Add to your authenticator app</strong>
              <div class="field mt-sm">
                <label>Manual secret</label>
                <div class="mono" style="word-break:break-all;">${escapeHtml(state.totpSetup.secret)}</div>
              </div>
              <div class="field">
                <label>otpauth:// URI</label>
                <div class="mono" style="word-break:break-all;font-size:12px;">${escapeHtml(state.totpSetup.otpauth_uri)}</div>
              </div>
              <div class="row mb-md">
                <button id="totp-copy-uri-btn" class="btn secondary compact" type="button">Copy otpauth URI</button>
                <button id="totp-cancel-setup-btn" class="btn secondary compact" type="button" ${state.mfaBusy ? "disabled" : ""}>Cancel</button>
              </div>
              <form id="totp-confirm-form">
                <div class="field">
                  <label for="totp-confirm-code-input">Step 2: Enter 6-digit verification code</label>
                  <input
                    id="totp-confirm-code-input"
                    type="text"
                    inputmode="numeric"
                    autocomplete="one-time-code"
                    placeholder="123456"
                    value="${escapeHtml(state.totpConfirmCode)}"
                    ${state.mfaBusy ? "disabled" : ""}
                    required
                  />
                </div>
                <button type="submit" class="btn" ${state.mfaBusy ? "disabled" : ""}>
                  ${state.mfaBusy ? "Verifying…" : "Confirm &amp; enable TOTP"}
                </button>
              </form>
            </div>
          `
              : `
            <div class="row mt-md">
              <button id="totp-setup-btn" class="btn" type="button" ${state.mfaBusy ? "disabled" : ""}>
                ${state.mfaBusy ? "Starting…" : "Set up authenticator (TOTP)"}
              </button>
            </div>
          `
            : `
          <form id="totp-disable-form" class="mt-md" style="padding:12px;border:1px solid var(--border);border-radius:10px;">
            <strong>Disable authenticator (TOTP)</strong>
            <div class="muted-sm mt-sm mb-md">Requires both your account password and a current 6-digit TOTP or backup code.</div>
            <div class="field">
              <label for="totp-disable-password-input">Account password</label>
              <input
                id="totp-disable-password-input"
                type="password"
                placeholder="••••••••"
                value="${escapeHtml(state.totpDisablePassword)}"
                ${state.mfaBusy ? "disabled" : ""}
                required
              />
            </div>
            <div class="field">
              <label for="totp-disable-code-input">Current TOTP or backup code</label>
              <input
                id="totp-disable-code-input"
                type="text"
                autocomplete="one-time-code"
                placeholder="123456 or backup code"
                value="${escapeHtml(state.totpDisableCode)}"
                ${state.mfaBusy ? "disabled" : ""}
                required
              />
            </div>
            <button type="submit" class="btn danger compact" ${state.mfaBusy ? "disabled" : ""}>
              ${state.mfaBusy ? "Disabling…" : "Disable TOTP"}
            </button>
          </form>
        `
        }

        <div class="mt-lg">
          <h3>Registered passkeys</h3>
          ${
            passkeys.length === 0
              ? `<p class="muted-sm mt-sm">No passkeys registered on this account.</p>`
              : `
            <div class="mt-sm" style="display:flex;flex-direction:column;gap:8px;">
              ${passkeys
                .map(
                  (pk) => `
                <div class="row" style="justify-content:space-between;align-items:center;padding:8px 10px;border:1px solid var(--border);border-radius:8px;">
                  <div>
                    <strong>${escapeHtml(pk.label || "Passkey")}</strong>
                    <div class="muted-sm">
                      Added ${escapeHtml(pk.created_at)}${pk.last_used_at ? ` · Last used ${escapeHtml(pk.last_used_at)}` : ""}
                    </div>
                  </div>
                  <button
                    type="button"
                    class="btn danger compact"
                    data-revoke-passkey="${escapeHtml(pk.id)}"
                    data-revoke-passkey-label="${escapeHtml(pk.label || "Passkey")}"
                    ${state.mfaBusy ? "disabled" : ""}
                  >Revoke</button>
                </div>
              `
                )
                .join("")}
            </div>
          `
          }
        </div>
      </section>

      <section class="card">
        <h2>Data &amp; GDPR account controls</h2>
        <p class="subtitle">
          Export a portable JSON archive of your account (GDPR Article 20) or permanently delete your account and cloud captures.
        </p>

        ${state.gdprNotice ? `<div class="alert ok mt-md">${escapeHtml(state.gdprNotice)}</div>` : ""}
        ${state.gdprError ? `<div class="alert err mt-md">${escapeHtml(state.gdprError)}</div>` : ""}

        <div class="mt-md">
          <h3>Export my data</h3>
          <p class="muted-sm mt-sm mb-md">
            Downloads your profile, linked devices, body sites, capture metadata, and analysis results as JSON.
          </p>
          <button id="gdpr-export-btn" class="btn secondary" type="button" ${state.gdprExportBusy ? "disabled" : ""}>
            ${state.gdprExportBusy ? "Exporting…" : "Export My Data (JSON)"}
          </button>
        </div>

        <form id="gdpr-delete-form" class="mt-lg" style="padding:12px;border:1px solid var(--danger, #c53030);border-radius:10px;">
          <h3>Delete account</h3>
          <p class="muted-sm mt-sm mb-md">
            Permanently deletes your account, cloud captures, analysis results, body sites, and passkeys, and unclaims your linked Loupe instruments. This action cannot be undone.
          </p>
          <div class="field">
            <label for="gdpr-delete-password-input">Confirm your password</label>
            <input
              id="gdpr-delete-password-input"
              type="password"
              placeholder="••••••••"
              value="${escapeHtml(state.deleteAccountPassword)}"
              ${state.deleteAccountBusy ? "disabled" : ""}
              required
            />
          </div>
          <label class="row mb-md" style="gap:8px;align-items:flex-start;cursor:pointer;">
            <input
              id="gdpr-delete-confirm-chk"
              type="checkbox"
              ${state.deleteAccountConfirm ? "checked" : ""}
              ${state.deleteAccountBusy ? "disabled" : ""}
            />
            <span class="muted-sm">I understand this permanently deletes my account and all cloud captures.</span>
          </label>
          <button
            type="submit"
            class="btn danger"
            ${!state.deleteAccountConfirm || state.deleteAccountBusy ? "disabled" : ""}
          >
            ${state.deleteAccountBusy ? "Deleting account…" : "Delete Account Permanently"}
          </button>
        </form>
      </section>
    </div>
  `;
}

function renderAuthView(): string {
  const caps = state.capabilities;
  return `
    <div class="section-head">
      <div>
        <span class="eyebrow">Endpoint &amp; account</span>
        <h1>Server</h1>
      </div>
      <span class="tag ${state.profile.localOnlyMode ? "" : state.profile.authenticated ? "ok" : "cobalt"}">
        ${state.profile.localOnlyMode ? "Offline mode" : state.profile.authenticated ? "Signed in" : "Not signed in"}
      </span>
    </div>

    <div class="grid-2">
      <section class="card">
        <h2>Server connection</h2>
        <p class="subtitle">
          Use Loupe Cloud, a self-hosted <code>loupe-server</code>, or work fully offline.
        </p>

        <div class="toggle-strip">
          <div>
            <strong>Offline / local-only mode</strong>
            <div class="muted-sm">Capture, verify, and analyze locally with zero server calls</div>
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

        <div class="row mb-md">
          <button id="discover-btn" class="btn" ${state.profile.localOnlyMode ? "disabled" : ""}>
            ${icon("refresh", 16)}<span>Discover</span>
          </button>
          <button id="preset-cloud" class="btn secondary" ${state.profile.localOnlyMode ? "disabled" : ""}>
            Loupe Cloud
          </button>
          <button id="preset-local" class="btn secondary" ${state.profile.localOnlyMode ? "disabled" : ""}>
            Localhost
          </button>
        </div>

        ${state.discoveryStatus ? `<div class="alert ok">${escapeHtml(state.discoveryStatus)}</div>` : ""}
        ${state.discoveryError ? `<div class="alert err">${escapeHtml(state.discoveryError)}</div>` : ""}

        ${
          caps && !state.profile.localOnlyMode
            ? `
          <div class="kv-grid mt-lg">
            <div><span class="k">Server version</span><span class="v">${escapeHtml(caps.server_version)}</span></div>
            <div><span class="k">loupe-core</span><span class="v">${escapeHtml(caps.loupe_core_version)}</span></div>
            <div><span class="k">Storage</span><span class="v">${escapeHtml(caps.storage_mode)}</span></div>
            <div><span class="k">AI feedback</span><span class="v">${caps.ai_feedback_enabled ? "Enabled" : "Disabled"}</span></div>
            <div><span class="k">Registration</span><span class="v">${caps.registration_open ? "Open" : "Invite only"}</span></div>
          </div>
        `
            : ""
        }
      </section>

      <section class="card">
        <h2>${
          state.authMode === "register"
            ? "Create account"
            : state.authMode === "forgot"
              ? "Reset password"
              : "Account sign in"
        }</h2>
        <p class="subtitle">
          ${
            state.profile.localOnlyMode
              ? "Local-only mode is active — no account required"
              : state.authMode === "forgot"
                ? `Send a single-use reset link from ${escapeHtml(state.profile.serverUrl)}`
                : `Endpoint: ${escapeHtml(state.profile.serverUrl)}`
          }
        </p>

        ${
          !state.profile.authenticated && !state.profile.localOnlyMode
            ? `
          <div class="segmented mb-md">
            <button type="button" id="auth-mode-login" class="${state.authMode === "login" ? "active" : ""}">Sign in</button>
            <button type="button" id="auth-mode-register" class="${state.authMode === "register" ? "active" : ""}">Create account</button>
            <button type="button" id="auth-mode-forgot" class="${state.authMode === "forgot" ? "active" : ""}">Reset</button>
          </div>
        `
            : ""
        }

        <form id="login-form">
          ${
            state.authMode === "register" && !state.profile.authenticated
              ? `
            <div class="field">
              <label for="display-name-input">Display name (optional)</label>
              <input
                id="display-name-input"
                type="text"
                placeholder="Your name"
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
              placeholder="name@domain.com"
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
              placeholder="••••••••"
              minlength="8"
              ${state.profile.localOnlyMode || state.authBusy ? "disabled" : ""}
              required
            />
          </div>
          `
              : ""
          }
          ${
            state.authMode === "login"
              ? `
          <div class="field">
            <label for="totp-code-input">
              ${
                state.authMfaRequired
                  ? "Authenticator or backup code (required)"
                  : "Authenticator or backup code (optional, if 2FA enabled)"
              }
            </label>
            <input
              id="totp-code-input"
              type="text"
              autocomplete="one-time-code"
              placeholder="6-digit code or backup code"
              value="${escapeHtml(state.authTotpCode)}"
              ${state.profile.localOnlyMode || state.authBusy ? "disabled" : ""}
              ${state.authMfaRequired ? "required" : ""}
            />
          </div>
          `
              : ""
          }
          <div class="row">
            <button type="submit" class="btn" ${state.profile.localOnlyMode || state.authBusy ? "disabled" : ""}>
              ${
                state.authBusy
                  ? "Working…"
                  : state.authMode === "forgot"
                    ? "Send reset link"
                    : state.authMode === "register"
                      ? "Create account"
                      : state.profile.authenticated
                        ? "Re-authenticate"
                        : "Sign in"
              }
            </button>
            ${
              state.profile.authenticated
                ? `<button type="button" id="signout-btn" class="btn secondary">${icon("logout", 16)}<span>Sign out</span></button>`
                : ""
            }
          </div>
        </form>

        ${state.authNotice ? `<div class="alert ok mt-md">${escapeHtml(state.authNotice)}</div>` : ""}
        ${state.authError ? `<div class="alert err mt-md">${escapeHtml(state.authError)}</div>` : ""}
        ${
          state.profile.authenticated
            ? `<div class="alert ok mt-md">
                Signed in as <strong>${escapeHtml(state.authUser?.email ?? state.profile.email ?? "")}</strong>
                ${state.authUser ? ` · ${escapeHtml(state.authUser.role)}${state.authUser.subscription_tier ? ` (${escapeHtml(state.authUser.subscription_tier)})` : ""}` : ""}
              </div>`
            : ""
        }
      </section>
    </div>

    ${renderAccountSecurityAndGdprSection()}
  `;
}

function renderDevicesView(): string {
  const localConnected = state.scan.connection === "connected" && state.scan.hello;
  return `
    <div class="section-head">
      <div>
        <span class="eyebrow">Hardware registry · LOUPE_AUTH_V1</span>
        <h1>Linked instruments</h1>
      </div>
      <div class="row">
        ${
          state.profile.authenticated && !state.profile.localOnlyMode
            ? `<button id="refresh-cloud-devices-btn" class="btn secondary compact" type="button" ${state.cloudDevicesLoading ? "disabled" : ""}>
                ${icon("refresh", 14)}<span>${state.cloudDevicesLoading ? "Refreshing…" : "Refresh"}</span>
              </button>`
            : ""
        }
      </div>
    </div>

    ${
      localConnected
        ? `
      <section class="card">
        <div class="item-header">
          <div>
            <strong>Connected local instrument</strong>
            <div class="mono muted-sm">${escapeHtml(localConnected.serial)} · fw v${escapeHtml(localConnected.fw_ver)}</div>
          </div>
          <span class="tag ok">${isUsbSupported() && state.scan.transportMode === "usb" ? "USB-C" : "Wi-Fi"} live</span>
        </div>
        ${
          state.profile.authenticated && !state.profile.localOnlyMode
            ? `
          <div class="row-stretch mt-md">
            <input id="claim-nickname-input" type="text" class="flex-1" placeholder="Nickname (optional)" value="${escapeHtml(state.claimNickname)}" />
            <button id="claim-connected-device-btn" class="btn compact" type="button" ${state.claimingDevice ? "disabled" : ""}>
              ${icon("link", 14)}<span>${state.claimingDevice ? "Claiming…" : "Claim instrument"}</span>
            </button>
          </div>
          ${state.claimStatus ? `<div class="alert ok mt-md">${escapeHtml(state.claimStatus)}</div>` : ""}
        `
            : `<p class="muted mt-md">Sign in on the <strong>Server</strong> tab to claim this instrument via <code>LOUPE_AUTH_V1</code>.</p>`
        }
      </section>
    `
        : ""
    }

    <section class="card">
      <h3>Account instruments</h3>
      ${state.cloudDevicesError ? `<div class="alert err mb-md">${escapeHtml(state.cloudDevicesError)}</div>` : ""}
      ${
        !state.profile.authenticated || state.profile.localOnlyMode
          ? `<p class="muted">Sign in on the <strong>Server</strong> tab to view devices linked to your account.</p>`
          : state.cloudDevices.length === 0
            ? `<p class="muted">${state.cloudDevicesLoading ? "Loading devices…" : "No instruments claimed to this account"}</p>`
            : `
        <div class="ledger">
          ${state.cloudDevices
            .map((d) => {
              return `
                <div class="ledger-row">
                  <div class="item-header">
                    <div>
                      <strong>${escapeHtml(d.nickname ?? d.serial_number)}</strong>
                      <div class="mono muted-sm">${escapeHtml(d.serial_number)}</div>
                    </div>
                    <div class="row">
                      <span class="tag ${d.qc_passed ? "ok" : "warn"}">${escapeHtml(d.lifecycle_status)}</span>
                    </div>
                  </div>

                  <div class="kv-grid">
                    <div><span class="k">Hardware rev</span><span class="v">${escapeHtml(d.hw_rev)}</span></div>
                    <div><span class="k">Firmware</span><span class="v">${escapeHtml(d.firmware_version ?? "—")}</span></div>
                    <div><span class="k">LCAL SHA-256</span><span class="v">${escapeHtml(d.lcal_sha256.slice(0, 16))}…</span></div>
                    <div><span class="k">Counter</span><span class="v">#${d.last_counter}</span></div>
                  </div>

                  <div class="row">
                    <button class="btn danger compact" data-unlink-cloud-device="${escapeHtml(d.id)}">${icon("unlink", 14)}<span>Unlink</span></button>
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
  /* Official 6-biomarker spectral palette from BRAND_GUIDELINES.md §3 */
  const seriesMeta: Array<{ key: keyof AnalysisHistoryPoint["scores"]; label: string; color: string }> = [
    { key: "pigmentation", label: "Pigmentation", color: "#C88A3B" },
    { key: "redness", label: "Redness", color: "#C85A4A" },
    { key: "texture_pores", label: "Texture & pores", color: "#4D5B6B" },
    { key: "fluorescence", label: "405 nm fluorescence", color: "#6E56CF" },
    { key: "shine", label: "Surface shine", color: "#2E7D9B" },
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

  const w = 720;
  const h = 220;
  const padL = 36;
  const padR = 16;
  const padT = 16;
  const padB = 28;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;

  const gridLines = [0, 25, 50, 75, 100]
    .map((val) => {
      const y = padT + plotH - (val / 100) * plotH;
      return `
        <line x1="${padL}" y1="${y.toFixed(1)}" x2="${w - padR}" y2="${y.toFixed(1)}" stroke="currentColor" stroke-opacity="0.10" />
        <text x="${padL - 8}" y="${(y + 4).toFixed(1)}" text-anchor="end" font-size="11" font-family="IBM Plex Mono, monospace" fill="currentColor" fill-opacity="0.55">${val}</text>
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
                  `<circle cx="${c.x.toFixed(1)}" cy="${c.y.toFixed(1)}" r="3" fill="${s.color}" />`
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
    <section class="card">
      <div class="item-header mb-md">
        <div>
          <h2>Longitudinal trends</h2>
          <div class="muted-sm">Biomarker appearance indices (0–100) across local analyses</div>
        </div>
        <div class="row">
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
          <button id="export-csv-btn" class="btn secondary compact" type="button">${icon("download", 14)}<span>CSV</span></button>
          <button id="export-html-btn" class="btn secondary compact" type="button">${icon("download", 14)}<span>Report</span></button>
        </div>
      </div>

      ${state.exportStatus ? `<div class="alert ok mb-md">${escapeHtml(state.exportStatus)}</div>` : ""}

      <div class="trend-chart-wrap">
        ${
          pts.length === 0
            ? `<p class="empty-state">Run one or more local 12-frame analyses to plot longitudinal curves</p>`
            : `<svg class="trend-svg" viewBox="0 0 ${w} ${h}" role="img" aria-label="Biomarker trend chart">
                ${gridLines}
                ${polylines}
                <text x="${padL}" y="${h - 6}" font-size="11" font-family="IBM Plex Mono, monospace" fill="currentColor" fill-opacity="0.55">${escapeHtml(pts[0].timestamp_utc.slice(0, 10))}</text>
                <text x="${w - padR}" y="${h - 6}" text-anchor="end" font-size="11" font-family="IBM Plex Mono, monospace" fill="currentColor" fill-opacity="0.55">${escapeHtml(pts[pts.length - 1].timestamp_utc.slice(0, 10))}</text>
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
    <section class="card">
      <div class="item-header mb-md">
        <div>
          <h3>Stateless cosmetic insights</h3>
          <div class="muted-sm">Sends numeric metrics only — never raw skin imagery</div>
        </div>
        <button id="ai-feedback-btn" class="btn secondary compact" type="button" ${state.aiBusy ? "disabled" : ""}>
          ${icon("activity", 14)}<span>${state.aiBusy ? "Generating…" : "Generate"}</span>
        </button>
      </div>
      <div class="row-stretch">
        <input id="ai-question-input" type="text" class="flex-2" placeholder="Focus question (optional)" value="${escapeHtml(state.aiQuestion)}" />
        <input id="ai-byo-key-input" type="password" class="flex-1" placeholder="Session API key (optional)" value="${escapeHtml(state.aiByoKey)}" />
      </div>
      ${state.aiError ? `<div class="alert err mt-md">${escapeHtml(state.aiError)}</div>` : ""}
      ${
        state.aiFeedback
          ? `<div class="alert ok mt-md">
              <div class="pre-wrap">${escapeHtml(state.aiFeedback.summary)}</div>
              <div class="muted-sm mt-sm">${escapeHtml(state.aiFeedback.model)} · ${escapeHtml(state.aiFeedback.disclaimer)}</div>
            </div>`
          : ""
      }
    </section>
  `;
}

function renderUploadQueueCard(): string {
  const pendingCount = state.uploadQueue.filter((i) => i.status !== "completed").length;
  return `
    <section class="card">
      <div class="item-header mb-md">
        <div>
          <h3>Offline upload queue</h3>
          <div class="muted-sm">Automatic retry queue for <code>.loupe</code> archives</div>
        </div>
        <div class="row">
          <span class="tag ${pendingCount > 0 ? "warn" : "ok"}">${pendingCount} pending</span>
          <button id="sync-queue-btn" class="btn secondary compact" type="button" ${
            state.uploadQueueBusy || !state.profile.authenticated || state.profile.localOnlyMode
              ? "disabled"
              : ""
          }>${icon("upload", 14)}<span>${state.uploadQueueBusy ? "Syncing…" : "Sync now"}</span></button>
        </div>
      </div>
      ${state.uploadQueueError ? `<div class="alert err mb-sm">${escapeHtml(state.uploadQueueError)}</div>` : ""}
      ${
        state.uploadQueue.length === 0
          ? `<p class="muted">No archives queued</p>`
          : `
        <div class="ledger">
          ${state.uploadQueue
            .map(
              (item) => `
            <div class="ledger-row">
              <div class="item-header">
                <div>
                  <strong class="mono">${escapeHtml(item.local_path.split(/[\\/]/).pop() ?? item.local_path)}</strong>
                  <div class="muted-sm">Attempts: ${item.attempts}${item.last_error ? ` · ${escapeHtml(item.last_error)}` : ""}</div>
                </div>
                <div class="row">
                  <span class="tag ${
                    item.status === "completed"
                      ? "ok"
                      : item.status === "failed"
                        ? "err"
                        : "warn"
                  }">${escapeHtml(item.status)}</span>
                  <button class="btn secondary compact" type="button" data-remove-queue-item="${escapeHtml(item.id)}">${icon("trash", 14)}<span>Remove</span></button>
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

function renderCapturesArchiveSubView(canCloud: boolean): string {
  return `
    <section class="panel-stack">
      <div class="panel-section">
        <h3>Offline .loupe verification</h3>
        <div class="row-stretch">
          <input
            id="verify-path-input"
            type="text"
            class="flex-1"
            value="${escapeHtml(state.verifyPathInput)}"
            placeholder="/path/to/capture.loupe"
          />
          <button id="verify-archive-btn" class="btn" type="button">${icon("verify", 16)}<span>Verify</span></button>
        </div>
        ${
          state.verifyResult
            ? `<div class="alert ok">
                Verified <strong>${escapeHtml(state.verifyResult.device_serial)}</strong> · counter #${state.verifyResult.capture_counter} · ${state.verifyResult.frame_count}f · CA ${escapeHtml(
                  state.verifyResult.ca_key_id
                )}
              </div>`
            : ""
        }
        ${state.verifyError ? `<div class="alert err">${escapeHtml(state.verifyError)}</div>` : ""}
      </div>

      ${
        canCloud
          ? `
        <div class="panel-section">
          <h3>Body site tagging</h3>
          <div class="row-stretch">
            <select id="body-site-select" class="flex-1">
              <option value="">No body site selected</option>
              ${state.bodySites
                .map(
                  (s) =>
                    `<option value="${escapeHtml(s.id)}" ${s.id === state.selectedBodySiteId ? "selected" : ""}>${escapeHtml(s.label)}</option>`
                )
                .join("")}
            </select>
            <input id="new-body-site-input" type="text" class="flex-1" placeholder="New site (e.g. Left cheek)" />
            <button id="create-body-site-btn" class="btn secondary compact" type="button">${icon("plus", 14)}<span>Add site</span></button>
          </div>
          ${state.cloudCapturesError ? `<div class="alert err">${escapeHtml(state.cloudCapturesError)}</div>` : ""}
        </div>
      `
          : ""
      }
    </section>

    ${
      state.frameGallery || state.frameGalleryBusy || state.frameGalleryError
        ? `
      <section class="card">
        <div class="item-header mb-md">
          <div>
            <h3>Burst frame preview</h3>
            <div class="muted-sm">Individual spectral frames from the selected capture</div>
          </div>
          ${
            state.frameGallery
              ? `<div class="row">
                  <span class="tag ok">${state.frameGallery.frames.length}f · ${state.frameGallery.width}×${state.frameGallery.height} · ${state.frameGallery.elapsed_ms.toFixed(0)} ms</span>
                  <button class="btn compact" type="button" data-analyze-local="${escapeHtml(state.frameGallery.source_path)}" ${state.localAnalysisBusy ? "disabled" : ""}>${icon("activity", 14)}<span>Analyze locally</span></button>
                </div>`
              : ""
          }
        </div>

        ${state.frameGalleryError ? `<div class="alert err">${escapeHtml(state.frameGalleryError)}</div>` : ""}
        ${
          state.frameGalleryBusy
            ? `<p class="muted">Unpacking RAW10 burst frames…</p>`
            : state.frameGallery
              ? (() => {
                  const gal = state.frameGallery;
                  const activeFrame =
                    gal.frames.find((f) => f.name === state.frameGalleryActive) ?? gal.frames[0];
                  const activeUrl = activeFrame ? state.frameGalleryUrls[activeFrame.name] : undefined;
                  return `
                    <div class="burst-preview-stage">
                      ${
                        activeUrl
                          ? `<img class="burst-preview-main" src="${activeUrl}" alt="${escapeHtml(activeFrame?.name ?? "Burst frame")}" />`
                          : `<div class="muted">Preview image unavailable</div>`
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
              : ""
        }
      </section>
    `
        : ""
    }

    <section class="card">
      <div class="item-header mb-md">
        <div>
          <h3>Local archive ledger</h3>
          <div class="muted-sm">Select a row to inspect spectral frames</div>
        </div>
        <span class="mono muted-sm">${state.captures.length} ${state.captures.length === 1 ? "capture" : "captures"}</span>
      </div>

      ${
        state.captures.length === 0
          ? `<p class="empty-state">No local captures found</p>`
          : `
        <div class="ledger">
          ${state.captures
            .map((c) => {
              const isRawBurst = c.filename.toLowerCase().endsWith(".bin");
              const isSelected = state.selectedCapturePath === c.path;
              const status = isRawBurst
                ? `<span class="tag">Raw LPB1</span>`
                : c.verified
                  ? `<span class="status-inline ok"><span class="status-dot"></span><span>Verified</span></span>`
                  : `<span class="status-inline err"><span class="status-dot"></span><span>Failed</span></span>`;
              const isUploading = state.uploadingPath === c.path;
              return `
                <div class="ledger-row selectable ${isSelected ? "selected" : ""}" data-preview-capture="${escapeHtml(c.path)}">
                  <div class="item-header">
                    <div>
                      <strong class="mono">${escapeHtml(c.filename)}</strong>
                      <div class="muted-sm">${escapeHtml(c.captured_at_utc ?? "Unknown timestamp")} · ${formatBytes(c.size_bytes)} · ${c.frame_count ?? 12}f</div>
                    </div>
                    <div class="row">
                      ${status}
                      ${
                        isTauriRuntime()
                          ? `<button class="btn secondary compact" type="button" data-preview-capture-btn="${escapeHtml(c.path)}" ${state.frameGalleryBusy ? "disabled" : ""}>${icon("preview", 14)}<span>Frames</span></button>`
                          : ""
                      }
                      ${
                        isTauriRuntime() && isRawBurst
                          ? `<button class="btn secondary compact" type="button" data-package-burst="${escapeHtml(c.path)}">${icon("package", 14)}<span>Package</span></button>`
                          : ""
                      }
                      ${
                        isTauriRuntime()
                          ? `<button class="btn ${canCloud && c.verified ? "secondary" : ""} compact" type="button" data-analyze-local="${escapeHtml(c.path)}" ${state.localAnalysisBusy ? "disabled" : ""}>${icon("activity", 14)}<span>Analyze</span></button>`
                          : ""
                      }
                      ${
                        canCloud && c.verified
                          ? `<button class="btn compact" type="button" data-upload-capture="${escapeHtml(c.path)}" ${isUploading ? "disabled" : ""}>
                              ${icon("upload", 14)}<span>${isUploading ? "Uploading…" : "Upload"}</span>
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
                      <div><span class="k">ToF distance</span><span class="v">${c.telemetry.tof_distance_mm.toFixed(1)} mm</span></div>
                      <div><span class="k">Hydration</span><span class="v">${c.telemetry.hydration_pf.toFixed(1)} pF</span></div>
                      <div><span class="k">LED / sensor</span><span class="v">${c.telemetry.temp_led_c.toFixed(1)}°C / ${c.telemetry.temp_sensor_c.toFixed(1)}°C</span></div>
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
      `
      }
    </section>
  `;
}

function renderCapturesAnalysisSubView(): string {
  return `
    <section class="card">
      <div class="item-header mb-md">
        <div>
          <h2>Offline skin analysis</h2>
          <div class="muted-sm">12-frame radiometric reconstruction running locally in Rust</div>
        </div>
        ${
          state.localAnalysis
            ? `<span class="tag ok">${state.localAnalysis.frame_count}f · ${state.localAnalysis.elapsed_ms.toFixed(0)} ms</span>`
            : `<span class="tag">Local engine</span>`
        }
      </div>

      ${state.localAnalysisError ? `<div class="alert err mb-md">${escapeHtml(state.localAnalysisError)}</div>` : ""}
      ${
        state.localAnalysisBusy
          ? `<p class="muted">Running 12-frame reconstruction &amp; Poisson relief map…</p>`
          : !state.localAnalysis
            ? `<p class="empty-state">Select <strong>Analyze</strong> on any capture in Archive &amp; Verify to inspect spectral maps and biomarker indices</p>`
            : (() => {
                const a = state.localAnalysis;
                const activeUrl = state.localAnalysisMaps[state.localAnalysisActiveMap];
                const scoreRows: Array<[string, number | null, string]> = [
                  ["Pigmentation", a.scores.pigmentation, "var(--spec-melanin)"],
                  ["Redness", a.scores.redness, "var(--spec-erythema)"],
                  ["Texture & pores", a.scores.texture_pores, "var(--spec-topography)"],
                  ["405 nm fluorescence", a.scores.fluorescence, "var(--spec-uv)"],
                  ["Surface shine", a.scores.shine, "var(--spec-hydration)"],
                  ["Hydration", a.scores.hydration, "var(--spec-hydration)"],
                ];
                return `
                  <div class="analysis-layout">
                    <div>
                      <div class="row mb-sm">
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
                            : `<div class="muted">Select a map</div>`
                        }
                      </div>
                    </div>
                    <div class="stack-md">
                      <div class="score-list">
                        ${scoreRows
                          .filter(([, v]) => v !== null)
                          .map(([lbl, val, color]) => {
                            const frac = Math.max(0, Math.min(100, val ?? 0)) / 100;
                            return `
                          <div class="score-row" style="--score-color: ${color};">
                            <div class="score-head"><span>${escapeHtml(lbl)}</span><span class="mono">${(val ?? 0).toFixed(0)} / 100</span></div>
                            <div class="score-bar"><div class="score-fill" style="transform: scaleX(${frac.toFixed(3)});"></div></div>
                          </div>
                        `;
                          })
                          .join("")}
                      </div>
                      <div class="row">
                        ${Object.entries(a.flags)
                          .map(
                            ([k, v]) =>
                              `<span class="tag ${
                                k === "dark_seal_ok" ? (v ? "ok" : "err") : v ? "warn" : "ok"
                              }">${escapeHtml(k.replaceAll("_", " "))}: ${v ? "Yes" : "No"}</span>`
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
      <h2>Longitudinal compare</h2>
      <p class="subtitle">SE(2) registration aligning a follow-up capture onto a baseline scan</p>
      ${
        state.scan.guidanceCandidates.length < 2
          ? `<p class="muted">${isTauriRuntime() ? "Save at least two local captures to compare side by side" : "Available in Tauri desktop and mobile"}</p>`
          : `
        <div class="row-stretch mb-md">
          <select id="cmp-baseline-select" class="flex-1">
            ${state.scan.guidanceCandidates
              .map(
                (c) =>
                  `<option value="${escapeHtml(c.path)}" ${c.path === state.compareBaselinePath ? "selected" : ""}>Baseline: ${escapeHtml(c.filename)}</option>`
              )
              .join("")}
          </select>
          <select id="cmp-followup-select" class="flex-1">
            ${state.scan.guidanceCandidates
              .map(
                (c) =>
                  `<option value="${escapeHtml(c.path)}" ${c.path === state.compareFollowupPath ? "selected" : ""}>Follow-up: ${escapeHtml(c.filename)}</option>`
              )
              .join("")}
          </select>
          <button id="btn-compare-local" class="btn compact" type="button" ${state.compareBusy ? "disabled" : ""}>
            ${icon("compare", 14)}<span>${state.compareBusy ? "Aligning…" : "Compare"}</span>
          </button>
        </div>
      `
      }
      ${state.compareError ? `<div class="alert err mb-md">${escapeHtml(state.compareError)}</div>` : ""}
      ${
        state.compareResult && state.compareBaselineUrl && state.compareFollowupUrl
          ? `
        <div class="row mb-md">
          <span class="tag ${state.compareResult.alignment.state === "locked" ? "ok" : "warn"}">${escapeHtml(state.compareResult.alignment.state)}</span>
          <span class="mono muted-sm">Δx ${state.compareResult.alignment.dx_mm.toFixed(2)} mm · Δy ${state.compareResult.alignment.dy_mm.toFixed(2)} mm · Δθ ${state.compareResult.alignment.dtheta_deg.toFixed(1)}° · NCC ${state.compareResult.alignment.ncc.toFixed(2)} · Overlap ${state.compareResult.alignment.overlap_pct.toFixed(0)}%</span>
        </div>
        <div class="swipe-stage">
          <img class="swipe-img" src="${escapeHtml(state.compareBaselineUrl)}" alt="Baseline aligned" />
          <img id="swipe-followup-img" class="swipe-img swipe-top" src="${escapeHtml(state.compareFollowupUrl)}" alt="Follow-up aligned" style="clip-path: inset(0 ${100 - state.compareSwipePct}% 0 0);" />
          <div id="swipe-divider" class="swipe-divider" style="left:${state.compareSwipePct}%"></div>
          <span class="swipe-label left">Follow-up</span>
          <span class="swipe-label right">Baseline</span>
        </div>
        <input id="swipe-slider" type="range" min="0" max="100" value="${state.compareSwipePct}" class="mt-sm" />
        <div class="kv-grid mt-md">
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
  `;
}

function renderCapturesTrendsSubView(canCloud: boolean): string {
  return `
    ${renderTrendAndExportsCard()}
    ${renderUploadQueueCard()}
    ${canCloud ? renderAiInsightsCard() : ""}
    ${
      canCloud
        ? `
      <section class="card">
        <div class="item-header mb-md">
          <h3>Cloud captures</h3>
          <div class="w-filter">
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
            ? `<p class="muted">${state.cloudCapturesLoading ? "Loading cloud captures…" : "No captures uploaded yet"}</p>`
            : `
          <div class="ledger">
            ${state.cloudCaptures
              .map(
                (cc) => `
              <div class="ledger-row">
                <div class="item-header">
                  <div>
                    <strong class="mono">Counter #${cc.capture_counter}</strong>
                    <div class="muted-sm">${escapeHtml(cc.captured_at_utc)} · ${formatBytes(cc.archive_size_bytes)}</div>
                  </div>
                  <div class="row">
                    <span class="tag ${cc.signature_verified ? "ok" : "err"}">${cc.signature_verified ? "Verified" : "Unverified"}</span>
                    <button class="btn secondary compact" type="button" data-view-results="${escapeHtml(cc.id)}">${icon("preview", 14)}<span>Results</span></button>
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
            ? `<p class="muted mt-md">Loading analysis results…</p>`
            : state.selectedResults
              ? `
            <div class="results-panel">
              <h4>Analysis results · Capture #${state.selectedResults.capture.capture_counter}</h4>
              ${
                state.selectedResults.results.length === 0
                  ? `<p class="muted">No analysis results recorded yet</p>`
                  : state.selectedResults.results
                      .map((r) => {
                        const metricEntries = Object.entries(r.metrics_json ?? {});
                        return `
                          <div class="mt-md">
                            <div class="row mb-sm">
                              <span class="tag ${r.status === "succeeded" || r.status === "completed" ? "ok" : r.status === "failed" ? "err" : "warn"}">${escapeHtml(r.status)}</span>
                              <span class="mono muted-sm">${escapeHtml(r.pipeline_kind)} v${escapeHtml(r.pipeline_version)}</span>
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
                                : `<p class="muted">Metrics pending worker completion</p>`
                            }
                            ${
                              r.ai_feedback_md
                                ? `<div class="alert ok mt-sm">${escapeHtml(r.ai_feedback_md)}</div>`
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

function renderCapturesView(): string {
  const canCloud = state.profile.authenticated && !state.profile.localOnlyMode;
  const pendingQueue = state.uploadQueue.filter((i) => i.status !== "completed").length;
  const subTabs: Array<{ id: CapturesSubTab; label: string; iconHtml: string; count?: number }> = [
    { id: "archive", label: "Archive & verify", iconHtml: icon("archive", 16), count: state.captures.length },
    { id: "analysis", label: "Analysis & compare", iconHtml: icon("layers", 16) },
    { id: "trends", label: "Trends & sync", iconHtml: icon("trends", 16), count: pendingQueue > 0 ? pendingQueue : undefined },
  ];

  const subContent =
    state.capturesSubTab === "archive"
      ? renderCapturesArchiveSubView(canCloud)
      : state.capturesSubTab === "analysis"
        ? renderCapturesAnalysisSubView()
        : renderCapturesTrendsSubView(canCloud);

  return `
    <div class="section-head">
      <div>
        <span class="eyebrow">Cryptographic provenance &amp; biomarkers</span>
        <h1>Captures</h1>
      </div>
      <div class="row">
        <button id="refresh-captures-btn" class="btn secondary compact" type="button">${icon("refresh", 14)}<span>Rescan local</span></button>
        ${
          canCloud
            ? `<button id="refresh-cloud-captures-btn" class="btn secondary compact" type="button" ${state.cloudCapturesLoading ? "disabled" : ""}>${icon("refresh", 14)}<span>Refresh cloud</span></button>`
            : ""
        }
      </div>
    </div>

    <div class="subnav" role="tablist" aria-label="Captures sections">
      ${subTabs
        .map(
          (st) => `
        <button type="button" role="tab" aria-selected="${state.capturesSubTab === st.id ? "true" : "false"}" data-captures-subtab="${st.id}" class="${state.capturesSubTab === st.id ? "active" : ""}">
          ${st.iconHtml}
          <span>${st.label}</span>
          ${st.count !== undefined ? `<span class="nav-count">${st.count}</span>` : ""}
        </button>
      `
        )
        .join("")}
    </div>

    ${subContent}
  `;
}

function renderSettingsView(): string {
  const telemetry = getTelemetryPrefs();
  return `
    <div class="section-head">
      <div>
        <span class="eyebrow">Client configuration</span>
        <h1>Settings</h1>
      </div>
      <span class="tag">${isTauriRuntime() ? "Tauri native" : "Web preview"}</span>
    </div>

    <div class="grid-2">
      <section class="panel-stack">
        <div class="panel-section">
          <h3>Appearance</h3>
          <p class="subtitle">
            Applies Light or Dark theme consistently across all screens, including Live Scan
          </p>
          <div class="segmented">
            <button data-theme-mode="light" class="${state.themeMode === "light" ? "active" : ""}" type="button">Light</button>
            <button data-theme-mode="dark" class="${state.themeMode === "dark" ? "active" : ""}" type="button">Dark</button>
          </div>
        </div>

        <div class="panel-section">
          <h3>Server endpoint</h3>
          <div class="field compact-field">
            <label for="settings-server-url">Active server URL</label>
            <input
              id="settings-server-url"
              type="url"
              value="${escapeHtml(state.profile.serverUrl)}"
            />
          </div>

          <div class="row">
            <button id="settings-save-url" class="btn" type="button">${icon("check", 16)}<span>Save &amp; discover</span></button>
            <button id="settings-reset-cloud" class="btn secondary" type="button">Loupe Cloud</button>
          </div>
        </div>
      </section>

      <section class="card">
        <h3>Local archive &amp; trust anchor</h3>
        <p class="subtitle">
          Local <code>.loupe</code> storage directory and embedded Factory CA
        </p>

        <div class="field">
          <label for="settings-captures-dir">Captures directory</label>
          <input
            id="settings-captures-dir"
            type="text"
            value="${escapeHtml(state.capturesDir)}"
          />
        </div>

        <div class="kv-grid">
          <div><span class="k">Factory root CA</span><span class="v">loupe-factory-ca-v1</span></div>
          <div><span class="k">Verifier</span><span class="v">loupe-client-core</span></div>
          <div><span class="k">Hardware</span><span class="v">STM32N6570-DK / Rev E</span></div>
          <div><span class="k">Server</span><span class="v">${escapeHtml(state.profile.serverUrl.replace(/^https?:\/\//, ""))}</span></div>
        </div>
      </section>
    </div>

    <section class="card mt-lg">
      <h3>Privacy &amp; diagnostics (opt-in)</h3>
      <p class="subtitle">
        Disabled by default. Hosted by Loupe in the EU (OVHcloud) — no third-party trackers, no user IDs, no device serials, and never any skin or capture data.
      </p>

      <div class="row mt-md" style="justify-content:space-between;align-items:flex-start;gap:16px;">
        <div>
          <label for="settings-optin-analytics" style="font-weight:500;display:block;">Anonymous usage analytics (Umami)</label>
          <p class="muted" style="margin:2px 0 0;font-size:12px;">
            Shares screen navigation and high-level feature usage (platform &amp; app version only) to help us improve Loupe.
          </p>
        </div>
        <input
          id="settings-optin-analytics"
          type="checkbox"
          ${telemetry.analyticsOptIn ? "checked" : ""}
        />
      </div>

      <div class="row mt-md" style="justify-content:space-between;align-items:flex-start;gap:16px;">
        <div>
          <label for="settings-optin-crashes" style="font-weight:500;display:block;">Crash &amp; error reporting (GlitchTip)</label>
          <p class="muted" style="margin:2px 0 0;font-size:12px;">
            Sends scrubbed exception stack traces when something breaks (30-day automatic retention; emails, tokens, and local paths are redacted).
          </p>
        </div>
        <input
          id="settings-optin-crashes"
          type="checkbox"
          ${telemetry.crashesOptIn ? "checked" : ""}
        />
      </div>
    </section>

    ${renderAccountSecurityAndGdprSection()}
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

  const theme = resolveTheme(state.themeMode);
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
      ${renderTopbar()}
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
  document.querySelectorAll<HTMLButtonElement>("[data-theme-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.dataset.themeMode as ThemeMode;
      if (mode === "light" || mode === "dark") {
        setThemeMode(mode);
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-captures-subtab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const next = btn.dataset.capturesSubtab as CapturesSubTab;
      if (next === state.capturesSubTab) return;
      state.capturesSubTab = next;
      render();
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const next = btn.dataset.tab as AppTab;
      if (next === state.tab) return;
      state.tab = next;
      state.statusBanner = null;
      trackScreen(`/${next}`, next);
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
        if (mode === "usb" && !isUsbSupported()) return;
        if (mode === state.scan.transportMode) return;
        state.scan.transportMode = mode;
        if (mode === "wifi") {
          state.scan.previewRes = PREVIEW_RES_AUTO;
        }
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
      if (btn) btn.innerHTML = `${icon("reticle", 14)}<span>Reticle: ${state.scan.showReticle ? "On" : "Off"}</span>`;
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

    document.querySelectorAll<HTMLInputElement>("[data-guide-ref]").forEach((radio) => {
      radio.addEventListener("change", () => {
        if (!radio.checked) return;
        const path = radio.dataset.guideRef || "";
        state.scan.guidanceSelectedPaths = path ? [path] : [];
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
        syncOpticsControlsDom();
        void pushDeviceConfig(CFG_MASK_LIGHT_MODE, { light_mode: mode });
      });
    });

    const qualitySlider = document.querySelector<HTMLInputElement>("#slider-quality");
    qualitySlider?.addEventListener("input", () => {
      const q = Number(qualitySlider.value);
      state.scan.jpegQuality = q;
      const lbl = document.querySelector<HTMLSpanElement>("#val-quality");
      if (lbl) lbl.textContent = formatQualityLabel(q);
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
        void setDemosaicOptions({ demosaicInRust: state.scan.demosaicInRust });
        updateScanHud();
      });
    });

    document.querySelectorAll<HTMLButtonElement>("[data-gamma]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const gamma = btn.dataset.gamma as DemosaicGammaMode;
        state.scan.gammaMode = gamma;
        renderer?.setOptions({ gammaMode: gamma });
        void setDemosaicOptions({ gammaMode: gamma });
        document
          .querySelectorAll("[data-gamma]")
          .forEach((b) => b.classList.toggle("active", b === btn));
        updateScanHud();
        if (state.scan.syntheticActive) {
          void loadSyntheticStrategyBPattern();
        } else if (!state.scan.demosaicInRust && lastRawCfaFrame && renderer) {
          void renderer.renderFrame(lastRawCfaFrame);
        }
      });
    });

    const irSlider = document.querySelector<HTMLInputElement>("#slider-ir");
    irSlider?.addEventListener("input", () => {
      const w = Number(irSlider.value);
      state.scan.irSubtractWeight = w;
      renderer?.setOptions({ irSubtractWeight: w });
      void setDemosaicOptions({ irSubtractWeight: w });
      const lbl = document.querySelector<HTMLSpanElement>("#val-ir");
      if (lbl) lbl.textContent = w.toFixed(3);
      updateScanHud();
      if (state.scan.syntheticActive) {
        void loadSyntheticStrategyBPattern();
      } else if (!state.scan.demosaicInRust && lastRawCfaFrame && renderer) {
        void renderer.renderFrame(lastRawCfaFrame);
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
    state.authMfaRequired = false;
    state.authTotpCode = "";
    render();
  });

  document.querySelector("#auth-mode-register")?.addEventListener("click", () => {
    state.authMode = "register";
    state.authError = null;
    state.authNotice = null;
    state.authMfaRequired = false;
    state.authTotpCode = "";
    render();
  });

  document.querySelector("#auth-mode-forgot")?.addEventListener("click", () => {
    state.authMode = "forgot";
    state.authError = null;
    state.authNotice = null;
    state.authMfaRequired = false;
    state.authTotpCode = "";
    render();
  });

  document.querySelector("#totp-code-input")?.addEventListener("input", (ev) => {
    state.authTotpCode = (ev.target as HTMLInputElement).value;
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
    const totpCode = document.querySelector<HTMLInputElement>("#totp-code-input")?.value.trim();
    if (!email || (state.authMode !== "forgot" && !password)) return;
    const urlInput = document.querySelector<HTMLInputElement>("#server-url-input");
    if (urlInput && urlInput.value.trim()) {
      state.profile.serverUrl = urlInput.value.trim();
    }
    void handleAuthSubmit(email, password, displayName, totpCode || undefined);
  });

  document.querySelector("#signout-btn")?.addEventListener("click", () => {
    void handleAuthLogout();
  });

  // Account MFA & GDPR controls (shown on Account & Settings tabs when signed in)
  document.querySelector("#mfa-refresh-btn")?.addEventListener("click", () => {
    void handleRefreshMfaStatus();
  });

  document.querySelector("#totp-setup-btn")?.addEventListener("click", () => {
    void handleStartTotpSetup();
  });

  document.querySelector("#totp-cancel-setup-btn")?.addEventListener("click", () => {
    handleCancelTotpSetup();
  });

  document.querySelector("#totp-copy-uri-btn")?.addEventListener("click", () => {
    const uri = state.totpSetup?.otpauth_uri;
    if (uri && navigator.clipboard) {
      void navigator.clipboard.writeText(uri).then(() => {
        state.mfaNotice = "Copied otpauth:// URI to clipboard.";
        render();
      });
    }
  });

  document.querySelector("#totp-copy-backup-btn")?.addEventListener("click", () => {
    if (state.totpBackupCodes && navigator.clipboard) {
      void navigator.clipboard.writeText(state.totpBackupCodes.join("\n")).then(() => {
        state.mfaNotice = "Copied backup codes to clipboard.";
        render();
      });
    }
  });

  document.querySelector("#totp-dismiss-backup-btn")?.addEventListener("click", () => {
    state.totpBackupCodes = null;
    render();
  });

  document.querySelector("#totp-confirm-code-input")?.addEventListener("input", (ev) => {
    state.totpConfirmCode = (ev.target as HTMLInputElement).value;
  });

  document.querySelector<HTMLFormElement>("#totp-confirm-form")?.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const code =
      document.querySelector<HTMLInputElement>("#totp-confirm-code-input")?.value ??
      state.totpConfirmCode;
    void handleConfirmTotpSetup(code);
  });

  document.querySelector("#totp-disable-password-input")?.addEventListener("input", (ev) => {
    state.totpDisablePassword = (ev.target as HTMLInputElement).value;
  });

  document.querySelector("#totp-disable-code-input")?.addEventListener("input", (ev) => {
    state.totpDisableCode = (ev.target as HTMLInputElement).value;
  });

  document.querySelector<HTMLFormElement>("#totp-disable-form")?.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const password =
      document.querySelector<HTMLInputElement>("#totp-disable-password-input")?.value ??
      state.totpDisablePassword;
    const code =
      document.querySelector<HTMLInputElement>("#totp-disable-code-input")?.value ??
      state.totpDisableCode;
    void handleDisableTotp(password, code);
  });

  document.querySelectorAll<HTMLButtonElement>("[data-revoke-passkey]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.revokePasskey;
      const label = btn.dataset.revokePasskeyLabel || "Passkey";
      if (id) void handleRevokePasskey(id, label);
    });
  });

  document.querySelector("#gdpr-export-btn")?.addEventListener("click", () => {
    void handleExportMyData();
  });

  document.querySelector("#gdpr-delete-password-input")?.addEventListener("input", (ev) => {
    state.deleteAccountPassword = (ev.target as HTMLInputElement).value;
  });

  document.querySelector<HTMLInputElement>("#gdpr-delete-confirm-chk")?.addEventListener("change", (ev) => {
    state.deleteAccountConfirm = (ev.target as HTMLInputElement).checked;
    render();
  });

  document.querySelector<HTMLFormElement>("#gdpr-delete-form")?.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const password =
      document.querySelector<HTMLInputElement>("#gdpr-delete-password-input")?.value ??
      state.deleteAccountPassword;
    void handleDeleteMyAccount(password);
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
          state.statusBanner = `Packaged ${pkg.filename} (${pkg.frame_count}f, counter #${pkg.capture_counter}) — verified offline`;
          await handleRefreshCaptures();
        } catch (err) {
          state.frameGalleryError = errorMessage(err, "Packaging failed.");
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
      if (path) {
        state.capturesSubTab = "analysis";
        void handleAnalyzeLocalPath(path);
      }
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

  const optInAnalytics = document.querySelector<HTMLInputElement>("#settings-optin-analytics");
  optInAnalytics?.addEventListener("change", () => {
    setAnalyticsOptIn(optInAnalytics.checked);
    if (optInAnalytics.checked) {
      trackEvent("analytics_opt_in_enabled", {}, "/settings");
    }
  });

  const optInCrashes = document.querySelector<HTMLInputElement>("#settings-optin-crashes");
  optInCrashes?.addEventListener("change", () => {
    setCrashReportingOptIn(optInCrashes.checked);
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

window.addEventListener("error", (ev) => {
  captureAppError(ev.error ?? new Error(ev.message), "window.error");
});

window.addEventListener("unhandledrejection", (ev) => {
  captureAppError(ev.reason ?? new Error("Unhandled promise rejection"), "window.unhandledrejection");
});

async function hydratePlatformInfo(): Promise<void> {
  try {
    const info = await getPlatformInfo();
    const prevUsb = isUsbSupported();
    state.platformOs = info.os;
    state.usbSupported = info.usb_supported;
    if (!info.usb_supported) {
      state.scan.transportMode = "wifi";
      state.scan.previewRes = PREVIEW_RES_AUTO;
    }
    if (prevUsb !== isUsbSupported()) {
      render();
    }
  } catch {
    // keep UA-based defaults
  }
}

initTelemetry();
render();
dismissLaunchSplash();
void hydratePlatformInfo();
void hydrateCloudSession();
