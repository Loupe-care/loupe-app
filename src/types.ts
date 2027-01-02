export interface ServerProfile {
  serverUrl: string;
  email: string | null;
  authenticated: boolean;
  localOnlyMode: boolean;
}

export interface ServerCapabilities {
  server_version: string;
  loupe_core_version: string;
  storage_mode: string;
  ai_feedback_enabled: boolean;
  registration_open: boolean;
  ops_enabled?: boolean;
}

export interface UserSummary {
  id: string;
  email: string;
  display_name: string | null;
  role: string;
  subscription_tier?: string;
  subscription_status?: string;
  created_at: string;
}

export interface CloudSessionView {
  server_url: string;
  authenticated: boolean;
  user: UserSummary | null;
}

export interface CloudDeviceSummary {
  id: string;
  serial_number: string;
  hw_rev: string;
  lcal_version: number;
  lcal_sha256: string;
  last_counter: number;
  firmware_version: string | null;
  nickname: string | null;
  owner_user_id: string | null;
  claimed_at: string | null;
  lifecycle_status: string;
  qc_passed: boolean;
  created_at: string;
}

export interface BodySiteSummary {
  id: string;
  label: string;
  notes: string | null;
  created_at: string;
}

export interface CloudCaptureSummary {
  id: string;
  user_id: string;
  device_id: string;
  body_site_id: string | null;
  capture_counter: number;
  captured_at_utc: string;
  archive_storage_key: string;
  archive_size_bytes: number;
  archive_sha256: string;
  signature_verified: boolean;
  telemetry_json: Record<string, unknown>;
  created_at: string;
}

export interface CaptureUploadResponse {
  capture: CloudCaptureSummary;
  job_id: number;
  analysis_result_id: string;
}

export interface AnalysisResultSummary {
  id: string;
  capture_id: string;
  pipeline_kind: string;
  pipeline_version: string;
  status: string;
  metrics_json: Record<string, unknown>;
  artifacts_json: Record<string, unknown>;
  ai_feedback_md: string | null;
  error_message: string | null;
  created_at: string;
  completed_at: string | null;
}

export interface CaptureResultsResponse {
  capture: CloudCaptureSummary;
  results: AnalysisResultSummary[];
}

export interface Telemetry {
  temp_led_c: number;
  temp_sensor_c: number;
  tof_distance_mm: number;
  hydration_pf: number;
  battery_mv: number;
}

export interface VerificationReport {
  verified: boolean;
  device_serial: string;
  hw_rev: string;
  ca_key_id: string;
  capture_counter: number;
  captured_at_utc: string;
  firmware_version: string;
  lcal_sha256: string;
  lcal_embedded_and_verified: boolean;
  frame_count: number;
  telemetry: Telemetry;
}

export interface LocalCaptureEntry {
  filename: string;
  path: string;
  size_bytes: number;
  device_serial: string | null;
  capture_counter: number | null;
  captured_at_utc: string | null;
  frame_count: number | null;
  verified: boolean;
  verification_error: string | null;
  telemetry?: Telemetry;
  lcal_sha256?: string;
  ca_key_id?: string;
}

export type TransportKind = "USB-C" | "Wi-Fi" | "Offline";

export interface LoupeDevice {
  id: string;
  serial: string;
  nickname: string;
  hwRev: string;
  firmwareVersion: string;
  lcalSha256: string;
  transport: TransportKind;
  batteryMv: number;
  claimed: boolean;
  lastSeenCounter: number;
}

export interface DeviceHelloAck {
  proto_ver: number;
  active_transport: number;
  burst_frames: number;
  preview_w: number;
  preview_h: number;
  cam_w: number;
  cam_h: number;
  fw_ver: string;
  serial: string;
}

export interface DeviceConfig {
  mask: number;
  preview_enabled: number;
  light_mode: number;
  preview_fps: number;
  jpeg_quality: number;
  exposure_us: number;
  gain_x100: number;
  preview_res?: number;
  reserved?: number;
}

export interface BurstCaptureSummary {
  burst_id: number;
  num_frames: number;
  width: number;
  height: number;
  payload_bytes: number;
  crc_ok: boolean;
  saved_path: string;
}

export interface PackagedArchiveSummary {
  archive_path: string;
  filename: string;
  size_bytes: number;
  device_serial: string;
  capture_counter: number;
  frame_count: number;
  ca_key_id: string;
  ca_pubkey_hex: string;
  ca_pubkey_b64: string;
  verified: boolean;
  signing_mode: "hardware_production" | "dev_local_fallback";
  is_dev_signed: boolean;
}

export const PKT_FLAG_RAW_CFA = 1 << 1;
export const PKT_FLAG_RAW8_UNCOMP = 1 << 2;
export const PKT_FLAG_H264 = 1 << 3;
export const PKT_FLAG_H264_KEYFRAME = 1 << 4;

export const CFG_MASK_PREVIEW_ENABLED = 1 << 0;
export const CFG_MASK_LIGHT_MODE = 1 << 1;
export const CFG_MASK_PREVIEW_FPS = 1 << 2;
export const CFG_MASK_JPEG_QUALITY = 1 << 3;
export const CFG_MASK_EXPOSURE_US = 1 << 4;
export const CFG_MASK_GAIN_X100 = 1 << 5;
export const CFG_MASK_PREVIEW_RES = 1 << 6;

export const PREVIEW_RES_AUTO = 0;
export const PREVIEW_RES_BINNED_272 = 1;
export const PREVIEW_RES_FULL_1120 = 2;
export const PREVIEW_RES_RAW8_1120 = 3;

export const LIGHT_MODE_OFF = 0;
export const LIGHT_MODE_WHITE_PAR = 1;
export const LIGHT_MODE_WHITE_XPOL = 2;
export const LIGHT_MODE_WHITE_ALL = 3;

export const EVT_REASON_NONE = 0;
export const EVT_REASON_STATE_CHANGE = 1;
export const EVT_REASON_TRANSPORT_SWITCH = 2;
export const EVT_REASON_BUTTON_SHORT = 3;
export const EVT_REASON_THERMAL_FAULT = 4;
export const EVT_REASON_OVP_FAULT = 5;
export const EVT_REASON_SKIN_SEAL_FAIL = 6;
export const EVT_REASON_BURST_ABORTED = 7;

export const FAULT_OVP = 1 << 0;
export const FAULT_THERMAL = 1 << 1;
export const FAULT_USB_INIT = 1 << 2;
export const FAULT_WIFI_INIT = 1 << 3;

export const WIRE_XPORT_NONE = 0;
export const WIRE_XPORT_WIFI = 1;
export const WIRE_XPORT_USB = 2;

export type PreviewFrameEncoding = "jpeg" | "rgba8" | "raw8" | "raw8_lossless" | "h264";

export interface PreviewFramePacket {
  seq: number;
  flags: number;
  isRawCfa: boolean;
  isRaw8Uncompressed: boolean;
  isH264Keyframe: boolean;
  encoding: PreviewFrameEncoding;
  width: number;
  height: number;
  payload: Uint8Array<ArrayBuffer>;
}

export interface DeviceTelemetryEvent {
  temp_led_c: number;
  temp_sensor_c: number;
  tof_distance_mm: number;
  hydration_pf: number;
  battery_mv: number;
  charging: boolean;
  skin_seal: boolean;
  transport: number;
  device_state: number;
}

export interface DeviceStatusEvent {
  device_state: number;
  active_transport: number;
  fault_flags: number;
  reason: number;
}

export interface BurstReceivedEvent {
  burst_id: number;
  num_frames: number;
  width: number;
  height: number;
  payload_bytes: number;
  crc_ok: boolean;
}

export type DeviceSessionStateEvent =
  | "Disconnected"
  | "Handshaking"
  | { Connected: "Usb" | "Wifi" };

export interface PlatformInfo {
  os: string;
  usb_supported: boolean;
}

export type AppTab = "scan" | "auth" | "devices" | "captures" | "settings";

export interface GuidanceScanCandidate {
  id: string;
  filename: string;
  path: string;
  kind: "loupe" | "burst";
  timestamp: string | null;
  size_bytes: number;
}

export interface GuidanceConfigState {
  enabled: boolean;
  selected_paths: string[];
  loaded_count: number;
  references: GuidanceScanCandidate[];
}

export interface LandmarkPoint {
  ref_x: number;
  ref_y: number;
  live_x: number;
  live_y: number;
  matched: boolean;
}

export interface AlignmentEstimate {
  matched_scan_id: string;
  matched_label: string;
  state: "searching" | "near" | "aligning" | "locked";
  dx_mm: number;
  dy_mm: number;
  dtheta_deg: number;
  dx_px: number;
  dy_px: number;
  ncc: number;
  inliers: number;
  confidence: number;
  overlap_pct: number;
  sharpness: number;
  method: string;
  elapsed_ms: number;
  landmarks?: LandmarkPoint[];
}

export interface CosmeticScores {
  pigmentation: number;
  redness: number;
  texture_pores: number;
  fluorescence: number;
  shine: number;
  hydration: number | null;
}

export interface LocalAnalysisSummary {
  analysis_id: string;
  source_path: string;
  width: number;
  height: number;
  frame_count: number;
  metrics: Record<string, number>;
  flags: Record<string, boolean>;
  scores: CosmeticScores;
  map_names: string[];
  elapsed_ms: number;
}

export interface CaptureFramePreviewInfo {
  index: number;
  name: string;
  width: number;
  height: number;
}

export interface CaptureFrameGallerySummary {
  gallery_id: string;
  source_path: string;
  width: number;
  height: number;
  frames: CaptureFramePreviewInfo[];
  elapsed_ms: number;
}

export interface MetricDelta {
  key: string;
  baseline: number;
  followup: number;
  delta: number;
  delta_pct: number | null;
}

export interface LongitudinalComparisonView {
  comparison_id: string;
  alignment: AlignmentEstimate;
  width: number;
  height: number;
  deltas: MetricDelta[];
}

export type UploadStatus = "pending" | "uploading" | "failed" | "completed";

export interface QueuedUpload {
  id: string;
  local_path: string;
  body_site_id: string | null;
  status: UploadStatus;
  attempts: number;
  last_error: string | null;
  created_at_utc: string;
  next_retry_after_unix: number;
}

export type TrendRangeDays = 30 | 60 | 90 | 0;

export interface AnalysisHistoryPoint {
  id: string;
  timestamp_utc: string;
  source_name: string;
  body_site_label: string | null;
  scores: CosmeticScores;
}

export interface AiFeedbackResponse {
  model: string;
  summary: string;
  disclaimer: string;
  stateless: boolean;
}

export interface MfaPasskeySummary {
  id: string;
  label: string;
  created_at: string;
  last_used_at: string | null;
}

export interface MfaStatusResponse {
  totp_enabled: boolean;
  backup_codes_remaining: number;
  passkeys: MfaPasskeySummary[];
}

export interface TotpSetupResponse {
  secret: string;
  otpauth_uri: string;
}
