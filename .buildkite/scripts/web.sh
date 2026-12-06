#!/usr/bin/env bash
set -euo pipefail

cache="$PWD/.ci-cache"
# Elm packages, downloaded by `elm make`, elm-test and elm-review alike.
export ELM_HOME="$cache/elm"

echo "--- :pnpm: Install"
# The cache dir holds pnpm's supply-chain verification results (keyed by lockfile
# content, not path); persisting it skips re-verifying an unchanged lockfile.
pnpm --dir web install --frozen-lockfile \
  --store-dir "$cache/pnpm/store" \
  --config.cacheDir="$cache/pnpm/cache"

echo "--- :elm: Format"
just fmt-check-web
echo "--- :elm: Typecheck"
just check-web
echo "--- :elm: Lint"
just lint-web
echo "--- :elm: Test"
just test-web
echo "--- :vite: Build"
just build-web
