import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  PKT_FLAG_H264_KEYFRAME,
  PKT_FLAG_RAW8_UNCOMP,
  PKT_FLAG_RAW_CFA,
  type AiFeedbackResponse,
  type AlignmentEstimate,
  type BodySiteSummary,
  type BurstCaptureSummary,
  type BurstReceivedEvent,
  type CaptureFrameGallerySummary,
  type CaptureResultsResponse,
  type CaptureUploadResponse,
  type CloudCaptureSummary,
  type CloudDeviceSummary,
  type CloudSessionView,
  type DeviceConfig,
  type DeviceHelloAck,
  type DeviceSessionStateEvent,
  type DeviceStatusEvent,
  type DeviceTelemetryEvent,
  type GuidanceConfigState,
  type GuidanceScanCandidate,
  type LocalAnalysisSummary,
  type LocalCaptureEntry,
  type LongitudinalComparisonView,
  type MfaStatusResponse,
  type PackagedArchiveSummary,
  type PlatformInfo,
  type PreviewFramePacket,
  type QueuedUpload,
  type ServerCapabilities,
  type TotpSetupResponse,
  type UserSummary,
  type VerificationReport,
} from "./types";

const LPFR_HEADER_LEN = 12;

export function parseLpfrFrame(
  raw: ArrayBuffer | Uint8Array | number[]
): PreviewFramePacket {
  let bytes: Uint8Array<ArrayBuffer>;
  if (raw instanceof ArrayBuffer) {
    bytes = new Uint8Array(raw);
  } else if (raw instanceof Uint8Array) {
    bytes = new Uint8Array(raw.byteLength);
    bytes.set(raw);
  } else if (Array.isArray(raw)) {
    bytes = new Uint8Array(raw);
  } else {
    throw new Error(`Unexpected LPFR payload type: ${typeof raw}`);
  }
  if (bytes.byteLength < LPFR_HEADER_LEN) {
    throw new Error(`LPFR frame too short: ${bytes.byteLength} bytes`);
  }
  if (
    bytes[0] !== 0x4c || // 'L'
    bytes[1] !== 0x50 || // 'P'
    bytes[2] !== 0x46 || // 'F'
    bytes[3] !== 0x52 // 'R'
  ) {
    throw new Error("Invalid LPFR magic header");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const seq = view.getUint16(4, true);
  const flags = view.getUint8(6);
  const enc = view.getUint8(7);
  const width = view.getUint16(8, true);
  const height = view.getUint16(10, true);
  return {
    seq,
    flags,
    isRawCfa: (flags & PKT_FLAG_RAW_CFA) !== 0,
    isRaw8Uncompressed: (flags & PKT_FLAG_RAW8_UNCOMP) !== 0,
    isH264Keyframe: (flags & PKT_FLAG_H264_KEYFRAME) !== 0,
    encoding:
      enc === 1
        ? "rgba8"
        : enc === 2
          ? "raw8"
          : enc === 3
            ? "h264"
            : enc === 4
              ? "raw8_lossless"
              : "jpeg",
    width,
    height,
    payload: bytes.subarray(LPFR_HEADER_LEN),
  };
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);
}

export async function getPlatformInfo(): Promise<PlatformInfo> {
  if (isTauriRuntime()) {
    return invoke<PlatformInfo>("get_platform_info");
  }
  const isAppleTouch =
    typeof navigator !== "undefined" &&
    (/iPhone|iPad|iPod/i.test(navigator.userAgent) ||
      (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1));
  return {
    os: isAppleTouch ? "ios" : "web",
    usb_supported: !isAppleTouch,
  };
}

export async function discoverServer(
  serverUrl: string
): Promise<ServerCapabilities> {
  const normalized = serverUrl.trim().replace(/\/+$/, "");
  if (!normalized) {
    throw new Error("Server URL cannot be empty.");
  }

  if (isTauriRuntime()) {
    return invoke<ServerCapabilities>("discover_server", {
      serverUrl: normalized,
    });
  }

  // Browser preview fallback: attempt live fetch to {serverUrl}/api/v1/capabilities
  const res = await fetch(`${normalized}/api/v1/capabilities`, {
    headers: { Accept: "application/json" },
  });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} from ${normalized}/api/v1/capabilities`);
  }
  return (await res.json()) as ServerCapabilities;
}

export async function verifyLoupeArchive(
  path: string,
  caPubkeyHex?: string
): Promise<VerificationReport> {
  if (!path.trim()) {
    throw new Error("Please enter a path to a .loupe archive.");
  }

  if (isTauriRuntime()) {
    return invoke<VerificationReport>("verify_loupe_archive", {
      path: path.trim(),
      caPubkeyHex: caPubkeyHex?.trim() || null,
    });
  }

  throw new Error(
    "Offline file verification requires the Tauri desktop/mobile runtime (loupe-client-core)."
  );
}

export interface ConnectDeviceOptions {
  wifiAddr?: string;
  demosaicInRust?: boolean;
  gammaMode?: string;
  irSubtractWeight?: number;
}

export async function connectDevice(
  mode: "usb" | "wifi",
  onPreviewFrame: (frame: PreviewFramePacket) => void,
  options?: ConnectDeviceOptions
): Promise<DeviceHelloAck> {
  if (!isTauriRuntime()) {
    throw new Error(
      "Direct USB-C / Wi-Fi device streaming requires the Tauri desktop/mobile runtime."
    );
  }
  const previewChannel = new Channel<ArrayBuffer | Uint8Array | number[]>();
  previewChannel.onmessage = (buf) => {
    try {
      onPreviewFrame(parseLpfrFrame(buf));
    } catch (err) {
      console.error("[loupe-app] Failed to parse LPFR frame:", err);
    }
  };
  return invoke<DeviceHelloAck>("connect_device", {
    mode,
    wifiAddr: options?.wifiAddr?.trim() || null,
    demosaicInRust: options?.demosaicInRust ?? false,
    gammaMode: options?.gammaMode ?? null,
    irSubtractWeight: options?.irSubtractWeight ?? null,
    previewChannel,
  });
}

export async function setDemosaicOptions(options: {
  demosaicInRust?: boolean;
  gammaMode?: string;
  irSubtractWeight?: number;
}): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  await invoke("set_demosaic_options", {
    demosaicInRust: options.demosaicInRust ?? null,
    gammaMode: options.gammaMode ?? null,
    irSubtractWeight: options.irSubtractWeight ?? null,
  });
}

export async function demosaicPreviewJpeg(
  jpegBytes: Uint8Array,
  isRawCfa: boolean,
  irSubtractWeight?: number
): Promise<PreviewFramePacket> {
  if (!isTauriRuntime()) {
    throw new Error(
      "Rust preview demosaic requires the Tauri desktop/mobile runtime."
    );
  }
  const buf = await invoke<ArrayBuffer>("demosaic_preview_jpeg", {
    jpegBytes: Array.from(jpegBytes),
    isRawCfa,
    irSubtractWeight: irSubtractWeight ?? null,
  });
  return parseLpfrFrame(buf);
}

export interface DeviceEventHandlers {
  onStateChanged?: (state: DeviceSessionStateEvent) => void;
  onTelemetry?: (telemetry: DeviceTelemetryEvent) => void;
  onConfigUpdated?: (config: DeviceConfig) => void;
  onStatus?: (status: DeviceStatusEvent) => void;
  onBurstReceived?: (burst: BurstReceivedEvent) => void;
  onGuidanceUpdate?: (estimate: AlignmentEstimate) => void;
  onError?: (message: string) => void;
}

export async function subscribeDeviceEvents(
  handlers: DeviceEventHandlers
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }

  const unlisteners: UnlistenFn[] = [];
  const register = async <T>(
    event: string,
    cb?: (payload: T) => void
  ): Promise<void> => {
    if (!cb) return;
    const unlisten = await listen<T>(event, (ev) => cb(ev.payload));
    unlisteners.push(unlisten);
  };

  await Promise.all([
    register<DeviceSessionStateEvent>(
      "device-state-changed",
      handlers.onStateChanged
    ),
    register<DeviceTelemetryEvent>("device-telemetry", handlers.onTelemetry),
    register<DeviceConfig>("device-config-updated", handlers.onConfigUpdated),
    register<DeviceStatusEvent>("device-status", handlers.onStatus),
    register<BurstReceivedEvent>("burst-received", handlers.onBurstReceived),
    register<AlignmentEstimate>("guidance-update", handlers.onGuidanceUpdate),
    register<string>("device-error", handlers.onError),
  ]);

  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}

export async function disconnectDevice(): Promise<void> {
  if (isTauriRuntime()) {
    await invoke("disconnect_device");
  }
}

export async function setDeviceConfig(
  config: DeviceConfig
): Promise<DeviceConfig> {
  if (!isTauriRuntime()) {
    throw new Error("Device configuration requires the Tauri runtime.");
  }
  return invoke<DeviceConfig>("set_device_config", { config });
}

export async function triggerBurstCapture(
  requireSkinSeal: boolean,
  outDir?: string
): Promise<BurstCaptureSummary> {
  if (!isTauriRuntime()) {
    throw new Error("Burst capture requires the Tauri runtime.");
  }
  return invoke<BurstCaptureSummary>("trigger_burst_capture", {
    requireSkinSeal,
    outDir: outDir?.trim() || null,
  });
}

export async function packageBurstToLoupe(
  burstPath: string,
  outDir?: string,
  allowDevSigning?: boolean
): Promise<PackagedArchiveSummary> {
  if (!isTauriRuntime()) {
    throw new Error("Packaging .loupe archives requires the Tauri runtime.");
  }
  return invoke<PackagedArchiveSummary>("package_burst_to_loupe", {
    burstPath,
    outDir: outDir?.trim() || null,
    allowDevSigning: allowDevSigning ?? false,
  });
}

export async function listLocalCaptures(
  directory?: string,
  caPubkeyHex?: string
): Promise<LocalCaptureEntry[]> {
  if (isTauriRuntime()) {
    return invoke<LocalCaptureEntry[]>("list_local_captures", {
      directory: directory?.trim() || null,
      caPubkeyHex: caPubkeyHex?.trim() || null,
    });
  }

  return SAMPLE_LOCAL_CAPTURES;
}

// ============================================================================
// Cloud / Self-Hosted Server API (Tauri IPC + Browser fetch fallback)
// ============================================================================

const BROWSER_SESSION_KEY = "loupe.browserCloudSession";

interface BrowserSession {
  server_url: string;
  access_token: string | null;
  refresh_token: string | null;
  user: UserSummary | null;
}

function readBrowserSession(): BrowserSession {
  try {
    const raw = localStorage.getItem(BROWSER_SESSION_KEY);
    if (raw) return JSON.parse(raw) as BrowserSession;
  } catch {
    // ignore storage errors
  }
  return {
    server_url: "https://cloud.loupe.care",
    access_token: null,
    refresh_token: null,
    user: null,
  };
}

function writeBrowserSession(s: BrowserSession): CloudSessionView {
  try {
    localStorage.setItem(BROWSER_SESSION_KEY, JSON.stringify(s));
  } catch {
    // ignore storage errors
  }
  return {
    server_url: s.server_url,
    authenticated: Boolean(s.access_token),
    user: s.user,
  };
}

let browserRefreshPromise: Promise<string> | null = null;

async function refreshBrowserAccessToken(base: string, failedToken: string): Promise<string> {
  if (browserRefreshPromise) {
    return browserRefreshPromise;
  }
  const run = (async () => {
    const current = readBrowserSession();
    if (current.access_token && current.access_token !== failedToken) {
      return current.access_token;
    }
    if (!current.refresh_token) {
      writeBrowserSession({
        server_url: current.server_url,
        access_token: null,
        refresh_token: null,
        user: null,
      });
      throw new Error("Session expired; please sign in again.");
    }
    const res = await fetch(`${base}/api/v1/auth/refresh`, {
      method: "POST",
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ refresh_token: current.refresh_token }),
    });
    if (!res.ok) {
      writeBrowserSession({
        server_url: current.server_url,
        access_token: null,
        refresh_token: null,
        user: null,
      });
      throw new Error("Session expired; please sign in again.");
    }
    const data = (await res.json()) as {
      access_token: string;
      refresh_token?: string | null;
      user?: UserSummary | null;
    };
    writeBrowserSession({
      server_url: current.server_url,
      access_token: data.access_token,
      refresh_token: data.refresh_token ?? current.refresh_token,
      user: data.user ?? current.user,
    });
    return data.access_token;
  })();
  browserRefreshPromise = run;
  try {
    return await run;
  } finally {
    browserRefreshPromise = null;
  }
}

async function browserFetchJson<T>(
  path: string,
  init: RequestInit = {},
  overrideUrl?: string,
  allowRefresh = true
): Promise<T> {
  const sess = readBrowserSession();
  const base = (overrideUrl ?? sess.server_url).trim().replace(/\/+$/, "");
  const headers = new Headers(init.headers ?? {});
  headers.set("Accept", "application/json");
  const usedToken = !overrideUrl ? sess.access_token : null;
  if (usedToken) {
    headers.set("Authorization", `Bearer ${usedToken}`);
  }
  if (init.body && !(init.body instanceof FormData) && !headers.has("Content-Type")) {
    headers.set("Content-Type", "application/json");
  }
  const res = await fetch(`${base}${path}`, { ...init, headers });
  if (res.status === 401 && allowRefresh && usedToken) {
    const newToken = await refreshBrowserAccessToken(base, usedToken);
    const retryHeaders = new Headers(headers);
    retryHeaders.set("Authorization", `Bearer ${newToken}`);
    const retryRes = await fetch(`${base}${path}`, { ...init, headers: retryHeaders });
    if (!retryRes.ok) {
      const text = await retryRes.text().catch(() => "");
      throw new Error(`HTTP ${retryRes.status}: ${text || retryRes.statusText}`);
    }
    return (await retryRes.json()) as T;
  }
  if (!res.ok) {
    const text = await res.text().catch(() => "");
    throw new Error(`HTTP ${res.status}: ${text || res.statusText}`);
  }
  return (await res.json()) as T;
}

export async function getCloudSession(): Promise<CloudSessionView> {
  if (isTauriRuntime()) {
    return invoke<CloudSessionView>("get_cloud_session");
  }
  const s = readBrowserSession();
  return { server_url: s.server_url, authenticated: Boolean(s.access_token), user: s.user };
}

export async function authRegister(
  serverUrl: string,
  email: string,
  password: string,
  displayName?: string
): Promise<CloudSessionView> {
  const normalized = serverUrl.trim().replace(/\/+$/, "");
  if (isTauriRuntime()) {
    return invoke<CloudSessionView>("auth_register", {
      serverUrl: normalized,
      email: email.trim(),
      password,
      displayName: displayName?.trim() || null,
    });
  }
  const data = await browserFetchJson<{
    user: UserSummary;
    access_token: string;
    refresh_token: string;
  }>(
    "/api/v1/auth/register",
    {
      method: "POST",
      body: JSON.stringify({
        email: email.trim(),
        password,
        display_name: displayName?.trim() || undefined,
      }),
    },
    normalized
  );
  return writeBrowserSession({
    server_url: normalized,
    access_token: data.access_token,
    refresh_token: data.refresh_token,
    user: data.user,
  });
}

export async function authLogin(
  serverUrl: string,
  email: string,
  password: string,
  totpCode?: string
): Promise<CloudSessionView> {
  const normalized = serverUrl.trim().replace(/\/+$/, "");
  if (isTauriRuntime()) {
    return invoke<CloudSessionView>("auth_login", {
      serverUrl: normalized,
      email: email.trim(),
      password,
      totpCode: totpCode?.trim() || null,
    });
  }
  const data = await browserFetchJson<{
    user: UserSummary;
    access_token: string;
    refresh_token: string;
  }>(
    "/api/v1/auth/login",
    {
      method: "POST",
      body: JSON.stringify({
        email: email.trim(),
        password,
        totp_code: totpCode?.trim() || undefined,
      }),
    },
    normalized
  );
  return writeBrowserSession({
    server_url: normalized,
    access_token: data.access_token,
    refresh_token: data.refresh_token,
    user: data.user,
  });
}

export async function authLogout(): Promise<CloudSessionView> {
  if (isTauriRuntime()) {
    return invoke<CloudSessionView>("auth_logout");
  }
  const prev = readBrowserSession();
  return writeBrowserSession({
    server_url: prev.server_url,
    access_token: null,
    refresh_token: null,
    user: null,
  });
}

export async function authMe(): Promise<UserSummary> {
  if (isTauriRuntime()) {
    return invoke<UserSummary>("auth_me");
  }
  return browserFetchJson<UserSummary>("/api/v1/auth/me");
}

export async function listCloudDevices(): Promise<CloudDeviceSummary[]> {
  if (isTauriRuntime()) {
    return invoke<CloudDeviceSummary[]>("list_cloud_devices");
  }
  return browserFetchJson<CloudDeviceSummary[]>("/api/v1/devices");
}

export async function unlinkCloudDevice(
  deviceId: string,
  password: string
): Promise<CloudDeviceSummary> {
  if (isTauriRuntime()) {
    return invoke<CloudDeviceSummary>("unlink_cloud_device", {
      deviceId,
      password,
    });
  }
  return browserFetchJson<CloudDeviceSummary>(
    `/api/v1/devices/${encodeURIComponent(deviceId)}/unlink`,
    {
      method: "POST",
      body: JSON.stringify({ password }),
    }
  );
}

export async function listBodySites(): Promise<BodySiteSummary[]> {
  if (isTauriRuntime()) {
    return invoke<BodySiteSummary[]>("list_body_sites");
  }
  return browserFetchJson<BodySiteSummary[]>("/api/v1/body-sites");
}

export async function createBodySite(
  label: string,
  notes?: string
): Promise<BodySiteSummary> {
  if (isTauriRuntime()) {
    return invoke<BodySiteSummary>("create_body_site", {
      label: label.trim(),
      notes: notes?.trim() || null,
    });
  }
  return browserFetchJson<BodySiteSummary>("/api/v1/body-sites", {
    method: "POST",
    body: JSON.stringify({ label: label.trim(), notes: notes?.trim() || null }),
  });
}

export async function uploadCaptureFile(
  path: string,
  bodySiteId?: string
): Promise<CaptureUploadResponse> {
  if (isTauriRuntime()) {
    return invoke<CaptureUploadResponse>("upload_capture_file", {
      path,
      bodySiteId: bodySiteId?.trim() || null,
    });
  }
  throw new Error(
    "Uploading local .loupe files from disk requires the Tauri desktop/mobile runtime."
  );
}

export async function listCloudCaptures(
  bodySiteId?: string
): Promise<CloudCaptureSummary[]> {
  const trimmed = bodySiteId?.trim() || "";
  if (isTauriRuntime()) {
    return invoke<CloudCaptureSummary[]>("list_cloud_captures", {
      bodySiteId: trimmed || null,
    });
  }
  const qs = trimmed ? `?body_site_id=${encodeURIComponent(trimmed)}` : "";
  return browserFetchJson<CloudCaptureSummary[]>(`/api/v1/captures${qs}`);
}

export async function getCaptureResults(
  captureId: string
): Promise<CaptureResultsResponse> {
  if (isTauriRuntime()) {
    return invoke<CaptureResultsResponse>("get_capture_results", { captureId });
  }
  return browserFetchJson<CaptureResultsResponse>(
    `/api/v1/captures/${encodeURIComponent(captureId)}/results`
  );
}

export async function getResultArtifactUrl(
  captureId: string,
  resultId: string,
  artifactName: string
): Promise<string> {
  if (isTauriRuntime()) {
    const buf = await invoke<ArrayBuffer | Uint8Array | number[]>(
      "get_result_artifact",
      {
        captureId,
        resultId,
        artifactName,
      }
    );
    return bytesToDataUrl(buf, "image/png");
  }

  const sess = readBrowserSession();
  const base = sess.server_url.trim().replace(/\/+$/, "");
  const headers = new Headers();
  if (sess.access_token) {
    headers.set("Authorization", `Bearer ${sess.access_token}`);
  }
  const url = `${base}/api/v1/captures/${encodeURIComponent(
    captureId
  )}/results/${encodeURIComponent(resultId)}/artifacts/${encodeURIComponent(
    artifactName
  )}`;
  const res = await fetch(url, { headers });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} loading artifact ${artifactName}`);
  }
  const blob = await res.blob();
  return URL.createObjectURL(blob);
}

// ============================================================================
// Opt-In Guided Re-Scan (SE(2) Registration)
// ============================================================================

export async function listGuidanceCandidates(
  directory?: string
): Promise<GuidanceScanCandidate[]> {
  if (isTauriRuntime()) {
    return invoke<GuidanceScanCandidate[]>("list_guidance_candidates", {
      directory: directory?.trim() || null,
    });
  }
  return [];
}

export async function setGuidanceConfig(
  enabled: boolean,
  referencePaths: string[],
  directory?: string
): Promise<GuidanceConfigState> {
  if (isTauriRuntime()) {
    return invoke<GuidanceConfigState>("set_guidance_config", {
      enabled,
      referencePaths,
      directory: directory?.trim() || null,
    });
  }
  return {
    enabled: false,
    selected_paths: [],
    loaded_count: 0,
    references: [],
  };
}

export async function getGuidanceGhostPreview(
  scanId: string
): Promise<PreviewFramePacket> {
  if (!isTauriRuntime()) {
    throw new Error("Guidance ghost preview requires the Tauri runtime.");
  }
  const buf = await invoke<ArrayBuffer>("get_guidance_ghost_preview", {
    scanId,
  });
  return parseLpfrFrame(buf);
}

// ============================================================================
// Offline On-Client 12-Frame Skin Analysis & Longitudinal Comparison
// ============================================================================

export async function analyzeLocalCapture(
  path: string
): Promise<LocalAnalysisSummary> {
  if (!isTauriRuntime()) {
    throw new Error("Offline 12-frame analysis requires the Tauri runtime.");
  }
  return invoke<LocalAnalysisSummary>("analyze_local_capture", { path });
}

export async function inspectLocalCaptureFrames(
  path: string
): Promise<CaptureFrameGallerySummary> {
  if (!isTauriRuntime()) {
    throw new Error("Burst frame preview requires the Tauri runtime.");
  }
  return invoke<CaptureFrameGallerySummary>("inspect_local_capture_frames", { path });
}

function bytesToDataUrl(
  raw: ArrayBuffer | Uint8Array | number[],
  mime: string
): string {
  const bytes =
    raw instanceof ArrayBuffer
      ? new Uint8Array(raw)
      : raw instanceof Uint8Array
        ? raw
        : new Uint8Array(raw);
  let bin = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    bin += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return `data:${mime};base64,${btoa(bin)}`;
}

export async function getLocalAnalysisMapUrl(
  analysisId: string,
  mapName: string
): Promise<string> {
  if (!isTauriRuntime()) {
    throw new Error("Offline analysis maps require the Tauri runtime.");
  }
  const buf = await invoke<ArrayBuffer | Uint8Array | number[]>(
    "get_local_analysis_map",
    {
      analysisId,
      mapName,
    }
  );
  return bytesToDataUrl(buf, "image/png");
}

export async function compareLocalCaptures(
  baselinePath: string,
  followupPath: string
): Promise<LongitudinalComparisonView> {
  if (!isTauriRuntime()) {
    throw new Error("Longitudinal comparison requires the Tauri runtime.");
  }
  return invoke<LongitudinalComparisonView>("compare_local_captures", {
    baselinePath,
    followupPath,
  });
}

// ============================================================================
// Offline Upload Queue, Live Device Claiming & Pro Report Exports
// ============================================================================

export async function enqueueUpload(
  localPath: string,
  bodySiteId?: string
): Promise<QueuedUpload> {
  if (!isTauriRuntime()) {
    throw new Error("Offline upload queue requires the Tauri runtime.");
  }
  return invoke<QueuedUpload>("enqueue_upload", {
    localPath,
    bodySiteId: bodySiteId?.trim() || null,
  });
}

export async function listUploadQueue(): Promise<QueuedUpload[]> {
  if (!isTauriRuntime()) {
    return [];
  }
  return invoke<QueuedUpload[]>("list_upload_queue");
}

export async function removeUploadQueueItem(id: string): Promise<QueuedUpload[]> {
  if (!isTauriRuntime()) {
    return [];
  }
  return invoke<QueuedUpload[]>("remove_upload_queue_item", { id });
}

export async function processUploadQueue(): Promise<QueuedUpload[]> {
  if (!isTauriRuntime()) {
    throw new Error("Offline upload sync requires the Tauri runtime.");
  }
  return invoke<QueuedUpload[]>("process_upload_queue");
}

export async function claimConnectedDevice(
  nickname?: string
): Promise<CloudDeviceSummary> {
  if (!isTauriRuntime()) {
    throw new Error("Live hardware claiming requires the Tauri runtime.");
  }
  return invoke<CloudDeviceSummary>("claim_connected_device", {
    nickname: nickname?.trim() || null,
  });
}

export async function exportAnalysisReport(
  filename: string,
  content: string
): Promise<string> {
  if (isTauriRuntime()) {
    return invoke<string>("export_analysis_report", { filename, content });
  }
  const mime = filename.endsWith(".csv")
    ? "text/csv;charset=utf-8"
    : filename.endsWith(".html")
      ? "text/html;charset=utf-8"
      : "application/json;charset=utf-8";
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  return filename;
}

export async function authForgotPassword(
  serverUrl: string,
  email: string
): Promise<string> {
  const normalized = serverUrl.trim().replace(/\/+$/, "");
  if (isTauriRuntime()) {
    return invoke<string>("auth_forgot_password", {
      serverUrl: normalized,
      email: email.trim(),
    });
  }
  const resp = await browserFetchJson<{ status: string; detail: string }>(
    "/api/v1/auth/forgot-password",
    {
      method: "POST",
      body: JSON.stringify({ email: email.trim() }),
    },
    normalized
  );
  return resp.detail;
}

export async function authExportData(): Promise<Record<string, unknown>> {
  if (isTauriRuntime()) {
    return invoke<Record<string, unknown>>("auth_export_data");
  }
  return browserFetchJson<Record<string, unknown>>("/api/v1/auth/me/export");
}

export async function authDeleteAccount(password?: string): Promise<string> {
  if (isTauriRuntime()) {
    return invoke<string>("auth_delete_account", {
      password: password ?? null,
    });
  }
  const resp = await browserFetchJson<{ status: string; detail: string }>(
    "/api/v1/auth/me",
    {
      method: "DELETE",
      body: password !== undefined ? JSON.stringify({ password }) : undefined,
    }
  );
  const prev = readBrowserSession();
  writeBrowserSession({
    server_url: prev.server_url,
    access_token: null,
    refresh_token: null,
    user: null,
  });
  return resp.detail;
}

export async function authMfaStatus(): Promise<MfaStatusResponse> {
  if (isTauriRuntime()) {
    return invoke<MfaStatusResponse>("auth_mfa_status");
  }
  return browserFetchJson<MfaStatusResponse>("/api/v1/auth/mfa/status");
}

export async function authTotpSetup(): Promise<TotpSetupResponse> {
  if (isTauriRuntime()) {
    return invoke<TotpSetupResponse>("auth_totp_setup");
  }
  return browserFetchJson<TotpSetupResponse>("/api/v1/auth/totp/setup", { method: "POST" });
}

export async function authTotpConfirm(code: string): Promise<{
  status: string;
  totp_enabled: boolean;
  backup_codes: string[];
}> {
  if (isTauriRuntime()) {
    return invoke("auth_totp_confirm", { code: code.trim() });
  }
  return browserFetchJson("/api/v1/auth/totp/confirm", {
    method: "POST",
    body: JSON.stringify({ code: code.trim() }),
  });
}

export async function authTotpDisable(
  password: string,
  code?: string
): Promise<string> {
  if (isTauriRuntime()) {
    return invoke<string>("auth_totp_disable", {
      password,
      code: code?.trim() || null,
    });
  }
  const resp = await browserFetchJson<{ status: string; detail: string }>(
    "/api/v1/auth/totp/disable",
    {
      method: "POST",
      body: JSON.stringify({
        password,
        code: code?.trim() || undefined,
      }),
    }
  );
  return resp.detail;
}

export async function authDeletePasskey(passkeyId: string): Promise<string> {
  if (isTauriRuntime()) {
    return invoke<string>("auth_delete_passkey", { passkeyId });
  }
  const resp = await browserFetchJson<{ status: string; detail: string }>(
    `/api/v1/auth/passkeys/${encodeURIComponent(passkeyId)}`,
    { method: "DELETE" }
  );
  return resp.detail;
}

export async function requestAiFeedback(params: {
  bodySiteLabel?: string;
  metrics: Record<string, unknown>;
  longitudinalDeltas?: Record<string, unknown>;
  userQuestion?: string;
  byoApiKey?: string;
}): Promise<AiFeedbackResponse> {
  if (isTauriRuntime()) {
    return invoke<AiFeedbackResponse>("request_ai_feedback", {
      bodySiteLabel: params.bodySiteLabel?.trim() || null,
      metrics: params.metrics,
      longitudinalDeltas: params.longitudinalDeltas ?? null,
      userQuestion: params.userQuestion?.trim() || null,
      byoApiKey: params.byoApiKey?.trim() || null,
    });
  }
  const headers: Record<string, string> = {};
  if (params.byoApiKey?.trim()) {
    headers["X-AI-Api-Key"] = params.byoApiKey.trim();
  }
  return browserFetchJson<AiFeedbackResponse>("/api/v1/ai/feedback", {
    method: "POST",
    headers,
    body: JSON.stringify({
      body_site_label: params.bodySiteLabel?.trim() || undefined,
      metrics: params.metrics,
      longitudinal_deltas: params.longitudinalDeltas ?? undefined,
      user_question: params.userQuestion?.trim() || undefined,
    }),
  });
}

export const SAMPLE_LOCAL_CAPTURES: LocalCaptureEntry[] = [
  {
    filename: "capture_20261223T101500Z_000042.loupe",
    path: "~/Loupe/captures/capture_20261223T101500Z_000042.loupe",
    size_bytes: 28_412_928,
    device_serial: "LOUPE-D2-000142",
    capture_counter: 42,
    captured_at_utc: "2026-12-23T10:15:00Z",
    frame_count: 12,
    verified: true,
    verification_error: null,
    ca_key_id: "loupe-factory-ca-v1",
    lcal_sha256: "a3f1c8e29b0d4c61a7e8f0123456789abcdef0123456789abcdef0123456789a",
    telemetry: {
      temp_led_c: 29.4,
      temp_sensor_c: 31.1,
      tof_distance_mm: 38.2,
      hydration_pf: 14.8,
      battery_mv: 3980,
    },
  },
  {
    filename: "capture_20261221T084210Z_000041.loupe",
    path: "~/Loupe/captures/capture_20261221T084210Z_000041.loupe",
    size_bytes: 28_390_400,
    device_serial: "LOUPE-D2-000142",
    capture_counter: 41,
    captured_at_utc: "2026-12-21T08:42:10Z",
    frame_count: 12,
    verified: true,
    verification_error: null,
    ca_key_id: "loupe-factory-ca-v1",
    lcal_sha256: "a3f1c8e29b0d4c61a7e8f0123456789abcdef0123456789abcdef0123456789a",
    telemetry: {
      temp_led_c: 28.9,
      temp_sensor_c: 30.6,
      tof_distance_mm: 38.0,
      hydration_pf: 15.3,
      battery_mv: 4040,
    },
  },
  {
    filename: "capture_20261219T191004Z_000009.loupe",
    path: "~/Loupe/captures/capture_20261219T191004Z_000009.loupe",
    size_bytes: 27_910_144,
    device_serial: "LOUPE-D2-000208",
    capture_counter: 9,
    captured_at_utc: "2026-12-19T19:10:04Z",
    frame_count: 12,
    verified: false,
    verification_error:
      "Hash mismatch for frames/frame_01_xpol_white.raw10 (tampered or truncated archive)",
    ca_key_id: "loupe-factory-ca-v1",
    lcal_sha256: "7b2e09aa41c85d30e1920123456789abcdef0123456789abcdef0123456789ab",
  },
];
