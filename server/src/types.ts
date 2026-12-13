export interface Env {
  DB: D1Database;
  JWT_SECRET: string;
  ENVIRONMENT?: string;
  RESEND_API_KEY?: string;
  MAIL_FROM?: string;
}

export interface UserRow {
  id: string;
  email: string;
  password_hash: string;
  password_salt: string;
  mesh_network_name: string;
  mesh_network_secret: string;
  created_at: number;
}

export interface DeviceRow {
  id: string;
  user_id: string;
  device_name: string;
  hostname: string;
  os: string;
  device_pubkey: string | null;
  virtual_ip: string | null;
  allow_remote: number;
  prefer_virtual_display: number;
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
  iat: number;
  exp: number;
}
