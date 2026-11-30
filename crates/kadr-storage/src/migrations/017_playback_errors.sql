CREATE TABLE IF NOT EXISTS playback_errors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at INTEGER NOT NULL,
    severity TEXT NOT NULL CHECK (severity IN ('error', 'warning')),
    source TEXT NOT NULL CHECK (source IN ('client', 'server')),
    client_name TEXT,
    driver TEXT,
    user_id TEXT,
    username TEXT,
    media_item_id INTEGER,
    media_title TEXT,
    session_id TEXT,
    hls_session_id TEXT,
    stage TEXT NOT NULL CHECK (stage IN ('start', 'seek', 'midstream')),
    delivery_mode TEXT NOT NULL CHECK (delivery_mode IN ('direct', 'hls')),
    position_seconds INTEGER,
    target_seconds INTEGER,
    error_code TEXT NOT NULL,
    message TEXT NOT NULL,
    details TEXT
);

CREATE INDEX IF NOT EXISTS idx_playback_errors_id_desc
    ON playback_errors (id DESC);
CREATE INDEX IF NOT EXISTS idx_playback_errors_severity_id_desc
    ON playback_errors (severity, id DESC);
