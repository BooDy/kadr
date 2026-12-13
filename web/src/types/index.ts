// User & Authentication Types
import type { FilterNode } from './filterAst';

export type UserRole = 'admin' | 'standard';
export type LibraryAccessMode = 'all' | 'selected';

export interface User {
  id: string;
  username: string;
  role: UserRole;
  has_pin?: boolean;
  avatar_color?: string;
  library_access_mode?: LibraryAccessMode;
  allowed_library_ids?: string[];
  created_at?: number;
}

export interface AuthResponse {
  token: string;
  user_id: string;
  username: string;
  role: UserRole;
  user?: User;
}

export interface CreateUserPayload {
  username: string;
  role: UserRole;
  pin?: string;
  avatar_color?: string;
  library_access_mode?: LibraryAccessMode;
  allowed_library_ids?: string[];
}

export interface UpdateSelfProfilePayload {
  username?: string;
  avatar_color?: string | null;
  current_pin?: string;
  new_pin?: string;
  clear_pin?: boolean;
}

export interface UpdateSelfProfileResponse {
  profile: User;
  token: string;
  user: User;
}

export interface AdminUpdateUserPayload {
  username?: string;
  role?: UserRole;
  avatar_color?: string | null;
  pin?: string;
  clear_pin?: boolean;
  library_access_mode?: LibraryAccessMode;
  allowed_library_ids?: string[];
}

export interface AdminUpdateUserResponse {
  profile: User;
  token?: string;
  user?: User;
}

// Media Types
export type MediaType =
  | 'movie'
  | 'show'
  | 'anime'
  | 'music'
  | 'home_videos'
  | 'audiobook'
  | 'unknown';

// Layout & AST Types
export type TargetDevice = 'all' | 'tv' | 'web' | 'mobile';

export interface TimeWindow {
  start: string;
  end: string;
}

export interface ResolvedLayoutScope {
  user_id?: string;
  target_device: TargetDevice;
  is_exact_override: boolean;
}

export interface ScreenRequestOptions {
  targetDevice?: TargetDevice;
  localTime?: string;
  scopeUserId?: string;
}

export interface ScreenScopeOptions {
  scopeUserId?: string;
  targetDevice?: TargetDevice;
}

export interface ScreenSummary {
  id: string;
  title: string;
}

export interface CreateScreenPayload {
  id: string;
  title: string;
  description?: string;
}


export interface CardViewModel {
  id: number;
  title: string;
  subtitle?: string;
  poster_url?: string;
  poster_is_placeholder?: boolean;
  backdrop_url?: string;
  media_type: string;
  playback_progress?: number;
  rating?: number;
  release_year?: number;
  badge?: string;
  season?: number;
  episode?: number;
  duration_seconds?: number;
  is_favorite?: boolean;
}

export type QueryMacro =
  | 'continue_watching'
  | 'recently_added'
  | 'top_rated'
  | 'favorites'
  | 'custom_query'
  | { library_items: { library_id: string } }
  | { genre_shelf: { genre: string } }
  | { spotlight_item: { item_id?: number } }
  | { item_details: { item_id: number } }
  | { playlist_items: { playlist_id: string } };

export interface WidgetFilterConfig {
  exclude_private?: boolean;
  exclude_library_ids?: string[];
  exclude_genres?: string[];
  max_age_days?: number;
  all_libraries?: boolean;
  library_id?: string;
  rule_tree?: FilterNode;
}

export interface WidgetQueryBinding {
  macro_type: QueryMacro | string | Record<string, unknown>;
  limit: number;
  sort?: string;
  filters?: WidgetFilterConfig;
}

export type WidgetNode =
  | {
      type: 'hero_banner';
      display_type?: string;
      id: string;
      binding: WidgetQueryBinding;
      time_window?: TimeWindow;
      data?: CardViewModel;
    }
  | {
      type: 'carousel';
      display_type?: string;
      id: string;
      title: string;
      binding: WidgetQueryBinding;
      time_window?: TimeWindow;
      items?: CardViewModel[];
      next_cursor?: string;
    }
  | {
      type: 'grid';
      display_type?: string;
      id: string;
      title: string;
      binding: WidgetQueryBinding;
      columns: number;
      time_window?: TimeWindow;
      items?: CardViewModel[];
      next_cursor?: string;
      total_count?: number;
    }
  | {
      type: 'dense_list';
      display_type?: string;
      id: string;
      title: string;
      binding: WidgetQueryBinding;
      time_window?: TimeWindow;
      items?: CardViewModel[];
      next_cursor?: string;
      total_count?: number;
    }
  | {
      type: 'item_details';
      display_type?: string;
      id: string;
      item_id: number;
      details?: ItemDetailsPayload;
    };

export interface AudioStreamInfo {
  audio_index: number;
  stream_index: number;
  codec: string;
  channels?: number;
  language: string;
  title?: string;
  is_default: boolean;
  is_commentary: boolean;
}

export interface TechnicalInfo {
  duration_seconds: number;
  resolution?: string;
  video_codec?: string;
  audio_codec?: string;
  audio_channels?: number;
  container?: string;
  audio_tracks?: AudioStreamInfo[];
}

export interface ItemDetailsPayload {
  card: CardViewModel;
  original_title?: string;
  overview?: string;
  genres: string[];
  director?: string;
  writers?: string[];
  actors?: string[];
  tags?: string[];
  studio?: string;
  country?: string;
  language?: string;
  series_title?: string;
  tmdb_id?: number;
  locked_fields?: string[];
  duration_seconds?: number;
  technical?: TechnicalInfo;
  stream_url: string;
  resume_position_seconds?: number;
  episodes?: CardViewModel[];
  library_id?: string;
  folder_path?: string;
}

export interface UpdateItemMetadataPayload {
  title?: string;
  original_title?: string | null;
  release_year?: number | null;
  overview?: string | null;
  director?: string | null;
  writers?: string[];
  actors?: string[];
  genres?: string[];
  tags?: string[];
  studio?: string | null;
  country?: string | null;
  language?: string | null;
  rating?: number | null;
  poster_url?: string | null;
  backdrop_url?: string | null;
  series_title?: string | null;
  season?: number | null;
  episode?: number | null;
  reset_locks?: boolean;
}

export interface MetadataSettings {
  public_auto_enrich?: boolean;
  enabled: boolean;
  auto_fetch_on_scan: boolean;
  language: string;
  api_key_configured: boolean;
  api_key_hint?: string | null;
}

export interface UpdateMetadataSettingsPayload {
  public_auto_enrich?: boolean;
  enabled?: boolean;
  auto_fetch_on_scan?: boolean;
  language?: string;
  api_key?: string;
}

export interface AutoEnrichItemResponse {
  status: 'updated' | 'unchanged' | 'skipped';
  details: ItemDetailsPayload;
}

export interface TmdbSearchMatch {
  tmdb_id: number;
  media_type: 'movie' | 'tv' | string;
  title: string;
  original_title?: string;
  release_year?: number;
  overview?: string;
  rating?: number;
  poster_url?: string;
  backdrop_url?: string;
}

export interface TmdbSearchResponse {
  results: TmdbSearchMatch[];
}

export interface ApplyTmdbPayload {
  tmdb_id: number;
  media_type: 'movie' | 'tv' | string;
  download_artwork?: boolean;
}

export interface EnrichLibraryResponse {
  scanned: number;
  matched: number;
  skipped: number;
  errors: number;
}

export interface ScreenLayout {
  id: string;
  title: string;
  widgets: WidgetNode[];
  resolved_scope?: ResolvedLayoutScope;
}

export interface WidgetDataResponse {
  widget_id: string;
  items: CardViewModel[];
  next_cursor?: string;
  total_count?: number;
}

// Subtitles
export type SubtitleSource = 'sidecar' | 'embedded' | 'downloaded';
export type SubtitleFormat = 'srt' | 'vtt' | 'ass' | 'sub' | 'unknown';
export type SubtitleProvider = 'opensubtitles' | 'subdl';
export type HearingImpairedPreference = 'include' | 'prefer' | 'exclude';

export interface SubtitleProviderStatus {
  enabled: boolean;
  api_key_configured: boolean;
  api_key_hint?: string | null;
}

export interface SubtitleSettings {
  preferred_languages: string[];
  hearing_impaired: HearingImpairedPreference;
  opensubtitles: SubtitleProviderStatus;
  subdl: SubtitleProviderStatus;
}

export interface UpdateSubtitleSettingsPayload {
  preferred_languages?: string[];
  hearing_impaired?: HearingImpairedPreference;
  opensubtitles_enabled?: boolean;
  opensubtitles_api_key?: string;
  subdl_enabled?: boolean;
  subdl_api_key?: string;
}

export interface SubtitleTrack {
  id: number;
  media_item_id: number;
  source: SubtitleSource;
  language: string;
  title?: string;
  format: SubtitleFormat;
  is_default: boolean;
  is_forced: boolean;
  stream_url: string;
}

export interface SubtitleSearchResult {
  id: string;
  provider?: SubtitleProvider;
  language: string;
  format: string;
  release_name?: string | null;
  hearing_impaired?: boolean;
  download_count?: number;
  rating?: number | null;
}

export interface OnlineSubtitleMatch extends SubtitleSearchResult {
  hearing_impaired: boolean;
  download_count: number;
}

export interface OnlineSubtitleSearchResponse {
  configured: boolean;
  preferred_languages?: string[];
  providers?: SubtitleProvider[];
  matches: OnlineSubtitleMatch[];
  warnings?: string[];
}

export interface DownloadSubtitleRequest {
  file_id: string;
  language: string;
  title?: string;
  is_forced?: boolean;
}

// Playback
export interface PlaybackSessionResponse {
  session_id: string;
  media_item_id: number;
  duration_seconds: number;
  resume_position_seconds: number;
}

export interface PlaybackState {
  user_id: string;
  media_item_id: number;
  playback_position_seconds: number;
  watch_state: 'unwatched' | 'in_progress' | 'completed';
  last_watched_at: number;
  play_count: number;
}

export interface StoryboardSheet {
  index: number;
  url: string;
  first_tile: number;
  tile_count: number;
}

export interface StoryboardManifest {
  interval_ms: number;
  tile_width: number;
  tile_height: number;
  columns: number;
  rows: number;
  total_tiles: number;
  sheets: StoryboardSheet[];
}

export type StoryboardFetchResult =
  | { status: 'ready'; manifest: StoryboardManifest }
  | { status: 'generating'; retryAfterMs: number }
  | { status: 'unavailable' };

export interface BatchWatchStateResponse {
  updated: number;
  watched: boolean;
}

export interface HlsUrlOptions {
  videoCodec?: 'h264' | 'hevc' | 'none' | string;
  audioCodec?: 'aac' | 'ac3' | 'eac3' | string;
  maxHeight?: number;
  startTime?: number;
  audioTrack?: number;
}

// Telemetry & Events
export type PlaybackErrorSeverity = 'error' | 'warning';
export type PlaybackErrorSource = 'client' | 'server';
export type PlaybackErrorStage = 'start' | 'seek' | 'midstream';
export type PlaybackDeliveryMode = 'direct' | 'hls';

export interface PlaybackErrorRecord {
  id: number;
  created_at: number;
  severity: PlaybackErrorSeverity;
  source: PlaybackErrorSource;
  client_name?: string;
  driver?: string;
  user_id?: string;
  username?: string;
  media_item_id?: number;
  media_title?: string;
  session_id?: string;
  hls_session_id?: string;
  stage: PlaybackErrorStage;
  delivery_mode: PlaybackDeliveryMode;
  position_seconds?: number;
  target_seconds?: number;
  error_code: string;
  message: string;
  details?: string;
}

export interface PlaybackErrorReport {
  severity?: PlaybackErrorSeverity;
  client_name?: string;
  driver?: string;
  media_item_id?: number;
  media_title?: string;
  session_id?: string | null;
  hls_session_id?: string | null;
  stage?: PlaybackErrorStage;
  delivery_mode?: PlaybackDeliveryMode;
  position_seconds?: number;
  target_seconds?: number;
  error_code: string;
  message: string;
  details?: string;
}

export interface PlaybackErrorsQueryParams {
  limit?: number;
  severity?: PlaybackErrorSeverity;
  source?: PlaybackErrorSource;
}

export interface TelemetrySnapshot {
  active_sessions_count: number;
  rss_memory_bytes: number;
  db_size_bytes: number;
  wal_size_bytes: number;
  timestamp: number;
}

export type SystemEvent =
  | {
      type: 'library:updated';
      payload: {
        library_id: string;
        item_count: number;
        timestamp: number;
      };
    }
  | {
      type: 'layout:changed';
      payload: {
        screen_id: string;
        user_id?: string;
        target_device?: TargetDevice;
        timestamp: number;
      };
    }
  | {
      type: 'subtitle:downloaded';
      payload: {
        item_id: number;
        subtitle_id: number;
        language: string;
        timestamp: number;
      };
    }
  | {
      type: 'session:synced';
      payload: {
        session_id: string;
        item_id: number;
        user_id: string;
        position_seconds: number;
        timestamp: number;
      };
    }
  | {
      type: 'system:telemetry';
      payload: TelemetrySnapshot;
    }
  | {
      type: 'plugin:error';
      payload: {
        plugin_id: string;
        message: string;
        timestamp: number;
      };
    }
  | {
      type: 'playlist:updated';
      payload: {
        playlist_id: string;
        user_id: string;
        action: string;
        timestamp: number;
      };
    }
  | {
      type: 'favorite:updated';
      payload: {
        user_id: string;
        item_id: number;
        is_favorite: boolean;
        timestamp: number;
      };
    }
  | {
      type: 'playback:error';
      payload: PlaybackErrorRecord;
    };

// Filesystem Browsing Types
export interface FsDirectoryEntry {
  name: string;
  path: string;
}

export interface FsShortcut {
  name: string;
  path: string;
}

export interface FsBrowseResponse {
  current_path: string;
  parent_path: string | null;
  directories: FsDirectoryEntry[];
  shortcuts: FsShortcut[];
}

// Library Management Types
export interface FolderEntry {
  name: string;
  path: string;
  item_count: number;
}

export interface BreadcrumbItem {
  name: string;
  path: string;
}

export interface FolderImageEntry {
  name: string;
  path: string;
  url: string;
  size_bytes: number;
}

export interface LibraryFolderResponse {
  library_id: string;
  library_name: string;
  current_path: string;
  parent_path: string | null;
  breadcrumbs: BreadcrumbItem[];
  directories: FolderEntry[];
  items: CardViewModel[];
  images?: FolderImageEntry[];
}

export interface Library {
  id: string;
  name: string;
  path: string;
  paths?: string[];
  media_type: MediaType | 'Movie' | 'Episode' | 'Show' | 'Music' | 'Other' | string;
  is_private: boolean;
  created_at: number;
}

export interface CreateLibraryPayload {
  name: string;
  path?: string;
  paths?: string[];
  media_type: MediaType | 'Movie' | 'Episode' | string;
  is_private?: boolean;
  pin?: string;
}

export interface UpdateLibraryPayload {
  name: string;
}


export interface UnlockLibraryResponse {
  library_id: string;
  token: string;
  expires_at: number;
}

export interface ScanResultResponse {
  library_id: string;
  files_scanned: number;
  queued: boolean;
}

export interface DiscoveryResponse {
  app: 'kadr';
  server_id: string;
  name: string;
  version: string;
  protocol_version: number;
  port: number;
  setup_completed: boolean;
  status: 'online';
}

export interface InitialSetupPayload {
  username: string;
  pin: string;
  avatar_color?: string;
  server_name?: string;
}

export interface InitialSetupResponse {
  token: string;
  user: User;
  server_name: string;
}

// System Configuration Types
export interface SystemConfig {
  name: string;
  host: string;
  port: number;
  data_dir: string;
  web_dir?: string;
  database_path: string;
  max_readers: number;
  debounce_millis: number;
  use_ffprobe: boolean;
}

export interface UpdateConfigPayload {
  name?: string;
  host?: string;
  port?: number;
  debounce_millis?: number;
  use_ffprobe?: boolean;
}

// Plugin Types
export type PluginStatus = 'pending' | 'enabled' | 'disabled' | 'unhealthy';
export type PluginPermission = 'items:publish' | 'playback:resolve';
export type PluginInstallKind = 'external' | 'managed';
export type ForgeKind = 'github' | 'gitlab' | 'gitea';

export interface PluginManifest {
  id: string;
  name: string;
  version: string;
  api_version: number;
  permissions: PluginPermission[];
  capabilities: {
    virtual_library: boolean;
    playback_resolver: boolean;
  };
}

export interface PluginRecord {
  id: string;
  name: string;
  base_url: string;
  manifest: PluginManifest;
  granted_permissions: PluginPermission[];
  status: PluginStatus;
  created_at: number;
  install_kind?: PluginInstallKind;
  repo_url?: string | null;
  forge_kind?: ForgeKind | null;
  installed_tag?: string | null;
}

export interface InstallPluginPayload {
  repo_url: string;
  tag?: string;
  forge?: ForgeKind;
}

export interface InstallPluginResponse {
  plugin: PluginRecord;
}

export interface UpdatePluginResponse {
  updated: boolean;
  previous_version: string;
  requires_approval: boolean;
  plugin: PluginRecord;
}

export interface PluginSettings {
  enabled: boolean;
  resolve_timeout_secs: number;
  allow_private_proxy: boolean;
}

export type UpdatePluginSettingsPayload = Partial<PluginSettings>;

export interface PluginConnection {
  base_url: string;
  secret: string;
}

export interface RegisterPluginResponse {
  plugin: PluginRecord;
  secret: string;
}

export interface ApprovePluginResponse {
  plugin: PluginRecord;
  token: string;
}

// Playlists & Playback Queue Types
export interface PlaylistSummary {
  id: string;
  name: string;
  description?: string;
  owner_user_id: string;
  owner_username: string;
  is_public: boolean;
  is_editable: boolean;
  visible_item_count: number;
  locked_item_count: number;
  total_duration_seconds: number;
  cover_poster_urls: string[];
  created_at: number;
  updated_at: number;
  contains_queried_item?: boolean;
}

export interface PlaylistItemView {
  position: number;
  added_at: number;
  duration_seconds: number;
  resume_position_seconds?: number;
  card: CardViewModel;
}

export type QueueItem = PlaylistItemView;

export interface PlaylistDetail {
  summary: PlaylistSummary;
  items: PlaylistItemView[];
}

export interface AddShowItemsSpec {
  show_id: number;
  season_number?: number;
}

export interface AddFolderItemsSpec {
  library_id: string;
  path: string;
  recursive?: boolean;
}

export interface AddPlaylistItemsPayload {
  item_ids?: number[];
  show?: AddShowItemsSpec;
  folder?: AddFolderItemsSpec;
}

export interface CreatePlaylistPayload {
  name: string;
  description?: string;
  is_public?: boolean;
  items?: AddPlaylistItemsPayload;
}

export interface UpdatePlaylistPayload {
  name?: string;
  description?: string;
  is_public?: boolean;
}

export interface AddPlaylistItemsResponse {
  added_count: number;
  skipped_duplicate_count: number;
  summary: PlaylistSummary;
}

export type PlaylistAddTarget =
  | { kind: 'item'; itemId: number; title: string }
  | { kind: 'season'; showId: number; seasonNumber: number; title: string }
  | { kind: 'folder'; libraryId: string; path: string; recursive: boolean; title: string };

// Favorites / Watchlist Types
export type FavoritesFilterType =
  | 'all'
  | 'movie'
  | 'show'
  | 'episode'
  | 'home_videos'
  | 'live_channel'
  | 'music'
  | 'audiobook'
  | 'anime';

export type FavoritesSort =
  | 'favorited_at:desc'
  | 'favorited_at:asc'
  | 'title:asc'
  | 'title:desc'
  | 'rating:desc'
  | 'release_year:desc'
  | 'added_at:desc'
  | 'duration_seconds:asc';

export interface FavoriteItemView {
  favorited_at: number;
  duration_seconds: number;
  resume_position_seconds?: number;
  card: CardViewModel;
}

export interface FavoritesListResponse {
  items: FavoriteItemView[];
  total_count: number;
  locked_item_count: number;
}

export interface FavoriteStatusResponse {
  item_id: number;
  is_favorite: boolean;
}

export interface FavoritesQueryParams {
  item_type?: string;
  library_id?: string;
  sort?: string;
  limit?: number;
  offset?: number;
}

// Maintenance, Backups & Orphan Cache GC
export type BackupSchedule = 'off' | 'daily' | 'weekly';
export type BackupKind = 'manual' | 'scheduled' | 'pre_restore';

export interface MaintenanceSettings {
  backup_schedule: BackupSchedule;
  backup_retention: number;
  last_scheduled_backup_at: number | null;
  last_gc_at: number | null;
}

export interface UpdateMaintenanceSettingsPayload {
  backup_schedule?: BackupSchedule;
  backup_retention?: number;
}

export interface BackupEntry {
  filename: string;
  kind: BackupKind;
  size_bytes: number;
  created_at: number;
}

export interface CategoryStorageUsage {
  bytes: number;
  file_count: number;
}

export interface StorageBreakdown {
  database_bytes: number;
  backups_bytes: number;
  total_cache_bytes: number;
  thumbnails: CategoryStorageUsage;
  artwork: CategoryStorageUsage;
  storyboards: CategoryStorageUsage;
  subtitles: CategoryStorageUsage;
  subtitles_cache: CategoryStorageUsage;
}

export interface MaintenanceStatusResponse {
  settings: MaintenanceSettings;
  storage: StorageBreakdown;
  backups: BackupEntry[];
}

export interface RestoreBackupResponse {
  restored_from: string;
  safety_backup: BackupEntry;
  reconciled_dangling_subtitles: number;
  reconciled_dangling_artwork: number;
  session_token: string | null;
  requires_relogin: boolean;
}

export interface CacheGcCategoryStats {
  orphan_files: number;
  reclaimed_bytes: number;
}

export interface CacheGcReport {
  dry_run: boolean;
  total_orphan_files: number;
  total_reclaimed_bytes: number;
  dangling_db_rows_cleaned: number;
  thumbnails: CacheGcCategoryStats;
  artwork: CacheGcCategoryStats;
  storyboards: CacheGcCategoryStats;
  subtitles: CacheGcCategoryStats;
  subtitles_cache: CacheGcCategoryStats;
}

export * from './search';
export * from './filterAst';


