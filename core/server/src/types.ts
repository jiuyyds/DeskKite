import type { UpdateHub } from "./update_hub";

export interface Env {
  DB: D1Database;
  RELEASES_BUCKET?: R2Bucket;
  UPDATE_HUB?: DurableObjectNamespace<UpdateHub>;
  JWT_SECRET: string;
  UPDATE_ADMIN_TOKEN?: string;
  ENVIRONMENT?: string;
  RESEND_API_KEY?: string;
  MAIL_FROM?: string;
  ADMIN_BOOTSTRAP_USER?: string;
  ADMIN_BOOTSTRAP_PASSWORD?: string;
}

export interface AppReleaseRow {
  id: number;
  version: string;
  build: number;
  platform: string;
  arch: string;
  kind: "patch" | "installer";
  r2_key: string;
  sha256: string;
  size_bytes: number;
  notes: string;
  mandatory: number;
  published_at: number;
}

export interface ReleasePayload {
  version: string;
  build: number;
  platform: string;
  arch: string;
  kind: "patch" | "installer";
  sha256: string;
  size_bytes: number;
  notes: string;
  mandatory: boolean;
  published_at: number;
  download_url: string;
}

export interface UserRow {
  id: string;
  email: string;
  password_hash: string;
  password_salt: string;
  mesh_network_name: string;
  mesh_network_secret: string;
  has_password?: number;
  created_at: number;
}

export interface DeviceRow {
  id: string;
  user_id: string;
  device_name: string;
  hostname: string;
  os: string;
  device_pubkey: string | null;
  machine_id?: string | null;
  virtual_ip: string | null;
  lan_ips: string | null;
  allow_remote: number;
  prefer_virtual_display: number;
  is_offline?: number;
  sort_order?: number;
  last_seen_at: number;
  created_at: number;
}

export interface RefreshTokenRow {
  id: string;
  user_id: string;
  device_id: string | null;
  token_hash: string;
  expires_at: number;
  created_at: number;
}

export interface EmailOtpRow {
  id: string;
  email: string;
  code_hash: string;
  attempts: number;
  expires_at: number;
  created_at: number;
}

export interface TempPairingRow {
  code: string;
  status: "waiting" | "paired" | "destroyed";
  host_token_hash: string;
  controller_token_hash: string | null;
  host_name: string;
  host_virtual_ip: string | null;
  host_lan_ips: string | null;
  host_prefer_virtual_display: number;
  controller_name: string | null;
  controller_virtual_ip: string | null;
  mesh_network_name: string;
  mesh_network_secret: string;
  created_by_user_id: string | null;
  expires_at: number;
  paired_at: number | null;
  destroyed_at: number | null;
  created_at: number;
}

export interface PublicNodeRow {
  id: number;
  uri: string;
  region: string;
  priority: number;
  enabled: number;
  updated_at: number;
}

export interface JwtPayload {
  sub: string;
  email: string;
  aud?: string;
  iat: number;
  exp: number;
}

export type AdminRole = "super_admin" | "operator" | "viewer";

export interface AdminJwtPayload {
  sub: string;
  username: string;
  role: AdminRole;
  aud: "steeddesk-admin";
  iat: number;
  exp: number;
}

export interface AdminUserRow {
  id: string;
  username: string;
  display_name: string;
  email: string | null;
  role: AdminRole;
  password_hash: string;
  password_salt: string;
  enabled: number;
  last_login_at: number | null;
  last_login_ip: string | null;
  created_at: number;
  updated_at: number;
}

export interface SystemSettingRow {
  key: string;
  value: string;
  value_type: "string" | "number" | "boolean" | "json";
  category: string;
  label: string;
  description: string;
  is_secret: number;
  updated_at: number;
}

export interface ApiTrafficHourlyRow {
  bucket_hour: number;
  route_group: string;
  requests: number;
  errors_4xx: number;
  errors_5xx: number;
  bytes_out: number;
  total_latency_ms: number;
  max_latency_ms: number;
}

export interface ApiRequestLogRow {
  id: number;
  ts: number;
  method: string;
  path: string;
  route_group: string;
  status: number;
  latency_ms: number;
  bytes_out: number;
  ip: string | null;
  country: string | null;
  colo: string | null;
  user_agent: string | null;
  actor: string | null;
  detail: string | null;
}

export interface OnlineClientInfo {
  platform: string;
  arch: string;
  version: string;
  build: number;
  hostname: string;
  connectedAt: number;
  tag: string;
}
