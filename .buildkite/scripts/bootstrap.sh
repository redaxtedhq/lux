#!/usr/bin/env bash
set -euo pipefail

registry="${BUILDKITE_HOSTED_REGISTRY_URL:?run this on a Buildkite hosted agent}"
images=.buildkite/images

# Sets $image to the <stage> target of images/<file>, tagged by a hash of that
# file and the given build args; builds and pushes it only if the registry lacks
# the tag.
ensure_image() {
  local file="$1" stage="$2"
  shift 2
  local tag
  tag="$({ cat "$images/$file"; printf '%s\n' "$@"; } | sha256sum | cut -c1-16)"
  image="${registry}/lux-ci-${stage}:${tag}"

  if docker buildx imagetools inspect "$image" >/dev/null 2>&1; then
    echo "--- :docker: Reusing ${image}"
    return
  fi

  echo "--- :docker: Building ${image}"
  local build_args=()
  for arg in "$@"; do
    build_args+=(--build-arg "$arg")
  done
  docker buildx build \
    --file "$images/$file" \
    --target "$stage" \
    --platform linux/amd64 \
    "${build_args[@]}" \
    --tag "$image" \
    --progress plain \
    --push "$images"
}

ensure_image server.Dockerfile server
export CI_SERVER_IMAGE="$image"
ensure_image web.Dockerfile web
export CI_WEB_IMAGE="$image"
# The browsers in the image must be the ones web/package.json's Playwright
# expects, so its version is part of the tag.
playwright="$(sed -n 's/.*"@playwright\/test": "\([0-9][^"]*\)".*/\1/p' web/package.json)"
ensure_image e2e.Dockerfile e2e "PLAYWRIGHT_VERSION=${playwright:?no exact @playwright/test version in web/package.json}"
export CI_E2E_IMAGE="$image"

echo "--- :pipeline: Uploading CI steps"
buildkite-agent pipeline upload .buildkite/pipeline.ci.yml
