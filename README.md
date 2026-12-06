# Lūx

Insight into the media files in your libraries. Lūx probes each file with `ffprobe` and shows what's inside: codecs,
HDR formats, audio tracks and languages, and the files that break the rules you care about.

It's a single binary with the web app built in, meant to run on a NAS next to your media. It never modifies your
files.

> [!NOTE]
> Lūx is mid-rewrite (Rust + Elm). See [`docs/architecture.md`](docs/architecture.md) for the design and roadmap.

## Development

Everything you need comes from the Nix flake. With [direnv](https://direnv.net):

```sh
cp .envrc.example .envrc && direnv allow
just setup   # install web dependencies
just dev     # server + web app on http://localhost:5173
```

Without direnv, run `nix develop` first. `just` lists every command.

The end-to-end tests run in Chromium, Firefox and WebKit, against the release binary:

```sh
just setup-e2e   # install the browsers (once)
just test-e2e    # build, then run them; add --project chromium for one browser
```

## Configuration

Environment variables, read at startup. Invalid values stop the server with a message naming the variable.

| Variable                 | Default         | Meaning                                                                        |
| ------------------------ | --------------- | ------------------------------------------------------------------------------ |
| `LUX_HOST`               | `127.0.0.1`     | IP address to listen on. Use `0.0.0.0` in a container.                         |
| `LUX_PORT`               | `8040`          | Port to listen on. `0` picks a free one, which the log names.                  |
| `LUX_LOG`                | `warn,lux=info` | Log filter in [`tracing` syntax][filter], e.g. `lux=debug,tower_http=debug`.   |
| `LUX_DATABASE_PATH`      | `lux.db`        | The SQLite database, created if missing. Keep it on a local disk, not a share. |
| `LUX_FFPROBE_PATH`       | `ffprobe`       | The ffprobe binary, or a command on `PATH`. Checked at startup.                |
| `LUX_PROBE_TIMEOUT_SECS` | `60`            | How long probing one file may take before it's stopped and recorded as failed. |
| `LUX_PROBE_CONCURRENCY`  | `4`             | How many files a scan probes at once, from 1 to 32.                            |

[filter]: https://docs.rs/tracing-subscriber/latest/tracing_subscriber/filter/struct.EnvFilter.html

## Building

```sh
just build                # target/release/lux, with the web app embedded
./target/release/lux
```
