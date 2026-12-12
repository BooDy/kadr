# Official Multi-Arch Docker Image, Compose Stack & GHCR Publishing (`v0.7` Part 2)

- **Date:** 2026-12-12
- **Milestone:** `v0.7.0` — Part 2 of 2 (completing `v0.7.0` alongside Part 1 Online SQLite Backup/Restore & Orphan Cache GC)
- **Status:** Draft for User Spec Review

---

## 1. Goal & Scope

Deliver an official, turnkey, production-hardened container deployment experience for Kadr (`ghcr.io/boody/kadr`) across **`linux/amd64`** and **`linux/arm64`** (including Raspberry Pi 4/5, NAS appliances, and homelab servers), while preserving Kadr's zero-C-dependency static `musl` binary baseline and strict $\le 30\text{ MB}$ server RSS footprint.

### Core Deliverables
1. **Container-First Environment & CLI Healthcheck Support (`kadr-server`):**
   - Automatic `database_path` alignment with `KADR_DATA_DIR` (`<data_dir>/kadr.db`) when no explicit `database_path` was set in TOML or `KADR_DB_PATH`, preventing ephemeral container rootfs writes when running purely from environment variables.
   - New optional environment overrides: `KADR_DB_PATH`, `KADR_HWACCEL` (`none` | `vaapi` | `nvenc`), and `KADR_TRANSCODE_TEMP_DIR`.
   - Built-in `kadr --healthcheck` CLI probe querying `http://127.0.0.1:<port>/api/v1/discovery` with a 3-second timeout and validating `"app": "kadr"` + `"status": "online"` so the runtime container image requires neither `curl` nor `wget`.
2. **Dual-Target Multi-Stage `Dockerfile`, `.dockerignore` & Privilege-Dropping Entrypoint:**
   - `debian:bookworm-slim` runtime base bundling `ffmpeg`/`ffprobe`, `ca-certificates`, `tzdata`, `gosu`, and (`amd64` only) `mesa-va-drivers` + `i965-va-driver` for `/dev/dri` Intel/AMD VA-API hardware transcoding.
   - `packaging/docker/docker-entrypoint.sh` supporting default `kadr` (`1000:1000`), LinuxServer/Jellyfin-style `PUID`/`PGID` overrides (fixing `/data` ownership without ever touching `/media`, and auto-joining supplemental `/dev/dri/renderD*` GIDs for zero-friction VA-API access), and rootless `--user <uid>:<gid>` execution.
   - Dual final stages sharing `runtime-base`:
     - `release-runtime`: fast (~60–90s) multi-arch image assembly in GitHub Actions reusing the verified static `musl` binaries and `web/dist` bundle.
     - `runtime` (default final stage): self-contained multi-stage source build (`node:20-bookworm-slim` + `rust:1-bookworm` targeting `*-unknown-linux-musl`) so `docker build -t kadr .` and `docker compose up --build` work out of the box from a fresh `git clone`.
3. **Turnkey `docker-compose.yml` & Container Smoke Test Script:**
   - Root `docker-compose.yml` configured for `ghcr.io/boody/kadr:latest` with `/data`, `/media:ro`, `PUID`/`PGID`/`TZ`, optional `KADR_ADMIN_PIN` headless bootstrap, and commented 1-block `/dev/dri` VA-API hardware acceleration.
   - Reusable `packaging/docker/smoke-test.sh` verifying container startup, `PUID`/`PGID` file ownership (`kadr.db` and `0600` `jwt.secret`), Docker `HEALTHCHECK` (`healthy`), `/api/v1/discovery`, SPA `/` delivery, and `ffmpeg`/`ffprobe` availability.
4. **CI Smoke Gate (`ci.yml`), Multi-Arch GHCR Publishing (`release.yml`) & Documentation (`README.md`):**
   - `docker-smoke` job in `.github/workflows/ci.yml` gating every push/PR to `main`.
   - `publish-docker` job in `.github/workflows/release.yml` publishing multi-arch (`linux/amd64`, `linux/arm64`) manifests to `ghcr.io/boody/kadr` with SemVer tags (`0.7.0`, `0.7`, `v0.7.0`, and `latest` on stable releases; exact tag only on `-rc`/`-beta`/`-alpha` prereleases) using built-in `GITHUB_TOKEN` (`packages: write`).
   - Updated `README.md` (GHCR badge, Docker Compose & `docker run` Quick Install, Upgrading, and VA-API notes).

### Explicit Non-Goals
- No new Rust crate dependencies in `Cargo.lock`, no new npm packages, and no SQLite schema migrations.
- No `:edge` / `:main` pushes on every commit to `main` (CI runs local smoke verification; registry pushes occur only on `v*` release tags).
- No proprietary NVIDIA CUDA libraries baked into the base image (NVIDIA container toolkit injects NVENC libraries from the host at runtime when `NVIDIA_DRIVER_CAPABILITIES=compute,video,utility` is configured by the operator).

---

## 2. Architecture & Component Design

### 2.1 Environment Overrides & Config Precedence (`crates/kadr-server/src/config.rs` & `main.rs`)

Extract pure, unit-testable configuration resolution helpers in `crates/kadr-server/src/config.rs`:

```rust
pub struct EnvOverrides {
    pub config_path: Option<PathBuf>,
    pub host: Option<String>,
    pub port: Option<String>,
    pub data_dir: Option<PathBuf>,
    pub db_path: Option<PathBuf>,
    pub hwaccel: Option<String>,
    pub transcode_temp_dir: Option<PathBuf>,
}
```

**Resolution Rules (`AppConfig::load_with_env` / `apply_env_overrides`):**
1. **Base config loading (unchanged order):**
   - Explicit `--config <path>` CLI flag (errors if missing).
   - Else first existing file among `$KADR_CONFIG`, `./kadr.toml`, `/etc/kadr/kadr.toml`.
   - Else `AppConfig::default()`.
   - Track whether `[storage].database_path` was explicitly specified in a loaded TOML file (`has_explicit_toml_db_path: bool`), determined by inspecting the parsed `toml::Value` for `storage.database_path` before deserializing into `AppConfig` (so even if a TOML file omits `[storage]`, `KADR_DATA_DIR` still moves `kadr.db` cleanly into `<data_dir>/kadr.db`).
2. **Environment variable overrides:**
   - `KADR_HOST` (non-empty trimmed) $\to$ `config.server.host`.
   - `KADR_PORT` (valid `u16`, `1..=65535`) $\to$ `config.server.port` (logs a `warn!` if unparseable or `0`, preserving existing behavior of not crashing on empty env vars unless invalid).
   - `KADR_DATA_DIR` (non-empty trimmed) $\to$ `config.server.data_dir = PathBuf::from(val)`.
   - `KADR_DB_PATH` (non-empty trimmed) $\to$ `config.storage.database_path = PathBuf::from(val)`.
   - **Automatic `database_path` derivation:** If `KADR_DB_PATH` is **not** set and `!has_explicit_toml_db_path`, set:
     ```rust
     config.storage.database_path = config.server.data_dir.join("kadr.db");
     ```
     - *Effect on default native runs (`data_dir = "./data"`, no TOML):* `./data/kadr.db` (100% identical to previous behavior).
     - *Effect on systemd `.deb` installs (`/etc/kadr/kadr.toml` defines `database_path = "/var/lib/kadr/kadr.db"`):* `/var/lib/kadr/kadr.db` (100% identical).
     - *Effect on Docker env-only runs (`KADR_DATA_DIR=/data`, no TOML):* `/data/kadr.db` (automatically persisted inside `/data` alongside `/data/jwt.secret`, `/data/server.id`, `/data/backups/`, and caches).
   - `KADR_HWACCEL` (non-empty trimmed lowercase: `"none"`, `"vaapi"`, or `"nvenc"`) $\to$ `config.transcoding.hwaccel`; logs a `warn!` if unrecognized and keeps the existing setting.
   - `KADR_TRANSCODE_TEMP_DIR` (non-empty trimmed) $\to$ `config.transcoding.temp_dir = PathBuf::from(val)`.

### 2.2 Built-In CLI Healthcheck (`kadr --healthcheck`)

Add a dedicated `crates/kadr-server/src/healthcheck.rs` module and `--healthcheck` CLI flag in `crates/kadr-server/src/main.rs`:

```rust
#[derive(Parser, Debug)]
#[command(name = "kadr", about = "Kadr Media Server", version)]
struct Args {
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// Probe the local Kadr HTTP server (/api/v1/discovery) and exit 0 if healthy or 1 if unhealthy.
    #[arg(long)]
    healthcheck: bool,
}
```

**Execution Flow:**
1. Before initializing tracing subscribers (or with quiet stderr-only errors) and **before** opening SQLite or binding ports, if `args.healthcheck` is `true`:
   - Resolve `config` using the exact same `--config` + env override logic (`config.server.host` and `config.server.port`).
   - Compute probe host: if `config.server.host` is `"0.0.0.0"`, `"::"`, `"[::]"`, or empty, connect to `"127.0.0.1"`; if IPv6 loopback `"::1"`, format `"[::1]"`; otherwise use `config.server.host`.
   - Call `healthcheck::probe_discovery(&url, Duration::from_secs(3)).await`:
     - Builds a `reqwest::Client` with `timeout(Duration::from_secs(3))` and `no_proxy()` (critical so container `HTTP_PROXY` / `ALL_PROXY` environment variables set for TMDb/OpenSubtitles never intercept `127.0.0.1` loopback healthchecks!).
     - Sends `GET http://<probe_host>:<port>/api/v1/discovery`.
     - Requires HTTP `200 OK` and JSON fields `app == "kadr"` and `status == "online"`.
   - On `Ok(())`, return `Ok(())` (process exit `0`).
   - On `Err(msg)`, write `eprintln!("kadr healthcheck failed: {msg}")` and `std::process::exit(1)`.

### 2.3 Container Entrypoint & UID/GID Privilege Model (`packaging/docker/docker-entrypoint.sh`)

POSIX `#!/bin/sh` (`set -eu`) script installed at `/usr/local/bin/docker-entrypoint.sh`:

1. **Default Paths Preparation:**
   - Reads `DATA_DIR="${KADR_DATA_DIR:-/data}"` and `TRANSCODE_TMP="${KADR_TRANSCODE_TEMP_DIR:-/tmp/kadr/transcodes}"`.
2. **Rootless Bypass (`$(id -u) != 0`):**
   - If the operator explicitly started the container with `--user 1005:1005` (or Kubernetes `runAsNonRoot: true`), skip `groupmod`/`usermod`/`chown`/`gosu`.
   - Ensure `"$TRANSCODE_TMP"` exists (`mkdir -p "$TRANSCODE_TMP"`), verify `"$DATA_DIR"` is writable (emitting a clear actionable diagnostic message if not), and `exec /usr/local/bin/kadr "$@"`.
3. **Standard Privilege-Drop Mode (`$(id -u) = 0`):**
   - Validate `PUID="${PUID:-1000}"` and `PGID="${PGID:-1000}"` are positive/non-negative numeric IDs (`[0-9]+`); fail fast with a clear error message if non-numeric.
   - Create/update the `kadr` group and user to match `PGID` and `PUID` (handling collisions gracefully if another system group in `/etc/group` already holds `PGID`, e.g., `groupmod -o -g "$PGID" kadr` and `usermod -o -u "$PUID" -g "$PGID" kadr`).
   - Create `"$DATA_DIR"` and `"$TRANSCODE_TMP"` if missing.
   - Ownership reconciliation (strictly scoped to `"$DATA_DIR"` and `"$TRANSCODE_TMP"` — **never touches `/media` or any library mount**):
     - Always `chown -R "${PUID}:${PGID}" "$TRANSCODE_TMP"`.
     - For `"$DATA_DIR"`: check top-level `"$DATA_DIR"` (and `"$DATA_DIR/kadr.db"` if present) via `stat -c '%u:%g'`; run `chown -R "${PUID}:${PGID}" "$DATA_DIR"` when ownership differs from `${PUID}:${PGID}`, avoiding slow recursive `chown` across tens of thousands of cached thumbnails on routine restarts when ownership already matches.
   - **Automatic `/dev/dri` VA-API Render Group Detection:**
     - Loop over `/dev/dri/renderD*` and `/dev/dri/card*` if `/dev/dri` is mounted: read device numeric GID via `stat -c '%g'`. For any non-zero device GID that `kadr` is not yet a member of, create a synthetic group (`kadr-dri-<gid>`) if no group exists for that GID and add `kadr` (`usermod -a -G <group> kadr`). This lets `/dev/dri:/dev/dri` work out of the box on Ubuntu, Debian, Fedora, Arch, and Unraid hosts regardless of whether the host's `render` group is GID `109`, `989`, or `44`.
   - Drop privileges cleanly and replace PID 1:
     - If `$#` is 0 or `$1` starts with `-` (e.g. `--config /data/kadr.toml`), run `exec gosu kadr /usr/local/bin/kadr "$@"`.
     - Otherwise (if operator ran `docker run --rm ghcr.io/boody/kadr ffmpeg -version` or `sh`), run `exec gosu kadr "$@"` so standard `docker run <image> <cmd>` ergonomics work seamlessly. *(Note: using user name `kadr` rather than numeric `${PUID}:${PGID}` with `gosu` ensures supplemental `/dev/dri` groups from `/etc/group` are initialized via `initgroups(3)`!)*

### 2.4 Dual-Target Multi-Stage `Dockerfile` & `.dockerignore`

#### Root `.dockerignore`
Excludes everything unnecessary for compilation while keeping all Cargo workspace members, `tests/` (referenced by `[[test]]` entries in `crates/kadr-server/Cargo.toml`), `web/`, `packaging/docker/`, and optional CI `docker-dist/`:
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

# Docs & non-docker packaging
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
*(Note: `tests/` is intentionally kept in the Docker build context because `crates/kadr-server/Cargo.toml` declares `[[test]] path = "../../tests/e2e_*.rs"`, which Cargo validates when parsing `crates/kadr-server/Cargo.toml` during `docker build .`.)*

#### Root `Dockerfile` Stages
1. **`web-builder` (`FROM --platform=$BUILDPLATFORM node:20-bookworm-slim AS web-builder`):**
   - `WORKDIR /build/web`
   - `COPY web/package.json web/package-lock.json ./`
   - `RUN npm ci --no-audit --no-fund`
   - `COPY web/ ./`
   - `RUN npm run build`
2. **`rust-builder` (`FROM rust:1-bookworm AS rust-builder`):**
   - `ARG TARGETARCH`
   - Installs `musl-tools` via `apt-get`, maps `amd64 -> x86_64-unknown-linux-musl` and `arm64 -> aarch64-unknown-linux-musl`, runs `rustup target add "$RUST_TARGET"`, compiles `cargo build -p kadr-server --bin kadr --target "$RUST_TARGET" --release`, strips symbols (`strip`), and places the static binary at `/out/kadr`.
3. **`runtime-base` (`FROM debian:bookworm-slim AS runtime-base`):**
   - `ARG TARGETARCH`
   - Installs `ca-certificates`, `tzdata`, `ffmpeg`, `gosu`, plus on `amd64`: `mesa-va-drivers` and `i965-va-driver` (`--no-install-recommends`), cleans `/var/lib/apt/lists/*`.
   - Creates `kadr` group (`1000`) and `kadr` user (`1000`, `/nonexistent` home or `/data`, `/usr/sbin/nologin`), creates `/data`, `/media`, `/tmp/kadr/transcodes`, `/usr/share/kadr/web`.
   - Copies `packaging/docker/docker-entrypoint.sh` to `/usr/local/bin/docker-entrypoint.sh` (`0755`).
   - Sets `ENV`, `EXPOSE 8492`, `VOLUME ["/data"]`, OCI `LABEL`s, `HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 CMD ["/usr/local/bin/kadr", "--healthcheck"]`, and `ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]`.
4. **`release-runtime` (`FROM runtime-base AS release-runtime`):**
   - `ARG TARGETARCH`
   - `COPY --chmod=0755 docker-dist/linux/${TARGETARCH}/kadr /usr/local/bin/kadr`
   - `COPY docker-dist/web/ /usr/share/kadr/web/`
5. **`runtime` (`FROM runtime-base AS runtime` — default final stage):**
   - `COPY --from=rust-builder --chmod=0755 /out/kadr /usr/local/bin/kadr`
   - `COPY --from=web-builder /build/web/dist/ /usr/share/kadr/web/`

### 2.5 Turnkey `docker-compose.yml`

Root `docker-compose.yml`:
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

### 2.6 CI Smoke Gate & Release GHCR Workflow

1. **Reusable Container Smoke Test (`packaging/docker/smoke-test.sh`):**
   - Accepts `<image_tag>` as `$1`.
   - Creates a temporary host directory (`mktemp -d`), starts a container (`docker run -d`) mapping `127.0.0.1::8492` (ephemeral host port) with `-e PUID=1001 -e PGID=1001 -e KADR_ADMIN_USER=dockeradmin -e KADR_ADMIN_PIN=4829 -v "$TMP_DATA:/data"`.
   - Polls `docker inspect --format='{{.State.Health.Status}}'` until `healthy` (timeout 45s; dumps `docker logs` on failure).
   - Verifies:
     - `GET http://127.0.0.1:<host_port>/api/v1/discovery` returns `"app":"kadr"`, `"status":"online"`, `"setup_completed":true`.
     - `GET http://127.0.0.1:<host_port>/` returns HTTP `200` containing `<div id="root">`.
     - `docker exec <cid> id -u kadr` equals `1001` and the running `kadr` process UID is `1001` (non-root).
     - `docker exec <cid> ffmpeg -version` and `docker exec <cid> ffprobe -version` succeed.
     - `$TMP_DATA/kadr.db` and `$TMP_DATA/jwt.secret` exist, are owned by `1001:1001`, and `jwt.secret` has `600` mode.
   - Always cleans up container and temp dir in an `EXIT` trap.

2. **`.github/workflows/ci.yml` Additions:**
   - In `musl-verification`, upload `target/x86_64-unknown-linux-musl/release/kadr` as artifact `musl-kadr-amd64` (`retention-days: 1`).
   - Add `docker-smoke` job (`needs: [web-ci, musl-verification]`):
     - Downloads `web-dist` $\to$ `docker-dist/web` and `musl-kadr-amd64` $\to$ `docker-dist/linux/amd64/kadr`.
     - Validates `docker compose config -q`.
     - Builds `docker build --target release-runtime -t kadr:ci-smoke .`.
     - Executes `./packaging/docker/smoke-test.sh kadr:ci-smoke`.

3. **`.github/workflows/release.yml` Additions:**
   - Top-level `permissions`:
     ```yaml
     permissions:
       contents: write
       packages: write
     ```
   - In `build-linux-packages`, add a second `actions/upload-artifact@v4` step uploading `target/${{ matrix.target }}/release/kadr` under `name: binary-${{ matrix.arch }}` (`retention-days: 1`). Ensure `publish-release`'s `download-artifact` uses `pattern: packages-*` so `release-assets/` continues to contain only the `.tar.gz` and `.deb` packages for `SHA256SUMS.txt` and GitHub Releases!
   - Add `publish-docker` job (`needs: [build-web, build-linux-packages]`):
     - Downloads `release-web-dist` $\to$ `docker-dist/web`, `binary-amd64` $\to$ `docker-dist/linux/amd64/kadr`, `binary-arm64` $\to$ `docker-dist/linux/arm64/kadr`, `chmod +x docker-dist/linux/*/kadr`.
     - Runs a native `linux/amd64` pre-push smoke gate: `docker build --target release-runtime -t kadr:release-smoke .` + `./packaging/docker/smoke-test.sh kadr:release-smoke` so broken images can **never** be pushed to GHCR.
     - Sets up QEMU + Buildx, logs into `ghcr.io` (`docker/login-action@v3` with `GITHUB_TOKEN`).
     - Computes tags cleanly:
       - Lowercase image repo: `IMAGE="ghcr.io/$(echo "${{ github.repository }}" | tr '[:upper:]' '[:lower:]')"` (`ghcr.io/boody/kadr`).
       - Always tags `${IMAGE}:${TAG}` (e.g. `v0.7.0`) and `${IMAGE}:${VERSION}` (e.g. `0.7.0`).
       - If not a prerelease (`-rc`, `-beta`, `-alpha`), also tags `${IMAGE}:${MAJOR_MINOR}` (e.g. `0.7`) and `${IMAGE}:latest`.
     - Runs `docker/build-push-action@v6` (`target: release-runtime`, `platforms: linux/amd64,linux/arm64`, `push: true`, OCI annotations/labels, GHA BuildKit cache).

---

## 3. Error Handling & Edge Cases

- **`HTTP_PROXY` / `HTTPS_PROXY` in Container Environment:** Operators who route outbound TMDb/OpenSubtitles requests through an HTTP proxy won't break `kadr --healthcheck` because `reqwest::Client::builder().no_proxy()` bypasses proxy env vars for loopback `127.0.0.1`.
- **Read-Only Media Mounts (`/media:ro`):** `docker-entrypoint.sh` strictly restricts `chown` to `$KADR_DATA_DIR` and `$KADR_TRANSCODE_TEMP_DIR`, so read-only NFS/SMB/bind mounts at `/media:ro` never trigger `Read-only file system` startup failures.
- **Pre-Existing Host GID Collisions (`PGID` = `20` `dialout` or `100` `users`):** `groupmod -o -g "$PGID" kadr` and `usermod -o -u "$PUID" -g "$PGID" kadr` use `-o` (`--non-unique`), so assigning `PGID=100` (common on Synology/Unraid where `users` is GID `100`) succeeds cleanly without `groupmod: GID '100' already exists` errors.
- **Supplemental `/dev/dri` Group Inheritance:** `gosu kadr ...` (by username rather than numeric `PUID:PGID`) invokes `initgroups("kadr", pgid)`, preserving supplemental `/dev/dri` render/video groups added during entrypoint setup.
- **`publish-release` Artifact Pattern Isolation:** Filtering `publish-release`'s `actions/download-artifact@v4` with `pattern: packages-*` guarantees `binary-amd64` / `binary-arm64` artifacts used by `publish-docker` never leak into `release-assets/SHA256SUMS.txt` or GitHub Release attachments.

---

## 4. Testing & Verification Strategy

1. **Rust Unit & Integration Tests (`crates/kadr-server`):**
   - `config` env-override tests:
     - Default config + `KADR_DATA_DIR=/data` $\to$ `server.data_dir == "/data"` and `storage.database_path == "/data/kadr.db"`.
     - TOML file with `[server]` only (no `[storage].database_path`) + `KADR_DATA_DIR=/data` $\to$ `storage.database_path == "/data/kadr.db"`.
     - TOML file with explicit `storage.database_path = "/var/lib/kadr/custom.db"` + `KADR_DATA_DIR=/data` $\to$ preserves `"/var/lib/kadr/custom.db"`.
     - Explicit `KADR_DB_PATH=/custom/kadr.db` wins over both TOML and `KADR_DATA_DIR`.
     - `KADR_HWACCEL` (`vaapi`, `nvenc`, `none`, invalid fallback) and `KADR_TRANSCODE_TEMP_DIR` resolution.
   - `healthcheck` tests:
     - Ephemeral local `TcpListener` / Axum router returning valid `/api/v1/discovery` JSON (`app: "kadr"`, `status: "online"`) $\to$ `probe_discovery` returns `Ok(())`.
     - Non-200 status, wrong `app` field, or closed local port $\to$ `probe_discovery` returns `Err(...)`.
     - Host normalization (`0.0.0.0` $\to$ `127.0.0.1`, `::` $\to$ `127.0.0.1`, `::1` $\to$ `[::1]`).
2. **Script & YAML Validation:**
   - `sh -n packaging/docker/docker-entrypoint.sh` and `bash -n packaging/docker/smoke-test.sh`.
   - `docker compose config -q` (if Docker Compose plugin is installed) / YAML structural checks on `docker-compose.yml`, `.github/workflows/ci.yml`, and `.github/workflows/release.yml`.
3. **Full Workspace Regression Suite:**
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - `npm --prefix web test -- --run` and `npm --prefix web run build`
