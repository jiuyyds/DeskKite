export interface UserInfo {
  id: string;
  email: string;
  created_at: number;
}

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
  allow_remote: boolean;
  keep_awake: boolean;
  prefer_virtual_display: boolean;
  active_controlled_by: string | null;
  mesh_peers: MeshPeerStatus[];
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
  device_name: string;
  hostname: string;
  os: string;
  device_pubkey: string | null;
  virtual_ip: string | null;
  allow_remote: boolean;
  prefer_virtual_display: boolean;
  last_seen_at: number;
  created_at: number;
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

export type QualityMode = "auto" | "ultra" | "high" | "balanced" | "smooth";
