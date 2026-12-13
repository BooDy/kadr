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
