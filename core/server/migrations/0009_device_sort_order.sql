-- Fixed device ordering (1..6) and per-account max bound devices setting
ALTER TABLE devices ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_devices_user_sort
  ON devices(user_id, sort_order ASC, created_at ASC);

INSERT OR IGNORE INTO system_settings (
  key, value, value_type, category, label, description, is_secret, updated_at
) VALUES (
  'max_devices_per_user',
  '6',
  'number',
  'device',
  '单账号最大绑定设备数',
  '单个用户账号最多可绑定的电脑数量（默认 6 台，超限时登录需选择踢出旧设备）',
  0,
  strftime('%s', 'now')
);
