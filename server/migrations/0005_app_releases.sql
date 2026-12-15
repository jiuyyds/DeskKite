-- DeskKite Auto-Update Release Manifests (D1 / SQLite)

CREATE TABLE IF NOT EXISTS app_releases (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  version TEXT NOT NULL,
  build INTEGER NOT NULL,
  platform TEXT NOT NULL DEFAULT 'windows',
  arch TEXT NOT NULL DEFAULT 'x64',
  kind TEXT NOT NULL DEFAULT 'patch',
  r2_key TEXT NOT NULL,
  sha256 TEXT NOT NULL,
  size_bytes INTEGER NOT NULL,
  notes TEXT NOT NULL DEFAULT '',
  mandatory INTEGER NOT NULL DEFAULT 1,
  published_at INTEGER NOT NULL,
  UNIQUE(platform, arch, version, build)
);

CREATE INDEX IF NOT EXISTS idx_app_releases_latest
  ON app_releases(platform, arch, build DESC, published_at DESC);
