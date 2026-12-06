# Architecture

Lūx probes the media files in your libraries with `ffprobe`, stores what it learns in SQLite, and shows it in a web
app: what's in each library, which files break your rules (audits), and the details of any one file. It's a
single-user tool that runs quietly on a NAS. It doesn't play, transcode or move media.

This is a rewrite of a SvelteKit app (`lux-svelte`). The old app is the reference for behavior, not for names or
structure. Its two planning documents (`docs/rust-elm-rewrite-plan.md`, `docs/effect-rewrite-plan.md` in that
repo) hold the research behind the decisions below.

## Decisions

| Topic        | Decision                                                                                                         |
| ------------ | ---------------------------------------------------------------------------------------------------------------- |
| Server       | Rust (edition 2024): axum, tokio, sqlx (SQLite), tower-http, tracing, thiserror                                  |
| Web app      | Elm (`Browser.application`), our own components, no Elm frameworks                                               |
| CSS          | Tailwind v4 utility classes in Elm. Desktop only, one light theme                                                |
| Wire types   | No codegen. Hand-written Elm decoders, kept honest by contract fixtures shared with the Rust tests               |
| SQL          | `sqlx::query_as` (checked at runtime, covered by tests) and embedded `sqlx::migrate!`. No `query!` macros        |
| Jobs         | Scans and audits start only from a user action. One job at a time. Nothing runs on startup or on a schedule      |
| Deployment   | One binary with the web app embedded, in one Docker container with `ffprobe`                                     |
| Live updates | Server-sent events. Events are hints to refetch plus progress; the snapshot endpoints are the source of truth    |
| Toolchain    | Pinned by `flake.lock` (Rust, Elm, Node, pnpm, ffmpeg). Node is build and test tooling only, never in production |
| Versions     | Date-based, `YYYY.MM.DD-N`, in `/VERSION`                                                                        |
| Data         | Fresh database at cutover; nothing is imported from the old app                                                  |

## Shape

```
┌────────────────────────────── one process ───────────────────────────────┐
│ axum                                                                     │
│   /api/*        JSON endpoints                                           │
│   /api/events   server-sent events                                       │
│   /*            the Elm app (embedded), index.html for client routes     │
│                                                                          │
│ jobs      one at a time: a scan (all libraries or one) or an audit run   │
│ scan      walk → stat → reconcile → ffprobe (bounded, cancellable) → tx  │
│ audits    SQL rules over the probed metadata → findings                  │
│ queries   read models for the pages (dashboard, search, file detail, …)  │
│                                                                          │
│ SQLite (WAL)                               ffprobe (child processes)     │
└──────────────────────────────────────────────────────────────────────────┘
Browser: Elm ── JSON over HTTP ── ports.js (EventSource, hotkeys, <dialog>)
```

## Invariants

- **Scans only start from an explicit user action.** No scheduler, no scan on startup, no file watching. This keeps
  disk wear on the NAS to what the user asked for.
- **One job at a time.** A scan or an audit run, never both, never two of either. Leftover `running` rows from a
  crash are marked failed at startup and never resumed.
- **A scan of one library only touches that library**: its walk, probes, sweep and timestamps.
- **Re-probing a file replaces its streams atomically** (one transaction).
- **Missing files are only swept after a library scan completes**, and never when the walk found nothing while the
  database has files for that library (an unmounted share looks exactly like that).
- **Audits only read** probed metadata. They write only their own results, and they never touch the filesystem.
- **The web app holds no domain rules.** The server sends derived, display-ready values (HDR format, audio format
  label, display name), so there's less to keep in sync across the two languages.

## API conventions

- JSON fields are `camelCase`; enum values are `snake_case` strings; ids are UUID strings; timestamps are ISO-8601
  UTC strings (epoch milliseconds in the database); durations are integer milliseconds.
- Optional fields are `null`, never omitted.
- Lists are pages: `{ results, total, page, pageSize }`.
- Every error has the same body: `{ "code": "library_not_found", "message": "…" }`. `code` is stable and meant for
  the web app to branch on; `message` is for people. Validation errors add `fields: { name: message }`.
- Every response carries `x-request-id`, which is also on every log line the request produced.

## Changes from the old app

Deliberate differences, so a comparison between the two doesn't flag them as bugs:

- Scans are manual only, and can target one library. Audits run on demand, not after every scan.
- Probe failures are stored with their reason (exit code, stderr excerpt), not just logged.
- A zero bitrate is stored as unknown, so files without bitrate metadata no longer count as "low quality".
- The DTS:X audit works. The old query matched the exact string `DTS-X`, which ffprobe never reports.
- Audio is classified into a typed format (AAC, AC-3, E-AC-3, TrueHD, DTS, DTS-HD HRA, DTS-HD MA, FLAC, PCM, other)
  plus immersive audio (Dolby Atmos, DTS:X) and a lossless flag. Audits use these instead of matching raw strings.
- Cover art (`attached_pic` streams) is not counted as video, so it no longer trips "multiple video streams".
- A stream tagged with language `und` ("undetermined") counts as having no language.
- Bit depth falls back to the pixel format (`yuv420p10le` is 10-bit) when ffprobe leaves `bits_per_raw_sample` out,
  which it does for most HEVC.
- HDR format is decided by the transfer function alone (PQ is HDR10, HLG is HLG); the old UI also required BT.2020
  primaries.
- ffprobe's version is read once at startup and stamped on every probe, instead of being requested on each run.

A field-by-field comparison of the old parser and the new one over the ten fixtures (M2) found no other
differences.

- File sizes are native 64-bit integers, not text.
- Search uses SQLite FTS5 with ranking instead of `LIKE '%q%'`: every word must match as a prefix of a word in the
  file's path, accents and case are ignored, and matches in the file name rank first.
- Only the latest probe of each file is kept; the old app kept every probe's raw JSON forever.
- A file whose probe fails is stored (with the reason) instead of being skipped until it changes. Its earlier streams
  are dropped, since they describe a file that has since changed.
- Tables are STRICT, so SQLite rejects a value of the wrong type instead of storing it.
- Live progress over SSE replaces polling the dashboard every three seconds.

## Roadmap

One branch and pull request per milestone.

| #   | Milestone                                                                              | Status |
| --- | -------------------------------------------------------------------------------------- | ------ |
| M1  | Skeleton: server, web app, embedded assets, dev loop, tooling                          | done   |
| M2  | Probe: ffprobe parsing (adapted from lunayo), fixtures, parity with the old app        | done   |
| M3  | Persistence: schema, migrations, repositories, FTS5                                    | done   |
| M4  | Libraries end to end: API, page, contract fixtures; sets conventions for both sides    |        |
| M5  | Scans: walk, reconcile, probe, job coordinator, events, cancellation                   |        |
| M6  | Audits: the rules, rewritten against the typed audio format                            |        |
| M7  | The rest of the API: dashboard, history, media files, search, preferences, backup, SSE |        |
| M8  | The rest of the web app: components, pages, search palette                             |        |
| M9  | End-to-end tests, Docker image, README for running it                                  |        |
