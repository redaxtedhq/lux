#!/usr/bin/env bash
set -euo pipefail

# The release build and the browsers, each from its own cache volume. Cargo
# fingerprints dependencies by absolute path, and the checkout path changes
# every job, so the cache is reached through a fixed one (as in server.sh).
cache=/tmp/e2e-cache
mkdir -p .ci-cache/e2e
ln -sfn "$PWD/.ci-cache/e2e" "$cache"
export CARGO_HOME="$cache/cargo-home"
export CARGO_TARGET_DIR="$cache/target"
export CARGO_INCREMENTAL=0
export CARGO_TERM_COLOR=always
export ELM_HOME="$cache/elm"
# The tests look for the binary here rather than in ./target.
export LUX_E2E_BINARY="$CARGO_TARGET_DIR/release/lux"
export CI=true

if [[ -d "$CARGO_TARGET_DIR" ]] && (( $(du -sm "$CARGO_TARGET_DIR" | cut -f1) > 4000 )); then
  echo "--- :broom: Clearing oversized target directory"
  rm -rf "$CARGO_TARGET_DIR"
fi

echo "--- :pnpm: Install"
pnpm --dir web install --frozen-lockfile \
  --store-dir "$cache/pnpm/store" \
  --config.cacheDir="$cache/pnpm/cache"

# The image's browsers are for the Playwright it was built with (bootstrap.sh
# builds it with the version web/package.json pins).
installed="$(web/node_modules/.bin/playwright --version | awk '{print $2}')"
if [[ "$installed" != "${PLAYWRIGHT_VERSION:?the image sets it}" ]]; then
  echo "Playwright is $installed, but the image's browsers are for $PLAYWRIGHT_VERSION" >&2
  exit 1
fi

echo "--- :playwright: End-to-end tests"
just test-e2e
