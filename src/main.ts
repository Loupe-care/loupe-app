import "./styles.css";
import {
  connectDevice,
  disconnectDevice,
  discoverServer,
  isTauriRuntime,
  listLocalCaptures,
  SAMPLE_LOCAL_CAPTURES,
  setDeviceConfig,
  subscribeDeviceEvents,
  triggerBurstCapture,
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
  type AppTab,
  type BurstCaptureSummary,
  type BurstReceivedEvent,
  type DeviceConfig,
  type DeviceHelloAck,
  type DeviceStatusEvent,
  type DeviceTelemetryEvent,
  type LocalCaptureEntry,
  type LoupeDevice,
  type PreviewFramePacket,
  type ServerCapabilities,
  type ServerProfile,
  type VerificationReport,
} from "./types";

const DEFAULT_CLOUD_URL = "https://cloud.loupe.care";
const LOCAL_SELF_HOST_URL = "http://localhost:8000";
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
}

interface AppState {
  tab: AppTab;
  profile: ServerProfile;
  capabilities: ServerCapabilities | null;
  discoveryStatus: string | null;
  discoveryError: string | null;
  devices: LoupeDevice[];
  captures: LocalCaptureEntry[];
  capturesDir: string;
  verifyPathInput: string;
  verifyResult: VerificationReport | null;
  verifyError: string | null;
  statusBanner: string | null;
  scan: ScanState;
}

const state: AppState = {
  tab: "scan",
  profile: {
    serverUrl: DEFAULT_CLOUD_URL,
    email: null,
    authenticated: false,
    localOnlyMode: false,
  },
  capabilities: {
    server_version: "1.0.0",
    loupe_core_version: "1.0.0",
    storage_mode: "s3",
    ai_feedback_enabled: true,
    registration_open: true,
  },
  discoveryStatus: null,
  discoveryError: null,
  devices: [
    {
      id: "dev-001",
      serial: "LOUPE-D2-000142",
      nickname: "Studio Loupe (Primary)",
      hwRev: "Loupe-Main-RevE",
      firmwareVersion: "0.1.0",
      lcalSha256: "a3f1c8e29b0d4c61",
      transport: "USB-C",
      batteryMv: 3980,
      claimed: true,
      lastSeenCounter: 42,
    },
    {
      id: "dev-002",
      serial: "LOUPE-DK-0001",
      nickname: "STM32N6570-DK Bench Unit",
      hwRev: "STM32N6570-DK",
      firmwareVersion: "0.1.0",
      lcalSha256: "7b2e09aa41c85d30",
      transport: "USB-C",
      batteryMv: 4000,
      claimed: false,
      lastSeenCounter: 9,
    },
  ],
  captures: [...SAMPLE_LOCAL_CAPTURES],
  capturesDir: "~/Loupe/captures",
  verifyPathInput: "",
  verifyResult: null,
  verifyError: null,
  statusBanner: null,
  scan: {
    connection: "disconnected",
    transportMode: "usb",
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
  },
};

let renderer: StrategyBDemosaicRenderer | null = null;
let unlistenDeviceEvents: (() => void) | null = null;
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
      </div>`;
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
  try {
    await disconnectDevice();
  } catch {
    // Ignore close errors during cleanup
  }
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
  state.scan.statusKind = "warn";
  state.scan.statusNote = "Disconnected cleanly (CMD_BYE).";
  render();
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

async function handleRefreshCaptures(): Promise<void> {
  try {
    state.captures = await listLocalCaptures(state.capturesDir);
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

function renderTopbar(): string {
  const s = state.scan;
  const connPill =
    s.connection === "connected"
      ? `<span class="pill ok">${s.hasTofSensor === true ? "MAINBOARD" : s.hasTofSensor === false || s.isDkBoard ? "BENCH" : "CONNECTED"} · ${escapeHtml(s.hello?.serial ?? "")}</span>`
      : s.connection === "connecting"
        ? `<span class="pill warn">HANDSHAKING…</span>`
        : `<span class="pill">No Device</span>`;

  const modePill = state.profile.localOnlyMode
    ? `<span class="pill warn">LOCAL-ONLY</span>`
    : `<span class="pill cobalt">${escapeHtml(state.profile.serverUrl.replace(/^https?:\/\//, ""))}</span>`;

  const runtimePill = isTauriRuntime()
    ? `<span class="pill ok">Tauri Native</span>`
    : `<span class="pill">Web Preview</span>`;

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
        <span>loupe</span>
      </div>
      <div class="status-pills">
        ${connPill}
        ${modePill}
        ${runtimePill}
      </div>
    </header>
  `;
}

function renderNav(): string {
  const tabs: Array<{ id: AppTab; label: string }> = [
    { id: "scan", label: "Live Scan" },
    { id: "captures", label: `Captures (${state.captures.length})` },
    { id: "devices", label: `Devices (${state.devices.length})` },
    { id: "auth", label: "Server & Auth" },
    { id: "settings", label: "Settings" },
  ];
  return `
    <nav class="nav">
      ${tabs
        .map(
          (t) =>
            `<button data-tab="${t.id}" class="${state.tab === t.id ? "active" : ""}">${t.label}</button>`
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
            <span class="pill ${connected ? "ok" : ""}">
              ${connected ? "LIVE" : "STANDBY"}
            </span>
            ${
              connected
                ? `<span id="board-status-badge" class="pill ${s.hasTofSensor ? "cobalt" : "warn"}">${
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
                ? `<span class="mono muted">proto v${s.hello.proto_ver} · fw ${escapeHtml(s.hello.fw_ver)} · ${s.hello.burst_frames}f burst</span>`
                : `<span class="mono muted">LUP2 · VD16GZ Strategy B RGB-IR</span>`
            }
          </div>
          <div class="row">
            <button id="btn-synthetic-pattern" class="btn secondary" style="padding:5px 10px;font-size:12px;">
              Test Pattern
            </button>
            <button id="btn-toggle-reticle" class="btn secondary" style="padding:5px 10px;font-size:12px;">
              Reticle: ${s.showReticle ? "ON" : "OFF"}
            </button>
          </div>
        </div>

        <div class="viewport-stage">
          <canvas id="preview-canvas" width="560" height="680"></canvas>

          <div id="viewport-reticle" class="viewport-reticle ${s.showReticle ? "" : "hidden"}">
            <div class="reticle-ring"></div>
          </div>

          <div id="viewport-empty" class="viewport-empty ${s.hasFrame ? "hidden" : ""}">
            <svg viewBox="0 0 512 512" width="68" height="68" aria-hidden="true">
              <g fill="none" stroke="currentColor" stroke-width="14" stroke-linecap="round" stroke-linejoin="round">
                <circle cx="256" cy="256" r="240.00"/>
                <circle cx="256" cy="256" r="45.71"/>
                <path d="M 256.00 102.49 C 327.85 102.49, 391.24 147.55, 413.13 190.91 C 344.78 203.93, 332.03 138.75, 256.00 138.75 C 179.97 138.75, 167.22 203.93, 98.87 190.91 C 120.76 147.55, 184.15 102.49, 256.00 102.49 Z"/>
                <path d="M 256.00 409.51 C 327.85 409.51, 391.24 364.45, 413.13 321.09 C 344.78 308.07, 332.03 373.25, 256.00 373.25 C 179.97 373.25, 167.22 308.07, 98.87 321.09 C 120.76 364.45, 184.15 409.51, 256.00 409.51 Z"/>
              </g>
            </svg>
            <p>
              ${
                tauri
                  ? "Connect your STM32N6570-DK or Loupe Mainboard over USB-C or Wi-Fi SoftAP to stream live optical preview."
                  : "Web Preview mode: direct USB-C / Wi-Fi streaming requires the Tauri runtime. Click Test Pattern to preview the WebGL2 RGB-IR demosaic shader."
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
          <h3>Telemetry</h3>
          <div class="telemetry-grid">
            <div class="kpi-tile"><span class="k">ToF Distance</span><span id="kpi-tof" class="v">—</span></div>
            <div class="kpi-tile"><span class="k">Skin Seal</span><span id="kpi-seal" class="v">—</span></div>
            <div class="kpi-tile"><span class="k">LED Temp</span><span id="kpi-temp" class="v">—</span></div>
            <div class="kpi-tile"><span class="k">Battery</span><span id="kpi-batt" class="v">—</span></div>
            <div class="kpi-tile"><span class="k">Hydration</span><span id="kpi-hyd" class="v">—</span></div>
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
        <h2>Account Sign In</h2>
        <p class="subtitle">
          ${
            state.profile.localOnlyMode
              ? "Offline Local-Only Mode is active. No account is required."
              : `Authenticating against ${escapeHtml(state.profile.serverUrl)}`
          }
        </p>

        <form id="login-form">
          <div class="field">
            <label for="email-input">Email</label>
            <input
              id="email-input"
              type="email"
              value="${escapeHtml(state.profile.email ?? "")}"
              placeholder="researcher@example.com"
              ${state.profile.localOnlyMode ? "disabled" : ""}
              required
            />
          </div>
          <div class="field">
            <label for="password-input">Password</label>
            <input
              id="password-input"
              type="password"
              placeholder="••••••••••••"
              ${state.profile.localOnlyMode ? "disabled" : ""}
              required
            />
          </div>
          <div class="row">
            <button type="submit" class="btn" ${state.profile.localOnlyMode ? "disabled" : ""}>
              ${state.profile.authenticated ? "Re-Authenticate" : "Sign In"}
            </button>
            ${
              state.profile.authenticated
                ? `<button type="button" id="signout-btn" class="btn secondary">Sign Out</button>`
                : ""
            }
          </div>
        </form>

        ${
          state.profile.authenticated
            ? `<div class="alert ok" style="margin-top: 12px;">Signed in as <strong>${escapeHtml(
                state.profile.email ?? ""
              )}</strong></div>`
            : ""
        }
      </section>
    </div>
  `;
}

function renderDevicesView(): string {
  return `
    <section class="card">
      <div class="item-header">
        <div>
          <h2>Multi-Device Manager</h2>
          <p class="subtitle">
            Bind one or more Loupe units via STM32N657 PKA challenge-response (USB-C or Wi-Fi).
          </p>
        </div>
        <span class="pill cobalt">1:N Account Binding</span>
      </div>

      <div class="list">
        ${state.devices
          .map((d) => {
            const transportClass =
              d.transport === "USB-C" || d.transport === "Wi-Fi" ? "ok" : "warn";
            return `
              <div class="item-card">
                <div class="item-header">
                  <div>
                    <strong>${escapeHtml(d.nickname)}</strong>
                    <span class="mono muted" style="margin-left: 8px;">${escapeHtml(d.serial)}</span>
                  </div>
                  <div class="row">
                    <span class="pill ${transportClass}">${escapeHtml(d.transport)}</span>
                    <span class="pill ${d.claimed ? "ok" : "warn"}">${d.claimed ? "Claimed" : "Unclaimed"}</span>
                  </div>
                </div>

                <div class="kv-grid">
                  <div><span class="k">Hardware Rev</span><span class="v">${escapeHtml(d.hwRev)}</span></div>
                  <div><span class="k">Firmware</span><span class="v">v${escapeHtml(d.firmwareVersion)}</span></div>
                  <div><span class="k">LCAL SHA-256</span><span class="v">${escapeHtml(d.lcalSha256)}…</span></div>
                  <div><span class="k">Battery</span><span class="v">${d.batteryMv} mV</span></div>
                  <div><span class="k">Monotonic Counter</span><span class="v">#${d.lastSeenCounter}</span></div>
                </div>

                <div class="row">
                  ${
                    d.claimed
                      ? `<button class="btn danger" data-unlink-device="${d.id}">Unlink Device</button>`
                      : `<button class="btn" data-claim-device="${d.id}">Claim via PKA Challenge</button>`
                  }
                </div>
              </div>
            `;
          })
          .join("")}
      </div>
    </section>
  `;
}

function renderCapturesView(): string {
  return `
    <section class="card">
      <div class="item-header">
        <div>
          <h2>Verify Local .loupe Archive Offline</h2>
          <p class="subtitle">
            Runs 3-step Proof-of-Skincare verification in Rust (<code>loupe-client-core</code>) with zero cloud calls.
          </p>
        </div>
        <button id="refresh-captures-btn" class="btn secondary">Rescan Local Captures</button>
      </div>

      <div class="row" style="margin-bottom: 10px;">
        <input
          id="verify-path-input"
          type="text"
          style="flex: 1; min-width: 240px;"
          value="${escapeHtml(state.verifyPathInput)}"
          placeholder="/path/to/capture_20261223T101500Z_000042.loupe"
        />
        <button id="verify-archive-btn" class="btn">Verify Offline</button>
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

    <section class="card">
      <h2>Capture Timeline &amp; Provenance</h2>
      <p class="subtitle">
        Every capture carries a Factory-CA-signed certificate, an STM32N657 ECDSA P-256 manifest signature, and per-frame SHA-256 hashes.
      </p>

      <div class="list">
        ${state.captures
          .map((c) => {
            const badge = c.verified
              ? `<span class="pill ok">✓ Proof-of-Skincare Verified</span>`
              : `<span class="pill err">✕ Verification Failed</span>`;
            return `
              <div class="item-card">
                <div class="item-header">
                  <div>
                    <strong class="mono">${escapeHtml(c.filename)}</strong>
                    <div class="muted">${escapeHtml(c.captured_at_utc ?? "Unknown timestamp")} · ${formatBytes(c.size_bytes)}</div>
                  </div>
                  ${badge}
                </div>

                <div class="verify-steps">
                  <span class="pill ${c.verified ? "ok" : ""}">1. Ed25519 Factory CA (${escapeHtml(c.ca_key_id ?? "loupe-factory-ca-v1")})</span>
                  <span class="pill ${c.verified ? "ok" : ""}">2. ECDSA P-256 capture.sig</span>
                  <span class="pill ${c.verified ? "ok" : "err"}">3. ${c.frame_count ?? 0} Frame SHA-256 + LCAL v1</span>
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
                    <div><span class="k">Device Serial</span><span class="v">${escapeHtml(c.device_serial ?? "—")}</span></div>
                    <div><span class="k">Counter</span><span class="v">#${c.capture_counter ?? "—"}</span></div>
                    <div><span class="k">ToF Distance</span><span class="v">${c.telemetry.tof_distance_mm.toFixed(1)} mm</span></div>
                    <div><span class="k">Hydration</span><span class="v">${c.telemetry.hydration_pf.toFixed(1)} pF</span></div>
                    <div><span class="k">LED / Sensor Temp</span><span class="v">${c.telemetry.temp_led_c.toFixed(1)}°C / ${c.telemetry.temp_sensor_c.toFixed(1)}°C</span></div>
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
  `;
}

function renderSettingsView(): string {
  return `
    <div class="grid-2">
      <section class="card">
        <h2>Server URL Switcher</h2>
        <p class="subtitle">
          Switch between Loupe Cloud and any self-hosted <code>loupe-server</code> at any time. Local captures remain intact.
        </p>

        <div class="field">
          <label for="settings-server-url">Active Server URL</label>
          <input
            id="settings-server-url"
            type="url"
            value="${escapeHtml(state.profile.serverUrl)}"
          />
        </div>

        <div class="row">
          <button id="settings-save-url" class="btn">Save &amp; Discover</button>
          <button id="settings-reset-cloud" class="btn secondary">Reset to Loupe Cloud</button>
        </div>
      </section>

      <section class="card">
        <h2>Local Archive &amp; Trust Anchor</h2>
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
          <div><span class="k">Factory Root CA ID</span><span class="v">loupe-factory-ca-v1</span></div>
          <div><span class="k">Verification Engine</span><span class="v">loupe-client-core (Rust)</span></div>
          <div><span class="k">Target Hardware</span><span class="v">STM32N6570-DK / Rev E</span></div>
          <div><span class="k">Target Platforms</span><span class="v">macOS / Win / Linux / iOS / Android</span></div>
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

  // Brand Guideline Section 5: Optical Obsidian dark canvas during Live Scan, Porcelain light otherwise.
  const theme = state.tab === "scan" ? "dark" : "light";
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
  } else {
    renderer?.dispose();
    renderer = null;
  }

  bindEvents();
}

function bindEvents(): void {
  document.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const next = btn.dataset.tab as AppTab;
      if (next === state.tab) return;
      state.tab = next;
      state.statusBanner = null;
      render();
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
        ?.classList.toggle("hidden", !state.scan.showReticle);
      const btn = document.querySelector<HTMLButtonElement>("#btn-toggle-reticle");
      if (btn) btn.textContent = `Reticle: ${state.scan.showReticle ? "ON" : "OFF"}`;
    });

    const skinSealChk = document.querySelector<HTMLInputElement>("#chk-skin-seal");
    skinSealChk?.addEventListener("change", () => {
      state.scan.skinSealUserTouched = true;
      state.scan.requireSkinSeal = skinSealChk.checked;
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

  const loginForm = document.querySelector<HTMLFormElement>("#login-form");
  loginForm?.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const email = document.querySelector<HTMLInputElement>("#email-input")?.value.trim();
    if (!email) return;
    state.profile.email = email;
    state.profile.authenticated = true;
    state.statusBanner = `Authenticated session active for ${email}.`;
    render();
  });

  document.querySelector("#signout-btn")?.addEventListener("click", () => {
    state.profile.authenticated = false;
    state.statusBanner = "Signed out.";
    render();
  });

  document.querySelectorAll<HTMLButtonElement>("[data-claim-device]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.claimDevice;
      const dev = state.devices.find((d) => d.id === id);
      if (dev) {
        dev.claimed = true;
        dev.lastSeenCounter += 1;
        state.statusBanner = `Claimed ${dev.serial} via PKA challenge-response (counter #${dev.lastSeenCounter}).`;
        render();
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-unlink-device]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.unlinkDevice;
      const dev = state.devices.find((d) => d.id === id);
      if (dev) {
        dev.claimed = false;
        state.statusBanner = `Unlinked ${dev.serial} from account.`;
        render();
      }
    });
  });

  document.querySelector("#refresh-captures-btn")?.addEventListener("click", () => {
    void handleRefreshCaptures();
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
    state.capturesDir = dirInput.value.trim() || "~/Loupe/captures";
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
