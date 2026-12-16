import {
  bytesToHex,
  generateMeshCredentials,
  hashPassword,
  randomHex,
  sha256Hex,
  signAdminJwt,
  verifyAdminJwt,
  verifyPassword,
} from "./crypto";
import { errorJson, extractBearerToken, json, readJsonBody } from "./http";
import { invalidateRuntimeConfigCache, listAllSettings, loadRuntimeConfig } from "./settings";
import { extractRequestMeta } from "./telemetry";
import type {
  AdminJwtPayload,
  AdminRole,
  AdminUserRow,
  ApiRequestLogRow,
  ApiTrafficHourlyRow,
  AppReleaseRow,
  DeviceRow,
  EmailOtpRow,
  Env,
  OnlineClientInfo,
  PublicNodeRow,
  RefreshTokenRow,
  ReleasePayload,
  TempPairingRow,
  UserRow,
} from "./types";

const EMAIL_REGEX = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
const USERNAME_REGEX = /^[a-zA-Z0-9_.-]{3,48}$/;
const TABLE_NAME_REGEX = /^[a-zA-Z_][a-zA-Z0-9_]{0,63}$/;
const PAIRING_ALPHABET = "23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const ADMIN_TOKEN_TTL_SECONDS = 12 * 3600;

interface UploadedFileLike {
  name: string;
  size: number;
  type: string;
  arrayBuffer(): Promise<ArrayBuffer>;
}

function getUploadedFile(form: FormData, key: string): UploadedFileLike | null {
  const raw: unknown = form.get(key);
  if (
    raw &&
    typeof raw === "object" &&
    "arrayBuffer" in raw &&
    typeof (raw as UploadedFileLike).arrayBuffer === "function" &&
    "size" in raw &&
    typeof (raw as UploadedFileLike).size === "number"
  ) {
    return raw as UploadedFileLike;
  }
  return null;
}

function parsePagination(url: URL, defaultLimit = 20, maxLimit = 200) {
  const page = Math.max(1, Number.parseInt(url.searchParams.get("page") || "1", 10) || 1);
  const pageSize = Math.max(
    1,
    Math.min(maxLimit, Number.parseInt(url.searchParams.get("pageSize") || String(defaultLimit), 10) || defaultLimit),
  );
  return { page, pageSize, offset: (page - 1) * pageSize };
}

function isValidLanIpv4(ip: string): boolean {
  const m = ip.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
  if (!m) return false;
  const parts = [Number(m[1]), Number(m[2]), Number(m[3]), Number(m[4])];
  if (parts.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) return false;
  const [a, b] = parts;
  if (a === 10 && b === 144) return false;
  return a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168);
}

function sanitizeLanIps(raw: unknown, maxCount = 8): string[] {
  const list =
    typeof raw === "string"
      ? raw
          .split(/[\s,;]+/)
          .map((s) => s.trim())
          .filter(Boolean)
      : Array.isArray(raw)
        ? raw
        : [];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of list) {
    if (typeof item !== "string") continue;
    const trimmed = item.trim();
    if (!isValidLanIpv4(trimmed) || seen.has(trimmed)) continue;
    seen.add(trimmed);
    out.push(trimmed);
    if (out.length >= maxCount) break;
  }
  return out;
}

function parseStoredLanIps(raw: string | null | undefined): string[] {
  if (!raw) return [];
  try {
    return sanitizeLanIps(JSON.parse(raw), 32);
  } catch {
    return [];
  }
}

function generatePairingCode(): string {
  const bytes = new Uint8Array(6);
  crypto.getRandomValues(bytes);
  let out = "";
  for (let i = 0; i < 6; i++) {
    out += PAIRING_ALPHABET[bytes[i] & 31];
  }
  return out;
}

function formatAdminUser(row: AdminUserRow) {
  return {
    id: row.id,
    username: row.username,
    display_name: row.display_name,
    email: row.email,
    role: row.role,
    enabled: row.enabled === 1,
    last_login_at: row.last_login_at,
    last_login_ip: row.last_login_ip,
    created_at: row.created_at,
    updated_at: row.updated_at,
  };
}

function formatRelease(row: AppReleaseRow, origin: string) {
  return {
    id: row.id,
    version: row.version,
    build: row.build,
    platform: row.platform,
    arch: row.arch,
    kind: row.kind === "installer" ? "installer" : "patch",
    r2_key: row.r2_key,
    sha256: row.sha256,
    size_bytes: row.size_bytes,
    notes: row.notes,
    mandatory: row.mandatory === 1,
    published_at: row.published_at,
    download_url: `${origin}/api/updates/download/${encodeURIComponent(row.r2_key)}`,
  };
}

function toReleasePayload(row: AppReleaseRow, origin: string): ReleasePayload {
  return {
    version: row.version,
    build: row.build,
    platform: row.platform,
    arch: row.arch,
    kind: row.kind === "installer" ? "installer" : "patch",
    sha256: row.sha256,
    size_bytes: row.size_bytes,
    notes: row.notes,
    mandatory: row.mandatory === 1,
    published_at: row.published_at,
    download_url: `${origin}/api/updates/download/${encodeURIComponent(row.r2_key)}`,
  };
}

async function ensureBootstrapAdmin(env: Env): Promise<void> {
  const bootUser = env.ADMIN_BOOTSTRAP_USER?.trim();
  const bootPass = env.ADMIN_BOOTSTRAP_PASSWORD?.trim();
  if (!bootUser || !bootPass) return;
  try {
    const countRow = await env.DB.prepare("SELECT COUNT(*) AS cnt FROM admin_users").first<{ cnt: number }>();
    if ((countRow?.cnt ?? 0) > 0) return;
    const now = Math.floor(Date.now() / 1000);
    const { hashHex, saltHex } = await hashPassword(bootPass);
    await env.DB.prepare(
      `INSERT OR IGNORE INTO admin_users (
         id, username, display_name, email, role, password_hash, password_salt, enabled, created_at, updated_at
       ) VALUES (?, ?, ?, NULL, 'super_admin', ?, ?, 1, ?, ?)`,
    )
      .bind(crypto.randomUUID(), bootUser, "超级管理员", hashHex, saltHex, now, now)
      .run();
  } catch {
    // ignore if table not migrated yet
  }
}

async function requireAdminAuth(
  request: Request,
  env: Env,
): Promise<{ payload: AdminJwtPayload; admin: AdminUserRow } | Response> {
  const token = extractBearerToken(request);
  if (!token) {
    return errorJson("UNAUTHORIZED", "缺少管理员登录凭证", 401);
  }
  const payload = await verifyAdminJwt(token, env.JWT_SECRET);
  if (!payload) {
    return errorJson("UNAUTHORIZED", "管理员登录凭证无效或已过期", 401);
  }
  const admin = await env.DB.prepare("SELECT * FROM admin_users WHERE id = ?")
    .bind(payload.sub)
    .first<AdminUserRow>();
  if (!admin || admin.enabled !== 1) {
    return errorJson("FORBIDDEN", "该管理员账号不存在或已被禁用", 403);
  }
  return { payload, admin };
}

function requireRole(admin: AdminUserRow, allowed: AdminRole[]): Response | null {
  if (!allowed.includes(admin.role)) {
    return errorJson("FORBIDDEN", `当前角色 (${admin.role}) 无权限执行此操作`, 403);
  }
  return null;
}

async function getOnlineClientsSnapshot(env: Env): Promise<{ count: number; clients: OnlineClientInfo[] }> {
  if (!env.UPDATE_HUB) return { count: 0, clients: [] };
  try {
    const hub = env.UPDATE_HUB.get(env.UPDATE_HUB.idFromName("global"));
    const clients = await hub.getOnlineClients();
    return { count: clients.length, clients };
  } catch {
    return { count: 0, clients: [] };
  }
}

async function getR2Summary(env: Env): Promise<{ configured: boolean; count: number; total_bytes: number }> {
  if (!env.RELEASES_BUCKET) return { configured: false, count: 0, total_bytes: 0 };
  try {
    let count = 0;
    let totalBytes = 0;
    let cursor: string | undefined;
    for (let i = 0; i < 10; i++) {
      const listed = await env.RELEASES_BUCKET.list({ limit: 500, cursor });
      for (const obj of listed.objects) {
        count += 1;
        totalBytes += obj.size;
      }
      if (!listed.truncated) break;
      cursor = listed.cursor;
    }
    return { configured: true, count, total_bytes: totalBytes };
  } catch {
    return { configured: true, count: 0, total_bytes: 0 };
  }
}

const ADMIN_OVERVIEW_CACHE_TTL_MS = 30_000;
let adminOverviewCache: { payload: Record<string, unknown>; expiresAt: number } | null = null;

function clearAdminOverviewCache(): void {
  adminOverviewCache = null;
}

export async function handleAdminRoutes(
  request: Request,
  env: Env,
  path: string,
  method: string,
): Promise<{ response: Response; actor?: string } | null> {
  if (!path.startsWith("/api/admin/")) return null;

  // Keep existing machine-to-machine endpoints handled by index.ts
  if (
    (method === "POST" && path === "/api/admin/releases/publish") ||
    (method === "GET" && path === "/api/admin/releases/online")
  ) {
    return null;
  }

  // ==================== ADMIN AUTH ====================
  if (method === "POST" && path === "/api/admin/auth/login") {
    await ensureBootstrapAdmin(env);
    const body = await readJsonBody<{ username?: string; password?: string }>(request);
    if (!body || typeof body.username !== "string" || typeof body.password !== "string") {
      return { response: errorJson("INVALID_INPUT", "请输入管理员账号和密码", 400) };
    }
    const username = body.username.trim();
    const admin = await env.DB.prepare("SELECT * FROM admin_users WHERE username = ?")
      .bind(username)
      .first<AdminUserRow>();
    if (!admin) {
      return { response: errorJson("INVALID_CREDENTIALS", "账号或密码错误", 401) };
    }
    if (admin.enabled !== 1) {
      return { response: errorJson("ACCOUNT_DISABLED", "该管理员账号已被停用", 403) };
    }
    const ok = await verifyPassword(body.password, admin.password_hash, admin.password_salt);
    if (!ok) {
      return { response: errorJson("INVALID_CREDENTIALS", "账号或密码错误", 401) };
    }

    const now = Math.floor(Date.now() / 1000);
    const meta = extractRequestMeta(request);
    await env.DB.prepare("UPDATE admin_users SET last_login_at = ?, last_login_ip = ? WHERE id = ?")
      .bind(now, meta.ip, admin.id)
      .run();

    const token = await signAdminJwt(
      admin.id,
      admin.username,
      admin.role,
      env.JWT_SECRET,
      ADMIN_TOKEN_TTL_SECONDS,
    );
    return {
      actor: `admin:${admin.username}`,
      response: json({
        ok: true,
        access_token: token,
        token_type: "Bearer",
        expires_in: ADMIN_TOKEN_TTL_SECONDS,
        admin: formatAdminUser({ ...admin, last_login_at: now, last_login_ip: meta.ip }),
      }),
    };
  }

  // All routes below require Admin JWT
  const auth = await requireAdminAuth(request, env);
  if (auth instanceof Response) {
    return { response: auth };
  }
  const { admin } = auth;
  const actor = `admin:${admin.username}`;
  const url = new URL(request.url);
  const origin = url.origin;

  if (method === "GET" && path === "/api/admin/auth/me") {
    return {
      actor,
      response: json({ ok: true, admin: formatAdminUser(admin) }),
    };
  }

  if (method === "POST" && path === "/api/admin/auth/change-password") {
    const body = await readJsonBody<{ current_password?: string; new_password?: string }>(request);
    if (
      !body ||
      typeof body.current_password !== "string" ||
      typeof body.new_password !== "string"
    ) {
      return { actor, response: errorJson("INVALID_INPUT", "请填写原密码和新密码", 400) };
    }
    if (body.new_password.length < 8 || body.new_password.length > 128) {
      return { actor, response: errorJson("INVALID_PASSWORD", "新密码长度需在 8~128 位之间", 400) };
    }
    const valid = await verifyPassword(body.current_password, admin.password_hash, admin.password_salt);
    if (!valid) {
      return { actor, response: errorJson("INVALID_CREDENTIALS", "原密码不正确", 401) };
    }
    const { hashHex, saltHex } = await hashPassword(body.new_password);
    const now = Math.floor(Date.now() / 1000);
    await env.DB.prepare(
      "UPDATE admin_users SET password_hash = ?, password_salt = ?, updated_at = ? WHERE id = ?",
    )
      .bind(hashHex, saltHex, now, admin.id)
      .run();
    return { actor, response: json({ ok: true }) };
  }

  // ==================== OVERVIEW & TRAFFIC ====================
  if (method === "GET" && path === "/api/admin/overview") {
    const nowMs = Date.now();
    const bypassCache = url.searchParams.get("refresh") === "1";
    if (!bypassCache && adminOverviewCache && nowMs < adminOverviewCache.expiresAt) {
      return { actor, response: json(adminOverviewCache.payload) };
    }
    const now = Math.floor(nowMs / 1000);
    const config = await loadRuntimeConfig(env);
    const onlineCutoff = now - config.deviceOnlineThresholdSeconds;
    const h24Cutoff = now - 24 * 3600;
    const d7Cutoff = now - 7 * 86400;

    const [
      usersCount,
      devicesStats,
      osBreakdown,
      nodesStats,
      pairingsStats,
      releasesCount,
      tokensStats,
      otpsCount,
      traffic24h,
      traffic7d,
      onlineWs,
      r2Summary,
      allUsersForTopo,
      allDevicesForTopo,
    ] = await Promise.all([
      env.DB.prepare("SELECT COUNT(*) AS total FROM users").first<{ total: number }>(),
      env.DB.prepare(
        `SELECT COUNT(*) AS total,
                SUM(CASE WHEN COALESCE(is_offline, 0) = 0 AND last_seen_at >= ? THEN 1 ELSE 0 END) AS online,
                SUM(CASE WHEN allow_remote = 1 THEN 1 ELSE 0 END) AS allow_remote
         FROM devices`,
      )
        .bind(onlineCutoff)
        .first<{ total: number; online: number | null; allow_remote: number | null }>(),
      env.DB.prepare("SELECT os, COUNT(*) AS count FROM devices GROUP BY os ORDER BY count DESC").all<{
        os: string;
        count: number;
      }>(),
      env.DB.prepare(
        "SELECT COUNT(*) AS total, SUM(CASE WHEN enabled = 1 THEN 1 ELSE 0 END) AS enabled FROM public_nodes",
      ).first<{ total: number; enabled: number | null }>(),
      env.DB.prepare(
        `SELECT COUNT(*) AS total,
                SUM(CASE WHEN status IN ('waiting', 'paired') AND expires_at > ? THEN 1 ELSE 0 END) AS active
         FROM temp_pairings`,
      )
        .bind(now)
        .first<{ total: number; active: number | null }>(),
      env.DB.prepare("SELECT COUNT(*) AS total FROM app_releases").first<{ total: number }>(),
      env.DB.prepare(
        `SELECT COUNT(*) AS total,
                SUM(CASE WHEN expires_at > ? THEN 1 ELSE 0 END) AS active
         FROM refresh_tokens`,
      )
        .bind(now)
        .first<{ total: number; active: number | null }>(),
      env.DB.prepare("SELECT COUNT(*) AS total FROM email_otps WHERE expires_at > ?")
        .bind(now)
        .first<{ total: number }>(),
      env.DB.prepare(
        `SELECT COALESCE(SUM(requests), 0) AS requests,
                COALESCE(SUM(errors_4xx), 0) AS errors_4xx,
                COALESCE(SUM(errors_5xx), 0) AS errors_5xx,
                COALESCE(SUM(bytes_out), 0) AS bytes_out,
                COALESCE(SUM(total_latency_ms), 0) AS total_latency_ms,
                COALESCE(MAX(max_latency_ms), 0) AS max_latency_ms
         FROM api_traffic_hourly WHERE bucket_hour >= ?`,
      )
        .bind(h24Cutoff - (h24Cutoff % 3600))
        .first<{
          requests: number;
          errors_4xx: number;
          errors_5xx: number;
          bytes_out: number;
          total_latency_ms: number;
          max_latency_ms: number;
        }>(),
      env.DB.prepare(
        `SELECT COALESCE(SUM(requests), 0) AS requests,
                COALESCE(SUM(bytes_out), 0) AS bytes_out
         FROM api_traffic_hourly WHERE bucket_hour >= ?`,
      )
        .bind(d7Cutoff - (d7Cutoff % 3600))
        .first<{ requests: number; bytes_out: number }>(),
      getOnlineClientsSnapshot(env),
      getR2Summary(env),
      env.DB.prepare(
        "SELECT id, email, mesh_network_name, created_at FROM users ORDER BY created_at DESC LIMIT 50",
      ).all<{ id: string; email: string; mesh_network_name: string; created_at: number }>(),
      env.DB.prepare(
        `SELECT id, user_id, device_name, hostname, os, virtual_ip, lan_ips, allow_remote, prefer_virtual_display, COALESCE(is_offline, 0) AS is_offline, last_seen_at
         FROM devices ORDER BY last_seen_at DESC LIMIT 200`,
      ).all<DeviceRow>(),
    ]);

    const devicesByUser = new Map<string, Array<Record<string, unknown>>>();
    for (const d of allDevicesForTopo.results ?? []) {
      const list = devicesByUser.get(d.user_id) ?? [];
      list.push({
        id: d.id,
        device_name: d.device_name,
        hostname: d.hostname,
        os: d.os,
        virtual_ip: d.virtual_ip,
        lan_ips: parseStoredLanIps(d.lan_ips),
        allow_remote: d.allow_remote === 1,
        prefer_virtual_display: d.prefer_virtual_display === 1,
        is_online: d.is_offline !== 1 && d.last_seen_at >= onlineCutoff,
        last_seen_at: d.last_seen_at,
      });
      devicesByUser.set(d.user_id, list);
    }

    const accountDevices = (allUsersForTopo.results ?? []).map((u) => {
      const devs = devicesByUser.get(u.id) ?? [];
      return {
        id: u.id,
        email: u.email,
        mesh_network_name: u.mesh_network_name,
        created_at: u.created_at,
        device_count: devs.length,
        online_device_count: devs.filter((d) => d.is_online).length,
        devices: devs,
      };
    });

    const req24 = traffic24h?.requests ?? 0;
    const avgLatency24 = req24 > 0 ? Math.round((traffic24h?.total_latency_ms ?? 0) / req24) : 0;

    const overviewPayload = {
      ok: true,
      server_time: now,
      environment: env.ENVIRONMENT ?? "production",
      bindings: {
        d1: true,
        r2: Boolean(env.RELEASES_BUCKET),
        update_hub: Boolean(env.UPDATE_HUB),
        resend_mail: Boolean(env.RESEND_API_KEY),
        update_admin_token: Boolean(env.UPDATE_ADMIN_TOKEN),
      },
      maintenance_mode: config.maintenanceMode,
      counts: {
        users: usersCount?.total ?? 0,
        devices_total: devicesStats?.total ?? 0,
        devices_online: devicesStats?.online ?? 0,
        devices_allow_remote: devicesStats?.allow_remote ?? 0,
        public_nodes_total: nodesStats?.total ?? 0,
        public_nodes_enabled: nodesStats?.enabled ?? 0,
        pairings_total: pairingsStats?.total ?? 0,
        pairings_active: pairingsStats?.active ?? 0,
        releases_total: releasesCount?.total ?? 0,
        sessions_total: tokensStats?.total ?? 0,
        sessions_active: tokensStats?.active ?? 0,
        active_otps: otpsCount?.total ?? 0,
        ws_online_clients: onlineWs.count,
      },
      traffic_24h: {
        requests: req24,
        errors_4xx: traffic24h?.errors_4xx ?? 0,
        errors_5xx: traffic24h?.errors_5xx ?? 0,
        bytes_out: traffic24h?.bytes_out ?? 0,
        avg_latency_ms: avgLatency24,
        max_latency_ms: traffic24h?.max_latency_ms ?? 0,
      },
      traffic_7d: {
        requests: traffic7d?.requests ?? 0,
        bytes_out: traffic7d?.bytes_out ?? 0,
      },
      r2: r2Summary,
      os_breakdown: osBreakdown.results ?? [],
      online_clients: onlineWs.clients.slice(0, 50),
      online_threshold_seconds: config.deviceOnlineThresholdSeconds,
      account_devices: accountDevices,
    };
    adminOverviewCache = {
      payload: overviewPayload,
      expiresAt: Date.now() + ADMIN_OVERVIEW_CACHE_TTL_MS,
    };
    return {
      actor,
      response: json(overviewPayload),
    };
  }

  if (method === "GET" && path === "/api/admin/traffic") {
    const hours = Math.max(
      1,
      Math.min(24 * 90, Number.parseInt(url.searchParams.get("hours") || "24", 10) || 24),
    );
    const now = Math.floor(Date.now() / 1000);
    const sinceHour = now - (now % 3600) - (hours - 1) * 3600;

    const [hourlyRows, byGroupRows, topPathsRows, statusRows] = await Promise.all([
      env.DB.prepare(
        `SELECT bucket_hour,
                SUM(requests) AS requests,
                SUM(errors_4xx) AS errors_4xx,
                SUM(errors_5xx) AS errors_5xx,
                SUM(bytes_out) AS bytes_out,
                SUM(total_latency_ms) AS total_latency_ms,
                MAX(max_latency_ms) AS max_latency_ms
         FROM api_traffic_hourly
         WHERE bucket_hour >= ?
         GROUP BY bucket_hour
         ORDER BY bucket_hour ASC`,
      )
        .bind(sinceHour)
        .all<Omit<ApiTrafficHourlyRow, "route_group">>(),
      env.DB.prepare(
        `SELECT route_group,
                SUM(requests) AS requests,
                SUM(errors_4xx) AS errors_4xx,
                SUM(errors_5xx) AS errors_5xx,
                SUM(bytes_out) AS bytes_out,
                SUM(total_latency_ms) AS total_latency_ms,
                MAX(max_latency_ms) AS max_latency_ms
         FROM api_traffic_hourly
         WHERE bucket_hour >= ?
         GROUP BY route_group
         ORDER BY requests DESC`,
      )
        .bind(sinceHour)
        .all<Omit<ApiTrafficHourlyRow, "bucket_hour">>(),
      env.DB.prepare(
        `SELECT method, path, route_group,
                COUNT(*) AS requests,
                ROUND(AVG(latency_ms), 1) AS avg_latency_ms,
                SUM(bytes_out) AS bytes_out,
                SUM(CASE WHEN status >= 400 THEN 1 ELSE 0 END) AS errors
         FROM api_request_logs
         WHERE ts >= ?
         GROUP BY method, path, route_group
         ORDER BY requests DESC
         LIMIT 20`,
      )
        .bind(now - hours * 3600)
        .all(),
      env.DB.prepare(
        `SELECT
           CASE
             WHEN status < 300 THEN '2xx'
             WHEN status < 400 THEN '3xx'
             WHEN status < 500 THEN '4xx'
             ELSE '5xx'
           END AS status_class,
           COUNT(*) AS count
         FROM api_request_logs
         WHERE ts >= ?
         GROUP BY status_class`,
      )
        .bind(now - hours * 3600)
        .all<{ status_class: string; count: number }>(),
    ]);

    return {
      actor,
      response: json({
        ok: true,
        hours,
        since: sinceHour,
        series: (hourlyRows.results ?? []).map((r) => ({
          ...r,
          avg_latency_ms: r.requests > 0 ? Math.round(r.total_latency_ms / r.requests) : 0,
        })),
        by_group: (byGroupRows.results ?? []).map((r) => ({
          ...r,
          avg_latency_ms: r.requests > 0 ? Math.round(r.total_latency_ms / r.requests) : 0,
        })),
        top_endpoints: topPathsRows.results ?? [],
        status_breakdown: statusRows.results ?? [],
      }),
    };
  }

  if (path === "/api/admin/logs") {
    if (method === "GET") {
      const { page, pageSize, offset } = parsePagination(url, 30, 200);
      const q = (url.searchParams.get("q") || "").trim();
      const routeGroup = (url.searchParams.get("route_group") || "").trim();
      const methodFilter = (url.searchParams.get("method") || "").trim().toUpperCase();
      const statusClass = (url.searchParams.get("status_class") || "").trim();

      const where: string[] = [];
      const binds: unknown[] = [];
      if (q) {
        where.push("(path LIKE ? OR ip LIKE ? OR actor LIKE ? OR detail LIKE ?)");
        const like = `%${q}%`;
        binds.push(like, like, like, like);
      }
      if (routeGroup) {
        where.push("route_group = ?");
        binds.push(routeGroup);
      }
      if (methodFilter) {
        where.push("method = ?");
        binds.push(methodFilter);
      }
      if (statusClass === "2xx") where.push("status >= 200 AND status < 300");
      else if (statusClass === "3xx") where.push("status >= 300 AND status < 400");
      else if (statusClass === "4xx") where.push("status >= 400 AND status < 500");
      else if (statusClass === "5xx") where.push("status >= 500");

      const whereSql = where.length ? `WHERE ${where.join(" AND ")}` : "";
      const [totalRow, rows] = await Promise.all([
        env.DB.prepare(`SELECT COUNT(*) AS total FROM api_request_logs ${whereSql}`)
          .bind(...binds)
          .first<{ total: number }>(),
        env.DB.prepare(
          `SELECT * FROM api_request_logs ${whereSql} ORDER BY id DESC LIMIT ? OFFSET ?`,
        )
          .bind(...binds, pageSize, offset)
          .all<ApiRequestLogRow>(),
      ]);

      return {
        actor,
        response: json({
          ok: true,
          items: rows.results ?? [],
          total: totalRow?.total ?? 0,
          page,
          pageSize,
        }),
      };
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const olderThanDays = Number.parseInt(url.searchParams.get("older_than_days") || "0", 10);
      if (olderThanDays > 0) {
        const cutoff = Math.floor(Date.now() / 1000) - olderThanDays * 86400;
        const res = await env.DB.prepare("DELETE FROM api_request_logs WHERE ts < ?")
          .bind(cutoff)
          .run();
        return { actor, response: json({ ok: true, deleted: res.meta?.changes ?? 0 }) };
      }
      const res = await env.DB.prepare("DELETE FROM api_request_logs").run();
      return { actor, response: json({ ok: true, deleted: res.meta?.changes ?? 0 }) };
    }
  }

  // ==================== USERS CRUD ====================
  if (path === "/api/admin/users") {
    if (method === "GET") {
      const { page, pageSize, offset } = parsePagination(url, 20, 100);
      const q = (url.searchParams.get("q") || "").trim().toLowerCase();
      const whereSql = q ? "WHERE LOWER(u.email) LIKE ? OR LOWER(u.mesh_network_name) LIKE ? OR u.id LIKE ?" : "";
      const binds = q ? [`%${q}%`, `%${q}%`, `%${q}%`] : [];
      const config = await loadRuntimeConfig(env);
      const now = Math.floor(Date.now() / 1000);
      const onlineCutoff = now - config.deviceOnlineThresholdSeconds;

      const [totalRow, rows] = await Promise.all([
        env.DB.prepare(`SELECT COUNT(*) AS total FROM users u ${whereSql}`)
          .bind(...binds)
          .first<{ total: number }>(),
        env.DB.prepare(
          `SELECT u.id, u.email, u.mesh_network_name, u.mesh_network_secret, u.created_at,
                  (SELECT COUNT(*) FROM devices d WHERE d.user_id = u.id) AS device_count,
                  (SELECT COUNT(*) FROM devices d WHERE d.user_id = u.id AND COALESCE(d.is_offline, 0) = 0 AND d.last_seen_at >= ?) AS online_device_count,
                  (SELECT COUNT(*) FROM refresh_tokens rt WHERE rt.user_id = u.id AND rt.expires_at > ?) AS session_count
           FROM users u
           ${whereSql}
           ORDER BY u.created_at DESC
           LIMIT ? OFFSET ?`,
        )
          .bind(onlineCutoff, now, ...binds, pageSize, offset)
          .all<{
            id: string;
            email: string;
            mesh_network_name: string;
            mesh_network_secret: string;
            created_at: number;
            device_count: number;
            online_device_count: number;
            session_count: number;
          }>(),
      ]);

      const usersList = rows.results ?? [];
      const userIds = usersList.map((u) => u.id);
      const devicesByUser = new Map<string, Array<Record<string, unknown>>>();
      if (userIds.length > 0) {
        const placeholders = userIds.map(() => "?").join(",");
        const devRes = await env.DB.prepare(
          `SELECT * FROM devices WHERE user_id IN (${placeholders}) ORDER BY last_seen_at DESC`,
        )
          .bind(...userIds)
          .all<DeviceRow>();
        for (const d of devRes.results ?? []) {
          const list = devicesByUser.get(d.user_id) ?? [];
          list.push({
            id: d.id,
            device_name: d.device_name,
            hostname: d.hostname,
            os: d.os,
            virtual_ip: d.virtual_ip,
            lan_ips: parseStoredLanIps(d.lan_ips),
            allow_remote: d.allow_remote === 1,
            prefer_virtual_display: d.prefer_virtual_display === 1,
            is_online: d.is_offline !== 1 && d.last_seen_at >= onlineCutoff,
            last_seen_at: d.last_seen_at,
            created_at: d.created_at,
          });
          devicesByUser.set(d.user_id, list);
        }
      }

      return {
        actor,
        response: json({
          ok: true,
          online_threshold_seconds: config.deviceOnlineThresholdSeconds,
          items: usersList.map((u) => ({
            ...u,
            devices: devicesByUser.get(u.id) ?? [],
          })),
          total: totalRow?.total ?? 0,
          page,
          pageSize,
        }),
      };
    }

    if (method === "POST") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const body = await readJsonBody<{ email?: string; password?: string }>(request);
      if (!body || typeof body.email !== "string" || typeof body.password !== "string") {
        return { actor, response: errorJson("INVALID_INPUT", "email 和 password 为必填项", 400) };
      }
      const email = body.email.trim().toLowerCase();
      if (!EMAIL_REGEX.test(email)) {
        return { actor, response: errorJson("INVALID_EMAIL", "邮箱格式无效", 400) };
      }
      if (body.password.length < 8 || body.password.length > 128) {
        return { actor, response: errorJson("INVALID_PASSWORD", "密码长度需在 8~128 位之间", 400) };
      }
      const existing = await env.DB.prepare("SELECT id FROM users WHERE email = ?").bind(email).first();
      if (existing) {
        return { actor, response: errorJson("EMAIL_EXISTS", "该邮箱已存在", 409) };
      }
      const userId = crypto.randomUUID();
      const now = Math.floor(Date.now() / 1000);
      const { hashHex, saltHex } = await hashPassword(body.password);
      const { meshNetworkName, meshNetworkSecret } = generateMeshCredentials(userId);
      await env.DB.prepare(
        `INSERT INTO users (id, email, password_hash, password_salt, mesh_network_name, mesh_network_secret, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)`,
      )
        .bind(userId, email, hashHex, saltHex, meshNetworkName, meshNetworkSecret, now)
        .run();

      return {
        actor,
        response: json(
          {
            ok: true,
            user: {
              id: userId,
              email,
              mesh_network_name: meshNetworkName,
              mesh_network_secret: meshNetworkSecret,
              created_at: now,
              device_count: 0,
              session_count: 0,
            },
          },
          201,
        ),
      };
    }
  }

  const userMatch = path.match(/^\/api\/admin\/users\/([^/]+)$/);
  if (userMatch) {
    const userId = decodeURIComponent(userMatch[1]);
    if (method === "PATCH") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const existing = await env.DB.prepare("SELECT * FROM users WHERE id = ?")
        .bind(userId)
        .first<UserRow>();
      if (!existing) {
        return { actor, response: errorJson("NOT_FOUND", "用户不存在", 404) };
      }
      const body = await readJsonBody<{
        email?: string;
        password?: string;
        rotate_mesh?: boolean;
        mesh_network_name?: string;
        mesh_network_secret?: string;
      }>(request);
      if (!body) {
        return { actor, response: errorJson("INVALID_INPUT", "请求体格式无效", 400) };
      }

      let email = existing.email;
      if (typeof body.email === "string" && body.email.trim()) {
        const nextEmail = body.email.trim().toLowerCase();
        if (!EMAIL_REGEX.test(nextEmail)) {
          return { actor, response: errorJson("INVALID_EMAIL", "邮箱格式无效", 400) };
        }
        if (nextEmail !== existing.email) {
          const dup = await env.DB.prepare("SELECT id FROM users WHERE email = ? AND id != ?")
            .bind(nextEmail, userId)
            .first();
          if (dup) return { actor, response: errorJson("EMAIL_EXISTS", "该邮箱已被占用", 409) };
          email = nextEmail;
        }
      }

      let passwordHash = existing.password_hash;
      let passwordSalt = existing.password_salt;
      if (typeof body.password === "string" && body.password.length > 0) {
        if (body.password.length < 8 || body.password.length > 128) {
          return { actor, response: errorJson("INVALID_PASSWORD", "密码长度需在 8~128 位之间", 400) };
        }
        const hashed = await hashPassword(body.password);
        passwordHash = hashed.hashHex;
        passwordSalt = hashed.saltHex;
      }

      let meshName = existing.mesh_network_name;
      let meshSecret = existing.mesh_network_secret;
      if (body.rotate_mesh) {
        const nextMesh = generateMeshCredentials(userId);
        meshName = nextMesh.meshNetworkName;
        meshSecret = nextMesh.meshNetworkSecret;
      } else {
        if (typeof body.mesh_network_name === "string" && body.mesh_network_name.trim()) {
          meshName = body.mesh_network_name.trim().slice(0, 64);
        }
        if (typeof body.mesh_network_secret === "string" && body.mesh_network_secret.trim()) {
          meshSecret = body.mesh_network_secret.trim().slice(0, 128);
        }
      }

      await env.DB.prepare(
        `UPDATE users
         SET email = ?, password_hash = ?, password_salt = ?, mesh_network_name = ?, mesh_network_secret = ?
         WHERE id = ?`,
      )
        .bind(email, passwordHash, passwordSalt, meshName, meshSecret, userId)
        .run();

      return {
        actor,
        response: json({
          ok: true,
          user: {
            id: userId,
            email,
            mesh_network_name: meshName,
            mesh_network_secret: meshSecret,
            created_at: existing.created_at,
          },
        }),
      };
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const existing = await env.DB.prepare("SELECT id FROM users WHERE id = ?").bind(userId).first();
      if (!existing) {
        return { actor, response: errorJson("NOT_FOUND", "用户不存在", 404) };
      }
      await env.DB.batch([
        env.DB.prepare("DELETE FROM devices WHERE user_id = ?").bind(userId),
        env.DB.prepare("DELETE FROM refresh_tokens WHERE user_id = ?").bind(userId),
        env.DB.prepare("DELETE FROM users WHERE id = ?").bind(userId),
      ]);
      return { actor, response: json({ ok: true, deleted_id: userId }) };
    }
  }

  // ==================== DEVICES CRUD ====================
  if (path === "/api/admin/devices") {
    if (method === "GET") {
      const { page, pageSize, offset } = parsePagination(url, 20, 100);
      const q = (url.searchParams.get("q") || "").trim().toLowerCase();
      const osFilter = (url.searchParams.get("os") || "").trim().toLowerCase();
      const userIdFilter = (url.searchParams.get("user_id") || "").trim();
      const onlineFilter = (url.searchParams.get("online") || "").trim();
      const config = await loadRuntimeConfig(env);
      const now = Math.floor(Date.now() / 1000);
      const onlineCutoff = now - config.deviceOnlineThresholdSeconds;

      const where: string[] = [];
      const binds: unknown[] = [];
      if (q) {
        where.push(
          "(LOWER(d.device_name) LIKE ? OR LOWER(d.hostname) LIKE ? OR LOWER(COALESCE(d.virtual_ip,'')) LIKE ? OR LOWER(COALESCE(u.email,'')) LIKE ? OR d.id LIKE ?)",
        );
        const like = `%${q}%`;
        binds.push(like, like, like, like, like);
      }
      if (osFilter) {
        where.push("LOWER(d.os) = ?");
        binds.push(osFilter);
      }
      if (userIdFilter) {
        where.push("d.user_id = ?");
        binds.push(userIdFilter);
      }
      if (onlineFilter === "true" || onlineFilter === "1") {
        where.push("COALESCE(d.is_offline, 0) = 0 AND d.last_seen_at >= ?");
        binds.push(onlineCutoff);
      } else if (onlineFilter === "false" || onlineFilter === "0") {
        where.push("(COALESCE(d.is_offline, 0) = 1 OR d.last_seen_at < ?)");
        binds.push(onlineCutoff);
      }

      const whereSql = where.length ? `WHERE ${where.join(" AND ")}` : "";
      const [totalRow, rows] = await Promise.all([
        env.DB.prepare(
          `SELECT COUNT(*) AS total FROM devices d LEFT JOIN users u ON u.id = d.user_id ${whereSql}`,
        )
          .bind(...binds)
          .first<{ total: number }>(),
        env.DB.prepare(
          `SELECT d.*, u.email AS user_email
           FROM devices d
           LEFT JOIN users u ON u.id = d.user_id
           ${whereSql}
           ORDER BY d.last_seen_at DESC
           LIMIT ? OFFSET ?`,
        )
          .bind(...binds, pageSize, offset)
          .all<DeviceRow & { user_email: string | null }>(),
      ]);

      return {
        actor,
        response: json({
          ok: true,
          online_threshold_seconds: config.deviceOnlineThresholdSeconds,
          items: (rows.results ?? []).map((d) => ({
            id: d.id,
            user_id: d.user_id,
            user_email: d.user_email,
            device_name: d.device_name,
            hostname: d.hostname,
            os: d.os,
            device_pubkey: d.device_pubkey,
            virtual_ip: d.virtual_ip,
            lan_ips: parseStoredLanIps(d.lan_ips),
            allow_remote: d.allow_remote === 1,
            prefer_virtual_display: d.prefer_virtual_display === 1,
            is_online: d.is_offline !== 1 && d.last_seen_at >= onlineCutoff,
            last_seen_at: d.last_seen_at,
            created_at: d.created_at,
          })),
          total: totalRow?.total ?? 0,
          page,
          pageSize,
        }),
      };
    }

    if (method === "POST") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const body = await readJsonBody<{
        id?: string;
        user_id?: string;
        device_name?: string;
        hostname?: string;
        os?: string;
        virtual_ip?: string | null;
        lan_ips?: unknown;
        device_pubkey?: string | null;
        allow_remote?: boolean;
        prefer_virtual_display?: boolean;
      }>(request);
      if (!body || !body.user_id?.trim() || !body.hostname?.trim()) {
        return { actor, response: errorJson("INVALID_INPUT", "user_id 和 hostname 为必填项", 400) };
      }
      const owner = await env.DB.prepare("SELECT id FROM users WHERE id = ?")
        .bind(body.user_id.trim())
        .first();
      if (!owner) {
        return { actor, response: errorJson("USER_NOT_FOUND", "所属用户不存在", 404) };
      }
      const config = await loadRuntimeConfig(env);
      const id = body.id?.trim() || crypto.randomUUID();
      const now = Math.floor(Date.now() / 1000);
      const hostname = body.hostname.trim().slice(0, 128);
      const deviceName = body.device_name?.trim().slice(0, 128) || hostname;
      const os = body.os?.trim().toLowerCase().slice(0, 64) || "windows";
      const virtualIp = body.virtual_ip?.trim() || null;
      const lanIps = sanitizeLanIps(body.lan_ips, config.maxLanIpsPerDevice);
      const lanIpsJson = lanIps.length > 0 ? JSON.stringify(lanIps) : null;
      const pubkey = body.device_pubkey?.trim() || null;
      const allowRemote = body.allow_remote === false ? 0 : 1;
      const preferVirtualDisplay = body.prefer_virtual_display === true ? 1 : 0;

      await env.DB.prepare(
        `INSERT INTO devices (
           id, user_id, device_name, hostname, os, device_pubkey, virtual_ip, lan_ips,
           allow_remote, prefer_virtual_display, last_seen_at, created_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
        .bind(
          id,
          body.user_id.trim(),
          deviceName,
          hostname,
          os,
          pubkey,
          virtualIp,
          lanIpsJson,
          allowRemote,
          preferVirtualDisplay,
          now,
          now,
        )
        .run();

      return { actor, response: json({ ok: true, id }, 201) };
    }
  }

  const deviceMatch = path.match(/^\/api\/admin\/devices\/([^/]+)$/);
  if (deviceMatch) {
    const deviceId = decodeURIComponent(deviceMatch[1]);
    if (method === "PATCH") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const existing = await env.DB.prepare("SELECT * FROM devices WHERE id = ?")
        .bind(deviceId)
        .first<DeviceRow>();
      if (!existing) return { actor, response: errorJson("NOT_FOUND", "设备不存在", 404) };

      const body = await readJsonBody<{
        device_name?: string;
        hostname?: string;
        os?: string;
        virtual_ip?: string | null;
        lan_ips?: unknown;
        device_pubkey?: string | null;
        allow_remote?: boolean;
        prefer_virtual_display?: boolean;
      }>(request);
      if (!body) return { actor, response: errorJson("INVALID_INPUT", "请求体格式无效", 400) };

      const config = await loadRuntimeConfig(env);
      const deviceName = body.device_name?.trim() ? body.device_name.trim().slice(0, 128) : existing.device_name;
      const hostname = body.hostname?.trim() ? body.hostname.trim().slice(0, 128) : existing.hostname;
      const os = body.os?.trim() ? body.os.trim().toLowerCase().slice(0, 64) : existing.os;
      const virtualIp = body.virtual_ip !== undefined ? (body.virtual_ip?.trim() || null) : existing.virtual_ip;
      const lanIpsJson =
        body.lan_ips !== undefined
          ? JSON.stringify(sanitizeLanIps(body.lan_ips, config.maxLanIpsPerDevice))
          : existing.lan_ips;
      const pubkey = body.device_pubkey !== undefined ? (body.device_pubkey?.trim() || null) : existing.device_pubkey;
      const allowRemote =
        typeof body.allow_remote === "boolean" ? (body.allow_remote ? 1 : 0) : existing.allow_remote;
      const preferVirtualDisplay =
        typeof body.prefer_virtual_display === "boolean"
          ? body.prefer_virtual_display
            ? 1
            : 0
          : existing.prefer_virtual_display;

      await env.DB.prepare(
        `UPDATE devices
         SET device_name = ?, hostname = ?, os = ?, virtual_ip = ?, lan_ips = ?,
             device_pubkey = ?, allow_remote = ?, prefer_virtual_display = ?
         WHERE id = ?`,
      )
        .bind(deviceName, hostname, os, virtualIp, lanIpsJson, pubkey, allowRemote, preferVirtualDisplay, deviceId)
        .run();

      return { actor, response: json({ ok: true, id: deviceId }) };
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      await env.DB.prepare("DELETE FROM refresh_tokens WHERE device_id = ?").bind(deviceId).run();
      const res = await env.DB.prepare("DELETE FROM devices WHERE id = ?").bind(deviceId).run();
      if (!res.meta?.changes) return { actor, response: errorJson("NOT_FOUND", "设备不存在", 404) };
      if (env.UPDATE_HUB) {
        try {
          const hub = env.UPDATE_HUB.get(env.UPDATE_HUB.idFromName("global"));
          await hub.kickDevice(deviceId, "deleted");
        } catch {
          // ignore
        }
      }
      return { actor, response: json({ ok: true, deleted_id: deviceId }) };
    }
  }

  // ==================== PUBLIC NODES CRUD ====================
  if (path === "/api/admin/public-nodes") {
    if (method === "GET") {
      const rows = await env.DB.prepare(
        "SELECT * FROM public_nodes ORDER BY priority ASC, id ASC",
      ).all<PublicNodeRow>();
      return {
        actor,
        response: json({
          ok: true,
          items: (rows.results ?? []).map((n) => ({
            ...n,
            enabled: n.enabled === 1,
          })),
        }),
      };
    }

    if (method === "POST") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const body = await readJsonBody<{
        uri?: string;
        region?: string;
        priority?: number;
        enabled?: boolean;
      }>(request);
      if (!body || !body.uri?.trim() || !body.region?.trim()) {
        return { actor, response: errorJson("INVALID_INPUT", "uri 和 region 为必填项", 400) };
      }
      const uri = body.uri.trim();
      const region = body.region.trim().slice(0, 64);
      const priority = Number.isFinite(Number(body.priority)) ? Math.floor(Number(body.priority)) : 100;
      const enabled = body.enabled === false ? 0 : 1;
      const now = Math.floor(Date.now() / 1000);
      try {
        const res = await env.DB.prepare(
          `INSERT INTO public_nodes (uri, region, priority, enabled, updated_at)
           VALUES (?, ?, ?, ?, ?)`,
        )
          .bind(uri, region, priority, enabled, now)
          .run();
        return { actor, response: json({ ok: true, id: res.meta?.last_row_id }, 201) };
      } catch {
        return { actor, response: errorJson("DUPLICATE_URI", "该节点 URI 已存在", 409) };
      }
    }
  }

  const nodeMatch = path.match(/^\/api\/admin\/public-nodes\/(\d+)$/);
  if (nodeMatch) {
    const nodeId = Number.parseInt(nodeMatch[1], 10);
    if (method === "PATCH") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const existing = await env.DB.prepare("SELECT * FROM public_nodes WHERE id = ?")
        .bind(nodeId)
        .first<PublicNodeRow>();
      if (!existing) return { actor, response: errorJson("NOT_FOUND", "节点不存在", 404) };
      const body = await readJsonBody<{
        uri?: string;
        region?: string;
        priority?: number;
        enabled?: boolean;
      }>(request);
      if (!body) return { actor, response: errorJson("INVALID_INPUT", "请求体格式无效", 400) };
      const uri = body.uri?.trim() || existing.uri;
      const region = body.region?.trim().slice(0, 64) || existing.region;
      const priority = Number.isFinite(Number(body.priority)) ? Math.floor(Number(body.priority)) : existing.priority;
      const enabled = typeof body.enabled === "boolean" ? (body.enabled ? 1 : 0) : existing.enabled;
      const now = Math.floor(Date.now() / 1000);
      try {
        await env.DB.prepare(
          "UPDATE public_nodes SET uri = ?, region = ?, priority = ?, enabled = ?, updated_at = ? WHERE id = ?",
        )
          .bind(uri, region, priority, enabled, now, nodeId)
          .run();
        return { actor, response: json({ ok: true, id: nodeId }) };
      } catch {
        return { actor, response: errorJson("DUPLICATE_URI", "该节点 URI 已被其他记录使用", 409) };
      }
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const res = await env.DB.prepare("DELETE FROM public_nodes WHERE id = ?").bind(nodeId).run();
      if (!res.meta?.changes) return { actor, response: errorJson("NOT_FOUND", "节点不存在", 404) };
      return { actor, response: json({ ok: true, deleted_id: nodeId }) };
    }
  }

  // ==================== TEMP PAIRINGS CRUD ====================
  if (path === "/api/admin/pairings") {
    if (method === "GET") {
      const { page, pageSize, offset } = parsePagination(url, 20, 100);
      const statusFilter = (url.searchParams.get("status") || "").trim();
      const q = (url.searchParams.get("q") || "").trim().toLowerCase();

      const where: string[] = [];
      const binds: unknown[] = [];
      if (statusFilter) {
        where.push("status = ?");
        binds.push(statusFilter);
      }
      if (q) {
        where.push(
          "(LOWER(code) LIKE ? OR LOWER(host_name) LIKE ? OR LOWER(COALESCE(controller_name,'')) LIKE ? OR LOWER(mesh_network_name) LIKE ?)",
        );
        const like = `%${q}%`;
        binds.push(like, like, like, like);
      }
      const whereSql = where.length ? `WHERE ${where.join(" AND ")}` : "";
      const now = Math.floor(Date.now() / 1000);
      const [totalRow, rows] = await Promise.all([
        env.DB.prepare(`SELECT COUNT(*) AS total FROM temp_pairings ${whereSql}`)
          .bind(...binds)
          .first<{ total: number }>(),
        env.DB.prepare(
          `SELECT * FROM temp_pairings ${whereSql} ORDER BY created_at DESC LIMIT ? OFFSET ?`,
        )
          .bind(...binds, pageSize, offset)
          .all<TempPairingRow>(),
      ]);

      return {
        actor,
        response: json({
          ok: true,
          items: (rows.results ?? []).map((r) => ({
            code: r.code,
            status: r.status,
            is_expired: r.expires_at <= now,
            host_name: r.host_name,
            host_virtual_ip: r.host_virtual_ip,
            host_lan_ips: parseStoredLanIps(r.host_lan_ips),
            host_prefer_virtual_display: r.host_prefer_virtual_display === 1,
            controller_name: r.controller_name,
            controller_virtual_ip: r.controller_virtual_ip,
            mesh_network_name: r.mesh_network_name,
            created_by_user_id: r.created_by_user_id,
            expires_at: r.expires_at,
            paired_at: r.paired_at,
            destroyed_at: r.destroyed_at,
            created_at: r.created_at,
          })),
          total: totalRow?.total ?? 0,
          page,
          pageSize,
        }),
      };
    }

    if (method === "POST") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const body =
        (await readJsonBody<{
          host_name?: string;
          ttl_seconds?: number;
          host_virtual_ip?: string | null;
          host_lan_ips?: unknown;
          host_prefer_virtual_display?: boolean;
        }>(request)) ?? {};
      const config = await loadRuntimeConfig(env);
      const now = Math.floor(Date.now() / 1000);
      const ttl =
        Number.isFinite(Number(body.ttl_seconds)) && Number(body.ttl_seconds) >= 60
          ? Math.min(86400, Math.floor(Number(body.ttl_seconds)))
          : config.pairingTtlSeconds;
      const expiresAt = now + ttl;
      const hostName = body.host_name?.trim().slice(0, 128) || "管理员创建被控端";
      const hostToken = `fdph_${randomHex(24)}`;
      const hostTokenHash = await sha256Hex(hostToken);
      const meshName = `freedesk-tmp-${randomHex(6)}`;
      const meshSecret = randomHex(24);
      const lanIps = sanitizeLanIps(body.host_lan_ips, config.maxLanIpsPerDevice);
      const code = generatePairingCode();

      await env.DB.prepare(
        `INSERT INTO temp_pairings (
           code, status, host_token_hash, controller_token_hash,
           host_name, host_virtual_ip, host_lan_ips, host_prefer_virtual_display,
           controller_name, controller_virtual_ip,
           mesh_network_name, mesh_network_secret, created_by_user_id,
           expires_at, paired_at, destroyed_at, created_at
         ) VALUES (?, 'waiting', ?, NULL, ?, ?, ?, ?, NULL, NULL, ?, ?, NULL, ?, NULL, NULL, ?)`,
      )
        .bind(
          code,
          hostTokenHash,
          hostName,
          body.host_virtual_ip?.trim() || null,
          lanIps.length ? JSON.stringify(lanIps) : null,
          body.host_prefer_virtual_display ? 1 : 0,
          meshName,
          meshSecret,
          expiresAt,
          now,
        )
        .run();

      return {
        actor,
        response: json({ ok: true, code, host_token: hostToken, expires_at: expiresAt }, 201),
      };
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const now = Math.floor(Date.now() / 1000);
      const res = await env.DB.prepare(
        "DELETE FROM temp_pairings WHERE status = 'destroyed' OR expires_at <= ?",
      )
        .bind(now)
        .run();
      return { actor, response: json({ ok: true, deleted: res.meta?.changes ?? 0 }) };
    }
  }

  const pairingMatch = path.match(/^\/api\/admin\/pairings\/([^/]+)$/);
  if (pairingMatch) {
    const code = decodeURIComponent(pairingMatch[1]).toUpperCase();
    if (method === "PATCH") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const existing = await env.DB.prepare("SELECT * FROM temp_pairings WHERE code = ?")
        .bind(code)
        .first<TempPairingRow>();
      if (!existing) return { actor, response: errorJson("NOT_FOUND", "配对码不存在", 404) };
      const body = await readJsonBody<{
        action?: "destroy" | "extend";
        extend_seconds?: number;
        host_name?: string;
      }>(request);
      if (!body) return { actor, response: errorJson("INVALID_INPUT", "请求体格式无效", 400) };
      const now = Math.floor(Date.now() / 1000);

      if (body.action === "destroy") {
        await env.DB.prepare(
          "UPDATE temp_pairings SET status = 'destroyed', mesh_network_secret = '', host_lan_ips = NULL, destroyed_at = COALESCE(destroyed_at, ?) WHERE code = ?",
        )
          .bind(now, code)
          .run();
        return { actor, response: json({ ok: true, code, status: "destroyed" }) };
      }

      let expiresAt = existing.expires_at;
      if (body.action === "extend") {
        const add = Math.max(60, Math.min(86400, Number(body.extend_seconds) || 900));
        expiresAt = Math.max(now, existing.expires_at) + add;
      }
      const hostName = body.host_name?.trim().slice(0, 128) || existing.host_name;
      await env.DB.prepare("UPDATE temp_pairings SET host_name = ?, expires_at = ? WHERE code = ?")
        .bind(hostName, expiresAt, code)
        .run();
      return { actor, response: json({ ok: true, code, expires_at: expiresAt }) };
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const res = await env.DB.prepare("DELETE FROM temp_pairings WHERE code = ?").bind(code).run();
      if (!res.meta?.changes) return { actor, response: errorJson("NOT_FOUND", "配对码不存在", 404) };
      return { actor, response: json({ ok: true, deleted_code: code }) };
    }
  }

  // ==================== RELEASES & ONLINE CLIENTS CRUD ====================
  if (method === "GET" && path === "/api/admin/online-clients") {
    const snap = await getOnlineClientsSnapshot(env);
    return { actor, response: json({ ok: true, ...snap }) };
  }

  if (path === "/api/admin/releases") {
    if (method === "GET") {
      const platform = (url.searchParams.get("platform") || "").trim().toLowerCase();
      const arch = (url.searchParams.get("arch") || "").trim().toLowerCase();
      const where: string[] = [];
      const binds: unknown[] = [];
      if (platform) {
        where.push("platform = ?");
        binds.push(platform);
      }
      if (arch) {
        where.push("arch = ?");
        binds.push(arch);
      }
      const whereSql = where.length ? `WHERE ${where.join(" AND ")}` : "";
      const rows = await env.DB.prepare(
        `SELECT * FROM app_releases ${whereSql} ORDER BY build DESC, published_at DESC`,
      )
        .bind(...binds)
        .all<AppReleaseRow>();
      return {
        actor,
        response: json({
          ok: true,
          items: (rows.results ?? []).map((r) => formatRelease(r, origin)),
        }),
      };
    }

    if (method === "POST") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const contentType = request.headers.get("Content-Type") || "";

      // Multipart upload with binary artifact -> upload to R2 + compute SHA-256 + insert D1 + optional WS broadcast
      if (contentType.includes("multipart/form-data")) {
        if (!env.RELEASES_BUCKET) {
          return { actor, response: errorJson("STORAGE_UNAVAILABLE", "RELEASES_BUCKET 未绑定", 503) };
        }
        const form = await request.formData();
        const file = getUploadedFile(form, "file");
        const version = String(form.get("version") || "").trim();
        const build = Number(form.get("build") || "0");
        const platform = String(form.get("platform") || "windows").trim().toLowerCase();
        const arch = String(form.get("arch") || "x64").trim().toLowerCase();
        const kindRaw = String(form.get("kind") || "patch").trim().toLowerCase();
        const kind: "patch" | "installer" = kindRaw === "installer" ? "installer" : "patch";
        const notes = String(form.get("notes") || "").slice(0, 2000);
        const mandatory = String(form.get("mandatory") || "true") !== "false" && String(form.get("mandatory") || "1") !== "0" ? 1 : 0;
        const broadcast = String(form.get("broadcast") || "true") !== "false";

        if (!/^\d+\.\d+\.\d+([-.+][0-9A-Za-z.]+)?$/.test(version)) {
          return { actor, response: errorJson("INVALID_VERSION", "版本号须符合 SemVer (如 0.2.5)", 400) };
        }
        if (!Number.isInteger(build) || build <= 0) {
          return { actor, response: errorJson("INVALID_BUILD", "Build 号必须为正整数", 400) };
        }
        if (!file || file.size <= 0) {
          return { actor, response: errorJson("EMPTY_FILE", "请上传发布包文件", 400) };
        }

        const buf = await file.arrayBuffer();
        const digest = await crypto.subtle.digest("SHA-256", buf);
        const sha256 = bytesToHex(new Uint8Array(digest));
        const ext = kind === "installer" ? "exe" : file.name.split(".").pop()?.toLowerCase() || "zip";
        const r2Key = `steeddesk-${platform}-${arch}-${version}-b${build}-${kind}.${ext}`;

        const putObj = await env.RELEASES_BUCKET.put(r2Key, buf, {
          httpMetadata: {
            contentType:
              kind === "installer"
                ? "application/vnd.microsoft.portable-executable"
                : "application/zip",
          },
          customMetadata: { version, build: String(build), sha256, kind },
        });
        if (!putObj) {
          return { actor, response: errorJson("UPLOAD_FAILED", "上传 R2 存储桶失败", 500) };
        }

        const now = Math.floor(Date.now() / 1000);
        await env.DB.prepare(
          `INSERT INTO app_releases (
             version, build, platform, arch, kind, r2_key, sha256, size_bytes, notes, mandatory, published_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT(platform, arch, version, build) DO UPDATE SET
             kind = excluded.kind,
             r2_key = excluded.r2_key,
             sha256 = excluded.sha256,
             size_bytes = excluded.size_bytes,
             notes = excluded.notes,
             mandatory = excluded.mandatory,
             published_at = excluded.published_at`,
        )
          .bind(version, build, platform, arch, kind, r2Key, sha256, putObj.size, notes, mandatory, now)
          .run();

        const saved = await env.DB.prepare(
          "SELECT * FROM app_releases WHERE platform = ? AND arch = ? AND version = ? AND build = ?",
        )
          .bind(platform, arch, version, build)
          .first<AppReleaseRow>();

        let notified = 0;
        if (broadcast && saved && env.UPDATE_HUB) {
          try {
            const hub = env.UPDATE_HUB.get(env.UPDATE_HUB.idFromName("global"));
            notified = await hub.broadcastRelease(toReleasePayload(saved, origin));
          } catch {
            // ignore broadcast error
          }
        }

        return {
          actor,
          response: json(
            {
              ok: true,
              release: saved ? formatRelease(saved, origin) : null,
              notified_online_clients: notified,
            },
            201,
          ),
        };
      }

      // JSON metadata-only create (e.g. referencing an existing R2 object)
      const body = await readJsonBody<{
        version?: string;
        build?: number;
        platform?: string;
        arch?: string;
        kind?: "patch" | "installer";
        r2_key?: string;
        sha256?: string;
        size_bytes?: number;
        notes?: string;
        mandatory?: boolean;
      }>(request);
      if (!body || !body.version?.trim() || !body.r2_key?.trim() || !body.sha256?.trim()) {
        return { actor, response: errorJson("INVALID_INPUT", "version, r2_key, sha256 为必填项", 400) };
      }
      const version = body.version.trim();
      const build = Math.floor(Number(body.build) || 0);
      const platform = (body.platform || "windows").trim().toLowerCase();
      const arch = (body.arch || "x64").trim().toLowerCase();
      const kind: "patch" | "installer" = body.kind === "installer" ? "installer" : "patch";
      const sha256 = body.sha256.trim().toLowerCase();
      if (!/^[a-f0-9]{64}$/.test(sha256)) {
        return { actor, response: errorJson("INVALID_SHA256", "SHA-256 必须为 64 位十六进制字符串", 400) };
      }
      if (build <= 0) {
        return { actor, response: errorJson("INVALID_BUILD", "Build 号必须为正整数", 400) };
      }
      const now = Math.floor(Date.now() / 1000);
      await env.DB.prepare(
        `INSERT INTO app_releases (
           version, build, platform, arch, kind, r2_key, sha256, size_bytes, notes, mandatory, published_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
        .bind(
          version,
          build,
          platform,
          arch,
          kind,
          body.r2_key.trim(),
          sha256,
          Math.max(0, Math.floor(Number(body.size_bytes) || 0)),
          (body.notes || "").slice(0, 2000),
          body.mandatory === false ? 0 : 1,
          now,
        )
        .run();
      return { actor, response: json({ ok: true }, 201) };
    }
  }

  const releaseBroadcastMatch = path.match(/^\/api\/admin\/releases\/(\d+)\/broadcast$/);
  if (method === "POST" && releaseBroadcastMatch) {
    const denied = requireRole(admin, ["super_admin", "operator"]);
    if (denied) return { actor, response: denied };
    const id = Number.parseInt(releaseBroadcastMatch[1], 10);
    const row = await env.DB.prepare("SELECT * FROM app_releases WHERE id = ?")
      .bind(id)
      .first<AppReleaseRow>();
    if (!row) return { actor, response: errorJson("NOT_FOUND", "版本记录不存在", 404) };
    if (!env.UPDATE_HUB) {
      return { actor, response: errorJson("UPDATE_HUB_UNAVAILABLE", "UpdateHub 未配置", 503) };
    }
    const hub = env.UPDATE_HUB.get(env.UPDATE_HUB.idFromName("global"));
    const notified = await hub.broadcastRelease(toReleasePayload(row, origin));
    return { actor, response: json({ ok: true, notified_online_clients: notified }) };
  }

  const releaseMatch = path.match(/^\/api\/admin\/releases\/(\d+)$/);
  if (releaseMatch) {
    const id = Number.parseInt(releaseMatch[1], 10);
    if (method === "PATCH") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const existing = await env.DB.prepare("SELECT * FROM app_releases WHERE id = ?")
        .bind(id)
        .first<AppReleaseRow>();
      if (!existing) return { actor, response: errorJson("NOT_FOUND", "版本记录不存在", 404) };
      const body = await readJsonBody<{
        notes?: string;
        mandatory?: boolean;
        kind?: "patch" | "installer";
      }>(request);
      if (!body) return { actor, response: errorJson("INVALID_INPUT", "请求体格式无效", 400) };
      const notes = body.notes !== undefined ? String(body.notes).slice(0, 2000) : existing.notes;
      const mandatory =
        typeof body.mandatory === "boolean" ? (body.mandatory ? 1 : 0) : existing.mandatory;
      const kind = body.kind === "installer" || body.kind === "patch" ? body.kind : existing.kind;
      await env.DB.prepare("UPDATE app_releases SET notes = ?, mandatory = ?, kind = ? WHERE id = ?")
        .bind(notes, mandatory, kind, id)
        .run();
      return { actor, response: json({ ok: true, id }) };
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const existing = await env.DB.prepare("SELECT * FROM app_releases WHERE id = ?")
        .bind(id)
        .first<AppReleaseRow>();
      if (!existing) return { actor, response: errorJson("NOT_FOUND", "版本记录不存在", 404) };
      const deleteR2 = url.searchParams.get("delete_r2") === "true" || url.searchParams.get("delete_r2") === "1";
      await env.DB.prepare("DELETE FROM app_releases WHERE id = ?").bind(id).run();
      let r2Deleted = false;
      if (deleteR2 && env.RELEASES_BUCKET && existing.r2_key) {
        const stillReferenced = await env.DB.prepare(
          "SELECT COUNT(*) AS cnt FROM app_releases WHERE r2_key = ?",
        )
          .bind(existing.r2_key)
          .first<{ cnt: number }>();
        if ((stillReferenced?.cnt ?? 0) === 0) {
          await env.RELEASES_BUCKET.delete(existing.r2_key);
          r2Deleted = true;
        }
      }
      return { actor, response: json({ ok: true, deleted_id: id, r2_deleted: r2Deleted }) };
    }
  }

  // ==================== R2 STORAGE OBJECTS ====================
  if (path === "/api/admin/r2/objects") {
    if (!env.RELEASES_BUCKET) {
      return { actor, response: errorJson("STORAGE_UNAVAILABLE", "RELEASES_BUCKET 未绑定", 503) };
    }
    if (method === "GET") {
      const prefix = url.searchParams.get("prefix") || undefined;
      const listed = await env.RELEASES_BUCKET.list({ prefix, limit: 500 });
      const releases = await env.DB.prepare("SELECT r2_key, version, build FROM app_releases").all<{
        r2_key: string;
        version: string;
        build: number;
      }>();
      const refMap = new Map<string, string>();
      for (const r of releases.results ?? []) {
        refMap.set(r.r2_key, `v${r.version} (b${r.build})`);
      }

      return {
        actor,
        response: json({
          ok: true,
          truncated: listed.truncated,
          items: listed.objects.map((o) => ({
            key: o.key,
            size: o.size,
            etag: o.httpEtag,
            uploaded: o.uploaded.toISOString(),
            content_type: o.httpMetadata?.contentType ?? null,
            custom_metadata: o.customMetadata ?? {},
            referenced_by: refMap.get(o.key) ?? null,
            download_url: `${origin}/api/updates/download/${encodeURIComponent(o.key)}`,
          })),
        }),
      };
    }

    if (method === "POST") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const form = await request.formData();
      const file = getUploadedFile(form, "file");
      const customKey = String(form.get("key") || "").trim();
      if (!file || file.size <= 0) {
        return { actor, response: errorJson("EMPTY_FILE", "请选择要上传的文件", 400) };
      }
      const key = (customKey || file.name).replace(/^\/+/, "");
      if (!key || key.includes("..")) {
        return { actor, response: errorJson("INVALID_KEY", "对象 Key 路径不合法", 400) };
      }
      const putObj = await env.RELEASES_BUCKET.put(key, await file.arrayBuffer(), {
        httpMetadata: { contentType: file.type || "application/octet-stream" },
      });
      return {
        actor,
        response: json({ ok: true, key, size: putObj?.size ?? file.size }, 201),
      };
    }
  }

  const r2ObjMatch = path.match(/^\/api\/admin\/r2\/objects\/(.+)$/);
  if (r2ObjMatch && method === "DELETE") {
    const denied = requireRole(admin, ["super_admin", "operator"]);
    if (denied) return { actor, response: denied };
    if (!env.RELEASES_BUCKET) {
      return { actor, response: errorJson("STORAGE_UNAVAILABLE", "RELEASES_BUCKET 未绑定", 503) };
    }
    const key = decodeURIComponent(r2ObjMatch[1]);
    if (!key || key.includes("..") || key.startsWith("/")) {
      return { actor, response: errorJson("INVALID_KEY", "无效的对象 Key", 400) };
    }
    await env.RELEASES_BUCKET.delete(key);
    return { actor, response: json({ ok: true, deleted_key: key }) };
  }

  // ==================== REFRESH TOKENS & EMAIL OTPS ====================
  if (path === "/api/admin/sessions") {
    if (method === "GET") {
      const { page, pageSize, offset } = parsePagination(url, 20, 100);
      const q = (url.searchParams.get("q") || "").trim().toLowerCase();
      const whereSql = q ? "WHERE LOWER(COALESCE(u.email,'')) LIKE ? OR rt.user_id LIKE ? OR COALESCE(rt.device_id,'') LIKE ?" : "";
      const binds = q ? [`%${q}%`, `%${q}%`, `%${q}%`] : [];
      const now = Math.floor(Date.now() / 1000);
      const [totalRow, rows] = await Promise.all([
        env.DB.prepare(
          `SELECT COUNT(*) AS total FROM refresh_tokens rt LEFT JOIN users u ON u.id = rt.user_id ${whereSql}`,
        )
          .bind(...binds)
          .first<{ total: number }>(),
        env.DB.prepare(
          `SELECT rt.id, rt.user_id, u.email AS user_email, rt.device_id, rt.expires_at, rt.created_at
           FROM refresh_tokens rt
           LEFT JOIN users u ON u.id = rt.user_id
           ${whereSql}
           ORDER BY rt.created_at DESC
           LIMIT ? OFFSET ?`,
        )
          .bind(...binds, pageSize, offset)
          .all<Omit<RefreshTokenRow, "token_hash"> & { user_email: string | null }>(),
      ]);
      return {
        actor,
        response: json({
          ok: true,
          items: (rows.results ?? []).map((r) => ({
            ...r,
            is_expired: r.expires_at <= now,
          })),
          total: totalRow?.total ?? 0,
          page,
          pageSize,
        }),
      };
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const userId = url.searchParams.get("user_id")?.trim();
      if (userId) {
        const res = await env.DB.prepare("DELETE FROM refresh_tokens WHERE user_id = ?")
          .bind(userId)
          .run();
        return { actor, response: json({ ok: true, deleted: res.meta?.changes ?? 0 }) };
      }
      const now = Math.floor(Date.now() / 1000);
      const res = await env.DB.prepare("DELETE FROM refresh_tokens WHERE expires_at <= ?")
        .bind(now)
        .run();
      return { actor, response: json({ ok: true, deleted: res.meta?.changes ?? 0 }) };
    }
  }

  const sessionMatch = path.match(/^\/api\/admin\/sessions\/([^/]+)$/);
  if (sessionMatch && method === "DELETE") {
    const denied = requireRole(admin, ["super_admin", "operator"]);
    if (denied) return { actor, response: denied };
    const id = decodeURIComponent(sessionMatch[1]);
    const res = await env.DB.prepare("DELETE FROM refresh_tokens WHERE id = ?").bind(id).run();
    if (!res.meta?.changes) return { actor, response: errorJson("NOT_FOUND", "会话记录不存在", 404) };
    return { actor, response: json({ ok: true, deleted_id: id }) };
  }

  if (path === "/api/admin/otps") {
    if (method === "GET") {
      const { page, pageSize, offset } = parsePagination(url, 20, 100);
      const q = (url.searchParams.get("q") || "").trim().toLowerCase();
      const whereSql = q ? "WHERE LOWER(email) LIKE ?" : "";
      const binds = q ? [`%${q}%`] : [];
      const now = Math.floor(Date.now() / 1000);
      const [totalRow, rows] = await Promise.all([
        env.DB.prepare(`SELECT COUNT(*) AS total FROM email_otps ${whereSql}`)
          .bind(...binds)
          .first<{ total: number }>(),
        env.DB.prepare(
          `SELECT id, email, attempts, expires_at, created_at FROM email_otps ${whereSql} ORDER BY created_at DESC LIMIT ? OFFSET ?`,
        )
          .bind(...binds, pageSize, offset)
          .all<Omit<EmailOtpRow, "code_hash">>(),
      ]);
      return {
        actor,
        response: json({
          ok: true,
          items: (rows.results ?? []).map((r) => ({ ...r, is_expired: r.expires_at <= now })),
          total: totalRow?.total ?? 0,
          page,
          pageSize,
        }),
      };
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const now = Math.floor(Date.now() / 1000);
      const res = await env.DB.prepare("DELETE FROM email_otps WHERE expires_at <= ?")
        .bind(now)
        .run();
      return { actor, response: json({ ok: true, deleted: res.meta?.changes ?? 0 }) };
    }
  }

  const otpMatch = path.match(/^\/api\/admin\/otps\/([^/]+)$/);
  if (otpMatch && method === "DELETE") {
    const denied = requireRole(admin, ["super_admin", "operator"]);
    if (denied) return { actor, response: denied };
    const id = decodeURIComponent(otpMatch[1]);
    const res = await env.DB.prepare("DELETE FROM email_otps WHERE id = ?").bind(id).run();
    if (!res.meta?.changes) return { actor, response: errorJson("NOT_FOUND", "验证码记录不存在", 404) };
    return { actor, response: json({ ok: true, deleted_id: id }) };
  }

  // ==================== SYSTEM SETTINGS CRUD ====================
  if (path === "/api/admin/settings") {
    if (method === "GET") {
      const items = await listAllSettings(env);
      return {
        actor,
        response: json({
          ok: true,
          items: items.map((s) => ({ ...s, is_secret: s.is_secret === 1 })),
        }),
      };
    }

    if (method === "PUT") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const body = await readJsonBody<{
        items?: Array<{
          key: string;
          value: string;
          value_type?: "string" | "number" | "boolean" | "json";
          category?: string;
          label?: string;
          description?: string;
          is_secret?: boolean;
        }>;
      }>(request);
      if (!body || !Array.isArray(body.items) || body.items.length === 0) {
        return { actor, response: errorJson("INVALID_INPUT", "请提供需要保存的参数列表", 400) };
      }
      const now = Math.floor(Date.now() / 1000);
      const stmts = [];
      for (const item of body.items) {
        if (typeof item.key !== "string" || !/^[a-zA-Z0-9_.-]{1,64}$/.test(item.key.trim())) {
          return { actor, response: errorJson("INVALID_KEY", `参数键名不合法: ${String(item.key)}`, 400) };
        }
        const key = item.key.trim();
        const value = String(item.value ?? "");
        const valueType = item.value_type ?? "string";
        const category = (item.category || "general").trim().slice(0, 32);
        const label = (item.label || key).trim().slice(0, 128);
        const description = (item.description || "").trim().slice(0, 500);
        const isSecret = item.is_secret ? 1 : 0;

        stmts.push(
          env.DB.prepare(
            `INSERT INTO system_settings (key, value, value_type, category, label, description, is_secret, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               value_type = COALESCE(NULLIF(excluded.value_type, ''), system_settings.value_type),
               category = COALESCE(NULLIF(excluded.category, ''), system_settings.category),
               label = COALESCE(NULLIF(excluded.label, ''), system_settings.label),
               description = CASE WHEN excluded.description != '' THEN excluded.description ELSE system_settings.description END,
               updated_at = excluded.updated_at`,
          ).bind(key, value, valueType, category, label, description, isSecret, now),
        );
      }
      await env.DB.batch(stmts);
      invalidateRuntimeConfigCache();
      clearAdminOverviewCache();
      const updated = await listAllSettings(env);
      return {
        actor,
        response: json({
          ok: true,
          items: updated.map((s) => ({ ...s, is_secret: s.is_secret === 1 })),
        }),
      };
    }

    if (method === "POST") {
      const denied = requireRole(admin, ["super_admin", "operator"]);
      if (denied) return { actor, response: denied };
      const body = await readJsonBody<{
        key?: string;
        value?: string;
        value_type?: "string" | "number" | "boolean" | "json";
        category?: string;
        label?: string;
        description?: string;
        is_secret?: boolean;
      }>(request);
      if (!body || !body.key?.trim() || !/^[a-zA-Z0-9_.-]{1,64}$/.test(body.key.trim())) {
        return { actor, response: errorJson("INVALID_KEY", "请输入有效的参数键名 (字母/数字/下划线)", 400) };
      }
      const key = body.key.trim();
      const now = Math.floor(Date.now() / 1000);
      try {
        await env.DB.prepare(
          `INSERT INTO system_settings (key, value, value_type, category, label, description, is_secret, updated_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
        )
          .bind(
            key,
            String(body.value ?? ""),
            body.value_type ?? "string",
            (body.category || "general").trim().slice(0, 32),
            (body.label || key).trim().slice(0, 128),
            (body.description || "").trim().slice(0, 500),
            body.is_secret ? 1 : 0,
            now,
          )
          .run();
        return { actor, response: json({ ok: true, key }, 201) };
      } catch {
        return { actor, response: errorJson("DUPLICATE_KEY", "该参数键名已存在", 409) };
      }
    }
  }

  const settingMatch = path.match(/^\/api\/admin\/settings\/([^/]+)$/);
  if (settingMatch && method === "DELETE") {
    const denied = requireRole(admin, ["super_admin", "operator"]);
    if (denied) return { actor, response: denied };
    const key = decodeURIComponent(settingMatch[1]);
    const res = await env.DB.prepare("DELETE FROM system_settings WHERE key = ?").bind(key).run();
    if (!res.meta?.changes) return { actor, response: errorJson("NOT_FOUND", "参数项不存在", 404) };
    invalidateRuntimeConfigCache();
    return { actor, response: json({ ok: true, deleted_key: key }) };
  }

  // ==================== ADMIN ACCOUNTS CRUD ====================
  if (path === "/api/admin/admins") {
    if (method === "GET") {
      const rows = await env.DB.prepare(
        "SELECT * FROM admin_users ORDER BY created_at ASC",
      ).all<AdminUserRow>();
      return {
        actor,
        response: json({ ok: true, items: (rows.results ?? []).map(formatAdminUser) }),
      };
    }

    if (method === "POST") {
      const denied = requireRole(admin, ["super_admin"]);
      if (denied) return { actor, response: denied };
      const body = await readJsonBody<{
        username?: string;
        display_name?: string;
        email?: string | null;
        role?: AdminRole;
        password?: string;
        enabled?: boolean;
      }>(request);
      if (!body || !body.username?.trim() || !body.password) {
        return { actor, response: errorJson("INVALID_INPUT", "username 和 password 为必填项", 400) };
      }
      const username = body.username.trim();
      if (!USERNAME_REGEX.test(username)) {
        return { actor, response: errorJson("INVALID_USERNAME", "用户名需为 3~48 位字母/数字/._-", 400) };
      }
      if (body.password.length < 8 || body.password.length > 128) {
        return { actor, response: errorJson("INVALID_PASSWORD", "密码长度需在 8~128 位之间", 400) };
      }
      const role: AdminRole =
        body.role === "super_admin" || body.role === "operator" || body.role === "viewer"
          ? body.role
          : "operator";
      const dup = await env.DB.prepare("SELECT id FROM admin_users WHERE username = ?")
        .bind(username)
        .first();
      if (dup) return { actor, response: errorJson("USERNAME_EXISTS", "管理员用户名已存在", 409) };

      const id = crypto.randomUUID();
      const now = Math.floor(Date.now() / 1000);
      const { hashHex, saltHex } = await hashPassword(body.password);
      await env.DB.prepare(
        `INSERT INTO admin_users (
           id, username, display_name, email, role, password_hash, password_salt, enabled, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
        .bind(
          id,
          username,
          body.display_name?.trim().slice(0, 64) || username,
          body.email?.trim() || null,
          role,
          hashHex,
          saltHex,
          body.enabled === false ? 0 : 1,
          now,
          now,
        )
        .run();
      return { actor, response: json({ ok: true, id }, 201) };
    }
  }

  const adminMatch = path.match(/^\/api\/admin\/admins\/([^/]+)$/);
  if (adminMatch) {
    const targetId = decodeURIComponent(adminMatch[1]);
    if (method === "PATCH") {
      const denied = requireRole(admin, ["super_admin"]);
      if (denied) return { actor, response: denied };
      const existing = await env.DB.prepare("SELECT * FROM admin_users WHERE id = ?")
        .bind(targetId)
        .first<AdminUserRow>();
      if (!existing) return { actor, response: errorJson("NOT_FOUND", "管理员不存在", 404) };
      const body = await readJsonBody<{
        display_name?: string;
        email?: string | null;
        role?: AdminRole;
        enabled?: boolean;
        password?: string;
      }>(request);
      if (!body) return { actor, response: errorJson("INVALID_INPUT", "请求体格式无效", 400) };

      const nextRole: AdminRole =
        body.role === "super_admin" || body.role === "operator" || body.role === "viewer"
          ? body.role
          : existing.role;
      const nextEnabled = typeof body.enabled === "boolean" ? (body.enabled ? 1 : 0) : existing.enabled;

      if (targetId === admin.id && (nextEnabled !== 1 || nextRole !== "super_admin")) {
        return { actor, response: errorJson("FORBIDDEN", "不能禁用或降级当前登录的超级管理员", 400) };
      }

      let hashHex = existing.password_hash;
      let saltHex = existing.password_salt;
      if (typeof body.password === "string" && body.password.length > 0) {
        if (body.password.length < 8 || body.password.length > 128) {
          return { actor, response: errorJson("INVALID_PASSWORD", "密码长度需在 8~128 位之间", 400) };
        }
        const hashed = await hashPassword(body.password);
        hashHex = hashed.hashHex;
        saltHex = hashed.saltHex;
      }

      const now = Math.floor(Date.now() / 1000);
      await env.DB.prepare(
        `UPDATE admin_users
         SET display_name = ?, email = ?, role = ?, enabled = ?, password_hash = ?, password_salt = ?, updated_at = ?
         WHERE id = ?`,
      )
        .bind(
          body.display_name?.trim().slice(0, 64) || existing.display_name,
          body.email !== undefined ? (body.email?.trim() || null) : existing.email,
          nextRole,
          nextEnabled,
          hashHex,
          saltHex,
          now,
          targetId,
        )
        .run();
      return { actor, response: json({ ok: true, id: targetId }) };
    }

    if (method === "DELETE") {
      const denied = requireRole(admin, ["super_admin"]);
      if (denied) return { actor, response: denied };
      if (targetId === admin.id) {
        return { actor, response: errorJson("FORBIDDEN", "不能删除当前正在登录的管理员账号", 400) };
      }
      const res = await env.DB.prepare("DELETE FROM admin_users WHERE id = ?").bind(targetId).run();
      if (!res.meta?.changes) return { actor, response: errorJson("NOT_FOUND", "管理员不存在", 404) };
      return { actor, response: json({ ok: true, deleted_id: targetId }) };
    }
  }

  // ==================== D1 DATABASE EXPLORER & SQL CONSOLE ====================
  if (method === "GET" && path === "/api/admin/db/tables") {
    const tablesRes = await env.DB.prepare(
      `SELECT name, sql FROM sqlite_master
       WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_cf_KV'
       ORDER BY name ASC`,
    ).all<{ name: string; sql: string }>();

    const tables = [];
    for (const t of tablesRes.results ?? []) {
      if (!TABLE_NAME_REGEX.test(t.name)) continue;
      const [cntRow, colsRes] = await Promise.all([
        env.DB.prepare(`SELECT COUNT(*) AS cnt FROM "${t.name}"`).first<{ cnt: number }>(),
        env.DB.prepare(`PRAGMA table_info("${t.name}")`).all<{
          cid: number;
          name: string;
          type: string;
          notnull: number;
          dflt_value: string | null;
          pk: number;
        }>(),
      ]);
      tables.push({
        name: t.name,
        row_count: cntRow?.cnt ?? 0,
        create_sql: t.sql,
        columns: colsRes.results ?? [],
      });
    }
    return { actor, response: json({ ok: true, tables }) };
  }

  const dbTableRowsMatch = path.match(/^\/api\/admin\/db\/tables\/([^/]+)\/rows$/);
  if (method === "GET" && dbTableRowsMatch) {
    const tableName = decodeURIComponent(dbTableRowsMatch[1]);
    if (!TABLE_NAME_REGEX.test(tableName)) {
      return { actor, response: errorJson("INVALID_TABLE", "无效的数据表名", 400) };
    }
    const exists = await env.DB.prepare(
      "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?",
    )
      .bind(tableName)
      .first();
    if (!exists) {
      return { actor, response: errorJson("NOT_FOUND", "数据表不存在", 404) };
    }

    const { page, pageSize, offset } = parsePagination(url, 30, 200);
    const colsRes = await env.DB.prepare(`PRAGMA table_info("${tableName}")`).all<{
      name: string;
      type: string;
      pk: number;
    }>();
    const cols = colsRes.results ?? [];
    // Mask sensitive password hashes when browsing admin_users / users directly
    const selectCols = cols
      .map((c) =>
        c.name === "password_hash" || c.name === "password_salt"
          ? `'[REDACTED]' AS "${c.name}"`
          : `"${c.name}"`,
      )
      .join(", ");

    const [cntRow, rowsRes] = await Promise.all([
      env.DB.prepare(`SELECT COUNT(*) AS total FROM "${tableName}"`).first<{ total: number }>(),
      env.DB.prepare(`SELECT ${selectCols || "*"} FROM "${tableName}" LIMIT ? OFFSET ?`)
        .bind(pageSize, offset)
        .all(),
    ]);

    return {
      actor,
      response: json({
        ok: true,
        table: tableName,
        columns: cols,
        rows: rowsRes.results ?? [],
        total: cntRow?.total ?? 0,
        page,
        pageSize,
      }),
    };
  }

  if (method === "POST" && path === "/api/admin/db/query") {
    const body = await readJsonBody<{ sql?: string; allow_write?: boolean }>(request);
    if (!body || typeof body.sql !== "string" || !body.sql.trim()) {
      return { actor, response: errorJson("INVALID_INPUT", "请输入 SQL 语句", 400) };
    }
    const sql = body.sql.trim();
    const normalized = sql.replace(/^\/\*[\s\S]*?\*\/\s*/g, "").replace(/^--.*$/gm, "").trim().toUpperCase();
    const isReadOnly =
      normalized.startsWith("SELECT ") ||
      normalized.startsWith("PRAGMA ") ||
      normalized.startsWith("EXPLAIN ") ||
      normalized.startsWith("WITH ");

    if (!isReadOnly) {
      if (!body.allow_write) {
        return {
          actor,
          response: errorJson(
            "READ_ONLY_QUERY",
            "默认仅允许只读查询 (SELECT / PRAGMA / EXPLAIN / WITH)，如需写入请勾选“允许写操作”",
            403,
          ),
        };
      }
      const denied = requireRole(admin, ["super_admin"]);
      if (denied) return { actor, response: denied };
    }

    const start = Date.now();
    try {
      if (isReadOnly) {
        const res = await env.DB.prepare(sql).all();
        const rows = (res.results ?? []).slice(0, 500) as Record<string, unknown>[];
        const masked = rows.map((row) => {
          const copy: Record<string, unknown> = { ...row };
          if ("password_hash" in copy) copy.password_hash = "[REDACTED]";
          if ("password_salt" in copy) copy.password_salt = "[REDACTED]";
          return copy;
        });
        const columns = masked.length > 0 ? Object.keys(masked[0]) : [];
        return {
          actor,
          response: json({
            ok: true,
            mode: "read",
            duration_ms: Date.now() - start,
            row_count: masked.length,
            truncated: (res.results?.length ?? 0) > 500,
            columns,
            rows: masked,
          }),
        };
      } else {
        const res = await env.DB.prepare(sql).run();
        return {
          actor,
          response: json({
            ok: true,
            mode: "write",
            duration_ms: Date.now() - start,
            changes: res.meta?.changes ?? 0,
            last_row_id: res.meta?.last_row_id ?? null,
          }),
        };
      }
    } catch (err) {
      return {
        actor,
        response: errorJson(
          "SQL_ERROR",
          err instanceof Error ? err.message : "SQL 执行失败",
          400,
        ),
      };
    }
  }

  return {
    actor,
    response: errorJson("NOT_FOUND", `Admin route not found: ${method} ${path}`, 404),
  };
}
