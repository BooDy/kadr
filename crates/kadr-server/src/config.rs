use kadr_core::models::MediaType;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerSettings {
    #[serde(default = "default_server_name")]
    pub name: String,
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    #[serde(default)]
    pub web_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageSettings {
    #[serde(default = "default_db_path")]
    pub database_path: PathBuf,
    #[serde(default = "default_max_readers")]
    pub max_readers: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannerSettings {
    #[serde(default = "default_debounce")]
    pub debounce_millis: u64,
    #[serde(default = "default_ffprobe")]
    pub use_ffprobe: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryConfig {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub media_type: MediaType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscodingSettings {
    #[serde(default = "default_transcoding_enabled")]
    pub enabled: bool,
    #[serde(default = "default_ffmpeg_path")]
    pub ffmpeg_path: String,
    #[serde(default = "default_max_concurrent_transcodes")]
    pub max_concurrent_transcodes: usize,
    #[serde(default = "default_inactivity_timeout_secs")]
    pub inactivity_timeout_secs: u64,
    #[serde(default = "default_temp_dir")]
    pub temp_dir: PathBuf,
    #[serde(default = "default_hwaccel")]
    pub hwaccel: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_plugin_resolve_timeout_secs")]
    pub resolve_timeout_secs: u64,
    #[serde(default)]
    pub allow_private_proxy: bool,
}

fn default_plugin_resolve_timeout_secs() -> u64 {
    5
}

impl Default for PluginSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            resolve_timeout_secs: default_plugin_resolve_timeout_secs(),
            allow_private_proxy: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardSettings {
    #[serde(default = "default_storyboard_enabled")]
    pub enabled: bool,
    #[serde(default = "default_storyboard_max_concurrent")]
    pub max_concurrent: usize,
    #[serde(default = "default_storyboard_interval_secs")]
    pub interval_secs: u64,
    #[serde(default = "default_storyboard_tile_width")]
    pub tile_width: u32,
    #[serde(default)]
    pub generate_on_scan: bool,
}

fn default_storyboard_enabled() -> bool {
    true
}
fn default_storyboard_max_concurrent() -> usize {
    1
}
fn default_storyboard_interval_secs() -> u64 {
    10
}
fn default_storyboard_tile_width() -> u32 {
    320
}

impl Default for StoryboardSettings {
    fn default() -> Self {
        Self {
            enabled: default_storyboard_enabled(),
            max_concurrent: default_storyboard_max_concurrent(),
            interval_secs: default_storyboard_interval_secs(),
            tile_width: default_storyboard_tile_width(),
            generate_on_scan: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub server: ServerSettings,
    #[serde(default)]
    pub storage: StorageSettings,
    #[serde(default)]
    pub scanner: ScannerSettings,
    #[serde(default)]
    pub libraries: Vec<LibraryConfig>,
    #[serde(default)]
    pub transcoding: TranscodingSettings,
    #[serde(default)]
    pub plugins: PluginSettings,
    #[serde(default)]
    pub storyboard: StoryboardSettings,
}

fn default_server_name() -> String {
    "Kadr Media Server".to_string()
}
fn default_host() -> String {
    "0.0.0.0".to_string()
}
fn default_port() -> u16 {
    8492
}
fn default_data_dir() -> PathBuf {
    PathBuf::from("./data")
}
fn default_db_path() -> PathBuf {
    PathBuf::from("./data/kadr.db")
}
fn default_max_readers() -> usize {
    4
}
fn default_debounce() -> u64 {
    500
}
fn default_ffprobe() -> bool {
    true
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            name: default_server_name(),
            host: default_host(),
            port: default_port(),
            data_dir: default_data_dir(),
            web_dir: None,
        }
    }
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self {
            database_path: default_db_path(),
            max_readers: default_max_readers(),
        }
    }
}

impl Default for ScannerSettings {
    fn default() -> Self {
        Self {
            debounce_millis: default_debounce(),
            use_ffprobe: default_ffprobe(),
        }
    }
}

fn default_transcoding_enabled() -> bool {
    true
}
fn default_ffmpeg_path() -> String {
    "ffmpeg".to_string()
}
fn default_max_concurrent_transcodes() -> usize {
    2
}
fn default_inactivity_timeout_secs() -> u64 {
    60
}
fn default_temp_dir() -> PathBuf {
    PathBuf::from("/tmp/kadr/transcodes")
}
fn default_hwaccel() -> String {
    "none".to_string()
}

impl Default for TranscodingSettings {
    fn default() -> Self {
        Self {
            enabled: default_transcoding_enabled(),
            ffmpeg_path: default_ffmpeg_path(),
            max_concurrent_transcodes: default_max_concurrent_transcodes(),
            inactivity_timeout_secs: default_inactivity_timeout_secs(),
            temp_dir: default_temp_dir(),
            hwaccel: default_hwaccel(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvOverrides {
    pub config_path: Option<PathBuf>,
    pub host: Option<String>,
    pub port: Option<String>,
    pub data_dir: Option<PathBuf>,
    pub db_path: Option<PathBuf>,
    pub hwaccel: Option<String>,
    pub transcode_temp_dir: Option<PathBuf>,
}

impl EnvOverrides {
    pub fn from_process_env() -> Self {
        fn non_empty_var(key: &str) -> Option<String> {
            std::env::var(key)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        }

        Self {
            config_path: non_empty_var("KADR_CONFIG").map(PathBuf::from),
            host: non_empty_var("KADR_HOST"),
            port: non_empty_var("KADR_PORT"),
            data_dir: non_empty_var("KADR_DATA_DIR").map(PathBuf::from),
            db_path: non_empty_var("KADR_DB_PATH").map(PathBuf::from),
            hwaccel: non_empty_var("KADR_HWACCEL"),
            transcode_temp_dir: non_empty_var("KADR_TRANSCODE_TEMP_DIR").map(PathBuf::from),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub config: AppConfig,
    pub has_explicit_toml_db_path: bool,
}

impl AppConfig {
    pub fn load_from_str_tracking(content: &str) -> Result<LoadedConfig, toml::de::Error> {
        let raw: toml::Value = toml::from_str(content)?;
        let has_explicit_toml_db_path = raw
            .get("storage")
            .and_then(|s| s.get("database_path"))
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        let config: AppConfig = toml::from_str(content)?;
        Ok(LoadedConfig {
            config,
            has_explicit_toml_db_path,
        })
    }

    pub fn load_from_file_tracking<P: AsRef<Path>>(
        path: P,
    ) -> Result<LoadedConfig, Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(path)?;
        let loaded = Self::load_from_str_tracking(&content)?;
        Ok(loaded)
    }

    pub fn load_from_file<P: AsRef<Path>>(path: P) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self::load_from_file_tracking(path)?.config)
    }

    pub fn apply_env_overrides(&mut self, env: &EnvOverrides, has_explicit_toml_db_path: bool) {
        if let Some(ref port_str) = env.port {
            match port_str.parse::<u16>() {
                Ok(port) if port > 0 => self.server.port = port,
                _ => warn!(
                    value = %port_str,
                    "Ignoring invalid KADR_PORT value (expected 1..=65535)"
                ),
            }
        }
        if let Some(ref host) = env.host {
            self.server.host = host.clone();
        }
        if let Some(ref data_dir) = env.data_dir {
            self.server.data_dir = data_dir.clone();
        }
        if let Some(ref db_path) = env.db_path {
            self.storage.database_path = db_path.clone();
        } else if !has_explicit_toml_db_path {
            self.storage.database_path = self.server.data_dir.join("kadr.db");
        }
        if let Some(ref hwaccel) = env.hwaccel {
            let normalized = hwaccel.trim().to_ascii_lowercase();
            match normalized.as_str() {
                "none" | "vaapi" | "nvenc" => self.transcoding.hwaccel = normalized,
                _ => warn!(
                    value = %hwaccel,
                    "Ignoring unrecognized KADR_HWACCEL value (expected 'none', 'vaapi', or 'nvenc')"
                ),
            }
        }
        if let Some(ref temp_dir) = env.transcode_temp_dir {
            self.transcoding.temp_dir = temp_dir.clone();
        }
    }

    pub fn resolve_startup_config(
        cli_config: Option<&Path>,
        env: &EnvOverrides,
        local_toml: &Path,
        sys_toml: &Path,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut loaded = match cli_config {
            Some(path) => {
                if !path.exists() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!("Config file not found: {}", path.display()),
                    )
                    .into());
                }
                Self::load_from_file_tracking(path)?
            }
            None => {
                if let Some(ref path) = env.config_path.as_ref().filter(|p| p.exists()) {
                    info!(path = ?path, "Loading configuration from KADR_CONFIG environment variable");
                    Self::load_from_file_tracking(path)?
                } else if local_toml.exists() {
                    info!(path = ?local_toml, "Loading configuration from local kadr.toml");
                    Self::load_from_file_tracking(local_toml)?
                } else if sys_toml.exists() {
                    info!(path = ?sys_toml, "Loading configuration from /etc/kadr/kadr.toml");
                    Self::load_from_file_tracking(sys_toml)?
                } else {
                    info!("Config file not found (checked KADR_CONFIG, ./kadr.toml, /etc/kadr/kadr.toml), using defaults");
                    LoadedConfig {
                        config: AppConfig::default(),
                        has_explicit_toml_db_path: false,
                    }
                }
            }
        };

        loaded
            .config
            .apply_env_overrides(env, loaded.has_explicit_toml_db_path);
        Ok(loaded.config)
    }
}
