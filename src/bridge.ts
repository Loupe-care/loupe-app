import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  PKT_FLAG_RAW_CFA,
  type BurstCaptureSummary,
  type BurstReceivedEvent,
  type DeviceConfig,
  type DeviceHelloAck,
  type DeviceSessionStateEvent,
  type DeviceStatusEvent,
  type DeviceTelemetryEvent,
  type LocalCaptureEntry,
  type PreviewFramePacket,
  type ServerCapabilities,
  type VerificationReport,
} from "./types";

const LPFR_HEADER_LEN = 12;

export function parseLpfrFrame(buf: ArrayBuffer): PreviewFramePacket {
  if (buf.byteLength < LPFR_HEADER_LEN) {
    throw new Error(`LPFR frame too short: ${buf.byteLength} bytes`);
  }
  const bytes = new Uint8Array(buf);
  if (
    bytes[0] !== 0x4c || // 'L'
    bytes[1] !== 0x50 || // 'P'
    bytes[2] !== 0x46 || // 'F'
    bytes[3] !== 0x52 // 'R'
  ) {
    throw new Error("Invalid LPFR magic header");
  }
  const view = new DataView(buf);
  const seq = view.getUint16(4, true);
  const flags = view.getUint8(6);
  const enc = view.getUint8(7);
  const width = view.getUint16(8, true);
  const height = view.getUint16(10, true);
  return {
    seq,
    flags,
    isRawCfa: (flags & PKT_FLAG_RAW_CFA) !== 0,
    encoding: enc === 1 ? "rgba8" : "jpeg",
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
  const previewChannel = new Channel<ArrayBuffer>();
  previewChannel.onmessage = (buf) => {
    onPreviewFrame(parseLpfrFrame(buf));
  };
  return invoke<DeviceHelloAck>("connect_device", {
    mode,
    wifiAddr: options?.wifiAddr?.trim() || null,
    demosaicInRust: options?.demosaicInRust ?? false,
    previewChannel,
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
