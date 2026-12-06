#!/usr/bin/env bash
set -euo pipefail

# The checkout path changes every job and Cargo fingerprints dependencies by
# absolute path, so reach the cache volume through a fixed one.
cache=/tmp/cargo-cache
mkdir -p .ci-cache/cargo
ln -sfn "$PWD/.ci-cache/cargo" "$cache"
export CARGO_HOME="$cache/home"
export CARGO_TARGET_DIR="$cache/target"
export CARGO_INCREMENTAL=0
export CARGO_TERM_COLOR=always

if [[ -d "$CARGO_TARGET_DIR" ]] && (( $(du -sm "$CARGO_TARGET_DIR" | cut -f1) > 8000 )); then
  echo "--- :broom: Clearing oversized target directory"
  rm -rf "$CARGO_TARGET_DIR"
fi

# Cache volumes are best-effort; this shows which run saved the restored one.
echo "Cargo cache: $(cat "$cache/last-success" 2>/dev/null || echo "no marker (cold or stale)")"

echo "--- :rust: Format"
just fmt-check-server
echo "--- :rust: Dependencies"
# Fail if Cargo.lock is out of date with the manifest instead of updating it.
# The lockfile is checked for the whole workspace; --target only limits downloads.
cargo fetch --locked --target "$(rustc --print host-tuple)"
echo "--- :rust: Clippy"
just lint-server
echo "--- :rust: Test"
just test-server

echo "build ${BUILDKITE_BUILD_NUMBER:-?} job ${BUILDKITE_JOB_ID:-?} at $(date -u +%FT%TZ) from $PWD" \
  > "$cache/last-success"
