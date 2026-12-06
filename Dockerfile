# syntax=docker/dockerfile:1

# Lūx in one image: the server, with the web app embedded, and ffprobe.
#
#   docker build --build-arg LUX_COMMIT="$(git rev-parse --short HEAD)" -t lux:local .
#
# `just docker-build` does this, and `just docker-smoke` tests the result. It
# builds for the platform it runs on (CI builds linux/amd64). Versions must
# match the dev shell (flake.lock) and the CI images (.buildkite/images/):
# Rust, Node, pnpm, Elm and FFmpeg.

# ── ffprobe ──────────────────────────────────────────────────────────────────
# Built from FFmpeg's release tarball at the flake's version, with FFmpeg's own
# demuxers, parsers and decoders and no external libraries but zlib and bzip2
# (for compressed Matroska tracks): 16 MB, where Debian's ffmpeg package adds
# 400. Nothing here is GPL, so the build is LGPL. Its reports match the flake's
# full ffprobe (see "Deployment" in docs/architecture.md).
FROM debian:trixie-slim AS ffprobe

RUN apt-get update \
  && apt-get install -y --no-install-recommends \
    gcc libc6-dev make nasm pkg-config xz-utils zlib1g-dev libbz2-dev \
  && rm -rf /var/lib/apt/lists/*

# The checksum of https://ffmpeg.org/releases/ffmpeg-9.0.2.tar.xz, whose
# signature (the .asc beside it) checks out against FFmpeg's release key,
# FCF9 86EA 15E6 E293 A564  4F10 B432 2F04 D676 58D8. Bump both with the flake.
ADD --checksum=sha256:8c3850283eb25fa026482078a04051e0be17347b09ef81a0849bec15a96e002e \
  https://ffmpeg.org/releases/ffmpeg-9.0.2.tar.xz /tmp/ffmpeg.tar.xz

WORKDIR /tmp/ffmpeg
RUN tar -xJf /tmp/ffmpeg.tar.xz --strip-components=1 \
  && ./configure \
    --prefix=/opt/ffmpeg \
    --disable-autodetect --enable-zlib --enable-bzlib \
    --disable-programs --enable-ffprobe \
    --disable-doc --disable-debug --disable-network \
    --disable-avdevice --disable-avfilter --disable-swscale \
    --disable-encoders --disable-muxers --disable-hwaccels --disable-devices \
    --disable-protocols --enable-protocol=file --enable-protocol=pipe \
  && make -j"$(nproc)" \
  && make install \
  && /opt/ffmpeg/bin/ffprobe -hide_banner -version

# ── The web app ──────────────────────────────────────────────────────────────
FROM node:26.14.0-trixie-slim AS web

# pnpm must match "packageManager" in web/package.json. Elm fetches its
# packages over HTTPS, so it needs the CA certificates.
RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates \
  && rm -rf /var/lib/apt/lists/* \
  && npm install -g pnpm@12.9.0 elm@0.19.2-0 \
  && rm -rf /root/.npm

WORKDIR /src/web
COPY web/package.json web/pnpm-lock.yaml web/.npmrc ./
RUN pnpm install --frozen-lockfile

# Vite compiles the TypeScript without checking it (`just check-web` does that),
# reading the tsconfig files for how.
COPY web/elm.json web/index.html web/vite.config.ts web/tsconfig*.json ./
COPY web/public public
COPY web/src src
RUN pnpm build

# ── The server ───────────────────────────────────────────────────────────────
# Rust must match rust-version in Cargo.toml.
FROM rust:1.99.1-slim-trixie AS server

WORKDIR /src

# The dependencies first, in a layer that only the manifests and Cargo.lock
# change, built against a stand-in crate that's thrown away afterwards.
COPY Cargo.toml Cargo.lock ./
COPY server/Cargo.toml server/
RUN mkdir server/src \
  && echo 'fn main() {}' > server/src/main.rs \
  && touch server/src/lib.rs \
  && cargo build --release --locked \
  && rm -rf server/src target/release/lux target/release/.fingerprint/lux-* \
    target/release/deps/lux-* target/release/deps/liblux-*

# build.rs reads /VERSION, and takes the commit from LUX_COMMIT, since there's
# no .git here. The web app is embedded from web/dist.
COPY VERSION ./
COPY server/build.rs server/
COPY server/migrations server/migrations
COPY server/src server/src
COPY --from=web /src/web/dist web/dist
ARG LUX_COMMIT=""
RUN cargo build --release --locked \
  && cp target/release/lux /usr/local/bin/lux

# ── The image ────────────────────────────────────────────────────────────────
FROM debian:trixie-slim

# tini is PID 1: it passes `docker stop`'s SIGTERM on to lux and reaps any
# process left without a parent. lux runs as 1000:1000, which owns /data;
# `--user` picks another (see the README on permissions).
RUN apt-get update \
  && apt-get install -y --no-install-recommends tini \
  && rm -rf /var/lib/apt/lists/* \
  && groupadd --gid 1000 lux \
  && useradd --uid 1000 --gid 1000 --no-create-home --home-dir /nonexistent \
    --shell /usr/sbin/nologin lux \
  && mkdir /data \
  && chown 1000:1000 /data

COPY --from=ffprobe /opt/ffmpeg/bin/ffprobe /usr/local/bin/ffprobe
COPY --from=server /usr/local/bin/lux /usr/local/bin/lux

ENV LUX_HOST=0.0.0.0 \
  LUX_PORT=8040 \
  LUX_DATABASE_PATH=/data/lux.db \
  LUX_FFPROBE_PATH=/usr/local/bin/ffprobe

ARG LUX_COMMIT=""
LABEL org.opencontainers.image.title="Lūx" \
  org.opencontainers.image.description="Insight into the media files in your libraries" \
  org.opencontainers.image.source="https://github.com/redaxtedhq/lux" \
  org.opencontainers.image.revision="${LUX_COMMIT}"

USER 1000:1000
VOLUME ["/data"]
EXPOSE 8040

# `lux healthcheck` asks the server for /api/health on LUX_HOST and LUX_PORT,
# so the image needs no curl.
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --start-interval=1s --retries=3 \
  CMD ["lux", "healthcheck"]

# -s: still the reaper when something else is PID 1 (`docker run --init`).
ENTRYPOINT ["/usr/bin/tini", "-s", "--"]
CMD ["lux"]
