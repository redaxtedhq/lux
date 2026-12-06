# Agent guide

## Project

Lūx probes the media files in your libraries with `ffprobe`, stores the metadata in SQLite, and shows it in a web
app: library overviews, audits (files that break a rule), and per-file detail. It's single-user and runs on a NAS.
It is not a media server, player or transcoder.

Read `docs/architecture.md` before changing behavior: it lists the decisions, the invariants, the API conventions,
and what's deferred and why.

Stack: a Rust server (axum, tokio, sqlx/SQLite) that serves a JSON API and embeds the web app, which is written in
Elm with Tailwind CSS and built by Vite. The toolchain comes from the Nix flake (`direnv allow`, or `nix develop`).

## Concepts

- **Library**: a directory the user wants scanned, with a name and an enabled flag. Libraries can't nest.
- **Media file**: a file found under a library. Identity is its path; a moved file is a deletion plus a new file.
- **Fingerprint**: size and modification time. A changed fingerprint means the file gets probed again.
- **Probe**: one `ffprobe` run over a media file: the raw JSON plus what we derived from it.
- **Stream**: a video, audio or subtitle track found by a probe.
- **Scan**: one user-started job over all enabled libraries or one chosen library. It can be cancelled.
- **Library scan**: the part of a scan that covers one library, with its own status and counters.
- **Audit**: a named rule over probed metadata ("DTS-HD MA without an E-AC-3 fallback"). **Findings** are the media
  files that break it.

## Layout

- `server/src/`: the Rust crate (`lux`). `http/` holds routing, middleware, error responses and asset serving;
  `probe/` runs ffprobe and parses its report (`PARSER_VERSION` must be bumped when parsing rules change).
- `server/migrations/`: SQL migrations, embedded and applied at startup. The first one documents the schema's
  conventions (STRICT tables, UUIDv7 ids, epoch-millisecond timestamps).
- `server/tests/`: integration tests. `fixtures/ffprobe/` holds real ffprobe reports; `snapshots/` holds `insta`
  snapshots, reviewed with `cargo insta review`.
- `web/src/`: the Elm app. `Main.elm` (application), `Route.elm`, `Api.elm` and `Api/` (requests and decoders),
  `Page/` (pages with state), `Ui/` (shared view code), `Format.elm`.
- `web/tests/`: elm-test suites. `web/review/`: elm-review configuration.
- `web/e2e/`: Playwright end-to-end tests against the release binary. `lux.ts` starts a server per test, with a
  temporary database and libraries and a stand-in ffprobe that answers with the server's fixtures.
- `contract/`: the API's JSON, rendered by `server/tests/contract.rs` and also written into
  `web/tests/ContractFixtures.elm`. Generated: change them with `just contract-update`, never by hand.
- `docs/`: architecture and decisions.
- `Dockerfile`, `.dockerignore`: the image (ffprobe built from FFmpeg's source, the web app, the release binary,
  a slim runtime with tini). `docker/smoke-test.sh` tests it; `docker-compose.yml` is the example for users. See
  "Deployment" in `docs/architecture.md`. Its tool versions, FFmpeg's included, must match the flake.
- `.buildkite/`: CI on Buildkite hosted agents. A bootstrap step builds the images in `images/` (tagged by content
  hash, so they rebuild only when their Dockerfile changes), then uploads `pipeline.ci.yml`: a server job, a web
  job and an end-to-end job, each running a script from `scripts/` that calls the `just` recipes, and an image job
  that builds the Docker image for amd64 and runs its smoke test, only on a release tag (`v<VERSION>`) or when the
  image's own files change (nothing is published). Tool versions in the images must match
  the flake. To reproduce a failure on Apple silicon, build the image for `linux/arm64`: amd64
  emulation can hide failures (a missing program can look like one that ran and exited 127).

## Commands

The `justfile` is the single entry point. Recipe names use hyphens.

- `just setup`: install web dependencies. `just setup-browser`: install the Chromium the Playwright MCP server
  drives (once, and after upgrading `@playwright/mcp`). `just setup-e2e`: install the browsers the end-to-end tests
  run in (once, and after upgrading `@playwright/test`).
- `just dev`: server (restarts on change) plus Vite on http://localhost:5173, which proxies `/api`.
- `just build`: release binary with the web app embedded; `just build-web` builds only the web app.
- `just check`: type-check both sides. `just lint` / `just lint-fix`. `just fmt` / `just fmt-check`. The check
  recipes have `-server` and `-web` halves, which CI runs separately.
- `just test`: the server and web tests. `just test-server <args>` passes arguments to `cargo test`; `just test-web
  <args>` to `elm-test`. `just test-e2e <args>` builds the release binary and runs the end-to-end tests, passing
  arguments to `playwright test` (`--project chromium`, a file name, `-g <title>`).
- `just contract-update`: rewrite the contract fixtures after changing the API's JSON, then update the Elm
  decoders to match.
- `just docker-build <args>`: the Docker image, as `lux:local`, for this machine's platform. `just docker-smoke`
  builds it and runs the smoke test (needs Docker, and ffmpeg on `PATH`).
- `just ci`: everything CI checks, then the release build, except the image: run `just docker-smoke` for that.

## Conventions

- Rust: errors are `thiserror` enums; API errors go through `http::ApiError`, which produces the shared
  `{ code, message, fields }` body. No `unwrap` outside tests (clippy enforces it). Unit tests sit next to the code
  in `#[cfg(test)]` modules, named `test_<behavior>`.
- Elm: elm-format and elm-review are enforced. Decoders are written by hand and checked against the contract
  fixtures the server tests produce. The web app displays what the server derives; it doesn't re-implement domain
  rules.
- CSS: Tailwind utility classes, written directly in Elm views.
- TypeScript, strict, is limited to `web/src/main.ts` (and the ports it grows into), the end-to-end tests and config
  files. `web/src/Main.elm.d.ts` types the Elm app's flags and ports by hand: change it with them. Vite and Playwright
  compile it without checking it; `just check-web` runs `tsc`. oxfmt and oxlint cover it, along with JSON, CSS and
  Markdown.
- Names: prefer the clearest name over the old app's name. The old app (`lux-svelte`) is a reference for behavior
  only.

## Testing and validation

To see a web change in a real browser, use the `playwright` MCP server (configured in `.mcp.json` for Claude Code
and `.pi/mcp.json` for pi) rather than writing a browser script. Serve the app with `just dev`, or `just build-web`
and then the server, against a temporary database (`LUX_DATABASE_PATH`) with libraries in temporary directories.

Add or update tests for changed behavior: end-to-end tests for what only a browser shows (the custom elements and
ports in `main.ts`, `Main`'s wiring, flows across pages). They set up through the API and check what the pages show,
and wait on conditions, never on time: a file whose content says `gated` holds its probe until the test calls
`lux.openGate()`. For code changes run `just check`, `just lint` and the relevant tests; `just ci` (which includes
the end-to-end tests) before opening a pull request, and `just docker-smoke` when the change could affect the
image (the Dockerfile, startup, shutdown, configuration, probing). Report what ran and what didn't; don't imply tests passed if they
weren't run.

## Safety

- Don't scan or probe real media, or point the server at a real database, as incidental validation. Use fixtures
  and temporary directories.
- Don't hand-edit generated output (`target/`, `web/dist/`, `elm-stuff/`, `node_modules/`).
- Migrations are immutable once committed to `main`; add a new one instead.
- Don't bump `/VERSION` unless asked. Versions are date-based (`YYYY.MM.DD-N`), not semver.

## Git

Conventional commits (`feat(server): …`, `fix(web): …`, `chore(repo): …`). One branch and pull request per
change. Commits are GPG-signed. Don't push or open pull requests unless asked.
