use axum::{routing::get, Json, Router};
use kadr_server::config::{AppConfig, EnvOverrides};
use kadr_server::healthcheck::{build_discovery_probe_url, probe_discovery, run_healthcheck};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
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

    let cfg = AppConfig::resolve_startup_config(None, &env, &missing_local, &missing_sys).unwrap();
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

    run_healthcheck(&cfg)
        .await
        .expect("valid kadr discovery must pass");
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

#[tokio::test]
async fn cli_healthcheck_binary_exits_0_when_healthy_and_1_when_closed() {
    let tmp = TempDir::new().unwrap();
    let cfg_path = tmp.path().join("kadr.toml");
    std::fs::write(&cfg_path, "").unwrap();

    let ok_app = Router::new().route(
        "/api/v1/discovery",
        get(|| async {
            Json(json!({
                "app": "kadr",
                "server_id": "cli-test-id",
                "name": "Kadr",
                "version": "0.7.0",
                "protocol_version": 1,
                "port": 8492,
                "setup_completed": true,
                "status": "online"
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        axum::serve(listener, ok_app).await.unwrap();
    });

    let bin = env!("CARGO_BIN_EXE_kadr");

    let tmp_dir_ok = tmp.path().to_path_buf();
    let cfg_path_ok = cfg_path.clone();
    let ok_out = tokio::task::spawn_blocking(move || {
        Command::new(bin)
            .arg("--healthcheck")
            .current_dir(&tmp_dir_ok)
            .env("KADR_CONFIG", &cfg_path_ok)
            .env("KADR_HOST", "0.0.0.0")
            .env("KADR_PORT", port.to_string())
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env("http_proxy", "http://127.0.0.1:1")
            .output()
            .expect("failed to execute kadr --healthcheck")
    })
    .await
    .unwrap();
    assert!(
        ok_out.status.success(),
        "expected exit 0, got {:?}, stderr: {}",
        ok_out.status.code(),
        String::from_utf8_lossy(&ok_out.stderr)
    );
    assert!(
        !tmp.path().join("data").exists(),
        "--healthcheck must not initialize data directory or SQLite"
    );

    handle.abort();
    let _ = handle.await;

    let tmp2 = TempDir::new().unwrap();
    let cfg_path2 = tmp2.path().join("kadr.toml");
    std::fs::write(&cfg_path2, "").unwrap();
    let fail_out = tokio::task::spawn_blocking(move || {
        Command::new(bin)
            .arg("--healthcheck")
            .current_dir(tmp2.path())
            .env("KADR_CONFIG", &cfg_path2)
            .env("KADR_HOST", "127.0.0.1")
            .env("KADR_PORT", port.to_string())
            .output()
            .expect("failed to execute kadr --healthcheck on closed port")
    })
    .await
    .unwrap();
    assert_eq!(
        fail_out.status.code(),
        Some(1),
        "expected exit 1 on closed port, stderr: {}",
        String::from_utf8_lossy(&fail_out.stderr)
    );
    let stderr = String::from_utf8_lossy(&fail_out.stderr);
    assert!(
        stderr.contains("kadr healthcheck failed:"),
        "expected diagnostic on stderr, got: {stderr}"
    );
}
