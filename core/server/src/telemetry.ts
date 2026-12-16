import type { Env } from "./types";

export function classifyRouteGroup(path: string): string {
  if (path === "/api/health") return "health";
  if (path.startsWith("/api/auth/")) return "auth";
  if (path.startsWith("/api/devices") || path === "/api/me") return "devices";
  if (path.startsWith("/api/network/")) return "network";
  if (path.startsWith("/api/pairing/")) return "pairing";
  if (path.startsWith("/api/updates/download/")) return "downloads";
  if (path.startsWith("/api/updates/")) return "updates";
  if (path.startsWith("/api/admin/")) return "admin";
  return "other";
}

export interface TelemetryRecord {
  method: string;
  path: string;
  status: number;
  latencyMs: number;
  bytesOut: number;
  ip: string | null;
  country: string | null;
  colo: string | null;
  userAgent: string | null;
  actor?: string | null;
  detail?: string | null;
}

export function extractRequestMeta(request: Request): {
  ip: string | null;
  country: string | null;
  colo: string | null;
  userAgent: string | null;
} {
  const cf = (request as Request & { cf?: { country?: string; colo?: string } }).cf;
  const ip =
    request.headers.get("CF-Connecting-IP") ||
    request.headers.get("X-Forwarded-For")?.split(",")[0]?.trim() ||
    null;
  return {
    ip: ip ? ip.slice(0, 64) : null,
    country: typeof cf?.country === "string" ? cf.country.slice(0, 8) : null,
    colo: typeof cf?.colo === "string" ? cf.colo.slice(0, 16) : null,
    userAgent: request.headers.get("User-Agent")?.slice(0, 200) ?? null,
  };
}

function shouldRecordAuditLog(rec: TelemetryRecord): boolean {
  // Always record errors (4xx/5xx) and all admin actions
  if (rec.status >= 400 || rec.path.startsWith("/api/admin/")) {
    return true;
  }
  // Skip high-frequency polling/heartbeat/read-only endpoints from per-request detail logs
  // (they are still counted in api_traffic_hourly) to keep D1 row reads & storage minimal.
  if (rec.method === "GET") {
    if (
      rec.path === "/api/health" ||
      rec.path === "/api/devices" ||
      rec.path === "/api/me" ||
      rec.path === "/api/network/bootstrap" ||
      rec.path === "/api/updates/latest"
    ) {
      return false;
    }
  }
  if (
    rec.method === "POST" &&
    (rec.path.endsWith("/heartbeat") || rec.path === "/api/pairing/status")
  ) {
    return false;
  }
  return true;
}

export async function recordRequestTelemetry(env: Env, rec: TelemetryRecord): Promise<void> {
  try {
    const nowSec = Math.floor(Date.now() / 1000);
    const bucketHour = nowSec - (nowSec % 3600);
    const routeGroup = classifyRouteGroup(rec.path);
    const err4xx = rec.status >= 400 && rec.status < 500 ? 1 : 0;
    const err5xx = rec.status >= 500 ? 1 : 0;
    const latency = Math.max(0, Math.round(rec.latencyMs));
    const bytesOut = Math.max(0, Math.round(rec.bytesOut));

    const stmts: D1PreparedStatement[] = [
      env.DB.prepare(
        `INSERT INTO api_traffic_hourly (
           bucket_hour, route_group, requests, errors_4xx, errors_5xx, bytes_out, total_latency_ms, max_latency_ms
         ) VALUES (?, ?, 1, ?, ?, ?, ?, ?)
         ON CONFLICT(bucket_hour, route_group) DO UPDATE SET
           requests = requests + 1,
           errors_4xx = errors_4xx + excluded.errors_4xx,
           errors_5xx = errors_5xx + excluded.errors_5xx,
           bytes_out = bytes_out + excluded.bytes_out,
           total_latency_ms = total_latency_ms + excluded.total_latency_ms,
           max_latency_ms = MAX(max_latency_ms, excluded.max_latency_ms)`,
      ).bind(bucketHour, routeGroup, err4xx, err5xx, bytesOut, latency, latency),
    ];

    if (shouldRecordAuditLog(rec)) {
      stmts.push(
        env.DB.prepare(
          `INSERT INTO api_request_logs (
             ts, method, path, route_group, status, latency_ms, bytes_out, ip, country, colo, user_agent, actor, detail
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        ).bind(
          nowSec,
          rec.method.slice(0, 12),
          rec.path.slice(0, 256),
          routeGroup,
          rec.status,
          latency,
          bytesOut,
          rec.ip,
          rec.country,
          rec.colo,
          rec.userAgent,
          rec.actor ?? null,
          rec.detail ?? null,
        ),
      );
    }

    await env.DB.batch(stmts);

    // Opportunistic lightweight pruning (~0.4% of requests) keeping audit logs to 3 days
    const rand = new Uint8Array(1);
    crypto.getRandomValues(rand);
    if (rand[0] < 1) {
      const logCutoff = nowSec - 3 * 86400;
      const trafficCutoff = nowSec - 90 * 86400;
      await env.DB.batch([
        env.DB.prepare("DELETE FROM api_request_logs WHERE ts < ?").bind(logCutoff),
        env.DB.prepare("DELETE FROM api_traffic_hourly WHERE bucket_hour < ?").bind(trafficCutoff),
      ]);
    }
  } catch {
    // Telemetry must never break primary API requests
  }
}
