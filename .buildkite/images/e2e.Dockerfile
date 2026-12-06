# syntax=docker/dockerfile:1

# The end-to-end job builds the release binary (Rust, plus Node and Elm for the
# web app) and runs Playwright against it, so it needs both toolchains and the
# browsers. Versions must match the dev shell (flake.lock), server.Dockerfile
# and web.Dockerfile; PLAYWRIGHT_VERSION is @playwright/test's in
# web/package.json (bootstrap.sh passes it).
FROM node:26.14.0-trixie-slim AS node

FROM rust:1.99.1-slim-trixie AS e2e

ARG PLAYWRIGHT_VERSION

# git: build.rs stamps the commit.
RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates git just \
  && rm -rf /var/lib/apt/lists/* \
  && git config --system --add safe.directory '*'

COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
  && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
  && npm install -g pnpm@12.9.0 elm@0.19.2-0 \
  && rm -rf /root/.npm

# The browsers, and the system libraries they need, where the tests look.
ENV PLAYWRIGHT_BROWSERS_PATH=/ms-playwright PLAYWRIGHT_VERSION=${PLAYWRIGHT_VERSION}
RUN test -n "$PLAYWRIGHT_VERSION" \
  && npx --yes "playwright@${PLAYWRIGHT_VERSION}" install --with-deps chromium firefox webkit \
  && rm -rf /root/.npm /var/lib/apt/lists/*
