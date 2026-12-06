# Lūx development commands. Run `just` to list them.
#
# This file is the one entry point for both toolchains (cargo for the server,
# pnpm + elm for the web app). Recipes stop at the first failing command.

set shell := ["bash", "-euo", "pipefail", "-c"]

oxfmt := "web/node_modules/.bin/oxfmt"
oxlint := "web/node_modules/.bin/oxlint"
tsc := "web/node_modules/.bin/tsc"
elm_dirs := "web/src web/tests web/review/src"

# List all recipes
default:
    @just --list --unsorted

# ── Develop ───────────────────────────────────────────────────────────────

# Install web dependencies (first run, or after pulling dependency changes)
setup:
    pnpm --dir web install

# Install the browser the Playwright MCP server drives, into web/.playwright-browsers
setup-browser:
    # With the MCP server's own Playwright, so the browser build is the one it expects.
    web/node_modules/@playwright/mcp/node_modules/.bin/playwright install chromium

# Install the browsers the end-to-end tests run in, into web/.playwright-browsers
setup-e2e:
    web/node_modules/.bin/playwright install chromium firefox webkit

# Run the server and the web app together; open http://localhost:5173
dev: (_require "watchexec" "cargo" "pnpm" "elm")
    #!/usr/bin/env bash
    set -euo pipefail
    # If either half exits, stop the other: a web app with no server behind it
    # looks like it works until the first API call.
    trap 'kill 0' EXIT
    just dev-server &
    just dev-web &
    wait -n

# Run only the server, restarting it when server code changes
dev-server: (_require "watchexec" "cargo")
    watchexec --restart --watch server --exts rs,toml,sql -- cargo run

# Run only the Vite dev server, which proxies /api to the server
dev-web: (_require "pnpm" "elm")
    pnpm --dir web dev

# ── Build ─────────────────────────────────────────────────────────────────

# Build the release binary, with the web app embedded
build: build-web
    cargo build --release

# Build the web app into web/dist
build-web:
    pnpm --dir web build

# Build, then run the release binary
run: build
    ./target/release/lux

# ── Check ─────────────────────────────────────────────────────────────────

# Everything CI checks but the image (see docker-smoke): formats, lints, types, tests, the release build, end-to-end tests
ci: fmt-check lint check test build test-e2e

# Type-check the server and the web app
check: check-server check-web

# Type-check the server
check-server:
    cargo check --all-targets

# Type-check the web app: the Elm, and the TypeScript (both projects)
check-web:
    cd web && elm make src/Main.elm --output=/dev/null
    {{ tsc }} --build web

# Lint everything; warnings fail
lint: lint-server lint-web

# Lint the server; warnings fail
lint-server:
    cargo clippy --all-targets -- -D warnings

# Lint the web app, plus the TypeScript, JSON, CSS and Markdown repo-wide
lint-web:
    cd web && elm-review
    {{ oxlint }} --deny-warnings .

# Lint everything and apply automatic fixes
lint-fix:
    cargo clippy --all-targets --fix --allow-dirty
    cd web && elm-review --fix-all-without-prompt
    {{ oxlint }} --fix .

# Format everything
fmt:
    cargo fmt
    elm-format --yes {{ elm_dirs }}
    {{ oxfmt }} .

# Check formatting without changing files
fmt-check: fmt-check-server fmt-check-web

# Check the server's formatting
fmt-check-server:
    cargo fmt --check

# Check the web app's formatting, plus the TypeScript, JSON, CSS and Markdown repo-wide
fmt-check-web:
    elm-format --validate {{ elm_dirs }}
    {{ oxfmt }} --check .

# Run all tests once
test: test-server test-web

# Run server tests; extra arguments go to `cargo test`
test-server *args:
    cargo test {{ args }}

# Run web tests; extra arguments go to `elm-test`
test-web *args:
    cd web && elm-test {{ args }}

# Build the release binary, then run the end-to-end tests against it; extra arguments go to `playwright test`
test-e2e *args: build
    cd web && node_modules/.bin/playwright test {{ args }}

# Rewrite the contract fixtures (contract/, web/tests/ContractFixtures.elm) from the server's types
contract-update:
    LUX_UPDATE_CONTRACT=1 cargo test --test contract

# ── Docker ────────────────────────────────────────────────────────────────

# Build the Docker image as lux:local, for this machine's platform; extra arguments go to `docker build`
docker-build *args: (_require "docker")
    docker build --build-arg LUX_COMMIT="$(git rev-parse --short HEAD)" --tag lux:local {{ args }} .

# Build the image, then smoke-test it: generated media, a scan, and `docker stop` mid-scan
docker-smoke: docker-build
    docker/smoke-test.sh lux:local

# ── Housekeeping ──────────────────────────────────────────────────────────

# Remove build output and installed web dependencies
clean:
    cargo clean
    rm -rf web/dist web/node_modules web/elm-stuff web/review/elm-stuff

# Delete local branches whose remote branch is gone
git-clean:
    git remote prune origin
    git branch -vv | awk '/: gone]/ {print $1}' | xargs -r git branch --delete

# Fail early, with the fix, when a tool from the dev shell is missing
[private]
_require +tools:
    #!/usr/bin/env bash
    missing=()
    for tool in {{ tools }}; do command -v "$tool" >/dev/null || missing+=("$tool"); done
    if (( ${#missing[@]} )); then
        echo "error: not found: ${missing[*]}" >&2
        echo "The dev shell is missing or stale. Run 'direnv reload' (or re-enter 'nix develop')." >&2
        exit 1
    fi
