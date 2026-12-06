# syntax=docker/dockerfile:1

# Versions must match the dev shell (flake.lock), and pnpm must match
# "packageManager" in web/package.json.
FROM node:26.14.0-trixie-slim AS web

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates git just \
  && rm -rf /var/lib/apt/lists/* \
  && git config --system --add safe.directory '*' \
  && npm install -g \
    pnpm@12.9.0 \
    elm@0.19.2-0 \
    elm-format@0.8.8 \
    elm-test@0.19.2-1 \
    elm-review@2.13.5 \
  && rm -rf /root/.npm
