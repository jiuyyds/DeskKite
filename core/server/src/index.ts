import { handleAdminRoutes } from "./admin";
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
import { DEFAULT_RUNTIME_CONFIG, loadRuntimeConfig, type RuntimeConfig } from "./settings";
import { extractRequestMeta, recordRequestTelemetry } from "./telemetry";
import type {
  AppReleaseRow,
  DeviceRow,
  EmailOtpRow,
  Env,
  JwtPayload,
  PublicNodeRow,
  RefreshTokenRow,
  ReleasePayload,
  TempPairingRow,
  UserRow,
} from "./types";
export { UpdateHub } from "./update_hub";

const PAIRING_ALPHABET = "23456789ABCDEFGHJKLMNPQRSTUVWXYZ"; // 32 chars (no 0/O/1/I/L)
const PAIRING_CODE_REGEX = /^[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{6}$/;
const EMAIL_REGEX = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

function generateSixDigitCode(): string {
  const buf = new Uint32Array(1);
  crypto.getRandomValues(buf);
  return String(buf[0] % 1_000_000).padStart(6, "0");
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

function normalizePairingCode(raw: string): string {
  return raw.replace(/[\s-]+/g, "").toUpperCase();
}

async function createUserRecord(
  env: Env,
  email: string,
  password: string,
  hasPassword = true,
): Promise<UserRow> {
  const userId = crypto.randomUUID();
  const now = Math.floor(Date.now() / 1000);
  const { hashHex, saltHex } = await hashPassword(password);
  const { meshNetworkName, meshNetworkSecret } = generateMeshCredentials(userId);
  const hasPwdFlag = hasPassword ? 1 : 0;

  await env.DB.prepare(
    `INSERT INTO users (id, email, password_hash, password_salt, mesh_network_name, mesh_network_secret, has_password, created_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
  )
    .bind(userId, email, hashHex, saltHex, meshNetworkName, meshNetworkSecret, hasPwdFlag, now)
    .run();

  return {
    id: userId,
    email,
    password_hash: hashHex,
    password_salt: saltHex,
    mesh_network_name: meshNetworkName,
    mesh_network_secret: meshNetworkSecret,
    has_password: hasPwdFlag,
    created_at: now,
  };
}

function formatUser(user: UserRow) {
  return {
    id: user.id,
    email: user.email,
    has_password: user.has_password !== 0,
    created_at: user.created_at,
  };
}

function formatMesh(user: UserRow) {
  return {
    network_name: user.mesh_network_name,
    network_secret: user.mesh_network_secret,
  };
}

function isValidLanIpv4(ip: string): boolean {
  const m = ip.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
  if (!m) return false;
  const parts = [Number(m[1]), Number(m[2]), Number(m[3]), Number(m[4])];
  if (parts.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) return false;
  const [a, b] = parts;
  if (a === 10 && b === 144) return false; // Exclude EasyTier virtual LAN range
  return a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168);
}

function sanitizeLanIps(raw: unknown, maxCount = 8): string[] {
  if (!Array.isArray(raw)) return [];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of raw) {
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
    return sanitizeLanIps(JSON.parse(raw));
  } catch {
    return [];
  }
}

function formatDevice(device: DeviceRow) {
  return {
    id: device.id,
    user_id: device.user_id,
    device_name: device.device_name,
    hostname: device.hostname,
    os: device.os,
    device_pubkey: device.device_pubkey,
    machine_id: device.machine_id ?? null,
    virtual_ip: device.virtual_ip,
    lan_ips: parseStoredLanIps(device.lan_ips),
    allow_remote: device.allow_remote === 1,
    prefer_virtual_display: device.prefer_virtual_display === 1,
    is_offline: device.is_offline === 1,
    sort_order: device.sort_order ?? 0,
    last_seen_at: device.last_seen_at,
    created_at: device.created_at,
  };
}

async function issueSession(
  env: Env,
  user: UserRow,
  deviceId: string | null = null,
  cfg: RuntimeConfig = DEFAULT_RUNTIME_CONFIG,
) {
  const now = Math.floor(Date.now() / 1000);
  const accessToken = await signJwt(user.id, user.email, env.JWT_SECRET, cfg.accessTokenTtlSeconds);
  const rawRefreshToken = `fdrt_${randomHex(32)}`;
  const refreshHash = await sha256Hex(rawRefreshToken);
  const refreshId = crypto.randomUUID();
  const expiresAt = now + cfg.refreshTokenTtlSeconds;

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
    expires_in: cfg.accessTokenTtlSeconds,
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

async function handleRegister(
  request: Request,
  env: Env,
  cfg: RuntimeConfig,
): Promise<Response> {
  if (!cfg.allowRegistration) {
    return errorJson("REGISTRATION_DISABLED", "当前已关闭新用户注册", 403);
  }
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

  const session = await issueSession(env, user, null, cfg);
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

async function handleSendEmailOtp(
  request: Request,
  env: Env,
  cfg: RuntimeConfig,
): Promise<Response> {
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

  // Leave a small 2s drift grace window so a client clicking immediately after its cooldown timer ends won't hit "Please wait 1s".
  const effectiveCooldown = Math.max(1, cfg.otpCooldownSeconds - 2);
  const elapsed = latest ? now - latest.created_at : effectiveCooldown;
  if (latest && elapsed < effectiveCooldown) {
    const retryAfter = effectiveCooldown - elapsed;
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
  const expiresAt = now + cfg.otpTtlSeconds;

  if (env.RESEND_API_KEY) {
    const from = cfg.mailFrom || env.MAIL_FROM || "SteedDesk <noreply@xiaojiu.men>";
    const mailRes = await fetch("https://api.resend.com/emails", {
      method: "POST",
      headers: {
        Authorization: `Bearer ${env.RESEND_API_KEY}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        from,
        to: [email],
        subject: `SteedDesk 登录验证码：${code}`,
        text: `你的 SteedDesk 登录验证码是：${code}，${Math.round(cfg.otpTtlSeconds / 60)} 分钟内有效。如非本人操作请忽略。`,
        html: `<div style="font-family:sans-serif;line-height:1.6;color:#111827">
  <h2 style="margin:0 0 12px">SteedDesk 登录验证码</h2>
  <p style="margin:0 0 16px">你正在登录 SteedDesk，请在客户端输入以下 6 位验证码（${Math.round(cfg.otpTtlSeconds / 60)} 分钟内有效）：</p>
  <div style="font-size:28px;font-weight:700;letter-spacing:6px;padding:12px 18px;background:#f3f4f6;border-radius:8px;display:inline-block">${code}</div>
  <p style="margin:16px 0 0;color:#6b7280;font-size:12px">如非本人操作，请忽略此邮件。</p>
</div>`,
      }),
    });
    if (!mailRes.ok) {
      const detail = await mailRes.text();
      console.error("Resend email delivery failed:", mailRes.status, detail);
      let reason = "Failed to send verification email";
      try {
        const parsed = JSON.parse(detail) as { message?: string };
        if (typeof parsed.message === "string" && parsed.message.trim()) {
          reason = `Failed to send verification email: ${parsed.message.trim()}`;
        }
      } catch {
        // ignore non-JSON body
      }
      return errorJson("MAIL_SEND_FAILED", reason, 502);
    }

    await env.DB.prepare("DELETE FROM email_otps WHERE email = ?").bind(email).run();
    await env.DB.prepare(
      `INSERT INTO email_otps (id, email, code_hash, attempts, expires_at, created_at)
       VALUES (?, ?, ?, 0, ?, ?)`,
    )
      .bind(otpId, email, codeHash, expiresAt, now)
      .run();

    return json({
      ok: true,
      expires_in: cfg.otpTtlSeconds,
      retry_after: cfg.otpCooldownSeconds,
    });
  }

  if ((env.ENVIRONMENT ?? "production") === "development") {
    await env.DB.prepare("DELETE FROM email_otps WHERE email = ?").bind(email).run();
    await env.DB.prepare(
      `INSERT INTO email_otps (id, email, code_hash, attempts, expires_at, created_at)
       VALUES (?, ?, ?, 0, ?, ?)`,
    )
      .bind(otpId, email, codeHash, expiresAt, now)
      .run();

    return json({
      ok: true,
      expires_in: cfg.otpTtlSeconds,
      retry_after: cfg.otpCooldownSeconds,
      dev_code: code,
    });
  }

  return errorJson("MAIL_NOT_CONFIGURED", "邮件服务尚未配置 RESEND_API_KEY", 503);
}

async function verifyAndConsumeEmailOtp(
  env: Env,
  cfg: RuntimeConfig,
  email: string,
  code: string,
): Promise<Response | null> {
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

  if (record.attempts >= cfg.otpMaxAttempts) {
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
  return null;
}

async function handleVerifyEmailOtp(
  request: Request,
  env: Env,
  cfg: RuntimeConfig,
): Promise<Response> {
  const body = await readJsonBody<{ email?: string; code?: string; device_id?: string }>(request);
  if (!body || typeof body.email !== "string" || typeof body.code !== "string") {
    return errorJson("INVALID_INPUT", "email and code are required", 400);
  }
  const email = body.email.trim().toLowerCase();
  const code = body.code.trim();
  const otpErr = await verifyAndConsumeEmailOtp(env, cfg, email, code);
  if (otpErr) return otpErr;

  let user = await env.DB.prepare("SELECT * FROM users WHERE email = ?")
    .bind(email)
    .first<UserRow>();
  if (!user) {
    if (!cfg.allowRegistration) {
      return errorJson("REGISTRATION_DISABLED", "当前已关闭新用户注册", 403);
    }
    // New OTP-created account has no user-chosen password yet; require fresh OTP before setting one.
    user = await createUserRecord(env, email, randomHex(32), false);
  }

  const session = await issueSession(
    env,
    user,
    typeof body.device_id === "string" ? body.device_id : null,
    cfg,
  );
  return json({
    ok: true,
    ...session,
    user: formatUser(user),
    mesh: formatMesh(user),
  });
}

async function handleSetPasswordWithOtp(
  request: Request,
  env: Env,
  auth: JwtPayload,
  cfg: RuntimeConfig,
): Promise<Response> {
  const body = await readJsonBody<{ code?: string; new_password?: string }>(request);
  if (!body || typeof body.code !== "string" || typeof body.new_password !== "string") {
    return errorJson("INVALID_INPUT", "code and new_password are required", 400);
  }
  const newPassword = body.new_password;
  if (newPassword.length < 8 || newPassword.length > 128) {
    return errorJson("INVALID_PASSWORD", "Password must be 8 to 128 characters", 400);
  }

  const user = await env.DB.prepare("SELECT * FROM users WHERE id = ?")
    .bind(auth.sub)
    .first<UserRow>();
  if (!user) {
    return errorJson("NOT_FOUND", "User not found", 404);
  }

  const otpErr = await verifyAndConsumeEmailOtp(env, cfg, user.email.toLowerCase(), body.code.trim());
  if (otpErr) return otpErr;

  const { hashHex, saltHex } = await hashPassword(newPassword);
  await env.DB.prepare(
    "UPDATE users SET password_hash = ?, password_salt = ?, has_password = 1 WHERE id = ?",
  )
    .bind(hashHex, saltHex, user.id)
    .run();

  return json({
    ok: true,
    user: formatUser({ ...user, password_hash: hashHex, password_salt: saltHex, has_password: 1 }),
  });
}

async function handleChangePassword(
  request: Request,
  env: Env,
  auth: JwtPayload,
): Promise<Response> {
  const body = await readJsonBody<{ old_password?: string; new_password?: string }>(request);
  if (!body || typeof body.old_password !== "string" || typeof body.new_password !== "string") {
    return errorJson("INVALID_INPUT", "old_password and new_password are required", 400);
  }
  const newPassword = body.new_password;
  if (newPassword.length < 8 || newPassword.length > 128) {
    return errorJson("INVALID_PASSWORD", "Password must be 8 to 128 characters", 400);
  }

  const user = await env.DB.prepare("SELECT * FROM users WHERE id = ?")
    .bind(auth.sub)
    .first<UserRow>();
  if (!user) {
    return errorJson("NOT_FOUND", "User not found", 404);
  }
  if (user.has_password === 0) {
    return errorJson("PASSWORD_NOT_SET", "当前账号尚未设置密码，请先通过邮箱验证码设置密码", 400);
  }

  const valid = await verifyPassword(body.old_password, user.password_hash, user.password_salt);
  if (!valid) {
    return errorJson("INVALID_OLD_PASSWORD", "旧密码不正确", 401);
  }

  const { hashHex, saltHex } = await hashPassword(newPassword);
  await env.DB.prepare(
    "UPDATE users SET password_hash = ?, password_salt = ?, has_password = 1 WHERE id = ?",
  )
    .bind(hashHex, saltHex, user.id)
    .run();

  return json({
    ok: true,
    user: formatUser({ ...user, password_hash: hashHex, password_salt: saltHex, has_password: 1 }),
  });
}

async function handleResetPasswordWithOtp(
  request: Request,
  env: Env,
  cfg: RuntimeConfig,
): Promise<Response> {
  const body = await readJsonBody<{ email?: string; code?: string; new_password?: string }>(request);
  if (
    !body ||
    typeof body.email !== "string" ||
    typeof body.code !== "string" ||
    typeof body.new_password !== "string"
  ) {
    return errorJson("INVALID_INPUT", "email, code and new_password are required", 400);
  }
  const email = body.email.trim().toLowerCase();
  const newPassword = body.new_password;
  if (newPassword.length < 8 || newPassword.length > 128) {
    return errorJson("INVALID_PASSWORD", "Password must be 8 to 128 characters", 400);
  }

  const otpErr = await verifyAndConsumeEmailOtp(env, cfg, email, body.code.trim());
  if (otpErr) return otpErr;

  const user = await env.DB.prepare("SELECT * FROM users WHERE email = ?")
    .bind(email)
    .first<UserRow>();
  if (!user) {
    return errorJson("USER_NOT_FOUND", "该邮箱尚未注册", 404);
  }

  const { hashHex, saltHex } = await hashPassword(newPassword);
  await env.DB.prepare(
    "UPDATE users SET password_hash = ?, password_salt = ?, has_password = 1 WHERE id = ?",
  )
    .bind(hashHex, saltHex, user.id)
    .run();

  return json({ ok: true });
}

async function handleLogin(request: Request, env: Env, cfg: RuntimeConfig): Promise<Response> {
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
    cfg,
  );
  return json({
    ok: true,
    ...session,
    user: formatUser(user),
    mesh: formatMesh(user),
  });
}

async function handleRefresh(request: Request, env: Env, cfg: RuntimeConfig): Promise<Response> {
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

  if (stored.device_id) {
    const devExists = await env.DB.prepare("SELECT id FROM devices WHERE id = ? AND user_id = ?")
      .bind(stored.device_id, stored.user_id)
      .first();
    if (!devExists) {
      await env.DB.prepare("DELETE FROM refresh_tokens WHERE id = ?").bind(stored.id).run();
      return errorJson("DEVICE_REVOKED", "该设备已被移除，请重新登录", 401);
    }
  }

  // Rotate refresh token
  await env.DB.prepare("DELETE FROM refresh_tokens WHERE id = ?").bind(stored.id).run();
  const session = await issueSession(env, user, stored.device_id, cfg);
  return json({
    ok: true,
    ...session,
    user: formatUser(user),
    mesh: formatMesh(user),
  });
}

async function handleLogout(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{ refresh_token?: string; device_id?: string }>(request);
  if (body && typeof body.refresh_token === "string" && body.refresh_token.trim()) {
    const tokenHash = await sha256Hex(body.refresh_token.trim());
    const stored = await env.DB.prepare(
      "SELECT id, user_id, device_id FROM refresh_tokens WHERE token_hash = ?",
    )
      .bind(tokenHash)
      .first<{ id: string; user_id: string; device_id: string | null }>();
    await env.DB.prepare("DELETE FROM refresh_tokens WHERE token_hash = ?").bind(tokenHash).run();
    const targetDevId =
      stored?.device_id || (typeof body.device_id === "string" && body.device_id.trim() ? body.device_id.trim() : null);
    if (stored && targetDevId) {
      await env.DB.prepare("UPDATE devices SET is_offline = 1 WHERE id = ? AND user_id = ?")
        .bind(targetDevId, stored.user_id)
        .run();
    }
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

async function listUserDevicesOrdered(env: Env, userId: string): Promise<DeviceRow[]> {
  const result = await env.DB.prepare(
    "SELECT * FROM devices WHERE user_id = ? ORDER BY sort_order ASC, created_at ASC, id ASC",
  )
    .bind(userId)
    .all<DeviceRow>();
  return result.results ?? [];
}

async function handleRegisterDevice(
  request: Request,
  env: Env,
  auth: JwtPayload,
  cfg: RuntimeConfig,
): Promise<Response> {
  const body = await readJsonBody<{
    id?: string;
    device_name?: string;
    hostname?: string;
    os?: string;
    device_pubkey?: string | null;
    machine_id?: string | null;
    virtual_ip?: string | null;
    lan_ips?: unknown;
    allow_remote?: boolean;
    prefer_virtual_display?: boolean;
    evict_device_id?: string | null;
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
  const machineId =
    typeof body.machine_id === "string" && body.machine_id.trim()
      ? body.machine_id.trim().slice(0, 128)
      : null;
  const virtualIp = typeof body.virtual_ip === "string" ? body.virtual_ip : null;
  const lanIpsProvided = body.lan_ips !== undefined;
  const lanIpsJson = lanIpsProvided ? JSON.stringify(sanitizeLanIps(body.lan_ips)) : null;
  const allowRemote = body.allow_remote === false ? 0 : 1;
  const preferVirtualDisplay = body.prefer_virtual_display === true ? 1 : 0;

  let existing = await env.DB.prepare("SELECT * FROM devices WHERE id = ?")
    .bind(requestedId)
    .first<DeviceRow>();

  if (existing && existing.user_id !== auth.sub) {
    return errorJson("FORBIDDEN", "Device ID belongs to another account", 403);
  }

  // Deduplicate same physical machine under the same account even when user changes device_name.
  if (!existing && machineId) {
    existing = await env.DB.prepare(
      "SELECT * FROM devices WHERE user_id = ? AND machine_id = ? ORDER BY last_seen_at DESC LIMIT 1",
    )
      .bind(auth.sub, machineId)
      .first<DeviceRow>();
  }

  const targetId = existing ? existing.id : requestedId;

  if (existing) {
    await env.DB.prepare(
      `UPDATE devices
       SET device_name = ?, hostname = ?, os = ?, device_pubkey = COALESCE(?, device_pubkey),
           machine_id = COALESCE(?, machine_id),
           virtual_ip = COALESCE(?, virtual_ip), lan_ips = COALESCE(?, lan_ips),
           allow_remote = ?, prefer_virtual_display = ?, is_offline = 0, last_seen_at = ?
       WHERE id = ? AND user_id = ?`,
    )
      .bind(
        deviceName,
        hostname,
        os,
        devicePubkey,
        machineId,
        virtualIp,
        lanIpsJson,
        allowRemote,
        preferVirtualDisplay,
        now,
        targetId,
        auth.sub,
      )
      .run();
  } else {
    const currentDevices = await listUserDevicesOrdered(env, auth.sub);
    const maxDevices = Math.max(1, cfg.maxDevicesPerUser);
    let nextSortOrder =
      currentDevices.reduce((maxVal, d, idx) => Math.max(maxVal, d.sort_order ?? 0, idx + 1), 0) + 1;

    if (currentDevices.length >= maxDevices) {
      const evictId =
        typeof body.evict_device_id === "string" && body.evict_device_id.trim()
          ? body.evict_device_id.trim()
          : "";
      const evictTarget = evictId ? currentDevices.find((d) => d.id === evictId) : undefined;
      if (!evictTarget) {
        return json(
          {
            ok: false,
            error: {
              code: "DEVICE_LIMIT_REACHED",
              message: `当前账号最多可绑定 ${maxDevices} 台电脑，请选择需要踢出的设备`,
              max_devices: maxDevices,
              devices: currentDevices.map(formatDevice),
            },
          },
          409,
        );
      }

      if ((evictTarget.sort_order ?? 0) > 0) {
        nextSortOrder = evictTarget.sort_order ?? nextSortOrder;
      }

      await env.DB.batch([
        env.DB.prepare("DELETE FROM refresh_tokens WHERE device_id = ? AND user_id = ?").bind(
          evictTarget.id,
          auth.sub,
        ),
        env.DB.prepare("DELETE FROM devices WHERE id = ? AND user_id = ?").bind(
          evictTarget.id,
          auth.sub,
        ),
      ]);

      if (env.UPDATE_HUB) {
        try {
          const hub = env.UPDATE_HUB.get(env.UPDATE_HUB.idFromName("global"));
          await hub.kickDevice(evictTarget.id, "evicted");
        } catch (err) {
          console.error("UpdateHub kickDevice (evicted) error:", err);
        }
      }
    }

    await env.DB.prepare(
      `INSERT INTO devices (id, user_id, device_name, hostname, os, device_pubkey, machine_id, virtual_ip, lan_ips, allow_remote, prefer_virtual_display, is_offline, sort_order, last_seen_at, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?)`,
    )
      .bind(
        targetId,
        auth.sub,
        deviceName,
        hostname,
        os,
        devicePubkey,
        machineId,
        virtualIp,
        lanIpsJson,
        allowRemote,
        preferVirtualDisplay,
        nextSortOrder,
        now,
        now,
      )
      .run();
  }

  // Clean up any older legacy duplicate rows for the same machine_id under this account
  if (machineId) {
    await env.DB.prepare("DELETE FROM devices WHERE user_id = ? AND machine_id = ? AND id != ?")
      .bind(auth.sub, machineId, targetId)
      .run();
  }

  const saved = await env.DB.prepare("SELECT * FROM devices WHERE id = ? AND user_id = ?")
    .bind(targetId, auth.sub)
    .first<DeviceRow>();

  return json({ ok: true, device: saved ? formatDevice(saved) : null }, existing ? 200 : 201);
}

async function handleListDevices(env: Env, auth: JwtPayload): Promise<Response> {
  const devices = await listUserDevicesOrdered(env, auth.sub);
  return json({
    ok: true,
    devices: devices.map(formatDevice),
  });
}

async function handleReorderDevices(
  request: Request,
  env: Env,
  auth: JwtPayload,
): Promise<Response> {
  const body = await readJsonBody<{ device_ids?: unknown }>(request);
  if (!body || !Array.isArray(body.device_ids)) {
    return errorJson("INVALID_INPUT", "device_ids array is required", 400);
  }

  const currentDevices = await listUserDevicesOrdered(env, auth.sub);
  const ownedIds = new Set(currentDevices.map((d) => d.id));
  const orderedIds: string[] = [];
  const seen = new Set<string>();

  for (const raw of body.device_ids) {
    if (typeof raw !== "string") continue;
    const id = raw.trim();
    if (!ownedIds.has(id) || seen.has(id)) continue;
    seen.add(id);
    orderedIds.push(id);
  }
  for (const dev of currentDevices) {
    if (!seen.has(dev.id)) {
      seen.add(dev.id);
      orderedIds.push(dev.id);
    }
  }

  if (orderedIds.length > 0) {
    await env.DB.batch(
      orderedIds.map((id, idx) =>
        env.DB.prepare("UPDATE devices SET sort_order = ? WHERE id = ? AND user_id = ?").bind(
          idx + 1,
          id,
          auth.sub,
        ),
      ),
    );
  }

  const updated = await listUserDevicesOrdered(env, auth.sub);
  return json({
    ok: true,
    devices: updated.map(formatDevice),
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
    lan_ips?: unknown;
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
  const lanIpsJson =
    body.lan_ips !== undefined ? JSON.stringify(sanitizeLanIps(body.lan_ips)) : existing.lan_ips;
  const devicePubkey =
    body.device_pubkey !== undefined ? body.device_pubkey : existing.device_pubkey;

  await env.DB.prepare(
    `UPDATE devices
     SET device_name = ?, allow_remote = ?, prefer_virtual_display = ?, virtual_ip = ?, lan_ips = ?, device_pubkey = ?
     WHERE id = ? AND user_id = ?`,
  )
    .bind(deviceName, allowRemote, preferVirtualDisplay, virtualIp, lanIpsJson, devicePubkey, deviceId, auth.sub)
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

  const body = (await readJsonBody<{ virtual_ip?: string | null; lan_ips?: unknown; os?: string; arch?: string }>(request)) ?? {};
  const now = Math.floor(Date.now() / 1000);
  const virtualIp = body.virtual_ip !== undefined ? body.virtual_ip : existing.virtual_ip;
  const lanIpsJson =
    body.lan_ips !== undefined ? JSON.stringify(sanitizeLanIps(body.lan_ips)) : existing.lan_ips;
  const os = typeof body.os === "string" && body.os.trim() ? body.os.trim().slice(0, 64) : existing.os;

  await env.DB.prepare(
    "UPDATE devices SET last_seen_at = ?, is_offline = 0, virtual_ip = ?, lan_ips = ?, os = ? WHERE id = ? AND user_id = ?",
  )
    .bind(now, virtualIp, lanIpsJson, os, deviceId, auth.sub)
    .run();

  const platform = os.trim().toLowerCase();
  // Legacy Windows clients only reported the OS. Other platforms must specify the architecture.
  const arch = (typeof body.arch === "string" && body.arch.trim().toLowerCase())
    || (platform === "windows" ? "x64" : null);
  const latestRelease = arch
    ? await queryLatestRelease(env, platform, arch, new URL(request.url).origin)
    : null;

  return json({
    ok: true,
    device_id: deviceId,
    last_seen_at: now,
    latest_release: latestRelease,
  });
}

async function handleDeviceOffline(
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
  await env.DB.prepare("UPDATE devices SET is_offline = 1 WHERE id = ? AND user_id = ?")
    .bind(deviceId, auth.sub)
    .run();
  return json({ ok: true, device_id: deviceId, is_offline: true });
}

function formatRelease(row: AppReleaseRow, origin: string): ReleasePayload {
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

const LATEST_RELEASE_CACHE_TTL_MS = 60_000;
const latestReleaseCache = new Map<string, { value: AppReleaseRow | null; expiresAt: number }>();

export function invalidateLatestReleaseCache(): void {
  latestReleaseCache.clear();
}

async function queryLatestRelease(
  env: Env,
  platform: string,
  arch: string,
  origin: string,
): Promise<ReleasePayload | null> {
  const key = `${platform}:${arch}`;
  const nowMs = Date.now();
  const cached = latestReleaseCache.get(key);
  if (cached && nowMs < cached.expiresAt) {
    return cached.value ? formatRelease(cached.value, origin) : null;
  }
  try {
    const row = await env.DB.prepare(
      `SELECT * FROM app_releases
       WHERE platform = ? AND arch = ?
       ORDER BY build DESC, published_at DESC
       LIMIT 1`,
    )
      .bind(platform, arch)
      .first<AppReleaseRow>();
    const val = row ?? null;
    latestReleaseCache.set(key, { value: val, expiresAt: nowMs + LATEST_RELEASE_CACHE_TTL_MS });
    return val ? formatRelease(val, origin) : null;
  } catch {
    return null;
  }
}

function decodeBase64Utf8(raw: string | null): string {
  if (!raw) return "";
  try {
    const bin = atob(raw);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) {
      bytes[i] = bin.charCodeAt(i);
    }
    return new TextDecoder().decode(bytes);
  } catch {
    return raw;
  }
}

async function verifyUpdateAdminToken(request: Request, env: Env): Promise<boolean> {
  const configured = env.UPDATE_ADMIN_TOKEN?.trim();
  if (!configured) return false;
  const provided = request.headers.get("X-Update-Admin-Token")?.trim();
  if (!provided) return false;
  const enc = new TextEncoder();
  const [a, b] = await Promise.all([
    crypto.subtle.digest("SHA-256", enc.encode(provided)),
    crypto.subtle.digest("SHA-256", enc.encode(configured)),
  ]);
  return constantTimeEqual(new Uint8Array(a), new Uint8Array(b));
}

async function handleGetLatestUpdate(request: Request, env: Env): Promise<Response> {
  const url = new URL(request.url);
  const platform = (url.searchParams.get("platform") || "windows").trim().toLowerCase();
  const arch = (url.searchParams.get("arch") || "x64").trim().toLowerCase();
  const release = await queryLatestRelease(env, platform, arch, url.origin);
  return json({ ok: true, release });
}

async function handleUpdatesWebSocket(request: Request, env: Env): Promise<Response> {
  if (!env.UPDATE_HUB) {
    return errorJson("UPDATE_HUB_UNAVAILABLE", "Real-time update hub is not configured", 503);
  }
  const hub = env.UPDATE_HUB.get(env.UPDATE_HUB.idFromName("global"));
  return hub.fetch(request);
}

async function handleDownloadRelease(env: Env, r2Key: string): Promise<Response> {
  if (!env.RELEASES_BUCKET) {
    return errorJson("STORAGE_UNAVAILABLE", "Releases bucket is not configured", 503);
  }
  if (!r2Key || r2Key.includes("..") || r2Key.startsWith("/")) {
    return errorJson("INVALID_KEY", "Invalid release asset key", 400);
  }
  const obj = await env.RELEASES_BUCKET.get(r2Key);
  if (!obj) {
    return errorJson("NOT_FOUND", "Release package not found", 404);
  }
  const headers = new Headers();
  obj.writeHttpMetadata(headers);
  headers.set("Content-Type", headers.get("Content-Type") || "application/octet-stream");
  headers.set("Content-Length", String(obj.size));
  headers.set("ETag", obj.httpEtag);
  headers.set("Cache-Control", "public, max-age=31536000, immutable");
  return new Response(obj.body, { status: 200, headers });
}

async function handleAdminPublishRelease(request: Request, env: Env): Promise<Response> {
  if (!(await verifyUpdateAdminToken(request, env))) {
    return errorJson("FORBIDDEN", "Invalid or missing X-Update-Admin-Token", 403);
  }
  if (!env.RELEASES_BUCKET) {
    return errorJson("STORAGE_UNAVAILABLE", "RELEASES_BUCKET is not bound", 503);
  }

  const version = (request.headers.get("X-Release-Version") || "").trim();
  const build = Number(request.headers.get("X-Release-Build") || "0");
  const platform = (request.headers.get("X-Release-Platform") || "windows").trim().toLowerCase();
  const arch = (request.headers.get("X-Release-Arch") || "x64").trim().toLowerCase();
  const kindRaw = (request.headers.get("X-Release-Kind") || "patch").trim().toLowerCase();
  const kind: "patch" | "installer" = kindRaw === "installer" ? "installer" : "patch";
  const sha256 = (request.headers.get("X-Release-Sha256") || "").trim().toLowerCase();
  const notes = decodeBase64Utf8(request.headers.get("X-Release-Notes-B64")).slice(0, 2000);
  const mandatory = request.headers.get("X-Release-Mandatory") !== "0" ? 1 : 0;

  if (!/^\d+\.\d+\.\d+([-.+][0-9A-Za-z.]+)?$/.test(version)) {
    return errorJson("INVALID_VERSION", "X-Release-Version must be valid semver (e.g. 0.2.1)", 400);
  }
  if (!Number.isInteger(build) || build <= 0) {
    return errorJson("INVALID_BUILD", "X-Release-Build must be a positive integer", 400);
  }
  if (!/^[a-f0-9]{64}$/.test(sha256)) {
    return errorJson("INVALID_SHA256", "X-Release-Sha256 must be a 64-char lowercase hex SHA-256", 400);
  }
  if (!request.body) {
    return errorJson("EMPTY_BODY", "Release binary body is required", 400);
  }

  const ext = kind === "installer" ? "exe" : "zip";
  const r2Key = `steeddesk-${platform}-${arch}-${version}-b${build}-${kind}.${ext}`;
  const putObj = await env.RELEASES_BUCKET.put(r2Key, request.body, {
    httpMetadata: {
      contentType: kind === "installer" ? "application/vnd.microsoft.portable-executable" : "application/zip",
    },
    customMetadata: {
      version,
      build: String(build),
      sha256,
      kind,
    },
  });

  if (!putObj) {
    return errorJson("UPLOAD_FAILED", "Failed to store release package in R2", 500);
  }

  const now = Math.floor(Date.now() / 1000);
  const sizeBytes = putObj.size;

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
    .bind(version, build, platform, arch, kind, r2Key, sha256, sizeBytes, notes, mandatory, now)
    .run();

  invalidateLatestReleaseCache();

  const origin = new URL(request.url).origin;
  const release: ReleasePayload = {
    version,
    build,
    platform,
    arch,
    kind,
    sha256,
    size_bytes: sizeBytes,
    notes,
    mandatory: mandatory === 1,
    published_at: now,
    download_url: `${origin}/api/updates/download/${encodeURIComponent(r2Key)}`,
  };

  let notifiedOnlineClients = 0;
  if (env.UPDATE_HUB) {
    try {
      const hub = env.UPDATE_HUB.get(env.UPDATE_HUB.idFromName("global"));
      notifiedOnlineClients = await hub.broadcastRelease(release);
    } catch (err) {
      console.error("UpdateHub broadcast error:", err);
    }
  }

  return json(
    {
      ok: true,
      release,
      notified_online_clients: notifiedOnlineClients,
    },
    201,
  );
}

async function handleAdminOnlineClients(request: Request, env: Env): Promise<Response> {
  if (!(await verifyUpdateAdminToken(request, env))) {
    return errorJson("FORBIDDEN", "Invalid or missing X-Update-Admin-Token", 403);
  }
  if (!env.UPDATE_HUB) {
    return json({ ok: true, online_clients: 0 });
  }
  const hub = env.UPDATE_HUB.get(env.UPDATE_HUB.idFromName("global"));
  const online = await hub.getOnlineCount();
  return json({ ok: true, online_clients: online });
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

  await env.DB.batch([
    env.DB.prepare("DELETE FROM refresh_tokens WHERE device_id = ? AND user_id = ?").bind(
      deviceId,
      auth.sub,
    ),
    env.DB.prepare("DELETE FROM devices WHERE id = ? AND user_id = ?").bind(deviceId, auth.sub),
  ]);

  let kicked = 0;
  if (env.UPDATE_HUB) {
    try {
      const hub = env.UPDATE_HUB.get(env.UPDATE_HUB.idFromName("global"));
      kicked = await hub.kickDevice(deviceId, "deleted");
    } catch (err) {
      console.error("UpdateHub kickDevice error:", err);
    }
  }

  return json({ ok: true, deleted_id: deviceId, kicked_clients: kicked });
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

async function listPublicNodes(env: Env) {
  const nodes = await env.DB.prepare(
    "SELECT * FROM public_nodes WHERE enabled = 1 ORDER BY priority ASC, id ASC",
  ).all<PublicNodeRow>();
  return (nodes.results ?? []).map((n) => ({
    uri: n.uri,
    region: n.region,
    priority: n.priority,
  }));
}

async function resolveOptionalUserId(request: Request, env: Env): Promise<string | null> {
  const token = extractBearerToken(request);
  if (!token) return null;
  const payload = await verifyJwt(token, env.JWT_SECRET);
  return payload ? payload.sub : null;
}

async function resolvePairingRole(
  row: TempPairingRow,
  sessionToken: string,
): Promise<"host" | "controller" | null> {
  const candidateHash = await sha256Hex(sessionToken);
  const candidateBytes = hexToBytes(candidateHash);
  if (constantTimeEqual(candidateBytes, hexToBytes(row.host_token_hash))) {
    return "host";
  }
  if (
    row.controller_token_hash &&
    constantTimeEqual(candidateBytes, hexToBytes(row.controller_token_hash))
  ) {
    return "controller";
  }
  return null;
}

async function handlePairingCreate(
  request: Request,
  env: Env,
  cfg: RuntimeConfig,
): Promise<Response> {
  if (!cfg.allowTempPairing) {
    return errorJson("PAIRING_DISABLED", "当前已暂停临时配对码功能", 403);
  }
  const body =
    (await readJsonBody<{
      host_name?: string;
      virtual_ip?: string | null;
      lan_ips?: unknown;
      prefer_virtual_display?: boolean;
    }>(request)) ?? {};

  const now = Math.floor(Date.now() / 1000);
  const expiresAt = now + cfg.pairingTtlSeconds;
  const hostName =
    typeof body.host_name === "string" && body.host_name.trim()
      ? body.host_name.trim().slice(0, 128)
      : "SteedDesk 被控端";
  const hostVirtualIp =
    typeof body.virtual_ip === "string" && body.virtual_ip.trim() ? body.virtual_ip.trim() : null;
  const hostLanIps = sanitizeLanIps(body.lan_ips, cfg.maxLanIpsPerDevice);
  const hostLanIpsJson = hostLanIps.length > 0 ? JSON.stringify(hostLanIps) : null;
  const preferVirtualDisplay = body.prefer_virtual_display === true ? 1 : 0;

  const createdByUserId = await resolveOptionalUserId(request, env);
  const hostToken = `fdph_${randomHex(24)}`;
  const hostTokenHash = await sha256Hex(hostToken);
  const meshNetworkName = `freedesk-tmp-${randomHex(6)}`;
  const meshNetworkSecret = randomHex(24);

  // Best-effort cleanup of stale pairings older than 1 hour
  await env.DB.prepare("DELETE FROM temp_pairings WHERE expires_at < ?")
    .bind(now - 3600)
    .run();

  let createdCode: string | null = null;
  for (let attempt = 0; attempt < 5; attempt++) {
    const candidate = generatePairingCode();
    try {
      await env.DB.prepare(
        `INSERT INTO temp_pairings (
           code, status, host_token_hash, controller_token_hash,
           host_name, host_virtual_ip, host_lan_ips, host_prefer_virtual_display,
           controller_name, controller_virtual_ip,
           mesh_network_name, mesh_network_secret, created_by_user_id,
           expires_at, paired_at, destroyed_at, created_at
         ) VALUES (?, 'waiting', ?, NULL, ?, ?, ?, ?, NULL, NULL, ?, ?, ?, ?, NULL, NULL, ?)`,
      )
        .bind(
          candidate,
          hostTokenHash,
          hostName,
          hostVirtualIp,
          hostLanIpsJson,
          preferVirtualDisplay,
          meshNetworkName,
          meshNetworkSecret,
          createdByUserId,
          expiresAt,
          now,
        )
        .run();
      createdCode = candidate;
      break;
    } catch {
      // Retry on rare 6-char primary key collision
    }
  }

  if (!createdCode) {
    return errorJson("PAIRING_CREATE_FAILED", "Failed to allocate unique pairing code", 500);
  }

  const publicNodes = await listPublicNodes(env);
  return json(
    {
      ok: true,
      code: createdCode,
      status: "waiting",
      host_token: hostToken,
      expires_in: cfg.pairingTtlSeconds,
      expires_at: expiresAt,
      mesh: {
        network_name: meshNetworkName,
        network_secret: meshNetworkSecret,
      },
      public_nodes: publicNodes,
    },
    201,
  );
}

async function handlePairingJoin(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{
    code?: string;
    controller_name?: string;
    virtual_ip?: string | null;
  }>(request);

  if (!body || typeof body.code !== "string") {
    return errorJson("INVALID_INPUT", "code is required", 400);
  }

  const code = normalizePairingCode(body.code);
  if (!PAIRING_CODE_REGEX.test(code)) {
    return errorJson("INVALID_PAIRING_CODE", "配对码格式无效（应为 6 位英文数字）", 400);
  }

  const now = Math.floor(Date.now() / 1000);
  const existing = await env.DB.prepare("SELECT * FROM temp_pairings WHERE code = ?")
    .bind(code)
    .first<TempPairingRow>();

  if (!existing || existing.status === "destroyed" || existing.expires_at <= now) {
    if (existing && existing.status !== "destroyed" && existing.expires_at <= now) {
      await env.DB.prepare(
        "UPDATE temp_pairings SET status = 'destroyed', mesh_network_secret = '', host_lan_ips = NULL, destroyed_at = ? WHERE code = ?",
      )
        .bind(now, code)
        .run();
    }
    return errorJson("PAIRING_NOT_FOUND", "配对码不存在、已过期或已销毁", 404);
  }

  if (existing.status !== "waiting") {
    return errorJson("PAIRING_ALREADY_USED", "该单次配对码已被使用", 409);
  }

  const controllerName =
    typeof body.controller_name === "string" && body.controller_name.trim()
      ? body.controller_name.trim().slice(0, 128)
      : "控制端设备";
  const controllerVirtualIp =
    typeof body.virtual_ip === "string" && body.virtual_ip.trim() ? body.virtual_ip.trim() : null;
  const controllerToken = `fdpc_${randomHex(24)}`;
  const controllerTokenHash = await sha256Hex(controllerToken);

  const updateRes = await env.DB.prepare(
    `UPDATE temp_pairings
     SET status = 'paired',
         controller_token_hash = ?,
         controller_name = ?,
         controller_virtual_ip = ?,
         paired_at = ?
     WHERE code = ? AND status = 'waiting' AND expires_at > ?`,
  )
    .bind(controllerTokenHash, controllerName, controllerVirtualIp, now, code, now)
    .run();

  if (!updateRes.meta || updateRes.meta.changes !== 1) {
    return errorJson("PAIRING_ALREADY_USED", "该单次配对码已被其他设备抢先使用", 409);
  }

  const publicNodes = await listPublicNodes(env);
  return json({
    ok: true,
    code,
    status: "paired",
    controller_token: controllerToken,
    expires_at: existing.expires_at,
    host: {
      host_name: existing.host_name,
      host_virtual_ip: existing.host_virtual_ip,
      host_lan_ips: parseStoredLanIps(existing.host_lan_ips),
      prefer_virtual_display: existing.host_prefer_virtual_display === 1,
    },
    mesh: {
      network_name: existing.mesh_network_name,
      network_secret: existing.mesh_network_secret,
    },
    public_nodes: publicNodes,
  });
}

async function handlePairingStatus(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{
    code?: string;
    session_token?: string;
    virtual_ip?: string | null;
    lan_ips?: unknown;
  }>(request);

  if (!body || typeof body.code !== "string" || typeof body.session_token !== "string") {
    return errorJson("INVALID_INPUT", "code and session_token are required", 400);
  }

  const code = normalizePairingCode(body.code);
  const row = await env.DB.prepare("SELECT * FROM temp_pairings WHERE code = ?")
    .bind(code)
    .first<TempPairingRow>();

  if (!row) {
    return errorJson("PAIRING_NOT_FOUND", "配对会话不存在", 404);
  }

  const role = await resolvePairingRole(row, body.session_token.trim());
  if (!role) {
    return errorJson("FORBIDDEN", "无效的配对会话凭证", 403);
  }

  const now = Math.floor(Date.now() / 1000);
  let status = row.status;
  let destroyedAt = row.destroyed_at;
  if (status !== "destroyed" && row.expires_at <= now) {
    status = "destroyed";
    destroyedAt = now;
    row.host_lan_ips = null;
    await env.DB.prepare(
      "UPDATE temp_pairings SET status = 'destroyed', mesh_network_secret = '', host_lan_ips = NULL, destroyed_at = ? WHERE code = ?",
    )
      .bind(now, code)
      .run();
  } else if (status !== "destroyed") {
    if (typeof body.virtual_ip === "string" && body.virtual_ip.trim()) {
      const vip = body.virtual_ip.trim();
      if (role === "host" && vip !== row.host_virtual_ip) {
        await env.DB.prepare("UPDATE temp_pairings SET host_virtual_ip = ? WHERE code = ?")
          .bind(vip, code)
          .run();
        row.host_virtual_ip = vip;
      } else if (role === "controller" && vip !== row.controller_virtual_ip) {
        await env.DB.prepare("UPDATE temp_pairings SET controller_virtual_ip = ? WHERE code = ?")
          .bind(vip, code)
          .run();
        row.controller_virtual_ip = vip;
      }
    }
    if (role === "host" && body.lan_ips !== undefined) {
      const sanitized = sanitizeLanIps(body.lan_ips);
      const nextJson = sanitized.length > 0 ? JSON.stringify(sanitized) : null;
      if (nextJson !== row.host_lan_ips) {
        await env.DB.prepare("UPDATE temp_pairings SET host_lan_ips = ? WHERE code = ?")
          .bind(nextJson, code)
          .run();
        row.host_lan_ips = nextJson;
      }
    }
  }

  return json({
    ok: true,
    code: row.code,
    role,
    status,
    host_name: row.host_name,
    host_virtual_ip: row.host_virtual_ip,
    host_lan_ips: status === "destroyed" ? [] : parseStoredLanIps(row.host_lan_ips),
    host_prefer_virtual_display: row.host_prefer_virtual_display === 1,
    controller_name: row.controller_name,
    controller_virtual_ip: row.controller_virtual_ip,
    expires_at: row.expires_at,
    paired_at: row.paired_at,
    destroyed_at: destroyedAt,
  });
}

async function handlePairingDestroy(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody<{ code?: string; session_token?: string }>(request);
  if (!body || typeof body.code !== "string" || typeof body.session_token !== "string") {
    return errorJson("INVALID_INPUT", "code and session_token are required", 400);
  }

  const code = normalizePairingCode(body.code);
  const row = await env.DB.prepare("SELECT * FROM temp_pairings WHERE code = ?")
    .bind(code)
    .first<TempPairingRow>();

  if (!row) {
    return errorJson("PAIRING_NOT_FOUND", "配对会话不存在", 404);
  }

  const role = await resolvePairingRole(row, body.session_token.trim());
  if (!role) {
    return errorJson("FORBIDDEN", "无效的配对会话凭证", 403);
  }

  const now = Math.floor(Date.now() / 1000);
  const destroyedAt = row.destroyed_at ?? now;
  await env.DB.prepare(
    "UPDATE temp_pairings SET status = 'destroyed', mesh_network_secret = '', host_lan_ips = NULL, destroyed_at = COALESCE(destroyed_at, ?) WHERE code = ?",
  )
    .bind(now, code)
    .run();

  return json({
    ok: true,
    code,
    status: "destroyed",
    destroyed_at: destroyedAt,
  });
}

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    if (request.method === "OPTIONS") {
      return corsPreflight();
    }

    if (!env.JWT_SECRET) {
      return errorJson("SERVER_MISCONFIGURED", "JWT_SECRET is not configured", 500);
    }

    const startMs = Date.now();
    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();
    const meta = extractRequestMeta(request);
    let actor: string | null = null;

    const finalize = (response: Response): Response => {
      if (response.status !== 101) {
        const contentLen = Number.parseInt(response.headers.get("Content-Length") || "0", 10) || 0;
        ctx.waitUntil(
          recordRequestTelemetry(env, {
            method,
            path,
            status: response.status,
            latencyMs: Date.now() - startMs,
            bytesOut: contentLen,
            ip: meta.ip,
            country: meta.country,
            colo: meta.colo,
            userAgent: meta.userAgent,
            actor,
          }),
        );
      }
      return response;
    };

    try {
      if (method === "GET" && path === "/api/health") {
        const cfg = await loadRuntimeConfig(env);
        return finalize(
          json({
            ok: true,
            service: "freedesk-api",
            environment: env.ENVIRONMENT ?? "production",
            maintenance_mode: cfg.maintenanceMode,
            announcement: cfg.announcement || undefined,
          }),
        );
      }

      // Admin Dashboard Management APIs (never blocked by maintenance mode)
      const adminHandled = await handleAdminRoutes(request, env, path, method);
      if (adminHandled) {
        actor = adminHandled.actor ?? null;
        return finalize(adminHandled.response);
      }

      // Auto-update admin machine-to-machine endpoints
      if (method === "POST" && path === "/api/admin/releases/publish") {
        actor = "token:update-admin";
        return finalize(await handleAdminPublishRelease(request, env));
      }
      if (method === "GET" && path === "/api/admin/releases/online") {
        actor = "token:update-admin";
        return finalize(await handleAdminOnlineClients(request, env));
      }

      const cfg = await loadRuntimeConfig(env);
      if (cfg.maintenanceMode) {
        return finalize(errorJson("MAINTENANCE_MODE", cfg.maintenanceMessage, 503));
      }

      // Auto-update distribution & real-time push endpoints
      if (method === "GET" && path === "/api/updates/latest") {
        return finalize(await handleGetLatestUpdate(request, env));
      }
      if (method === "GET" && path === "/api/updates/ws") {
        return await handleUpdatesWebSocket(request, env);
      }
      const downloadMatch = path.match(/^\/api\/updates\/download\/(.+)$/);
      if (method === "GET" && downloadMatch) {
        return finalize(await handleDownloadRelease(env, decodeURIComponent(downloadMatch[1])));
      }

      if (method === "POST" && path === "/api/auth/register") {
        return finalize(await handleRegister(request, env, cfg));
      }
      if (method === "POST" && path === "/api/auth/login") {
        return finalize(await handleLogin(request, env, cfg));
      }
      if (method === "POST" && path === "/api/auth/otp/send") {
        return finalize(await handleSendEmailOtp(request, env, cfg));
      }
      if (method === "POST" && path === "/api/auth/otp/verify") {
        return finalize(await handleVerifyEmailOtp(request, env, cfg));
      }
      if (method === "POST" && path === "/api/auth/refresh") {
        return finalize(await handleRefresh(request, env, cfg));
      }
      if (method === "POST" && path === "/api/auth/logout") {
        return finalize(await handleLogout(request, env));
      }
      if (method === "POST" && path === "/api/auth/password/reset") {
        return finalize(await handleResetPasswordWithOtp(request, env, cfg));
      }

      // Single-use pairing endpoints (available both without login and while logged in)
      if (method === "POST" && path === "/api/pairing/create") {
        return finalize(await handlePairingCreate(request, env, cfg));
      }
      if (method === "POST" && path === "/api/pairing/join") {
        return finalize(await handlePairingJoin(request, env));
      }
      if (method === "POST" && path === "/api/pairing/status") {
        return finalize(await handlePairingStatus(request, env));
      }
      if (method === "POST" && path === "/api/pairing/destroy") {
        return finalize(await handlePairingDestroy(request, env));
      }

      // Authenticated routes below
      const auth = await requireAuth(request, env);
      if (auth instanceof Response) return finalize(auth);
      actor = `user:${auth.email}`;

      if (method === "GET" && path === "/api/me") {
        return finalize(await handleMe(env, auth));
      }
      if (method === "POST" && path === "/api/auth/password/set") {
        return finalize(await handleSetPasswordWithOtp(request, env, auth, cfg));
      }
      if (method === "POST" && path === "/api/auth/password/change") {
        return finalize(await handleChangePassword(request, env, auth));
      }
      if (method === "POST" && path === "/api/devices/register") {
        return finalize(await handleRegisterDevice(request, env, auth, cfg));
      }
      if (method === "PUT" && path === "/api/devices/reorder") {
        return finalize(await handleReorderDevices(request, env, auth));
      }
      if (method === "GET" && path === "/api/devices") {
        return finalize(await handleListDevices(env, auth));
      }
      if (method === "GET" && path === "/api/network/bootstrap") {
        return finalize(await handleNetworkBootstrap(env, auth));
      }

      const heartbeatMatch = path.match(/^\/api\/devices\/([^/]+)\/heartbeat$/);
      if (method === "POST" && heartbeatMatch) {
        return finalize(
          await handleDeviceHeartbeat(request, env, auth, decodeURIComponent(heartbeatMatch[1])),
        );
      }

      const offlineMatch = path.match(/^\/api\/devices\/([^/]+)\/offline$/);
      if (method === "POST" && offlineMatch) {
        return finalize(
          await handleDeviceOffline(env, auth, decodeURIComponent(offlineMatch[1])),
        );
      }

      const deviceMatch = path.match(/^\/api\/devices\/([^/]+)$/);
      if (deviceMatch) {
        const deviceId = decodeURIComponent(deviceMatch[1]);
        if (method === "PATCH") {
          return finalize(await handlePatchDevice(request, env, auth, deviceId));
        }
        if (method === "DELETE") {
          return finalize(await handleDeleteDevice(env, auth, deviceId));
        }
      }

      return finalize(errorJson("NOT_FOUND", `Route not found: ${method} ${path}`, 404));
    } catch (err) {
      console.error("Unhandled worker error:", err);
      return finalize(errorJson("INTERNAL_ERROR", "Internal server error", 500));
    }
  },
};
