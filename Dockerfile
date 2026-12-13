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
