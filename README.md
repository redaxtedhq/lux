# Lūx

Insight into the media files in your libraries. Lūx probes each file with `ffprobe` and shows what's inside: codecs,
resolutions, HDR formats, audio tracks and languages. Its audits list the files that break rules you care about, such
as lossless audio without an E-AC-3 fallback, or Dolby Vision profile 5.

It's a single-user web app, one small Docker image with `ffprobe` built in, meant to run on a NAS next to your
media. It isn't a media server, a player or a transcoder.

What it never does:

- **It never modifies your media.** It only reads files, and you can mount them read-only (the examples below do).
  Removing a library or a file from Lūx removes it from Lūx's database, and nothing on disk.
- **It never scans on its own.** Scans and audits run when you start them, never on startup, on a schedule or when
  files change, so your disks spin up only when you ask. A scan reads each new or changed file's headers; unchanged
  files are skipped.
- It doesn't need the internet, and has no accounts. Anyone who can reach its port can use it, so keep it on your
  home network.

## Running Lūx

There's no published image yet: you build it from this repository, which takes a few minutes the first time. You
need Docker (with BuildKit, the default since Docker 23) and git.

```sh
git clone https://github.com/redaxtedhq/lux.git && cd lux
docker build --build-arg LUX_COMMIT="$(git rev-parse --short HEAD)" -t lux:local .
```

Then run it with your media mounted read-only under `/media`, and its database in a volume:

```sh
docker run --detach --name lux --restart unless-stopped --stop-timeout 10 \
  --publish 8040:8040 \
  --volume lux-data:/data \
  --volume /path/to/movies:/media/movies:ro \
  --volume /path/to/shows:/media/shows:ro \
  lux:local
```

Open `http://<your NAS>:8040`, add a library for each directory under `/media` (Libraries, "Add library"), and
start a scan. When it's done, run the audits from the Audits page.

### Docker Compose

[`docker-compose.yml`](docker-compose.yml) is the same setup. Change the media paths in it, then, from the clone:

```sh
docker compose up --detach --build
```

### Unraid

There's no Community Applications template yet. Build the image as above in Unraid's terminal, or on another machine
for Unraid's platform (`docker build --platform linux/amd64 ...`: an image built on an Apple-silicon Mac won't run on
Unraid otherwise) and move it over with `docker save lux:local | ssh root@tower docker load`. Then use Docker, Add
Container:

| Field             | Value                                                                                      |
| ----------------- | ------------------------------------------------------------------------------------------ |
| Repository        | `lux:local`                                                                                |
| Network Type      | Bridge                                                                                     |
| Extra Parameters  | `--user 99:100 --stop-timeout 10`: appdata belongs to `nobody:users` (see below)           |
| Port              | container port `8040`, host port `8040`                                                    |
| Path (database)   | container path `/data`, host path `/mnt/user/appdata/lux` (on a cache pool, not the array) |
| Path (each share) | container path `/media/movies`, host path `/mnt/user/movies`, access mode **Read Only**    |

### Volumes and permissions

- **`/data`** holds the database (`lux.db`, with the `lux.db-wal` and `lux.db-shm` files SQLite keeps beside it). Put
  it on a local disk or SSD, never on a network share: SQLite needs file locking that network filesystems don't
  give reliably. It's small (a few kilobytes per file), and it's everything Lūx knows: back it up (see below).
- **`/media`** (or any path you like) holds your media, mounted read-only. Lūx needs to read the files and list the
  directories. It skips hidden files and folders (names starting with `.`) and doesn't follow symbolic links below a
  library's directory.

The image runs as user 1000, group 1000, never as root. That user must be able to write `/data` and read your
media:

- A **named volume** (`lux-data:/data`, as above) is created writable by 1000:1000. Nothing to do.
- A **host directory** for `/data` must belong to the user Lūx runs as. Create it and give it to user 1000 first
  (`mkdir -p /srv/lux && sudo chown 1000:1000 /srv/lux`), or run Lūx as the directory's owner with
  `--user <uid>:<gid>` (compose: `user: "<uid>:<gid>"`). If it can't write there, it stops at once and its log says
  which user needs access.
- **Media** must be readable by that user. Media that's world-readable (the usual `rwxr-xr-x` and `rw-r--r--`) works
  for any user.

### Configuration

Environment variables, read at startup (`--env NAME=value`, or `environment:` in compose). Invalid values stop the
server with a message naming the variable. The image sets the first four already; you won't usually need any.

| Variable                 | Default         | In the image             | Meaning                                                                        |
| ------------------------ | --------------- | ------------------------ | ------------------------------------------------------------------------------ |
| `LUX_HOST`               | `127.0.0.1`     | `0.0.0.0`                | IP address to listen on. A container needs `0.0.0.0`.                          |
| `LUX_PORT`               | `8040`          | `8040`                   | Port to listen on. `0` picks a free one, which the log names.                  |
| `LUX_DATABASE_PATH`      | `lux.db`        | `/data/lux.db`           | The SQLite database, created if missing. Keep it on a local disk, not a share. |
| `LUX_FFPROBE_PATH`       | `ffprobe`       | `/usr/local/bin/ffprobe` | The ffprobe binary, or a command on `PATH`. Checked at startup.                |
| `LUX_LOG`                | `warn,lux=info` |                          | Log filter in [`tracing` syntax][filter], e.g. `lux=debug,tower_http=debug`.   |
| `LUX_PROBE_TIMEOUT_SECS` | `60`            |                          | How long probing one file may take before it's stopped and recorded as failed. |
| `LUX_PROBE_CONCURRENCY`  | `4`             |                          | How many files a scan probes at once, from 1 to 32. Lower it for slow disks.   |

[filter]: https://docs.rs/tracing-subscriber/latest/tracing_subscriber/filter/struct.EnvFilter.html

Logs are plain text on standard output (`docker logs lux`). The image's health check runs `lux healthcheck`, which
asks the server for `/api/health`; `docker ps` shows the result. Stopping the container (`docker stop`) cancels a
running scan, which is recorded as cancelled, and exits, usually in under a second. Lūx is built to stop within ten
seconds whatever is going on (a request that never finishes is dropped after seven), which is how long `docker stop`
traditionally waits before killing a container. Not every Docker's default is ten seconds, so the examples set it:
`--stop-timeout 10`, or `stop_grace_period: 10s` in compose. A container killed mid-scan loses nothing but the scan,
which is marked failed when Lūx starts again.

### Backup and restore

**Backing up**: on the Settings page, "Download a backup" downloads a copy of the whole database (`lux-YYYY-MM-DD.sqlite`):
your libraries, every file's probe, the history and your settings. It's safe to take while a scan runs. (It's
`GET /api/backup`, if you'd rather script it: `curl -OJ http://<your NAS>:8040/api/backup`.) Copying `lux.db` out of
`/data` while Lūx runs isn't safe: changes still in `lux.db-wal` would be missing.

**Restoring** replaces the database while Lūx is stopped: the backup becomes `lux.db`, and the `lux.db-wal` and
`lux.db-shm` files, which belong to the old database, are deleted. With the named volume (compose names it
`<project>_lux-data`; `docker volume ls` lists them), and the backup in the current directory:

```sh
docker stop lux
docker run --rm --volume lux-data:/data --volume "$PWD:/backup:ro" --entrypoint sh lux:local \
  -c 'cp /backup/lux-2026-12-06.sqlite /data/lux.db && rm -f /data/lux.db-wal /data/lux.db-shm'
docker start lux
```

With a host directory for `/data`, do the same with `cp` and `rm`, and keep the files owned by the user Lūx runs as.
A backup from an older version is brought up to date when Lūx starts.

Nothing else needs backing up. A lost database costs a full scan: add the libraries again and scan them.

### Upgrading

Take a backup first. Then update the clone, rebuild the image and recreate the container, keeping the same `/data`:

```sh
git pull
docker build --pull --build-arg LUX_COMMIT="$(git rev-parse --short HEAD)" -t lux:local .
docker stop lux && docker rm lux
docker run ...   # the same command as before
```

With compose, `git pull && docker compose build --pull && docker compose up --detach`. `--pull` fetches the
newest Debian base image, which brings its security updates; without it, Docker reuses the base it already has. The new version updates the database when it starts.
That can't be undone: to go back to an older version, restore the backup you took before upgrading. The version and
commit running are at the bottom of the sidebar, and in `/api/health`.

## Development

Everything you need comes from the Nix flake. With [direnv](https://direnv.net):

```sh
cp .envrc.example .envrc && direnv allow
just setup   # install web dependencies
just dev     # server + web app on http://localhost:5173
```

Without direnv, run `nix develop` first. `just` lists every command. Outside Docker, the server's defaults above
apply: it listens on `127.0.0.1:8040`, keeps `lux.db` in the current directory and runs `ffprobe` from `PATH`.

```sh
just build                # target/release/lux, with the web app embedded
./target/release/lux
```

The end-to-end tests run in Chromium, Firefox and WebKit, against the release binary:

```sh
just setup-e2e   # install the browsers (once)
just test-e2e    # build, then run them; add --project chromium for one browser
```

The Docker image has its own recipes, which need Docker:

```sh
just docker-build   # the image, as lux:local, for this machine's platform
just docker-smoke   # build it, then scan generated media in it and stop it mid-scan
```

CI builds and smoke-tests the image only for a release, or when the image's own files change. To release, set
`/VERSION` to the date-based version (`YYYY.MM.DD-N`), merge it, and push a tag `v` plus that version on the merge:

```sh
git tag --sign v2026.12.07-1 -m "Lūx 2026.12.07-1" && git push origin v2026.12.07-1
```

[`AGENTS.md`](AGENTS.md) is the contributor's guide, and [`docs/architecture.md`](docs/architecture.md) holds the
design and the decisions behind it.
