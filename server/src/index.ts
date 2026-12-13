import {
  constantTimeEqual,
  generateMeshCredentials,
  hashPassword,
  hexToBytes,
  randomHex,
  sha256Hex,
  signJwt,
  verifyJwt,
  verifyPassword,
} from "./crypto";
import { corsPreflight, errorJson, extractBearerToken, json, readJsonBody } from "./http";
import type {
  DeviceRow,
  EmailOtpRow,
  Env,
  JwtPayload,
  PublicNodeRow,
  RefreshTokenRow,
  UserRow,
} from "./types";

const ACCESS_TOKEN_TTL_SECONDS = 3600; // 1 hour
const REFRESH_TOKEN_TTL_SECONDS = 30 * 24 * 3600; // 30 days
const OTP_TTL_SECONDS = 600; // 10 minutes
const OTP_COOLDOWN_SECONDS = 60;
const OTP_MAX_ATTEMPTS = 5;
const EMAIL_REGEX = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

function generateSixDigitCode(): string {
  const buf = new Uint32Array(1);
  crypto.getRandomValues(buf);
  return String(buf[0] % 1_000_000).padStart(6, "0");
}

async function createUserRecord(env: Env, email: string, password: string): Promise<UserRow> {
  const userId = crypto.randomUUID();
  const now = Math.floor(Date.now() / 1000);
  const { hashHex, saltHex } = await hashPassword(password);
  const { meshNetworkName, meshNetworkSecret } = generateMeshCredentials(userId);

  await env.DB.prepare(
    `INSERT INTO users (id, email, password_hash, password_salt, mesh_network_name, mesh_network_secret, created_at)
     VALUES (?, ?, ?, ?, ?, ?, ?)`,
  )
    .bind(userId, email, hashHex, saltHex, meshNetworkName, meshNetworkSecret, now)
    .run();

  return {
    id: userId,
    email,
    password_hash: hashHex,
    password_salt: saltHex,
    mesh_network_name: meshNetworkName,
    mesh_network_secret: meshNetworkSecret,
    created_at: now,
  };
}

function formatUser(user: UserRow) {
  return {
    id: user.id,
    email: user.email,
    created_at: user.created_at,
  };
}

function formatMesh(user: UserRow) {
  return {
    network_name: user.mesh_network_name,
    network_secret: user.mesh_network_secret,
  };
}

function formatDevice(device: DeviceRow) {
  return {
    id: device.id,
    user_id: device.user_id,
    device_name: device.device_name,
    hostname: device.hostname,
    os: device.os,
    device_pubkey: device.device_pubkey,
    virtual_ip: device.virtual_ip,
    allow_remote: device.allow_remote === 1,
    prefer_virtual_display: device.prefer_virtual_display === 1,
    last_seen_at: device.last_seen_at,
    created_at: device.created_at,
  };
}

async function issueSession(env: Env, user: UserRow, deviceId: string | null = null) {
  const now = Math.floor(Date.now() / 1000);
  const accessToken = await signJwt(user.id, user.email, env.JWT_SECRET, ACCESS_TOKEN_TTL_SECONDS);
  const rawRefreshToken = `fdrt_${randomHex(32)}`;
  const refreshHash = await sha256Hex(rawRefreshToken);
  const refreshId = crypto.randomUUID();
  const expiresAt = now + REFRESH_TOKEN_TTL_SECONDS;

  await env.DB.prepare(
    `INSERT INTO refresh_tokens (id, user_id, device_id, token_hash, expires_at, created_at)
     VALUES (?, ?, ?, ?, ?, ?)`,
  )
    .bind(refreshId, user.id, deviceId, refreshHash, expiresAt, now)
    .run();

  return {
    access_token: accessToken,
    refresh_token: rawRefreshToken,
    token_type: "Bearer",
    expires_in: ACCESS_TOKEN_TTL_SECONDS,
  };
}

async function requireAuth(request: Request, env: Env): Promise<JwtPayload | Response> {
  const token = extractBearerToken(request);
  if (!token) {
    return errorJson("UNAUTHORIZED", "Missing Bearer access token", 401);
  }
  const payload = await verifyJwt(token, env.JWT_SECRET);
  if (!payload) {
    return errorJson("UNAUTHORIZED", "Invalid or expired access token", 401);
  }
  return payload;
}

async function handleRegister(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{ email?: string; password?: string }>(request);
  if (!body || typeof body.email !== "string" || typeof body.password !== "string") {
    return errorJson("INVALID_INPUT", "email and password are required", 400);
  }

  const email = body.email.trim().toLowerCase();
  const password = body.password;
  if (!EMAIL_REGEX.test(email)) {
    return errorJson("INVALID_EMAIL", "Please provide a valid email address", 400);
  }
  if (password.length < 8 || password.length > 128) {
    return errorJson("INVALID_PASSWORD", "Password must be 8 to 128 characters", 400);
  }

  const existing = await env.DB.prepare("SELECT id FROM users WHERE email = ?").bind(email).first();
  if (existing) {
    return errorJson("EMAIL_EXISTS", "This email is already registered", 409);
  }

  const user = await createUserRecord(env, email, password);

  const session = await issueSession(env, user);
  return json(
    {
      ok: true,
      ...session,
      user: formatUser(user),
      mesh: formatMesh(user),
    },
    201,
  );
}

async function handleSendEmailOtp(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{ email?: string }>(request);
  if (!body || typeof body.email !== "string") {
    return errorJson("INVALID_INPUT", "email is required", 400);
  }
  const email = body.email.trim().toLowerCase();
  if (!EMAIL_REGEX.test(email)) {
    return errorJson("INVALID_EMAIL", "Please provide a valid email address", 400);
  }

  const now = Math.floor(Date.now() / 1000);
  const latest = await env.DB.prepare(
    "SELECT created_at FROM email_otps WHERE email = ? ORDER BY created_at DESC LIMIT 1",
  )
    .bind(email)
    .first<{ created_at: number }>();

  if (latest && now - latest.created_at < OTP_COOLDOWN_SECONDS) {
    const retryAfter = OTP_COOLDOWN_SECONDS - (now - latest.created_at);
    return json(
      {
        ok: false,
        error: {
          code: "RATE_LIMITED",
          message: `Please wait ${retryAfter}s before requesting another code`,
          retry_after: retryAfter,
        },
      },
      429,
    );
  }

  const code = generateSixDigitCode();
  const codeHash = await sha256Hex(`${email}:${code}:${env.JWT_SECRET}`);
  const otpId = crypto.randomUUID();
  const expiresAt = now + OTP_TTL_SECONDS;

  await env.DB.prepare("DELETE FROM email_otps WHERE email = ?").bind(email).run();
  await env.DB.prepare(
    `INSERT INTO email_otps (id, email, code_hash, attempts, expires_at, created_at)
     VALUES (?, ?, ?, 0, ?, ?)`,
  )
    .bind(otpId, email, codeHash, expiresAt, now)
    .run();

  if (env.RESEND_API_KEY) {
    const from = env.MAIL_FROM ?? "FreeDesk <noreply@xiaojiu.men>";
    const mailRes = await fetch("https://api.resend.com/emails", {
      method: "POST",
      headers: {
        Authorization: `Bearer ${env.RESEND_API_KEY}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        from,
        to: [email],
        subject: `FreeDesk 登录验证码：${code}`,
        text: `你的 FreeDesk 登录验证码是：${code}，10 分钟内有效。如非本人操作请忽略。`,
        html: `<div style="font-family:sans-serif;line-height:1.6;color:#111827">
  <h2 style="margin:0 0 12px">FreeDesk 登录验证码</h2>
  <p style="margin:0 0 16px">你正在登录 FreeDesk，请在客户端输入以下 6 位验证码（10 分钟内有效）：</p>
  <div style="font-size:28px;font-weight:700;letter-spacing:6px;padding:12px 18px;background:#f3f4f6;border-radius:8px;display:inline-block">${code}</div>
  <p style="margin:16px 0 0;color:#6b7280;font-size:12px">如非本人操作，请忽略此邮件。</p>
</div>`,
      }),
    });
    if (!mailRes.ok) {
      const detail = await mailRes.text();
      console.error("Resend email delivery failed:", mailRes.status, detail);
      return errorJson("MAIL_SEND_FAILED", "Failed to send verification email", 502);
    }
    return json({
      ok: true,
      expires_in: OTP_TTL_SECONDS,
      retry_after: OTP_COOLDOWN_SECONDS,
    });
  }

  if ((env.ENVIRONMENT ?? "production") === "development") {
    return json({
      ok: true,
      expires_in: OTP_TTL_SECONDS,
      retry_after: OTP_COOLDOWN_SECONDS,
      dev_code: code,
    });
  }

  return errorJson("MAIL_NOT_CONFIGURED", "邮件服务尚未配置 RESEND_API_KEY", 503);
}

async function handleVerifyEmailOtp(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{ email?: string; code?: string; device_id?: string }>(request);
  if (!body || typeof body.email !== "string" || typeof body.code !== "string") {
    return errorJson("INVALID_INPUT", "email and code are required", 400);
  }
  const email = body.email.trim().toLowerCase();
  const code = body.code.trim();
  if (!EMAIL_REGEX.test(email) || !/^\d{6}$/.test(code)) {
    return errorJson("INVALID_OTP", "Invalid email or 6-digit verification code", 400);
  }

  const now = Math.floor(Date.now() / 1000);
  const record = await env.DB.prepare(
    "SELECT * FROM email_otps WHERE email = ? ORDER BY created_at DESC LIMIT 1",
  )
    .bind(email)
    .first<EmailOtpRow>();

  if (!record || record.expires_at <= now) {
    if (record) {
      await env.DB.prepare("DELETE FROM email_otps WHERE id = ?").bind(record.id).run();
    }
    return errorJson("INVALID_OTP", "Verification code is invalid or expired", 401);
  }

  if (record.attempts >= OTP_MAX_ATTEMPTS) {
    await env.DB.prepare("DELETE FROM email_otps WHERE id = ?").bind(record.id).run();
    return errorJson("OTP_TOO_MANY_ATTEMPTS", "Too many failed attempts; please request a new code", 429);
  }

  const candidateHash = await sha256Hex(`${email}:${code}:${env.JWT_SECRET}`);
  const matched = constantTimeEqual(hexToBytes(candidateHash), hexToBytes(record.code_hash));
  if (!matched) {
    await env.DB.prepare("UPDATE email_otps SET attempts = attempts + 1 WHERE id = ?")
      .bind(record.id)
      .run();
    return errorJson("INVALID_OTP", "Verification code is incorrect", 401);
  }

  await env.DB.prepare("DELETE FROM email_otps WHERE email = ?").bind(email).run();

  let user = await env.DB.prepare("SELECT * FROM users WHERE email = ?")
    .bind(email)
    .first<UserRow>();
  if (!user) {
    user = await createUserRecord(env, email, randomHex(32));
  }

  const session = await issueSession(
    env,
    user,
    typeof body.device_id === "string" ? body.device_id : null,
  );
  return json({
    ok: true,
    ...session,
    user: formatUser(user),
    mesh: formatMesh(user),
  });
}

async function handleLogin(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{ email?: string; password?: string; device_id?: string }>(request);
  if (!body || typeof body.email !== "string" || typeof body.password !== "string") {
    return errorJson("INVALID_INPUT", "email and password are required", 400);
  }

  const email = body.email.trim().toLowerCase();
  const user = await env.DB.prepare("SELECT * FROM users WHERE email = ?")
    .bind(email)
    .first<UserRow>();

  if (!user) {
    return errorJson("INVALID_CREDENTIALS", "Incorrect email or password", 401);
  }

  const valid = await verifyPassword(body.password, user.password_hash, user.password_salt);
  if (!valid) {
    return errorJson("INVALID_CREDENTIALS", "Incorrect email or password", 401);
  }

  const session = await issueSession(
    env,
    user,
    typeof body.device_id === "string" ? body.device_id : null,
  );
  return json({
    ok: true,
    ...session,
    user: formatUser(user),
    mesh: formatMesh(user),
  });
}

async function handleRefresh(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{ refresh_token?: string }>(request);
  if (!body || typeof body.refresh_token !== "string" || !body.refresh_token.trim()) {
    return errorJson("INVALID_INPUT", "refresh_token is required", 400);
  }

  const now = Math.floor(Date.now() / 1000);
  const tokenHash = await sha256Hex(body.refresh_token.trim());
  const stored = await env.DB.prepare("SELECT * FROM refresh_tokens WHERE token_hash = ?")
    .bind(tokenHash)
    .first<RefreshTokenRow>();

  if (!stored || stored.expires_at <= now) {
    if (stored) {
      await env.DB.prepare("DELETE FROM refresh_tokens WHERE id = ?").bind(stored.id).run();
    }
    return errorJson("INVALID_REFRESH_TOKEN", "Refresh token is invalid or expired", 401);
  }

  const user = await env.DB.prepare("SELECT * FROM users WHERE id = ?")
    .bind(stored.user_id)
    .first<UserRow>();
  if (!user) {
    return errorJson("UNAUTHORIZED", "User no longer exists", 401);
  }

  // Rotate refresh token
  await env.DB.prepare("DELETE FROM refresh_tokens WHERE id = ?").bind(stored.id).run();
  const session = await issueSession(env, user, stored.device_id);
  return json({
    ok: true,
    ...session,
    user: formatUser(user),
    mesh: formatMesh(user),
  });
}

async function handleLogout(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{ refresh_token?: string }>(request);
  if (body && typeof body.refresh_token === "string" && body.refresh_token.trim()) {
    const tokenHash = await sha256Hex(body.refresh_token.trim());
    await env.DB.prepare("DELETE FROM refresh_tokens WHERE token_hash = ?").bind(tokenHash).run();
  }
  return json({ ok: true });
}

async function handleMe(env: Env, auth: JwtPayload): Promise<Response> {
  const user = await env.DB.prepare("SELECT * FROM users WHERE id = ?")
    .bind(auth.sub)
    .first<UserRow>();
  if (!user) {
    return errorJson("NOT_FOUND", "User not found", 404);
  }
  return json({
    ok: true,
    user: formatUser(user),
    mesh: formatMesh(user),
  });
}

async function handleRegisterDevice(
  request: Request,
  env: Env,
  auth: JwtPayload,
): Promise<Response> {
  const body = await readJsonBody<{
    id?: string;
    device_name?: string;
    hostname?: string;
    os?: string;
    device_pubkey?: string | null;
    virtual_ip?: string | null;
    allow_remote?: boolean;
    prefer_virtual_display?: boolean;
  }>(request);

  if (!body || typeof body.hostname !== "string" || !body.hostname.trim()) {
    return errorJson("INVALID_INPUT", "hostname is required", 400);
  }

  const now = Math.floor(Date.now() / 1000);
  const requestedId =
    typeof body.id === "string" && body.id.trim() ? body.id.trim() : crypto.randomUUID();
  const hostname = body.hostname.trim().slice(0, 128);
  const deviceName =
    typeof body.device_name === "string" && body.device_name.trim()
      ? body.device_name.trim().slice(0, 128)
      : hostname;
  const os = typeof body.os === "string" && body.os.trim() ? body.os.trim().slice(0, 64) : "windows";
  const devicePubkey = typeof body.device_pubkey === "string" ? body.device_pubkey : null;
  const virtualIp = typeof body.virtual_ip === "string" ? body.virtual_ip : null;
  const allowRemote = body.allow_remote === false ? 0 : 1;
  const preferVirtualDisplay = body.prefer_virtual_display === true ? 1 : 0;

  const existing = await env.DB.prepare("SELECT * FROM devices WHERE id = ?")
    .bind(requestedId)
    .first<DeviceRow>();

  if (existing && existing.user_id !== auth.sub) {
    return errorJson("FORBIDDEN", "Device ID belongs to another account", 403);
  }

  if (existing) {
    await env.DB.prepare(
      `UPDATE devices
       SET device_name = ?, hostname = ?, os = ?, device_pubkey = COALESCE(?, device_pubkey),
           virtual_ip = COALESCE(?, virtual_ip), allow_remote = ?, prefer_virtual_display = ?, last_seen_at = ?
       WHERE id = ? AND user_id = ?`,
    )
      .bind(
        deviceName,
        hostname,
        os,
        devicePubkey,
        virtualIp,
        allowRemote,
        preferVirtualDisplay,
        now,
        requestedId,
        auth.sub,
      )
      .run();
  } else {
    await env.DB.prepare(
      `INSERT INTO devices (id, user_id, device_name, hostname, os, device_pubkey, virtual_ip, allow_remote, prefer_virtual_display, last_seen_at, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    )
      .bind(
        requestedId,
        auth.sub,
        deviceName,
        hostname,
        os,
        devicePubkey,
        virtualIp,
        allowRemote,
        preferVirtualDisplay,
        now,
        now,
      )
      .run();
  }

  const saved = await env.DB.prepare("SELECT * FROM devices WHERE id = ? AND user_id = ?")
    .bind(requestedId, auth.sub)
    .first<DeviceRow>();

  return json({ ok: true, device: saved ? formatDevice(saved) : null }, existing ? 200 : 201);
}

async function handleListDevices(env: Env, auth: JwtPayload): Promise<Response> {
  const result = await env.DB.prepare(
    "SELECT * FROM devices WHERE user_id = ? ORDER BY last_seen_at DESC",
  )
    .bind(auth.sub)
    .all<DeviceRow>();

  return json({
    ok: true,
    devices: (result.results ?? []).map(formatDevice),
  });
}

async function handlePatchDevice(
  request: Request,
  env: Env,
  auth: JwtPayload,
  deviceId: string,
): Promise<Response> {
  const existing = await env.DB.prepare("SELECT * FROM devices WHERE id = ? AND user_id = ?")
    .bind(deviceId, auth.sub)
    .first<DeviceRow>();

  if (!existing) {
    return errorJson("NOT_FOUND", "Device not found", 404);
  }

  const body = await readJsonBody<{
    device_name?: string;
    allow_remote?: boolean;
    prefer_virtual_display?: boolean;
    virtual_ip?: string | null;
    device_pubkey?: string | null;
  }>(request);

  if (!body) {
    return errorJson("INVALID_INPUT", "Invalid JSON body", 400);
  }

  const deviceName =
    typeof body.device_name === "string" && body.device_name.trim()
      ? body.device_name.trim().slice(0, 128)
      : existing.device_name;
  const allowRemote =
    typeof body.allow_remote === "boolean" ? (body.allow_remote ? 1 : 0) : existing.allow_remote;
  const preferVirtualDisplay =
    typeof body.prefer_virtual_display === "boolean"
      ? body.prefer_virtual_display
        ? 1
        : 0
      : existing.prefer_virtual_display;
  const virtualIp =
    body.virtual_ip !== undefined ? body.virtual_ip : existing.virtual_ip;
  const devicePubkey =
    body.device_pubkey !== undefined ? body.device_pubkey : existing.device_pubkey;

  await env.DB.prepare(
    `UPDATE devices
     SET device_name = ?, allow_remote = ?, prefer_virtual_display = ?, virtual_ip = ?, device_pubkey = ?
     WHERE id = ? AND user_id = ?`,
  )
    .bind(deviceName, allowRemote, preferVirtualDisplay, virtualIp, devicePubkey, deviceId, auth.sub)
    .run();

  const updated = await env.DB.prepare("SELECT * FROM devices WHERE id = ? AND user_id = ?")
    .bind(deviceId, auth.sub)
    .first<DeviceRow>();

  return json({ ok: true, device: updated ? formatDevice(updated) : null });
}

async function handleDeviceHeartbeat(
  request: Request,
  env: Env,
  auth: JwtPayload,
  deviceId: string,
): Promise<Response> {
  const existing = await env.DB.prepare("SELECT * FROM devices WHERE id = ? AND user_id = ?")
    .bind(deviceId, auth.sub)
    .first<DeviceRow>();

  if (!existing) {
    return errorJson("NOT_FOUND", "Device not found", 404);
  }

  const body = (await readJsonBody<{ virtual_ip?: string | null; os?: string }>(request)) ?? {};
  const now = Math.floor(Date.now() / 1000);
  const virtualIp = body.virtual_ip !== undefined ? body.virtual_ip : existing.virtual_ip;
  const os = typeof body.os === "string" && body.os.trim() ? body.os.trim().slice(0, 64) : existing.os;

  await env.DB.prepare(
    "UPDATE devices SET last_seen_at = ?, virtual_ip = ?, os = ? WHERE id = ? AND user_id = ?",
  )
    .bind(now, virtualIp, os, deviceId, auth.sub)
    .run();

  return json({
    ok: true,
    device_id: deviceId,
    last_seen_at: now,
  });
}

async function handleDeleteDevice(
  env: Env,
  auth: JwtPayload,
  deviceId: string,
): Promise<Response> {
  const existing = await env.DB.prepare("SELECT id FROM devices WHERE id = ? AND user_id = ?")
    .bind(deviceId, auth.sub)
    .first();

  if (!existing) {
    return errorJson("NOT_FOUND", "Device not found", 404);
  }

  await env.DB.prepare("DELETE FROM devices WHERE id = ? AND user_id = ?")
    .bind(deviceId, auth.sub)
    .run();

  return json({ ok: true, deleted_id: deviceId });
}

async function handleNetworkBootstrap(env: Env, auth: JwtPayload): Promise<Response> {
  const user = await env.DB.prepare("SELECT * FROM users WHERE id = ?")
    .bind(auth.sub)
    .first<UserRow>();
  if (!user) {
    return errorJson("NOT_FOUND", "User not found", 404);
  }

  const nodes = await env.DB.prepare(
    "SELECT * FROM public_nodes WHERE enabled = 1 ORDER BY priority ASC, id ASC",
  ).all<PublicNodeRow>();

  return json({
    ok: true,
    mesh: formatMesh(user),
    public_nodes: (nodes.results ?? []).map((n) => ({
      uri: n.uri,
      region: n.region,
      priority: n.priority,
    })),
  });
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    if (request.method === "OPTIONS") {
      return corsPreflight();
    }

    if (!env.JWT_SECRET) {
      return errorJson("SERVER_MISCONFIGURED", "JWT_SECRET is not configured", 500);
    }

    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();

    try {
      if (method === "GET" && path === "/api/health") {
        return json({
          ok: true,
          service: "freedesk-api",
          environment: env.ENVIRONMENT ?? "production",
        });
      }

      if (method === "POST" && path === "/api/auth/register") {
        return await handleRegister(request, env);
      }
      if (method === "POST" && path === "/api/auth/login") {
        return await handleLogin(request, env);
      }
      if (method === "POST" && path === "/api/auth/otp/send") {
        return await handleSendEmailOtp(request, env);
      }
      if (method === "POST" && path === "/api/auth/otp/verify") {
        return await handleVerifyEmailOtp(request, env);
      }
      if (method === "POST" && path === "/api/auth/refresh") {
        return await handleRefresh(request, env);
      }
      if (method === "POST" && path === "/api/auth/logout") {
        return await handleLogout(request, env);
      }

      // Authenticated routes below
      const auth = await requireAuth(request, env);
      if (auth instanceof Response) return auth;

      if (method === "GET" && path === "/api/me") {
        return await handleMe(env, auth);
      }
      if (method === "POST" && path === "/api/devices/register") {
        return await handleRegisterDevice(request, env, auth);
      }
      if (method === "GET" && path === "/api/devices") {
        return await handleListDevices(env, auth);
      }
      if (method === "GET" && path === "/api/network/bootstrap") {
        return await handleNetworkBootstrap(env, auth);
      }

      const heartbeatMatch = path.match(/^\/api\/devices\/([^/]+)\/heartbeat$/);
      if (method === "POST" && heartbeatMatch) {
        return await handleDeviceHeartbeat(request, env, auth, decodeURIComponent(heartbeatMatch[1]));
      }

      const deviceMatch = path.match(/^\/api\/devices\/([^/]+)$/);
      if (deviceMatch) {
        const deviceId = decodeURIComponent(deviceMatch[1]);
        if (method === "PATCH") {
          return await handlePatchDevice(request, env, auth, deviceId);
        }
        if (method === "DELETE") {
          return await handleDeleteDevice(env, auth, deviceId);
        }
      }

      return errorJson("NOT_FOUND", `Route not found: ${method} ${path}`, 404);
    } catch (err) {
      console.error("Unhandled worker error:", err);
      return errorJson("INTERNAL_ERROR", "Internal server error", 500);
    }
  },
};
