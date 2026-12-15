-- Single-use 6-character alphanumeric pairing codes for guest & logged-in temporary remote control

CREATE TABLE IF NOT EXISTS temp_pairings (
  code TEXT PRIMARY KEY,
  status TEXT NOT NULL,
  host_token_hash TEXT NOT NULL,
  controller_token_hash TEXT,
  host_name TEXT NOT NULL,
  host_virtual_ip TEXT,
  host_prefer_virtual_display INTEGER NOT NULL DEFAULT 0,
  controller_name TEXT,
  controller_virtual_ip TEXT,
  mesh_network_name TEXT NOT NULL,
  mesh_network_secret TEXT NOT NULL,
  created_by_user_id TEXT,
  expires_at INTEGER NOT NULL,
  paired_at INTEGER,
  destroyed_at INTEGER,
  created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_temp_pairings_expires
  ON temp_pairings(expires_at);
