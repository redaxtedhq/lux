#!/usr/bin/env bash
set -euo pipefail

# Builds the Docker image for linux/amd64 and smoke-tests it. Nothing is
# published: the image only lives on this agent.

registry="${BUILDKITE_HOSTED_REGISTRY_URL:?run this on a Buildkite hosted agent}"
image="lux:ci-${BUILDKITE_BUILD_NUMBER:-local}"
# --pull: the newest base images, as the README's upgrade steps build with.
# Layers, the ffprobe build and the Rust dependencies above all, are cached in
# the hosted registry between builds. Exporting every stage's layers (mode=max)
# needs a BuildKit container rather than the Docker daemon's own builder.
cache="${registry}/lux-image-cache:buildcache"
builder=lux-image

echo "--- :docker: Build"
docker buildx inspect "$builder" >/dev/null 2>&1 ||
  docker buildx create --name "$builder" --driver docker-container >/dev/null
docker buildx build \
  --builder "$builder" \
  --platform linux/amd64 \
  --pull \
  --build-arg LUX_COMMIT="${BUILDKITE_COMMIT:0:7}" \
  --cache-from "type=registry,ref=${cache}" \
  --cache-to "type=registry,ref=${cache},mode=max" \
  --load \
  --tag "$image" \
  --progress plain \
  .
docker image ls "$image"

echo "--- :docker: Smoke test"
# The agent has no ffmpeg; the CI server image does (pipeline.ci.yml passes it).
export LUX_SMOKE_FFMPEG_IMAGE="${LUX_SMOKE_FFMPEG_IMAGE:?pipeline.ci.yml sets it}"
docker/smoke-test.sh "$image"
