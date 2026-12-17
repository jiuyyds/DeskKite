import type { Env, SystemSettingRow } from "./types";

export interface RuntimeConfig {
  accessTokenTtlSeconds: number;
  refreshTokenTtlSeconds: number;
  otpTtlSeconds: number;
  otpCooldownSeconds: number;
  otpMaxAttempts: number;
  pairingTtlSeconds: number;
  deviceOnlineThresholdSeconds: number;
  maxLanIpsPerDevice: number;
  maxDevicesPerUser: number;
  allowRegistration: boolean;
  allowTempPairing: boolean;
  maintenanceMode: boolean;
  maintenanceMessage: string;
  mailFrom: string;
  announcement: string;
  auditLogRetentionDays: number;
  trafficRetentionDays: number;
}

export const DEFAULT_RUNTIME_CONFIG: RuntimeConfig = {
  accessTokenTtlSeconds: 3600,
  refreshTokenTtlSeconds: 30 * 24 * 3600,
  otpTtlSeconds: 600,
  otpCooldownSeconds: 60,
  otpMaxAttempts: 5,
  pairingTtlSeconds: 900,
  deviceOnlineThresholdSeconds: 300,
  maxLanIpsPerDevice: 8,
  maxDevicesPerUser: 6,
  allowRegistration: true,
  allowTempPairing: true,
  maintenanceMode: false,
  maintenanceMessage: "云端控制面正在维护，请稍后再试",
  mailFrom: "SteedDesk <noreply@xiaojiu.men>",
  announcement: "",
  auditLogRetentionDays: 14,
  trafficRetentionDays: 90,
};

function parseNum(raw: string | undefined, fallback: number, min: number, max: number): number {
  if (raw === undefined) return fallback;
  const n = Number(raw);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(min, Math.min(max, Math.floor(n)));
}

function parseBool(raw: string | undefined, fallback: boolean): boolean {
  if (raw === undefined) return fallback;
  const s = raw.trim().toLowerCase();
  if (s === "true" || s === "1" || s === "yes" || s === "on") return true;
  if (s === "false" || s === "0" || s === "no" || s === "off") return false;
  return fallback;
}

const RUNTIME_CONFIG_CACHE_TTL_MS = 60_000;
let runtimeConfigCache: { value: RuntimeConfig; expiresAt: number } | null = null;

export function invalidateRuntimeConfigCache(): void {
  runtimeConfigCache = null;
}

export async function loadRuntimeConfig(env: Env): Promise<RuntimeConfig> {
  const nowMs = Date.now();
  if (runtimeConfigCache && nowMs < runtimeConfigCache.expiresAt) {
    return runtimeConfigCache.value;
  }

  const base: RuntimeConfig = {
    ...DEFAULT_RUNTIME_CONFIG,
    mailFrom: env.MAIL_FROM ?? DEFAULT_RUNTIME_CONFIG.mailFrom,
  };

  try {
    const res = await env.DB.prepare("SELECT key, value FROM system_settings").all<{
      key: string;
      value: string;
    }>();
    const map = new Map<string, string>();
    for (const row of res.results ?? []) {
      map.set(row.key, row.value);
    }

    const parsed: RuntimeConfig = {
      accessTokenTtlSeconds: parseNum(map.get("access_token_ttl_seconds"), base.accessTokenTtlSeconds, 60, 30 * 86400),
      refreshTokenTtlSeconds: parseNum(map.get("refresh_token_ttl_seconds"), base.refreshTokenTtlSeconds, 300, 365 * 86400),
      otpTtlSeconds: parseNum(map.get("otp_ttl_seconds"), base.otpTtlSeconds, 60, 3600),
      otpCooldownSeconds: parseNum(map.get("otp_cooldown_seconds"), base.otpCooldownSeconds, 5, 600),
      otpMaxAttempts: parseNum(map.get("otp_max_attempts"), base.otpMaxAttempts, 1, 20),
      pairingTtlSeconds: parseNum(map.get("pairing_ttl_seconds"), base.pairingTtlSeconds, 60, 86400),
      deviceOnlineThresholdSeconds: parseNum(
        map.get("device_online_threshold_seconds"),
        base.deviceOnlineThresholdSeconds,
        30,
        3600,
      ),
      maxLanIpsPerDevice: parseNum(map.get("max_lan_ips_per_device"), base.maxLanIpsPerDevice, 1, 32),
      maxDevicesPerUser: parseNum(map.get("max_devices_per_user"), base.maxDevicesPerUser, 1, 50),
      allowRegistration: parseBool(map.get("allow_registration"), base.allowRegistration),
      allowTempPairing: parseBool(map.get("allow_temp_pairing"), base.allowTempPairing),
      maintenanceMode: parseBool(map.get("maintenance_mode"), base.maintenanceMode),
      maintenanceMessage: map.get("maintenance_message")?.trim() || base.maintenanceMessage,
      mailFrom: map.get("mail_from")?.trim() || base.mailFrom,
      announcement: map.get("announcement") ?? base.announcement,
      auditLogRetentionDays: parseNum(map.get("audit_log_retention_days"), base.auditLogRetentionDays, 1, 365),
      trafficRetentionDays: parseNum(map.get("traffic_retention_days"), base.trafficRetentionDays, 7, 730),
    };
    runtimeConfigCache = { value: parsed, expiresAt: nowMs + RUNTIME_CONFIG_CACHE_TTL_MS };
    return parsed;
  } catch {
    // Graceful fallback before 0007 migration is applied
    return base;
  }
}

export async function listAllSettings(env: Env): Promise<SystemSettingRow[]> {
  const res = await env.DB.prepare(
    "SELECT * FROM system_settings ORDER BY category ASC, key ASC",
  ).all<SystemSettingRow>();
  return res.results ?? [];
}
