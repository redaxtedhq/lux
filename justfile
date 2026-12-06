# Lūx development commands. Run `just` to list them.
#
# This file is the one entry point for both toolchains (cargo for the server,
# pnpm + elm for the web app). Recipes stop at the first failing command.

set shell := ["bash", "-euo", "pipefail", "-c"]

oxfmt := "web/node_modules/.bin/oxfmt"
oxlint := "web/node_modules/.bin/oxlint"
elm_dirs := "web/src web/tests web/review/src"

# List all recipes
default:
    @just --list --unsorted

# ── Develop ───────────────────────────────────────────────────────────────

# Install web dependencies (first run, or after pulling dependency changes)
setup:
    pnpm --dir web install

# Run the server and the web app together; open http://localhost:5173
dev:
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'kill 0' EXIT
    just dev-server &
    just dev-web &
    wait

# Run only the server, restarting it when server code changes
dev-server:
    watchexec --restart --watch server --exts rs,toml,sql -- cargo run

# Run only the Vite dev server, which proxies /api to the server
dev-web:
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

# Everything CI runs, in CI's order
ci: fmt-check lint check test build

# Type-check the server and the web app
check:
    cargo check --all-targets
    cd web && elm make src/Main.elm --output=/dev/null

# Lint everything; warnings fail
lint:
    cargo clippy --all-targets -- -D warnings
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
fmt-check:
    cargo fmt --check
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

# ── Housekeeping ──────────────────────────────────────────────────────────

# Remove build output and installed web dependencies
clean:
    cargo clean
    rm -rf web/dist web/node_modules web/elm-stuff web/review/elm-stuff

# Delete local branches whose remote branch is gone
git-clean:
    git remote prune origin
    git branch -vv | awk '/: gone]/ {print $1}' | xargs -r git branch --delete
