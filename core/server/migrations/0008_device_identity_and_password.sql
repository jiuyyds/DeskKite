-- Device hardware identity, explicit offline state, and OTP-account password tracking
ALTER TABLE users ADD COLUMN has_password INTEGER NOT NULL DEFAULT 1;
ALTER TABLE devices ADD COLUMN machine_id TEXT;
ALTER TABLE devices ADD COLUMN is_offline INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_devices_user_machine
  ON devices(user_id, machine_id);

-- Composite indexes to minimize D1 rows_read on hot queries
CREATE INDEX IF NOT EXISTS idx_devices_user_last_seen
  ON devices(user_id, last_seen_at DESC);
CREATE INDEX IF NOT EXISTS idx_app_releases_target_build
  ON app_releases(platform, arch, build DESC, published_at DESC);
CREATE INDEX IF NOT EXISTS idx_refresh_tokens_device
  ON refresh_tokens(device_id);
