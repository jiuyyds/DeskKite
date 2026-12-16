-- SteedDesk Cloud Admin, Runtime System Settings, Traffic Metrics & Request Audit Logs

CREATE TABLE IF NOT EXISTS admin_users (
  id TEXT PRIMARY KEY,
  username TEXT UNIQUE NOT NULL,
  display_name TEXT NOT NULL,
  email TEXT,
  role TEXT NOT NULL DEFAULT 'super_admin',
  password_hash TEXT NOT NULL,
  password_salt TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  last_login_at INTEGER,
  last_login_ip TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS system_settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL,
  value_type TEXT NOT NULL DEFAULT 'string',
  category TEXT NOT NULL DEFAULT 'general',
  label TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  is_secret INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);

INSERT OR IGNORE INTO system_settings (key, value, value_type, category, label, description, is_secret, updated_at) VALUES
  ('access_token_ttl_seconds', '3600', 'number', 'auth', 'Access Token 有效期 (秒)', '客户端 JWT 访问令牌的有效时长，默认 3600 秒 (1 小时)', 0, 1797136800),
  ('refresh_token_ttl_seconds', '2592000', 'number', 'auth', 'Refresh Token 有效期 (秒)', '刷新令牌的有效时长，默认 2592000 秒 (30 天)', 0, 1797136800),
  ('otp_ttl_seconds', '600', 'number', 'auth', '邮箱验证码有效期 (秒)', '6 位邮箱登录验证码的有效期，默认 600 秒 (10 分钟)', 0, 1797136800),
  ('otp_cooldown_seconds', '60', 'number', 'auth', '验证码发送冷却时间 (秒)', '同一邮箱两次发送验证码的最小间隔，默认 60 秒', 0, 1797136800),
  ('otp_max_attempts', '5', 'number', 'auth', '验证码最大错误次数', '单个验证码允许输错的最大次数，超限后立即作废', 0, 1797136800),
  ('pairing_ttl_seconds', '900', 'number', 'pairing', '临时配对码有效期 (秒)', '6 位一次性临时配对码的默认过期时长，默认 900 秒 (15 分钟)', 0, 1797136800),
  ('device_online_threshold_seconds', '180', 'number', 'device', '设备在线判定阈值 (秒)', '距上次心跳不超过该秒数则判定设备为在线状态，默认 180 秒', 0, 1797136800),
  ('max_lan_ips_per_device', '8', 'number', 'device', '单设备最大 LAN IP 数', '设备上报与保存的私网局域网 IP 候选数量上限', 0, 1797136800),
  ('allow_registration', 'true', 'boolean', 'security', '允许新用户注册', '关闭后将拒绝 /api/auth/register 与新邮箱 OTP 自动注册', 0, 1797136800),
  ('allow_temp_pairing', 'true', 'boolean', 'security', '允许创建临时配对码', '关闭后将拒绝新的 6 位免登录临时配对请求', 0, 1797136800),
  ('maintenance_mode', 'false', 'boolean', 'security', '维护模式开关', '开启后非健康检查与后台接口将返回 503 维护提示', 0, 1797136800),
  ('maintenance_message', '云端控制面正在维护，请稍后再试', 'string', 'security', '维护模式提示语', '开启维护模式时返回给客户端的提示文本', 0, 1797136800),
  ('mail_from', 'SteedDesk <noreply@xiaojiu.men>', 'string', 'mail', '发件人地址 (MAIL_FROM)', '发送邮箱 OTP 验证码时使用的发件人名称与邮箱', 0, 1797136800),
  ('announcement', '', 'string', 'general', '系统公告', '可选的全局运维公告或备注信息', 0, 1797136800),
  ('audit_log_retention_days', '14', 'number', 'telemetry', '请求日志保留天数', '超过该天数的 api_request_logs 将自动清理', 0, 1797136800),
  ('traffic_retention_days', '90', 'number', 'telemetry', '小时流量统计保留天数', '超过该天数的 api_traffic_hourly 聚合记录将自动清理', 0, 1797136800);

CREATE TABLE IF NOT EXISTS api_traffic_hourly (
  bucket_hour INTEGER NOT NULL,
  route_group TEXT NOT NULL,
  requests INTEGER NOT NULL DEFAULT 0,
  errors_4xx INTEGER NOT NULL DEFAULT 0,
  errors_5xx INTEGER NOT NULL DEFAULT 0,
  bytes_out INTEGER NOT NULL DEFAULT 0,
  total_latency_ms INTEGER NOT NULL DEFAULT 0,
  max_latency_ms INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (bucket_hour, route_group)
);

CREATE INDEX IF NOT EXISTS idx_api_traffic_hourly_bucket
  ON api_traffic_hourly(bucket_hour DESC);

CREATE TABLE IF NOT EXISTS api_request_logs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  method TEXT NOT NULL,
  path TEXT NOT NULL,
  route_group TEXT NOT NULL,
  status INTEGER NOT NULL,
  latency_ms INTEGER NOT NULL,
  bytes_out INTEGER NOT NULL DEFAULT 0,
  ip TEXT,
  country TEXT,
  colo TEXT,
  user_agent TEXT,
  actor TEXT,
  detail TEXT
);

CREATE INDEX IF NOT EXISTS idx_api_request_logs_ts
  ON api_request_logs(ts DESC);

CREATE INDEX IF NOT EXISTS idx_api_request_logs_group_ts
  ON api_request_logs(route_group, ts DESC);
