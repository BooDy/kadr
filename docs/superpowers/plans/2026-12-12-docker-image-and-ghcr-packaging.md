# Official Multi-Arch Docker Image, Compose Stack & GHCR Publishing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship Kadr's official multi-arch (`linux/amd64` + `linux/arm64`) Docker image (`ghcr.io/boody/kadr`), `docker-compose.yml`, self-contained `kadr --healthcheck` CLI probe, `PUID`/`PGID` + VA-API privilege-dropping entrypoint, CI container smoke gate, and automated SemVer GHCR publishing on release tags.

**Architecture:** Extract environment-first configuration resolution (`KADR_DATA_DIR` auto-deriving `<data_dir>/kadr.db`, `KADR_DB_PATH`, `KADR_HWACCEL`, `KADR_TRANSCODE_TEMP_DIR`) and a 3-second proxy-bypassing `kadr --healthcheck` probe inside `kadr-server` so the runtime container needs zero external HTTP CLI tools. Build a single root multi-stage `Dockerfile` sharing a `debian:bookworm-slim` `runtime-base` (`ffmpeg`, `ca-certificates`, `tzdata`, `gosu`, plus `mesa-va-drivers` + `i965-va-driver` on `amd64`) across both `release-runtime` (fast ~90s multi-arch CI assembly from verified static `musl` binaries + `web/dist`) and `runtime` (default local `docker build .` source compilation), verified by a reusable container smoke test in `ci.yml` and `release.yml`.

**Tech Stack:** Rust (`kadr-server`, `clap`, `reqwest`, `toml`, `tokio`), Docker / Buildx (`debian:bookworm-slim`, `node:20-bookworm-slim`, `rust:1-bookworm`, `gosu`, `ffmpeg`), Docker Compose, POSIX `sh` / `bash`, GitHub Actions (`docker/setup-qemu-action@v3`, `docker/setup-buildx-action@v3`, `docker/login-action@v3`, `docker/build-push-action@v6`, GHCR).

## Global Constraints

- **Zero New Dependencies & Zero Schema Migrations:** Do NOT add any crates to `Cargo.toml` / `Cargo.lock`, any npm packages to `web/package.json` / `web/package-lock.json`, or any SQL files to `crates/kadr-storage/src/migrations/`.
- **Formatting Gate:** Every Rust change MUST pass `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` with 0 warnings.
- **Backward Compatibility:** Existing native and systemd installations (`/etc/kadr/kadr.toml`, `./kadr.toml`, `./data/kadr.db`) must behave 100% identically when the new container env vars are unset.
- **Read-Only Media Safety:** `packaging/docker/docker-entrypoint.sh` must NEVER `chown` or mutate `/media` or any path outside `$KADR_DATA_DIR` and `$KADR_TRANSCODE_TEMP_DIR`.
- **Release Asset Isolation:** Adding `binary-amd64` / `binary-arm64` GitHub Actions artifacts for `publish-docker` in `.github/workflows/release.yml` MUST NOT leak bare binaries into `publish-release`'s `release-assets/` or `SHA256SUMS.txt` (filter `publish-release` download with `pattern: packages-*`).

---

### File Map

- **Modify:** `crates/kadr-server/src/config.rs` — add `LoadedConfig`, `EnvOverrides`, `AppConfig::load_from_str_tracking`, `AppConfig::load_from_file_tracking`, `AppConfig::resolve_startup_config`, and `AppConfig::apply_env_overrides`.
- **Create:** `crates/kadr-server/src/healthcheck.rs` — add `build_discovery_probe_url`, `probe_discovery`, and `run_healthcheck` (`reqwest::Client::builder().no_proxy().timeout(...)`).
- **Modify:** `crates/kadr-server/src/lib.rs` — export `pub mod healthcheck;`.
- **Modify:** `crates/kadr-server/src/main.rs` — add `--healthcheck` (`#[arg(long)]`) and `version` on `Args`, run `kadr_server::healthcheck::run_healthcheck` before DB/tracing setup when `--healthcheck` is passed, and switch startup config loading to `AppConfig::resolve_startup_config` + `EnvOverrides::from_process_env()`.
- **Create:** `crates/kadr-server/tests/config_and_healthcheck_test.rs` — unit & integration tests for TOML + env precedence (`KADR_DATA_DIR` auto-deriving `<data_dir>/kadr.db`, `KADR_DB_PATH`, `KADR_HWACCEL`, `KADR_TRANSCODE_TEMP_DIR`), loopback host normalization, healthy `/api/v1/discovery` probe, unhealthy/non-Kadr responses, and closed ports.
- **Create:** `packaging/docker/docker-entrypoint.sh` — POSIX `#!/bin/sh` (`set -eu`) entrypoint handling rootless bypass (`id -u != 0`), `PUID`/`PGID` `groupmod -o`/`usermod -o`, smart `/data` & `/tmp/kadr/transcodes` ownership fixup, `/dev/dri` supplemental GID auto-join, and `exec gosu kadr ...`.
- **Create:** `packaging/docker/smoke-test.sh` — executable `#!/usr/bin/env bash` (`set -euo pipefail`) container verification script shared by local runs, `ci.yml`, and `release.yml`.
- **Create:** `.dockerignore` — lean Docker build context preserving `crates/`, `tests/`, `web/`, `packaging/docker/`, and `!docker-dist/**`.
- **Create:** `Dockerfile` — 5-stage dual-target multi-arch Dockerfile (`web-builder`, `rust-builder`, `runtime-base`, `release-runtime`, and default `runtime`).
- **Create:** `docker-compose.yml` — turnkey Compose stack for `ghcr.io/boody/kadr:latest`.
- **Modify:** `packaging/systemd/kadr.env.example` — document optional `KADR_DB_PATH`, `KADR_HWACCEL`, and `KADR_TRANSCODE_TEMP_DIR` env vars.
- **Modify:** `.github/workflows/ci.yml` — upload `musl-kadr-amd64` in `musl-verification` and add `docker-smoke` job (`needs: [web-ci, musl-verification]`).
- **Modify:** `.github/workflows/release.yml` — add `packages: write`, upload `binary-${{ matrix.arch }}` in `build-linux-packages`, scope `publish-release` download with `pattern: packages-*`, and add `publish-docker` job (native `amd64` smoke gate + multi-arch `linux/amd64,linux/arm64` GHCR push with SemVer tags).
- **Modify:** `README.md` — add GHCR image badge, Docker Compose & `docker run` Quick Install option, Docker Upgrade instructions, VA-API `/dev/dri` hardware transcoding guide, and updated Release pipeline steps.

---

### Task 1: Container-First Config Env Resolution & Built-In `kadr --healthcheck` (`kadr-server`)

**Files:**
- Modify: `crates/kadr-server/src/config.rs`
- Create: `crates/kadr-server/src/healthcheck.rs`
- Modify: `crates/kadr-server/src/lib.rs`
- Modify: `crates/kadr-server/src/main.rs:32-135`
- Create: `crates/kadr-server/tests/config_and_healthcheck_test.rs`

**Interfaces:**
- Consumes: `AppConfig` (`crates/kadr-server/src/config.rs`), `DiscoveryResponse` (`crates/kadr-server/src/api/discovery_routes.rs`).
- Produces:
  - `kadr_server::config::EnvOverrides` (`config_path`, `host`, `port`, `data_dir`, `db_path`, `hwaccel`, `transcode_temp_dir`, plus `EnvOverrides::from_process_env() -> Self`)
  - `kadr_server::config::LoadedConfig { pub config: AppConfig, pub has_explicit_toml_db_path: bool }`
  - `AppConfig::load_from_str_tracking(content: &str) -> Result<LoadedConfig, toml::de::Error>`
  - `AppConfig::load_from_file_tracking<P: AsRef<Path>>(path: P) -> Result<LoadedConfig, Box<dyn std::error::Error>>`
  - `AppConfig::resolve_startup_config(cli_config: Option<&Path>, env: &EnvOverrides, local_toml: &Path, sys_toml: &Path) -> Result<AppConfig, Box<dyn std::error::Error>>`
  - `kadr_server::healthcheck::build_discovery_probe_url(host: &str, port: u16) -> String`
  - `kadr_server::healthcheck::probe_discovery(url: &str, timeout: Duration) -> Result<(), String>`
  - `kadr_server::healthcheck::run_healthcheck(config: &AppConfig) -> Result<(), String>`
  - CLI flag: `kadr --healthcheck` (exits `0` when healthy, prints diagnostic to stderr and exits `1` when unhealthy).

- [ ] **Step 1: Write failing integration tests for env config resolution and `--healthcheck` probing**

Create `crates/kadr-server/tests/config_and_healthcheck_test.rs`:

```rust
use axum::{routing::get, Json, Router};
use kadr_server::config::{AppConfig, EnvOverrides};
use kadr_server::healthcheck::{build_discovery_probe_url, probe_discovery, run_healthcheck};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tempfile::TempDir;

#[test]
fn env_data_dir_derives_database_path_when_no_toml_exists() {
    let tmp = TempDir::new().unwrap();
    let missing_local = tmp.path().join("no-local.toml");
    let missing_sys = tmp.path().join("no-sys.toml");

    let env = EnvOverrides {
        data_dir: Some(PathBuf::from("/data")),
        port: Some("9090".to_string()),
        host: Some("127.0.0.1".to_string()),
        hwaccel: Some("VAAPI".to_string()),
        transcode_temp_dir: Some(PathBuf::from("/tmp/custom-transcodes")),
        ..Default::default()
    };

    let cfg =
        AppConfig::resolve_startup_config(None, &env, &missing_local, &missing_sys).unwrap();
    assert_eq!(cfg.server.data_dir, PathBuf::from("/data"));
    assert_eq!(cfg.storage.database_path, PathBuf::from("/data/kadr.db"));
    assert_eq!(cfg.server.port, 9090);
    assert_eq!(cfg.server.host, "127.0.0.1");
    assert_eq!(cfg.transcoding.hwaccel, "vaapi");
    assert_eq!(
        cfg.transcoding.temp_dir,
        PathBuf::from("/tmp/custom-transcodes")
    );
}

#[test]
fn default_without_toml_or_env_preserves_legacy_relative_paths() {
    let tmp = TempDir::new().unwrap();
    let missing_local = tmp.path().join("no-local.toml");
    let missing_sys = tmp.path().join("no-sys.toml");

    let cfg = AppConfig::resolve_startup_config(
        None,
        &EnvOverrides::default(),
        &missing_local,
        &missing_sys,
    )
    .unwrap();
    assert_eq!(cfg.server.data_dir, PathBuf::from("./data"));
    assert_eq!(cfg.storage.database_path, PathBuf::from("./data/kadr.db"));
    assert_eq!(cfg.server.port, 8492);
    assert_eq!(cfg.transcoding.hwaccel, "none");
}

#[test]
fn toml_explicit_database_path_is_preserved_unless_kadr_db_path_is_set() {
    let tmp = TempDir::new().unwrap();
    let toml_with_db = tmp.path().join("explicit-db.toml");
    std::fs::write(
        &toml_with_db,
        r#"
[server]
data_dir = "/var/lib/kadr"

[storage]
database_path = "/var/lib/kadr-db/custom.db"
"#,
    )
    .unwrap();

    // 1. KADR_DATA_DIR overrides data_dir, but explicit TOML storage.database_path stays intact.
    let env_only_data = EnvOverrides {
        data_dir: Some(PathBuf::from("/data")),
        ..Default::default()
    };
    let cfg = AppConfig::resolve_startup_config(
        Some(&toml_with_db),
        &env_only_data,
        Path::new("unused.toml"),
        Path::new("unused-sys.toml"),
    )
    .unwrap();
    assert_eq!(cfg.server.data_dir, PathBuf::from("/data"));
    assert_eq!(
        cfg.storage.database_path,
        PathBuf::from("/var/lib/kadr-db/custom.db")
    );

    // 2. Explicit KADR_DB_PATH overrides even an explicit TOML storage.database_path.
    let env_with_db = EnvOverrides {
        data_dir: Some(PathBuf::from("/data")),
        db_path: Some(PathBuf::from("/override/kadr.db")),
        ..Default::default()
    };
    let cfg_override = AppConfig::resolve_startup_config(
        Some(&toml_with_db),
        &env_with_db,
        Path::new("unused.toml"),
        Path::new("unused-sys.toml"),
    )
    .unwrap();
    assert_eq!(
        cfg_override.storage.database_path,
        PathBuf::from("/override/kadr.db")
    );
}

#[test]
fn toml_without_explicit_database_path_follows_data_dir() {
    let tmp = TempDir::new().unwrap();
    let toml_no_db = tmp.path().join("no-db.toml");
    std::fs::write(
        &toml_no_db,
        r#"
[server]
name = "Container Kadr"
data_dir = "/srv/kadr"
"#,
    )
    .unwrap();

    let cfg = AppConfig::resolve_startup_config(
        Some(&toml_no_db),
        &EnvOverrides::default(),
        Path::new("unused.toml"),
        Path::new("unused-sys.toml"),
    )
    .unwrap();
    assert_eq!(cfg.server.data_dir, PathBuf::from("/srv/kadr"));
    assert_eq!(
        cfg.storage.database_path,
        PathBuf::from("/srv/kadr/kadr.db")
    );

    // Invalid KADR_HWACCEL or KADR_PORT keeps baseline values cleanly
    let bad_env = EnvOverrides {
        port: Some("0".to_string()),
        hwaccel: Some("bogus_accel".to_string()),
        ..Default::default()
    };
    let cfg_bad = AppConfig::resolve_startup_config(
        Some(&toml_no_db),
        &bad_env,
        Path::new("unused.toml"),
        Path::new("unused-sys.toml"),
    )
    .unwrap();
    assert_eq!(cfg_bad.server.port, 8492);
    assert_eq!(cfg_bad.transcoding.hwaccel, "none");
}

#[test]
fn build_discovery_probe_url_normalizes_wildcard_and_ipv6_hosts() {
    assert_eq!(
        build_discovery_probe_url("0.0.0.0", 8492),
        "http://127.0.0.1:8492/api/v1/discovery"
    );
    assert_eq!(
        build_discovery_probe_url("::", 8492),
        "http://127.0.0.1:8492/api/v1/discovery"
    );
    assert_eq!(
        build_discovery_probe_url("[::]", 9000),
        "http://127.0.0.1:9000/api/v1/discovery"
    );
    assert_eq!(
        build_discovery_probe_url("::1", 8492),
        "http://[::1]:8492/api/v1/discovery"
    );
    assert_eq!(
        build_discovery_probe_url("127.0.0.1", 8123),
        "http://127.0.0.1:8123/api/v1/discovery"
    );
}

#[tokio::test]
async fn healthcheck_succeeds_on_valid_discovery_and_fails_on_bad_payload_or_closed_port() {
    let ok_app = Router::new().route(
        "/api/v1/discovery",
        get(|| async {
            Json(json!({
                "app": "kadr",
                "server_id": "test-id",
                "name": "Kadr",
                "version": "0.7.0",
                "protocol_version": 1,
                "port": 8492,
                "setup_completed": false,
                "status": "online"
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        axum::serve(listener, ok_app).await.unwrap();
    });

    let mut cfg = AppConfig::default();
    cfg.server.host = "0.0.0.0".to_string();
    cfg.server.port = port;

    run_healthcheck(&cfg).await.expect("valid kadr discovery must pass");
    handle.abort();
    let _ = handle.await;

    // Closed port after shutdown must fail
    let closed_err = probe_discovery(
        &format!("http://127.0.0.1:{port}/api/v1/discovery"),
        Duration::from_millis(500),
    )
    .await
    .unwrap_err();
    assert!(
        closed_err.contains("request failed"),
        "unexpected error: {closed_err}"
    );

    // Non-Kadr service on another port must fail validation
    let wrong_app = Router::new().route(
        "/api/v1/discovery",
        get(|| async { Json(json!({ "app": "other", "status": "online" })) }),
    );
    let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port2 = listener2.local_addr().unwrap().port();
    let handle2 = tokio::spawn(async move {
        axum::serve(listener2, wrong_app).await.unwrap();
    });

    let wrong_err = probe_discovery(
        &format!("http://127.0.0.1:{port2}/api/v1/discovery"),
        Duration::from_secs(2),
    )
    .await
    .unwrap_err();
    assert!(
        wrong_err.contains("unexpected discovery payload"),
        "unexpected error: {wrong_err}"
    );
    handle2.abort();
}
```

- [ ] **Step 2: Run the test to verify it fails to compile**

Run: `cargo test -p kadr-server --test config_and_healthcheck_test`
Expected: FAIL (`unresolved import kadr_server::config::EnvOverrides` and `unresolved import kadr_server::healthcheck`).

- [ ] **Step 3: Implement `EnvOverrides` & `resolve_startup_config` in `config.rs`, `healthcheck.rs`, `lib.rs`, and wire `main.rs`**

Update `crates/kadr-server/src/config.rs` (extending `impl AppConfig` at the bottom of `config.rs` and adding `EnvOverrides` + `LoadedConfig`):

```rust
use std::path::{Path, PathBuf};
use tracing::{info, warn};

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
```

And in `impl AppConfig` (`crates/kadr-server/src/config.rs`):

```rust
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

    pub fn load_from_file<P: AsRef<Path>>(
        path: P,
    ) -> Result<Self, Box<dyn std::error::Error>> {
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
```

Create `crates/kadr-server/src/healthcheck.rs`:

```rust
use crate::config::AppConfig;
use serde::Deserialize;
use std::time::Duration;

const DEFAULT_HEALTHCHECK_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Deserialize)]
struct DiscoveryHealthPayload {
    app: String,
    status: String,
}

/// Normalizes a configured bind host into a loopback probe URL for `/api/v1/discovery`.
pub fn build_discovery_probe_url(host: &str, port: u16) -> String {
    let trimmed = host.trim();
    let connect_host = match trimmed {
        "" | "0.0.0.0" | "::" | "[::]" => "127.0.0.1".to_string(),
        h if h.starts_with('[') && h.ends_with(']') => h.to_string(),
        h if h.contains(':') => format!("[{h}]"),
        h => h.to_string(),
    };
    format!("http://{connect_host}:{port}/api/v1/discovery")
}

/// Probes a Kadr discovery endpoint, bypassing proxy environment variables.
pub async fn probe_discovery(url: &str, timeout: Duration) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(timeout)
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("request failed for {url}: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(format!("HTTP {status} from {url}"));
    }

    let payload: DiscoveryHealthPayload = resp
        .json()
        .await
        .map_err(|e| format!("invalid JSON from {url}: {e}"))?;

    if payload.app != "kadr" || payload.status != "online" {
        return Err(format!(
            "unexpected discovery payload from {url}: app='{}', status='{}'",
            payload.app, payload.status
        ));
    }

    Ok(())
}

/// Runs the local container/service healthcheck using resolved server host & port.
pub async fn run_healthcheck(config: &AppConfig) -> Result<(), String> {
    let url = build_discovery_probe_url(&config.server.host, config.server.port);
    probe_discovery(&url, DEFAULT_HEALTHCHECK_TIMEOUT).await
}
```

Export `pub mod healthcheck;` in `crates/kadr-server/src/lib.rs`.

Update `crates/kadr-server/src/main.rs`:
1. Add `version` and `--healthcheck` to `Args`:
```rust
#[derive(Parser, Debug)]
#[command(name = "kadr", about = "Kadr Media Server", version)]
struct Args {
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// Probe the local Kadr server (/api/v1/discovery) and exit 0 if healthy or 1 if unhealthy
    #[arg(long)]
    healthcheck: bool,
}
```
2. Parse `Args::parse()` at the very start of `main()`. If `args.healthcheck` is `true`, resolve `AppConfig::resolve_startup_config(args.config.as_deref(), &kadr_server::config::EnvOverrides::from_process_env(), std::path::Path::new("kadr.toml"), std::path::Path::new("/etc/kadr/kadr.toml"))` (exiting `1` on config error), run `kadr_server::healthcheck::run_healthcheck(&config).await`, and either return `Ok(())` or `eprintln!("kadr healthcheck failed: {err}"); std::process::exit(1);` without initializing tracing spam or touching SQLite.
3. For normal startup (`!args.healthcheck`), initialize `tracing_subscriber` as before, log `info!(config = ?args.config, "Starting Kadr media server")`, and load `let mut config = AppConfig::resolve_startup_config(args.config.as_deref(), &kadr_server::config::EnvOverrides::from_process_env(), std::path::Path::new("kadr.toml"), std::path::Path::new("/etc/kadr/kadr.toml"))?;` (replacing the inline config + `KADR_PORT`/`KADR_HOST`/`KADR_DATA_DIR` block).

- [ ] **Step 4: Run tests, formatting, and clippy to verify Task 1 passes**

Run:
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p kadr-server --test config_and_healthcheck_test
```
Expected: PASS (5 tests passing, 0 clippy warnings, clean rustfmt).

- [ ] **Step 5: Commit Task 1**

```bash
git add crates/kadr-server/src/config.rs crates/kadr-server/src/healthcheck.rs crates/kadr-server/src/lib.rs crates/kadr-server/src/main.rs crates/kadr-server/tests/config_and_healthcheck_test.rs
git commit -m "feat(server): align KADR_DATA_DIR database path defaults and add --healthcheck probe"
```

---

### Task 2: Multi-Stage `Dockerfile`, `.dockerignore`, Privilege-Dropping Entrypoint, `docker-compose.yml` & Smoke Test Script

**Files:**
- Create: `packaging/docker/docker-entrypoint.sh`
- Create: `packaging/docker/smoke-test.sh`
- Create: `.dockerignore`
- Create: `Dockerfile`
- Create: `docker-compose.yml`
- Modify: `packaging/systemd/kadr.env.example`

**Interfaces:**
- Consumes: `/usr/local/bin/kadr` (`--healthcheck`, `KADR_HOST`, `KADR_PORT`, `KADR_DATA_DIR`, `KADR_WEB_DIR`, `KADR_DB_PATH`, `KADR_HWACCEL`, `KADR_TRANSCODE_TEMP_DIR`, `KADR_ADMIN_USER`, `KADR_ADMIN_PIN`) from Task 1.
- Produces:
  - `Dockerfile` with named target `release-runtime` (consumes `docker-dist/linux/${TARGETARCH}/kadr` + `docker-dist/web/`) and default final target `runtime` (compiles from source).
  - `packaging/docker/docker-entrypoint.sh` (`0755`, installed at `/usr/local/bin/docker-entrypoint.sh`).
  - `packaging/docker/smoke-test.sh <image_tag>` (`0755`, exercised by Task 3 in `ci.yml` and `release.yml`).
  - `docker-compose.yml` (`ghcr.io/boody/kadr:latest`).

- [ ] **Step 1: Create `packaging/docker/docker-entrypoint.sh`**

Create `packaging/docker/docker-entrypoint.sh` (`chmod 0755`):

```sh
#!/bin/sh
set -eu

DATA_DIR="${KADR_DATA_DIR:-/data}"
TRANSCODE_TMP="${KADR_TRANSCODE_TEMP_DIR:-/tmp/kadr/transcodes}"

# Case 1: Rootless mode (operator explicitly passed --user uid:gid)
if [ "$(id -u)" -ne 0 ]; then
    mkdir -p "$TRANSCODE_TMP" 2>/dev/null || true
    if [ ! -d "$DATA_DIR" ] || [ ! -w "$DATA_DIR" ]; then
        echo "kadr-entrypoint: error: KADR_DATA_DIR ('$DATA_DIR') does not exist or is not writable by UID $(id -u):GID $(id -g)." >&2
        echo "kadr-entrypoint: ensure your bind-mounted host directory is writable by $(id -u):$(id -g) or start without --user and set PUID/PGID." >&2
        exit 1
    fi
    if [ "$#" -eq 0 ]; then
        exec /usr/local/bin/kadr
    elif [ "${1#-}" != "$1" ]; then
        exec /usr/local/bin/kadr "$@"
    else
        exec "$@"
    fi
fi

# Case 2: Standard container startup as root -> reconcile PUID/PGID & drop privileges via gosu
PUID="${PUID:-1000}"
PGID="${PGID:-1000}"

case "$PUID" in
    ''|*[!0-9]*)
        echo "kadr-entrypoint: error: PUID must be a numeric UID, got '$PUID'" >&2
        exit 1
        ;;
esac
case "$PGID" in
    ''|*[!0-9]*)
        echo "kadr-entrypoint: error: PGID must be a numeric GID, got '$PGID'" >&2
        exit 1
        ;;
esac

if [ "$(id -g kadr)" != "$PGID" ]; then
    groupmod -o -g "$PGID" kadr
fi
if [ "$(id -u kadr)" != "$PUID" ]; then
    usermod -o -u "$PUID" -g "$PGID" kadr
fi

mkdir -p "$DATA_DIR" "$TRANSCODE_TMP"
chown -R "${PUID}:${PGID}" "$TRANSCODE_TMP"

# Reconcile $DATA_DIR ownership only when top-level dir or kadr.db differs from PUID:PGID.
# NEVER touch /media or any library mount.
EXPECTED_UG="${PUID}:${PGID}"
NEEDS_CHOWN=0
if [ "$(stat -c '%u:%g' "$DATA_DIR")" != "$EXPECTED_UG" ]; then
    NEEDS_CHOWN=1
elif [ -e "$DATA_DIR/kadr.db" ] && [ "$(stat -c '%u:%g' "$DATA_DIR/kadr.db")" != "$EXPECTED_UG" ]; then
    NEEDS_CHOWN=1
elif [ -e "$DATA_DIR/jwt.secret" ] && [ "$(stat -c '%u:%g' "$DATA_DIR/jwt.secret")" != "$EXPECTED_UG" ]; then
    NEEDS_CHOWN=1
fi

if [ "$NEEDS_CHOWN" -eq 1 ]; then
    chown -R "${PUID}:${PGID}" "$DATA_DIR"
fi

# Auto-join /dev/dri render/video device groups for out-of-the-box VA-API hardware transcoding
if [ -d /dev/dri ]; then
    for dev in /dev/dri/renderD* /dev/dri/card*; do
        [ -e "$dev" ] || continue
        DEV_GID="$(stat -c '%g' "$dev" 2>/dev/null || true)"
        if [ -n "$DEV_GID" ] && [ "$DEV_GID" != "0" ]; then
            GRP_NAME="$(getent group "$DEV_GID" | cut -d: -f1 || true)"
            if [ -z "$GRP_NAME" ]; then
                GRP_NAME="kadr-dri-${DEV_GID}"
                groupadd -g "$DEV_GID" "$GRP_NAME" 2>/dev/null || true
            fi
            if [ -n "$GRP_NAME" ]; then
                usermod -a -G "$GRP_NAME" kadr 2>/dev/null || true
            fi
        fi
    done
fi

if [ "$#" -eq 0 ]; then
    exec gosu kadr /usr/local/bin/kadr
elif [ "${1#-}" != "$1" ]; then
    exec gosu kadr /usr/local/bin/kadr "$@"
else
    exec gosu kadr "$@"
fi
```

- [ ] **Step 2: Create `.dockerignore`, `Dockerfile`, `docker-compose.yml`, and update `packaging/systemd/kadr.env.example`**

Create `.dockerignore`:

```gitignore
# Build outputs & dependencies
target/
dist/
release-assets/
web/node_modules/
web/dist/

# VCS, worktrees & scratch
.git/
.github/
.worktrees/
.superpowers/

# Local runtime state & databases
data/
*.db
*.db-wal
*.db-shm
*.db-journal

# Docs & non-docker assets
docs/
assets/
examples/
kadr_project/
CHANGELOG.md
README.md
kadr_media_server_prd.md
theme.md

# Allow prebuilt CI artifacts for --target release-runtime
!docker-dist/
!docker-dist/**
```

Create `Dockerfile`:

```dockerfile
# syntax=docker/dockerfile:1

# =============================================================================
# Stage 1: Build React / TypeScript Web Client SPA (runs natively on build host)
# =============================================================================
FROM --platform=$BUILDPLATFORM node:20-bookworm-slim AS web-builder
WORKDIR /build/web

COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund

COPY web/ ./
RUN npm run build

# =============================================================================
# Stage 2: Build Static Musl Kadr Server Binary from Source (for local builds)
# =============================================================================
FROM rust:1-bookworm AS rust-builder
ARG TARGETARCH
WORKDIR /build

RUN apt-get update \
    && apt-get install -y --no-install-recommends musl-tools pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY tests/ tests/

RUN case "${TARGETARCH}" in \
        amd64) RUST_TARGET="x86_64-unknown-linux-musl" ;; \
        arm64) RUST_TARGET="aarch64-unknown-linux-musl" ;; \
        *) echo "Unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac \
    && rustup target add "${RUST_TARGET}" \
    && cargo build -p kadr-server --bin kadr --target "${RUST_TARGET}" --release \
    && mkdir -p /out \
    && cp "target/${RUST_TARGET}/release/kadr" /out/kadr \
    && strip /out/kadr

# =============================================================================
# Stage 3: Shared Debian Bookworm Slim Runtime Base (FFmpeg + Gosu + VA-API)
# =============================================================================
FROM debian:bookworm-slim AS runtime-base
ARG TARGETARCH

RUN apt-get update \
    && EXTRA_PKGS="" \
    && if [ "${TARGETARCH}" = "amd64" ]; then \
         EXTRA_PKGS="mesa-va-drivers i965-va-driver"; \
       fi \
    && apt-get install -y --no-install-recommends \
         ca-certificates \
         tzdata \
         ffmpeg \
         gosu \
         ${EXTRA_PKGS} \
    && apt-get clean \
    && rm -rf /var/lib/apt/lists/*

RUN groupadd -g 1000 kadr \
    && useradd -u 1000 -g 1000 -d /data -M -s /usr/sbin/nologin kadr \
    && mkdir -p /data /media /tmp/kadr/transcodes /usr/share/kadr/web \
    && chown -R kadr:kadr /data /tmp/kadr

COPY --chmod=0755 packaging/docker/docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh

ENV KADR_HOST=0.0.0.0 \
    KADR_PORT=8492 \
    KADR_DATA_DIR=/data \
    KADR_WEB_DIR=/usr/share/kadr/web \
    KADR_TRANSCODE_TEMP_DIR=/tmp/kadr/transcodes \
    PUID=1000 \
    PGID=1000 \
    RUST_LOG=info,kadr_server=info,kadr_ingest=info

LABEL org.opencontainers.image.title="Kadr Media Server" \
      org.opencontainers.image.description="Minimalist, ultra-high-performance self-hosted media server written in pure Rust" \
      org.opencontainers.image.url="https://github.com/BooDy/kadr" \
      org.opencontainers.image.source="https://github.com/BooDy/kadr" \
      org.opencontainers.image.licenses="GPL-3.0-only"

WORKDIR /data
VOLUME ["/data"]
EXPOSE 8492

HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["/usr/local/bin/kadr", "--healthcheck"]

ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]

# =============================================================================
# Stage 4: Prebuilt CI/Release Runtime Target (--target release-runtime)
# =============================================================================
FROM runtime-base AS release-runtime
ARG TARGETARCH

COPY --chmod=0755 docker-dist/linux/${TARGETARCH}/kadr /usr/local/bin/kadr
COPY docker-dist/web/ /usr/share/kadr/web/

# =============================================================================
# Stage 5: Default Local Source Build Target (docker build -t kadr .)
# =============================================================================
FROM runtime-base AS runtime

COPY --from=rust-builder --chmod=0755 /out/kadr /usr/local/bin/kadr
COPY --from=web-builder /build/web/dist/ /usr/share/kadr/web/
```

Create `docker-compose.yml`:

```yaml
services:
  kadr:
    image: ghcr.io/boody/kadr:latest
    # Uncomment to build locally from source instead of pulling from GHCR:
    # build: .
    container_name: kadr
    restart: unless-stopped
    ports:
      - "${KADR_PORT:-8492}:8492"
    environment:
      PUID: "${PUID:-1000}"
      PGID: "${PGID:-1000}"
      TZ: "${TZ:-UTC}"
      KADR_PORT: "8492"
      KADR_DATA_DIR: "/data"
      # Optional first-run headless administrator bootstrap (4-digit PIN; ignored once any user exists):
      # KADR_ADMIN_USER: "admin"
      # KADR_ADMIN_PIN: "4829"
      # Optional online subtitle provider API keys (can also be configured in Web UI -> Admin -> Subtitles):
      # KADR_OPENSUBTITLES_API_KEY: ""
      # KADR_SUBDL_API_KEY: ""
      # Optional hardware transcoding ("none" | "vaapi" | "nvenc"):
      # KADR_HWACCEL: "vaapi"
    volumes:
      - ./data:/data
      - ${KADR_MEDIA_PATH:-./media}:/media:ro
    # Uncomment to pass Intel / AMD GPU through for VA-API hardware transcoding:
    # devices:
    #   - /dev/dri:/dev/dri
```

Append the new optional env vars to `packaging/systemd/kadr.env.example`:
```dotenv

# Optional SQLite database file path override (defaults to <KADR_DATA_DIR>/kadr.db when unset)
# KADR_DB_PATH=/var/lib/kadr/kadr.db

# Optional transcoding hardware acceleration ("none" | "vaapi" | "nvenc") and temporary HLS segment directory
# KADR_HWACCEL=none
# KADR_TRANSCODE_TEMP_DIR=/tmp/kadr/transcodes
```

- [ ] **Step 3: Create `packaging/docker/smoke-test.sh`**

Create `packaging/docker/smoke-test.sh` (`chmod 0755`):

```bash
#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 1 ]; then
    echo "Usage: $0 <docker_image_tag>" >&2
    exit 1
fi

IMAGE="$1"
TMP_DATA="$(mktemp -d -t kadr-docker-smoke-data-XXXXXX)"
TMP_MEDIA="$(mktemp -d -t kadr-docker-smoke-media-XXXXXX)"
CONTAINER_NAME="kadr-smoke-$$"

cleanup() {
    docker rm -f "${CONTAINER_NAME}" >/dev/null 2>&1 || true
    rm -rf "${TMP_DATA}" "${TMP_MEDIA}" 2>/dev/null || true
}
trap cleanup EXIT

echo "Starting smoke container '${CONTAINER_NAME}' from image '${IMAGE}'..."
docker run -d \
    --name "${CONTAINER_NAME}" \
    -p 127.0.0.1::8492 \
    -e PUID=1001 \
    -e PGID=1001 \
    -e KADR_ADMIN_USER=dockeradmin \
    -e KADR_ADMIN_PIN=4829 \
    -v "${TMP_DATA}:/data" \
    -v "${TMP_MEDIA}:/media:ro" \
    "${IMAGE}" >/dev/null

echo "Waiting for container HEALTHCHECK to report 'healthy'..."
DEADLINE=$((SECONDS + 45))
STATUS="starting"
while [ "${SECONDS}" -lt "${DEADLINE}" ]; do
    STATUS="$(docker inspect --format='{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "${CONTAINER_NAME}" 2>/dev/null || echo "missing")"
    if [ "${STATUS}" = "healthy" ]; then
        break
    fi
    RUNNING="$(docker inspect --format='{{.State.Running}}' "${CONTAINER_NAME}" 2>/dev/null || echo "false")"
    if [ "${RUNNING}" != "true" ]; then
        echo "Container exited unexpectedly before becoming healthy. Logs:" >&2
        docker logs "${CONTAINER_NAME}" >&2 || true
        exit 1
    fi
    sleep 1
done

if [ "${STATUS}" != "healthy" ]; then
    echo "Timed out waiting for container to become healthy (last status: ${STATUS}). Logs:" >&2
    docker logs "${CONTAINER_NAME}" >&2 || true
    exit 1
fi

HOST_PORT="$(docker port "${CONTAINER_NAME}" 8492/tcp | head -n1 | awk -F: '{print $NF}')"
if [ -z "${HOST_PORT}" ]; then
    echo "Failed to resolve mapped host port for 8492/tcp" >&2
    exit 1
fi

echo "Probing /api/v1/discovery on 127.0.0.1:${HOST_PORT}..."
DISCOVERY_JSON="$(curl -fsS "http://127.0.0.1:${HOST_PORT}/api/v1/discovery")"
echo "${DISCOVERY_JSON}" | grep -q '"app":"kadr"'
echo "${DISCOVERY_JSON}" | grep -q '"status":"online"'
echo "${DISCOVERY_JSON}" | grep -q '"setup_completed":true'

echo "Probing Web SPA index at /..."
INDEX_HTML="$(curl -fsS "http://127.0.0.1:${HOST_PORT}/")"
echo "${INDEX_HTML}" | grep -qi 'id="root"'

echo "Verifying bundled ffmpeg/ffprobe and non-root UID/GID (1001:1001)..."
docker exec "${CONTAINER_NAME}" ffmpeg -version >/dev/null
docker exec "${CONTAINER_NAME}" ffprobe -version >/dev/null

KADR_UID="$(docker exec "${CONTAINER_NAME}" id -u kadr)"
KADR_GID="$(docker exec "${CONTAINER_NAME}" id -g kadr)"
if [ "${KADR_UID}" != "1001" ] || [ "${KADR_GID}" != "1001" ]; then
    echo "Expected kadr user 1001:1001 inside container, got ${KADR_UID}:${KADR_GID}" >&2
    exit 1
fi

DB_UG="$(docker exec "${CONTAINER_NAME}" stat -c '%u:%g' /data/kadr.db)"
SECRET_UG="$(docker exec "${CONTAINER_NAME}" stat -c '%u:%g' /data/jwt.secret)"
SECRET_MODE="$(docker exec "${CONTAINER_NAME}" stat -c '%a' /data/jwt.secret)"
if [ "${DB_UG}" != "1001:1001" ] || [ "${SECRET_UG}" != "1001:1001" ]; then
    echo "Expected /data/kadr.db and /data/jwt.secret owned by 1001:1001, got db=${DB_UG}, secret=${SECRET_UG}" >&2
    exit 1
fi
if [ "${SECRET_MODE}" != "600" ]; then
    echo "Expected /data/jwt.secret mode 600, got ${SECRET_MODE}" >&2
    exit 1
fi

echo "Docker container smoke test passed for '${IMAGE}'!"
```

- [ ] **Step 4: Validate shell syntax, executable permissions, and YAML structure**

Run:
```bash
chmod 0755 packaging/docker/docker-entrypoint.sh packaging/docker/smoke-test.sh
sh -n packaging/docker/docker-entrypoint.sh
bash -n packaging/docker/smoke-test.sh
python3 -c 'import yaml; yaml.safe_load(open("docker-compose.yml"))'
```
Expected: All commands exit `0` with no errors.

- [ ] **Step 5: Commit Task 2**

```bash
git add .dockerignore Dockerfile docker-compose.yml packaging/docker/docker-entrypoint.sh packaging/docker/smoke-test.sh packaging/systemd/kadr.env.example
git commit -m "feat(docker): add multi-stage Dockerfile, PUID/PGID entrypoint, Compose stack, and smoke test"
```

---

### Task 3: CI Docker Smoke Gate (`ci.yml`), Multi-Arch GHCR Release Pipeline (`release.yml`) & Documentation (`README.md`)

**Files:**
- Modify: `.github/workflows/ci.yml`
- Modify: `.github/workflows/release.yml`
- Modify: `README.md`

**Interfaces:**
- Consumes:
  - `Dockerfile` (`--target release-runtime`, expecting `docker-dist/linux/${TARGETARCH}/kadr` and `docker-dist/web/`)
  - `docker-compose.yml`
  - `packaging/docker/smoke-test.sh <image_tag>`
- Produces:
  - `docker-smoke` job in `.github/workflows/ci.yml`
  - `publish-docker` job in `.github/workflows/release.yml` publishing `linux/amd64` + `linux/arm64` manifests to `ghcr.io/boody/kadr`
  - Docker Quick Install, Upgrade, and Hardware Acceleration documentation in `README.md`

- [ ] **Step 1: Add `musl-kadr-amd64` artifact upload and `docker-smoke` job to `.github/workflows/ci.yml`**

In `.github/workflows/ci.yml`:
1. At the end of `musl-verification`, upload the static binary:
```yaml
      - name: Upload static musl server binary
        uses: actions/upload-artifact@v4
        with:
          name: musl-kadr-amd64
          path: target/x86_64-unknown-linux-musl/release/kadr
          retention-days: 1
```
2. Add job `5. Docker Runtime & Healthcheck Smoke Test`:
```yaml
  # =========================================================================
  # 5. Docker Image, Entrypoint & Healthcheck Smoke Verification
  # =========================================================================
  docker-smoke:
    name: Docker Runtime & Healthcheck Smoke Test
    runs-on: ubuntu-latest
    needs: [web-ci, musl-verification]
    steps:
      - name: Checkout repository
        uses: actions/checkout@v4

      - name: Validate docker-compose.yml
        run: docker compose config -q

      - name: Download web distribution bundle
        uses: actions/download-artifact@v4
        with:
          name: web-dist
          path: docker-dist/web

      - name: Download static musl server binary
        uses: actions/download-artifact@v4
        with:
          name: musl-kadr-amd64
          path: docker-dist/linux/amd64

      - name: Prepare staged binary permissions
        run: chmod 0755 docker-dist/linux/amd64/kadr

      - name: Build release-runtime Docker image
        run: docker build --target release-runtime -t kadr:ci-smoke .

      - name: Execute container smoke test (PUID/PGID, HEALTHCHECK, Discovery, SPA, FFmpeg)
        run: ./packaging/docker/smoke-test.sh kadr:ci-smoke
```

- [ ] **Step 2: Add `packages: write`, binary artifact upload, `packages-*` pattern isolation, and `publish-docker` job to `.github/workflows/release.yml`**

In `.github/workflows/release.yml`:
1. Update top-level `permissions`:
```yaml
permissions:
  contents: write
  packages: write
```
2. In `build-linux-packages`, upload the bare static musl binary as its own short-lived artifact right after `Upload package artifacts`:
```yaml
      - name: Upload static musl binary for Docker packaging
        uses: actions/upload-artifact@v4
        with:
          name: binary-${{ matrix.arch }}
          path: target/${{ matrix.target }}/release/kadr
          retention-days: 1
```
3. In `publish-release`, add `pattern: packages-*` to `Download all release artifacts` so `binary-amd64` and `binary-arm64` are NEVER downloaded into `release-assets/`:
```yaml
      - name: Download all release artifacts
        uses: actions/download-artifact@v4
        with:
          pattern: packages-*
          path: release-assets
          merge-multiple: true
```
4. Add `publish-docker` job at the bottom of `.github/workflows/release.yml`:
```yaml
  # =========================================================================
  # 4. Build & Publish Multi-Arch Docker Image to GHCR (linux/amd64, linux/arm64)
  # =========================================================================
  publish-docker:
    name: Publish Multi-Arch Docker Image (GHCR)
    runs-on: ubuntu-latest
    needs: [build-web, build-linux-packages]
    steps:
      - name: Checkout repository
        uses: actions/checkout@v4

      - name: Compute image name and SemVer tags
        id: meta
        run: |
          TAG="${{ github.event.inputs.tag || github.ref_name }}"
          VERSION="${TAG#v}"
          IMAGE="ghcr.io/$(echo "${{ github.repository }}" | tr '[:upper:]' '[:lower:]')"
          CREATED="$(date -u +'%Y-%m-%dT%H:%M:%SZ')"

          TAGS="${IMAGE}:${TAG},${IMAGE}:${VERSION}"
          case "${TAG}" in
            *-rc*|*-beta*|*-alpha*)
              IS_PRERELEASE="true"
              ;;
            *)
              IS_PRERELEASE="false"
              MAJOR_MINOR="$(echo "${VERSION}" | cut -d. -f1-2)"
              TAGS="${TAGS},${IMAGE}:${MAJOR_MINOR},${IMAGE}:latest"
              ;;
          esac

          echo "tag=${TAG}" >> "$GITHUB_OUTPUT"
          echo "version=${VERSION}" >> "$GITHUB_OUTPUT"
          echo "image=${IMAGE}" >> "$GITHUB_OUTPUT"
          echo "tags=${TAGS}" >> "$GITHUB_OUTPUT"
          echo "created=${CREATED}" >> "$GITHUB_OUTPUT"
          echo "is_prerelease=${IS_PRERELEASE}" >> "$GITHUB_OUTPUT"

      - name: Download web distribution bundle
        uses: actions/download-artifact@v4
        with:
          name: release-web-dist
          path: docker-dist/web

      - name: Download amd64 static musl binary
        uses: actions/download-artifact@v4
        with:
          name: binary-amd64
          path: docker-dist/linux/amd64

      - name: Download arm64 static musl binary
        uses: actions/download-artifact@v4
        with:
          name: binary-arm64
          path: docker-dist/linux/arm64

      - name: Set executable permissions on staged binaries
        run: chmod 0755 docker-dist/linux/amd64/kadr docker-dist/linux/arm64/kadr

      - name: Pre-push native amd64 container smoke test
        run: |
          docker build --target release-runtime -t kadr:release-smoke .
          ./packaging/docker/smoke-test.sh kadr:release-smoke

      - name: Set up QEMU for multi-arch image assembly
        uses: docker/setup-qemu-action@v3

      - name: Set up Docker Buildx
        uses: docker/setup-buildx-action@v3

      - name: Log in to GitHub Container Registry (GHCR)
        uses: docker/login-action@v3
        with:
          registry: ghcr.io
          username: ${{ github.actor }}
          password: ${{ secrets.GITHUB_TOKEN }}

      - name: Build and push multi-arch image to GHCR
        uses: docker/build-push-action@v6
        with:
          context: .
          target: release-runtime
          platforms: linux/amd64,linux/arm64
          push: true
          tags: ${{ steps.meta.outputs.tags }}
          labels: |
            org.opencontainers.image.version=${{ steps.meta.outputs.version }}
            org.opencontainers.image.revision=${{ github.sha }}
            org.opencontainers.image.created=${{ steps.meta.outputs.created }}
          cache-from: type=gha
          cache-to: type=gha,mode=max
```

- [ ] **Step 3: Document Official Docker & Docker Compose deployment in `README.md`**

Update `README.md`:
1. Add a GHCR Docker badge in the header badge block (`[![Docker: GHCR](https://img.shields.io/badge/Docker-ghcr.io%2Fboody%2Fkadr-2496ED.svg?logo=docker&logoColor=white)](#option-1-docker--docker-compose-recommended-for-containers--nas)`).
2. Under **Quick Install for Users (Linux)**, add **Docker & Docker Compose (`ghcr.io/boody/kadr` — `linux/amd64` & `linux/arm64`)** documenting:
   - `docker compose up -d` using the repository's `docker-compose.yml` (or a standalone copy-paste snippet),
   - one-liner `docker run -d --name kadr -p 8492:8492 -e PUID=1000 -e PGID=1000 -v ./data:/data -v /path/to/media:/media:ro --restart unless-stopped ghcr.io/boody/kadr:latest`,
   - built-in `kadr --healthcheck`, `PUID`/`PGID` automatic `/data` ownership & rootless `--user` compatibility, optional `KADR_ADMIN_PIN` bootstrap, and `/dev/dri:/dev/dri` + `KADR_HWACCEL=vaapi` Intel/AMD GPU passthrough.
3. Under **Upgrading Kadr**, add a **Docker Compose / Container Upgrade** subsection (`docker compose pull && docker compose up -d` preserving `/data/kadr.db`, `/data/jwt.secret`, `/data/backups/`, and caches).
4. Under **Automated Releases & Semantic Versioning**, add step 7 noting multi-arch `linux/amd64` + `linux/arm64` container publishing to `ghcr.io/boody/kadr`.

- [ ] **Step 4: Validate workflow YAML files and run workspace tests**

Run:
```bash
python3 -c 'import yaml; yaml.safe_load(open(".github/workflows/ci.yml")); yaml.safe_load(open(".github/workflows/release.yml")); yaml.safe_load(open("docker-compose.yml"))'
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p kadr-server --test config_and_healthcheck_test
```
Expected: All YAML files parse cleanly, `cargo fmt` & `clippy` exit `0`, and `config_and_healthcheck_test` passes.

- [ ] **Step 5: Commit Task 3**

```bash
git add .github/workflows/ci.yml .github/workflows/release.yml README.md
git commit -m "ci,docs: add Docker smoke check, multi-arch GHCR release publishing, and Compose docs"
```
