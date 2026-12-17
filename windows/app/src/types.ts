export interface UserInfo {
  id: string;
  email: string;
  created_at: number;
  has_password?: boolean;
}

export type RouteKind = "lan" | "p2p" | "relay";

export interface LanPeer {
  device_id: string;
  device_name: string;
  hostname: string;
  os: string;
  lan_ip: string;
  gateway_port: number;
  stream_port: number;
  allow_remote: boolean;
  busy: boolean;
  discoverable: boolean;
  same_account: boolean;
  pairing_code_tag?: string | null;
  last_seen_ms: number;
}

export interface PendingLanRequest {
  request_id: string;
  controller_name: string;
  controller_ip: string;
  controller_device_id?: string | null;
  created_at_ms: number;
  expires_at_ms: number;
}

export interface LanRequestSubmitResult {
  request_id: string;
  expires_in_ms: number;
}

export type LanConsentStatus =
  | { status: "pending"; remaining_ms: number }
  | {
      status: "approved";
      session_secret: string;
      stream_port: number;
      host_name: string;
      device_id: string;
    }
  | { status: "rejected"; reason: string }
  | { status: "expired" };

export interface MeshPeerStatus {
  ipv4: string;
  hostname: string;
  is_p2p: boolean;
  route_label: string;
  latency_ms: number | null;
  loss_rate_pct: number | null;
}

export interface DaemonStatus {
  logged_in: boolean;
  user: UserInfo | null;
  device_id: string | null;
  virtual_ip: string | null;
  lan_ips?: string[];
  allow_remote: boolean;
  keep_awake: boolean;
  prefer_virtual_display: boolean;
  lan_discoverable?: boolean;
  active_controlled_by: string | null;
  active_controlling?: string | null;
  mesh_peers: MeshPeerStatus[];
  lan_peers?: LanPeer[];
  pending_lan_request?: PendingLanRequest | null;
}

export interface DisplayItem {
  source_id: number;
  target_id: number;
  output_technology: string;
  is_virtual: boolean;
  target_available: boolean;
  refresh_hz: number;
  friendly_name: string;
  device_path: string;
}

export interface DisplayReport {
  active_path_count: number;
  physical_active_count: number;
  virtual_active_count: number;
  should_use_virtual_display: boolean;
  displays: DisplayItem[];
}

export interface DeviceRecord {
  id: string;
  user_id: string;
  machine_id?: string | null;
  device_name: string;
  hostname: string;
  os: string;
  device_pubkey: string | null;
  virtual_ip: string | null;
  lan_ips?: string[];
  allow_remote: boolean;
  prefer_virtual_display: boolean;
  is_offline?: boolean;
  sort_order?: number;
  last_seen_at: number;
  created_at: number;
}

export type LoginOutcome =
  | { outcome: "logged_in"; status: DaemonStatus }
  | {
      outcome: "device_limit_reached";
      max_devices: number;
      message: string;
      devices: DeviceRecord[];
    };

export interface DeviceSpeedProbeResult {
  target_ip: string;
  route: RouteKind;
  is_p2p: boolean;
  rtt_ms: number;
  throughput_mbps: number;
  recommended_tier: QualityTier;
}

export interface AppBootstrapState {
  daemon_connected: boolean;
  api_base_url: string;
  hostname: string;
  status: DaemonStatus;
  display: DisplayReport | null;
}

export interface OtpSentResult {
  expires_in: number;
  retry_after: number;
  dev_code: string | null;
}

export interface MeshCredentials {
  network_name: string;
  network_secret: string;
}

export interface PublicNode {
  uri: string;
  region: string;
  priority: number;
}

export interface TempPairingHostInfo {
  host_name: string;
  host_virtual_ip: string | null;
  host_lan_ips?: string[];
  prefer_virtual_display: boolean;
}

export interface TempPairingCreateResponse {
  ok: boolean;
  code: string;
  status: "waiting" | "paired" | "destroyed";
  host_token: string;
  expires_in: number;
  expires_at: number;
  mesh: MeshCredentials;
  public_nodes: PublicNode[];
}

export interface TempPairingJoinResponse {
  ok: boolean;
  code: string;
  status: "waiting" | "paired" | "destroyed";
  controller_token: string;
  expires_at: number;
  host: TempPairingHostInfo;
  mesh: MeshCredentials;
  public_nodes: PublicNode[];
}

export interface TempPairingStatusResponse {
  ok: boolean;
  code: string;
  role: "host" | "controller";
  status: "waiting" | "paired" | "destroyed";
  host_name: string;
  host_virtual_ip: string | null;
  host_lan_ips?: string[];
  host_prefer_virtual_display: boolean;
  controller_name: string | null;
  controller_virtual_ip: string | null;
  expires_at: number;
  paired_at: number | null;
  destroyed_at: number | null;
}

export interface TempPairingDestroyResponse {
  ok: boolean;
  code: string;
  status: "destroyed";
  destroyed_at: number;
}

export interface ActiveTempPairing {
  code: string;
  role: "host" | "controller";
  session_token: string;
  mesh_network_name: string;
  mesh_network_secret: string;
  peer_name: string | null;
  expires_at: number;
}

export interface QualityTier {
  id: "lan" | "ultra" | "high" | "balanced" | "smooth";
  label: string;
  width: number;
  height: number;
  fps: number;
  bitrate_kbps: number;
}

export interface RuntimeStatus {
  easytier_ready: boolean;
  capture_ready: boolean;
  encoder_name: string | null;
  is_elevated_or_service: boolean;
  active_stream_target: string | null;
  active_quality_tier: QualityTier | null;
  last_probe_mbps: number | null;
  last_probe_rtt_ms: number | null;
  easytier_error: string | null;
}

export interface UpdateStatus {
  current_version: string;
  current_build: number;
  auto_update_enabled: boolean;
  push_connected: boolean;
  state: string;
  latest_version: string | null;
  latest_build: number | null;
  latest_notes: string | null;
  last_checked_at: number | null;
  last_error: string | null;
}

export interface StreamConnectResult {
  target_ip: string;
  stream_port: number;
  mesh_secret: string;
  target_name: string;
  app_name: string;
  tier: QualityTier;
  measured_mbps: number;
  measured_rtt_ms: number;
  is_p2p: boolean;
  route?: RouteKind;
  used_virtual_display: boolean;
}

export type QualityMode = "auto" | "lan" | "ultra" | "high" | "balanced" | "smooth";

export interface ClipboardUiEvent {
  kind:
    | "synced_text"
    | "synced_image"
    | "synced_files"
    | "progress"
    | "offer_pending"
    | "error"
    | "loopback_skipped";
  direction: "inbound" | "outbound" | "system";
  offer_id: string | null;
  file_count: number;
  total_bytes: number;
  transferred_bytes: number;
  label: string;
}

export interface OcrRecognitionResult {
  text: string;
  language: string;
  line_count: number;
  elapsed_ms: number;
}
