-- Device hardware identity, explicit offline state, and OTP-account password tracking
ALTER TABLE users ADD COLUMN has_password INTEGER NOT NULL DEFAULT 1;
ALTER TABLE devices ADD COLUMN machine_id TEXT;
ALTER TABLE devices ADD COLUMN is_offline INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_devices_user_machine
  ON devices(user_id, machine_id);
