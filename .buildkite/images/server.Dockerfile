# syntax=docker/dockerfile:1

# Rust must match the dev shell (flake.lock) and rust-version in Cargo.toml.
FROM rust:1.99.1-slim-trixie AS server

# ffmpeg: the integration tests run ffprobe on media generated with ffmpeg.
# git: build.rs stamps the commit.
RUN rustup component add clippy rustfmt \
  && apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates git just ffmpeg \
  && rm -rf /var/lib/apt/lists/* \
  && git config --system --add safe.directory '*'
