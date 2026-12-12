use crate::error::Result;
use rusqlite::Connection;
use rusqlite_migration::{Migrations, M};

const MIGRATION_SQLS: &[&str] = &[
    include_str!("migrations/001_initial_schema.sql"),
    include_str!("migrations/002_playback_and_auth.sql"),
    include_str!("migrations/003_widget_query_indexes.sql"),
    include_str!("migrations/004_subtitles.sql"),
    include_str!("migrations/005_private_libraries.sql"),
    include_str!("migrations/006_multiple_library_paths.sql"),
    include_str!("migrations/007_plugins.sql"),
    include_str!("migrations/008_settings.sql"),
    include_str!("migrations/009_playlists.sql"),
    include_str!("migrations/010_managed_plugins.sql"),
    include_str!("migrations/011_search_fts.sql"),
    include_str!("migrations/012_metadata_overrides.sql"),
    include_str!("migrations/013_audio_tracks.sql"),
    include_str!("migrations/014_filter_ast_indexes.sql"),
    include_str!("migrations/015_user_favorites.sql"),
    include_str!("migrations/016_scoped_layouts.sql"),
    include_str!("migrations/017_playback_errors.sql"),
    include_str!("migrations/018_user_lifecycle.sql"),
    include_str!("migrations/019_user_library_access.sql"),
];

pub const LATEST_SCHEMA_VERSION: u32 = MIGRATION_SQLS.len() as u32;

pub fn latest_schema_version() -> u32 {
    LATEST_SCHEMA_VERSION
}

pub fn migrations() -> Migrations<'static> {
    Migrations::new(MIGRATION_SQLS.iter().copied().map(M::up).collect())
}

pub fn run_migrations(conn: &mut Connection) -> Result<()> {
    migrations().to_latest(conn)?;
    Ok(())
}
