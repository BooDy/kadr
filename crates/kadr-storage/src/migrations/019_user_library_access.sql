ALTER TABLE users ADD COLUMN library_access_mode TEXT NOT NULL DEFAULT 'all'
    CHECK (library_access_mode IN ('all', 'selected'));

CREATE TABLE IF NOT EXISTS user_library_access (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    library_id TEXT NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, library_id)
);

CREATE INDEX IF NOT EXISTS idx_user_library_access_library
    ON user_library_access(library_id);
