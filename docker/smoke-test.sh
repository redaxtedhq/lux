#!/usr/bin/env bash
# Smoke test of the Docker image: run it as a user would, scan generated media
# with the image's own ffprobe, and stop it mid-scan.
#
#   docker/smoke-test.sh [image]        (default lux:local; `just docker-smoke`)
#
# Needs docker, curl, bash 4+, and ffmpeg on PATH, or LUX_SMOKE_FFMPEG_IMAGE
# naming an image that has ffmpeg (CI uses its server image). The media is
# generated (testsrc and a sine), never real; the database lives in a volume
# made for the run. Everything is removed at the end, pass or fail.
set -euo pipefail

image="${1:-lux:local}"
run_id="lux-smoke-$$"
container="$run_id"
# A second container, run as another user.
other="$run_id-user"
volume="$run_id"
work="$(mktemp -d "${TMPDIR:-/tmp}/lux-smoke.XXXXXX")"
media="$work/media"
# A scan of the bulk files, probing one at a time, runs for ten seconds or more
# (a probe of the bulk sample, which has 16 audio tracks, takes ~5 ms on a
# laptop), and the test cancels or stops it within a second of its first probe.
# Not a gate, which would take a stand-in ffprobe, but a wide margin; if a scan
# ever finishes first, the failure says so. Hard links take no space.
bulk_files=2000

# ── Helpers ──────────────────────────────────────────────────────────────────

log() { printf '\n--- %s\n' "$*"; }
pass() { printf 'ok: %s\n' "$*"; }
fail() {
  printf 'FAIL: %s\n' "$*" >&2
  if docker container inspect "$container" >/dev/null 2>&1; then
    printf '\nContainer log:\n' >&2
    docker logs "$container" 2>&1 | tail -n 40 >&2
  fi
  exit 1
}

cleanup() {
  docker rm --force "$container" "$other" >/dev/null 2>&1 || true
  docker volume rm --force "$volume" >/dev/null 2>&1 || true
  # Files ffmpeg wrote from a container may belong to another user; the
  # directory is ours, so removing them works either way.
  rm -rf "$work"
}
trap cleanup EXIT

now_ms() {
  if [[ -n "${EPOCHREALTIME:-}" ]]; then
    local t="${EPOCHREALTIME/[.,]/}"
    echo "${t:0:-3}"
  else
    echo "$(($(date +%s) * 1000))"
  fi
}

# The API's JSON is compact, so fields can be picked out without jq. Each
# takes the first match, which is the outer object's when the field repeats.
json_string() { grep -o "\"$1\":\"[^\"]*\"" | head -n 1 | cut -d '"' -f 4; }
json_number() { grep -o "\"$1\":[0-9]*" | head -n 1 | cut -d : -f 2; }

api() {
  local method="$1" path="$2" body="${3:-}"
  local args=(--fail-with-body --silent --show-error --max-time 10 -X "$method")
  if [[ -n "$body" ]]; then
    args+=(-H 'content-type: application/json' --data "$body")
  fi
  curl "${args[@]}" "$base$path"
}

# Runs a command until it succeeds, for up to $1 seconds.
wait_for() {
  local seconds="$1" what="$2"
  shift 2
  local deadline=$(($(now_ms) + seconds * 1000))
  until "$@" >/dev/null 2>&1; do
    (($(now_ms) < deadline)) || fail "timed out after ${seconds}s waiting for $what"
    sleep 0.2
  done
}

scan_status() { api GET "/api/scans/$1" | json_string status; }
scan_is() { [[ "$(scan_status "$1")" == "$2" ]]; }
scan_has_probed() {
  local scan
  scan="$(api GET "/api/scans/$1")"
  [[ "$(json_string status <<<"$scan")" == running ]] &&
    (($(json_number probed <<<"$scan") >= 1))
}

healthy() { api GET /api/health; }

ffmpeg_run() {
  if [[ -n "${LUX_SMOKE_FFMPEG_IMAGE:-}" ]]; then
    docker run --rm --user "$(id -u):$(id -g)" -v "$media:$media" -w "$media" \
      --entrypoint ffmpeg "$LUX_SMOKE_FFMPEG_IMAGE" "$@"
  else
    (cd "$media" && ffmpeg "$@")
  fi
}

# Processes in the container, as "name state" lines (from /proc: the image
# has no ps).
processes() {
  docker exec "$container" sh -c \
    'for stat in /proc/[0-9]*/stat; do cut -d " " -f 2,3 "$stat" 2>/dev/null; done'
}
# Matched on a captured copy: `grep -q` in a pipeline would fail it under
# pipefail when it stops reading early.
no_ffprobe_left() { [[ "$(processes)" != *"(ffprobe)"* ]]; }
zombies() { processes | grep ' Z$' || true; }
no_zombies() { [[ -z "$(zombies)" ]]; }

# --stop-timeout: `docker stop`'s wait before SIGKILL, ten seconds as the
# README's examples set it. Docker's own default isn't always ten (Docker
# Desktop's was three where this was written).
start_container() {
  docker run --detach --name "$container" \
    --publish 127.0.0.1::8040 \
    --volume "$volume:/data" \
    --volume "$media:/media:ro" \
    --env LUX_PROBE_CONCURRENCY=1 \
    --stop-timeout 10 \
    "$image" >/dev/null
  base="http://$(docker port "$container" 8040/tcp | head -n 1)"
  wait_for 30 "the server to answer" healthy
}

# ── Sample media ─────────────────────────────────────────────────────────────

command -v docker >/dev/null || fail "docker isn't installed"
command -v curl >/dev/null || fail "curl isn't installed"
if [[ -z "${LUX_SMOKE_FFMPEG_IMAGE:-}" ]] && ! command -v ffmpeg >/dev/null; then
  fail "ffmpeg isn't on PATH; set LUX_SMOKE_FFMPEG_IMAGE to an image that has it"
fi
docker image inspect "$image" >/dev/null 2>&1 || fail "no image $image; run 'just docker-build'"

log "Generating sample media in $media"
mkdir -p "$media/samples/nested" "$media/bulk"
video=(-f lavfi -i testsrc=duration=1:size=320x240:rate=24)
audio=(-f lavfi -i sine=duration=1:sample_rate=48000)
# Encoders every ffmpeg build has.
ffmpeg_run -v error -y "${video[@]}" "${audio[@]}" -c:v mpeg4 -c:a ac3 -ac 2 \
  -metadata:s:a:0 language=fre samples/sample.mkv
ffmpeg_run -v error -y "${video[@]}" "${audio[@]}" -c:v mpeg4 -c:a aac samples/sample.mp4
ffmpeg_run -v error -y "${video[@]}" "${audio[@]}" -c:v mpeg2video -c:a flac \
  samples/nested/UPPER.MKV
printf 'not a media file\n' >"$media/samples/broken.mkv"
printf 'skipped: hidden\n' >"$media/samples/.hidden.mkv"
printf 'skipped: not media\n' >"$media/samples/notes.txt"

bulk_inputs=(-f lavfi -i testsrc=duration=1:size=320x240:rate=24)
bulk_maps=(-map 0:v)
for track in $(seq 1 16); do
  bulk_inputs+=(-f lavfi -i "sine=frequency=$((200 + track * 20)):duration=1:sample_rate=48000")
  bulk_maps+=(-map "$track:a")
done
ffmpeg_run -v error -y "${bulk_inputs[@]}" "${bulk_maps[@]}" -c:v mpeg4 -c:a ac3 -ac 2 bulk/0.mkv
for i in $(seq 1 $((bulk_files - 1))); do
  ln "$media/bulk/0.mkv" "$media/bulk/$i.mkv"
done
# Readable by whichever user the image runs as.
chmod -R a+rX "$media"
pass "4 samples (one broken), 2 files to skip, $bulk_files bulk files"

# ── Start ────────────────────────────────────────────────────────────────────

log "Starting $image"
docker volume create "$volume" >/dev/null
start_container
health="$(api GET /api/health)"
echo "$health"
ffprobe_version="$(json_string ffprobeVersion <<<"$health")"
image_ffprobe="$(docker exec "$container" ffprobe -version | head -n 1 | cut -d ' ' -f 3)"
[[ "$ffprobe_version" == "$image_ffprobe" ]] ||
  fail "the server reports ffprobe $ffprobe_version, the image has $image_ffprobe"
[[ "$(docker exec "$container" sh -c 'echo "$LUX_FFPROBE_PATH"')" == /usr/local/bin/ffprobe ]] ||
  fail "LUX_FFPROBE_PATH isn't the image's ffprobe"
pass "serving on $base, with the image's ffprobe $ffprobe_version"

page="$(api GET /libraries)"
assets="$(grep -o '/assets/[^"]*' <<<"$page" || true)"
[[ -n "$assets" ]] || fail "the web app's page names no assets: $page"
for asset in $assets; do
  api GET "$asset" >/dev/null || fail "the web app's $asset isn't served"
done
pass "the web app is embedded ($(wc -w <<<"$assets" | tr -d ' ') assets)"

[[ "$(docker exec "$container" id -u)" != 0 ]] || fail "the server runs as root"
[[ "$(docker exec "$container" id -u):$(docker exec "$container" id -g)" == 1000:1000 ]] ||
  fail "the server doesn't run as 1000:1000"
docker exec "$container" test -w /data || fail "/data isn't writable"
docker exec "$container" test -s /data/lux.db || fail "no database in /data"
! docker exec "$container" touch /media/samples/written 2>/dev/null ||
  fail "the media mount is writable"
pass "runs as 1000:1000, writes /data, media read-only"

[[ "$(docker exec "$container" cut -d ' ' -f 2 /proc/1/stat)" == "(tini)" ]] ||
  fail "tini isn't PID 1"
pass "tini is PID 1"

# Detached, so a server that starts anyway fails the test instead of hanging it.
docker run --detach --name "$other" --tmpfs /data:uid=0,mode=0755 "$image" >/dev/null
wait_for 30 "the server, with a /data it can't write, to exit" \
  bash -c "[[ \"\$(docker inspect -f '{{.State.Running}}' $other)\" == false ]]"
unwritable_code="$(docker inspect -f '{{.State.ExitCode}}' "$other")"
unwritable_log="$(docker logs "$other" 2>&1)"
docker rm --force "$other" >/dev/null
((unwritable_code != 0)) || fail "the server exited 0 with a /data it can't write"
[[ "$unwritable_log" == *"is writable by uid 1000, gid 1000, which Lūx runs as"* ]] ||
  fail "a /data it can't write isn't explained: $unwritable_log"
pass "a /data it can't write stops it, naming the user to give it to"

docker run --detach --name "$other" --user 4242:4242 \
  --tmpfs /data:uid=4242,gid=4242,mode=0700 "$image" >/dev/null
wait_for 30 "the server, run as 4242:4242, to answer" docker exec "$other" lux healthcheck
docker rm --force "$other" >/dev/null
pass "--user runs it as another user, with a /data that user owns"

wait_for 30 "Docker to report the container healthy" \
  bash -c "[[ \"\$(docker inspect -f '{{.State.Health.Status}}' $container)\" == healthy ]]"
pass "HEALTHCHECK reports healthy"

# ── Scan ─────────────────────────────────────────────────────────────────────

log "Scanning the samples"
samples_id="$(api POST /api/libraries '{"name":"Samples","path":"/media/samples","isEnabled":true}' | json_string id)"
scan="$(api POST /api/scans "{\"libraryId\":\"$samples_id\"}" | json_string id)"
wait_for 60 "the samples' scan to complete" scan_is "$scan" completed
result="$(api GET "/api/scans/$scan")"
echo "$result"
for expected in found:4 probed:3 failed:1 removed:0; do
  [[ "$(json_number "${expected%:*}" <<<"$result")" == "${expected#*:}" ]] ||
    fail "expected ${expected%:*} = ${expected#*:}"
done
pass "found 4, probed 3, 1 failed"

files="$(api GET "/api/media-files?libraryId=$samples_id&probeFailed=false")"
[[ "$(json_number total <<<"$files")" == 3 ]] || fail "expected 3 probed files"
grep -q '"name":"UPPER.MKV"' <<<"$files" || fail "UPPER.MKV wasn't probed"
grep -q '"codec":"mpeg4"' <<<"$files" || fail "no MPEG-4 video in the probed files"
grep -q '"language":"fre"' <<<"$files" || fail "the French audio wasn't found"
file_id="$(api GET "/api/media-files?libraryId=$samples_id&q=sample.mkv" | json_string id)"
probe="$(api GET "/api/media-files/$file_id")"
[[ "$(json_string ffprobeVersion <<<"$probe")" == "$ffprobe_version" ]] ||
  fail "the probe wasn't stamped with the image's ffprobe"
[[ "$(api GET "/api/media-files/$file_id/ffprobe")" == *'"codec_name"'* ]] ||
  fail "the raw report has no streams"
failed="$(api GET "/api/media-files?libraryId=$samples_id&probeFailed=true")"
grep -q '"name":"broken.mkv"' <<<"$failed" || fail "broken.mkv isn't recorded as failed"
pass "the image's ffprobe probed them; the broken file's failure is recorded"

# ── Processes ────────────────────────────────────────────────────────────────

log "Reaping"
# A process whose parent exits is adopted by PID 1, which must reap it.
docker exec "$container" sh -c 'sleep 0.5 & exit 0'
sleep 1.5
no_zombies || fail "an orphaned process was left a zombie: $(zombies)"
pass "orphans are reaped"

log "Cancelling a scan"
bulk_id="$(api POST /api/libraries '{"name":"Bulk","path":"/media/bulk","isEnabled":true}' | json_string id)"
scan="$(api POST /api/scans "{\"libraryId\":\"$bulk_id\"}" | json_string id)"
wait_for 30 "the bulk scan to probe" scan_has_probed "$scan"
api POST "/api/scans/$scan/cancel" >/dev/null ||
  fail "couldn't cancel the scan (if it had finished, raise bulk_files)"
wait_for 10 "the scan to be cancelled" scan_is "$scan" cancelled
wait_for 5 "ffprobe to be gone" no_ffprobe_left
no_zombies || fail "zombies after cancelling: $(zombies)"
pass "cancelled; no ffprobe or zombie left"

# ── docker stop ──────────────────────────────────────────────────────────────

log "Stopping mid-scan, with a request that never finishes"
scan="$(api POST /api/scans "{\"libraryId\":\"$bulk_id\"}" | json_string id)"
wait_for 30 "the bulk scan to probe" scan_has_probed "$scan"
# A request whose body stops arriving: the server mustn't wait for it past
# Docker's ten seconds.
exec 3<>"/dev/tcp/127.0.0.1/${base##*:}"
printf 'POST /api/libraries HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{' >&3
sleep 0.5
started="$(now_ms)"
docker stop "$container" >/dev/null
took=$(($(now_ms) - started))
exec 3>&-
code="$(docker inspect -f '{{.State.ExitCode}}' "$container")"
echo "docker stop took ${took} ms; exit code $code"
[[ "$code" == 0 ]] || fail "exit code $code (137 means Docker killed it after 10 s)"
((took < 10000)) || fail "stopping took ${took} ms"
stop_log="$(docker logs "$container" 2>&1)"
[[ "$stop_log" == *"requests still open at the deadline to stop were dropped"* ]] ||
  fail "the unfinished request wasn't waited for, so the deadline went untested"
[[ "$stop_log" == *"shutdown complete"* ]] || fail "no 'shutdown complete' in the log"
pass "stopped cleanly in ${took} ms, dropping the unfinished request"

log "Restarting on the same volume"
docker start "$container" >/dev/null
base="http://$(docker port "$container" 8040/tcp | head -n 1)"
wait_for 30 "the server to answer again" healthy
stopped="$(api GET "/api/scans/$scan")"
[[ "$(json_string status <<<"$stopped")" == cancelled ]] ||
  fail "the stopped scan is $(json_string status <<<"$stopped"), not cancelled (if completed, raise bulk_files)"
echo "it had probed $(json_number probed <<<"$stopped") of $(json_number toProbe <<<"$stopped") files"
[[ "$(api GET "/api/media-files?libraryId=$samples_id" | json_number total)" == 4 ]] ||
  fail "the samples didn't survive the restart"
[[ "$(docker logs "$container" 2>&1)" != *"interrupted by the last stop"* ]] ||
  fail "the restart found jobs interrupted by the stop"
pass "the scan was recorded as cancelled, and the data kept"

docker stop "$container" >/dev/null
printf '\nSmoke test passed.\n'
