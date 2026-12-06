# Architecture

Lūx probes the media files in your libraries with `ffprobe`, stores what it learns in SQLite, and shows it in a web
app: what's in each library, which files break your rules (audits), and the details of any one file. It's a
single-user tool that runs quietly on a NAS. It doesn't play, transcode or move media.

This is a rewrite of a SvelteKit app (`lux-svelte`). The old app is the reference for behavior, not for names or
structure. Its two planning documents (`docs/rust-elm-rewrite-plan.md`, `docs/effect-rewrite-plan.md` in that
repo) hold the research behind the decisions below.

## Decisions

| Topic        | Decision                                                                                                      |
| ------------ | ------------------------------------------------------------------------------------------------------------- |
| Server       | Rust (edition 2024): axum, tokio, sqlx (SQLite), tower-http, tracing, thiserror                               |
| Web app      | Elm (`Browser.application`), our own components, no Elm frameworks                                            |
| CSS          | Tailwind v4 utility classes in Elm. Desktop only, one light theme                                             |
| Wire types   | No codegen. Hand-written Elm decoders, kept honest by contract fixtures shared with the Rust tests            |
| SQL          | `sqlx::query_as` (checked at runtime, covered by tests) and embedded `sqlx::migrate!`. No `query!` macros     |
| Jobs         | Scans and audits start only from a user action. One job at a time. Nothing runs on startup or on a schedule   |
| Deployment   | One binary with the web app embedded, in one Docker image with `ffprobe` built from source. Not published yet |
| Live updates | Server-sent events. Events are hints to refetch plus progress; the snapshot endpoints are the source of truth |
| Toolchain    | Pinned by `flake.lock` (Rust, Elm, Node, pnpm, ffmpeg); the images match it. Node is never in production      |
| Versions     | Date-based, `YYYY.MM.DD-N`, in `/VERSION`                                                                     |
| Data         | Fresh database at cutover; nothing is imported from the old app                                               |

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
- Lists that grow with the media (files, findings, history) are pages: `{ results, total, page, pageSize }`, asked
  for with `?page=` (from 1) and `?pageSize=` (default 50, at most 200). A page past the end is empty, with the
  whole list's `total`. Short lists the user curates, like libraries, are plain arrays.
- Every error has the same body: `{ "code": "library_not_found", "message": "…", "fields": null }`. `code` is
  stable and meant for the web app to branch on. `message` is for people, a lowercase clause that reads after
  "Couldn't save the library: ". `fields` is `null` except on `validation_failed`.
- Statuses: `422 validation_failed` for values the user should correct, with `fields` mapping each field (by its
  JSON name) to a sentence shown next to its input; `invalid_request` (400, 415 or 422) for a request the web app
  should never send; `409` for a request the server's current state rules out, such as `scan_running`;
  `404 <thing>_not_found`, `404 route_not_found`, `405 method_not_allowed`, `500 internal`.
- Work that runs in the background (a scan, an audit run) is started with a `POST` that answers `202` with the job
  as it starts, and followed with a `GET` of it.
- Validation happens only on the server. The web app submits what was typed and shows the server's messages.
- Request bodies and query strings reject unknown fields.
- Every response carries `x-request-id`, which is also on every log line the request produced.
- No answer may be reused: they're live. WebKit reuses them in two ways, and either can leave a page showing a job
  as running after it has finished, because the page fetches again on the news that it finished. It answered a
  request for a run's state, made just after the run finished, with the answer to an identical one made just
  before; API answers, errors included, carry `Cache-Control: no-store`, which stopped that. And it merges a
  request with an identical one still on its way, whatever the caching headers say; `main.js` gives every request
  a different `x-lux-request` header, which stops that.
- **Contract fixtures** keep the hand-written Elm decoders honest. `server/tests/contract.rs` renders every
  response, request body and error the API has, with fixed data, through the same types and code the handlers use,
  into `contract/*.json` and into `web/tests/ContractFixtures.elm`. The Elm tests decode each one (and check that
  encoders produce the request bodies). The server test fails while the files are out of date; `just
  contract-update` rewrites them, and the diff is the change to the API's shape.

## Endpoints

| Method and path              | Success                               | Errors                                                       |
| ---------------------------- | ------------------------------------- | ------------------------------------------------------------ |
| `GET /api/health`            | `{ version, commit, ffprobeVersion }` |                                                              |
| `GET /api/libraries`         | `Library[]`, ordered by name          |                                                              |
| `POST /api/libraries`        | 201 `Library`, `Location`             | `validation_failed`                                          |
| `GET /api/libraries/{id}`    | `Library`                             | `library_not_found`                                          |
| `PUT /api/libraries/{id}`    | `Library`                             | `library_not_found`, `validation_failed`, `library_scanning` |
| `DELETE /api/libraries/{id}` | 204                                   | `library_not_found`, `library_scanning`                      |

A `Library` is `{ id, name, path, isEnabled, lastScannedAt, createdAt, updatedAt }`. `POST` and `PUT` take
`{ name, path, isEnabled }`, all required; `PUT` replaces them. The server trims the name and normalizes the path
before saving, and checks that:

- the name is 1–100 characters without control characters, and no other library has it, ignoring case (full
  Unicode case folding: "Straße" and "STRASSE" are the same name);
- the path is absolute, below `/`, without `..`, and neither equals, contains nor sits inside another library's
  path (compared by component: `/media/movies` and `/media/movies-4k` don't overlap);
- an enabled library's directory exists and is readable, when the library is added, moved or enabled. A disabled
  library can point at a share that isn't mounted yet, and an enabled one can be renamed while its share is down.

Saving checks the other libraries again inside the write's transaction, so concurrent saves can't create a
conflict. Removing a library removes its media files from the database; nothing on disk is touched. A new path
elsewhere takes the library's files with it (a share mounted somewhere new); a path inside the old one drops the
files outside it; a path around the old one keeps every file as it is (see `libraries::update`).

When the directory is checked (the library is added, moved or enabled), it's also compared with the other
libraries' directories with symbolic links resolved, so `/media/films`, a link to `/mnt/disk1/movies`, can't be
added next to a library at `/mnt/disk1/movies`. Libraries whose directory can't be resolved (a share that isn't
mounted) are skipped.

While a library's part of a scan is running, it can be renamed, enabled or disabled (which affects scans started
later), but moving or removing it answers `409 library_scanning`: the scan is walking its directory and saving files
under its path. The check runs in the same write transaction a scan uses to start a library, so neither can slip in
between. A library still waiting for its turn can be moved (the scan reads its path when the turn comes) or removed
(the scan skips it).

Known gaps, deliberately left for later: the overlap check sees symbolic links, but not bind mounts, nor a link created after the library was saved; and the recheck
inside the write's transaction compares text only. All of these can make one directory's files appear in two libraries under two
paths, never move a file from one library to another, since files are identified by path.

### Scans

| Method and path               | Success                | Errors                                                                          |
| ----------------------------- | ---------------------- | ------------------------------------------------------------------------------- |
| `POST /api/scans`             | 202 `Scan`, `Location` | `scan_running`, `library_not_found`, `library_disabled`, `no_enabled_libraries` |
| `GET /api/scans/active`       | `Scan` or `null`       |                                                                                 |
| `GET /api/scans/{id}`         | `Scan`                 | `scan_not_found`                                                                |
| `POST /api/scans/{id}/cancel` | 202 `Scan`             | `scan_not_found`, `scan_finished`                                               |

`POST /api/scans` takes `{ libraryId }`: one enabled library, or `null` for every enabled one. A `Scan` is
`{ id, libraryId, status, isCancelling, error, startedAt, finishedAt, libraries }`, where `status` is `running`,
`completed` (every library's part ran, even if some failed), `cancelled` or `failed` (the scan itself couldn't go
on: a database error, or the server stopped). `libraries` has a library scan per library, in the order they run
(by name): `{ libraryId, libraryName, status, error, startedAt, finishedAt, files }`, with `status` one of
`pending`, `running`, `completed`, `cancelled`, `failed`, and `files` the counts `{ found, unchanged, toProbe,
probed, failed, removed }` (`toProbe` is `null` until the walk has finished). While a scan runs, its counts are live.
`error`s are clauses that follow "Couldn't finish the scan: " and "Couldn't scan Movies: ".

A library scan:

1. Walks the library's directory for `.mkv` and `.mp4` files (ignoring case), in a blocking thread. It skips hidden
   entries (names starting with `.`: trash folders, and the `._` files macOS leaves on shares) and **doesn't follow
   symbolic links**, to files or directories, below the library's directory: a link can lead into another library,
   outside every library, or around in a loop, and the same file could be found under two paths. The library's
   directory itself may be a link. Paths that aren't valid UTF-8 are skipped and logged.
2. Compares what it found with the library's stored files. A file with the same size, mtime and parser version is
   unchanged, and only marked seen (in batches). New files, changed ones, ones probed under older parsing rules and
   ones whose last probe failed are probed, `LUX_PROBE_CONCURRENCY` (default 4) at a time, and each outcome is saved
   as it arrives.
3. Completes, and in one transaction sweeps the library's files it didn't find and sets the library's
   `lastScannedAt`. It fails instead, sweeping nothing, if its directory can't be read, if part of it couldn't be read
   (an unreadable subdirectory's files weren't found, but aren't gone), or if it found no files while some are stored
   (an unmounted share). A failed library scan doesn't stop the scan; the next library's runs.

Cancelling stops the walk at its next entry (or abandons it, if a stalled share has it blocked), stops spawning
probes, and drops the running ones, which kills their ffprobe. Nothing is swept and `lastScannedAt` doesn't change.
A cancel that arrives after the last file has been handled is too late, and the library scan completes: its walk
was complete, so the sweep is still right. SIGTERM cancels the running scan at once, refuses new ones
(`503 shutting_down`), and gives open requests and the scan seven seconds, from the signal, to finish and record that
it was cancelled. A request still open then (a client that stopped sending its body, a backup still being copied) is
dropped. Closing the database gets up to one more second, and blocking work left over (a walk stuck on a dead share)
one more, before the process exits anyway: nine seconds at most, inside the ten `docker stop` waits. Scans still `running` at
startup (the process was killed) are marked failed, never resumed. That happens after the port is bound, so a second
copy started by mistake on the same port exits without touching the first one's scan.

Deferred, with reasons:

- Nothing stops two servers on different ports from sharing one database. The second would mark the first one's
  scan failed, and each would run its own jobs. Lūx is one container on one NAS; an exclusive lock on the database
  for the process's lifetime is the fix if that ever changes.
- A walk abandoned on a stalled share keeps its blocking thread until the share answers. Repeated cancelled scans of
  the same dead share can pile these up, up to tokio's blocking-thread limit; the next scan of a dead share would
  wait for a thread. Rare enough on a NAS to wait for a real case.
- If recording a scan's end fails five times in a row, it stays `running` in the database until the next start,
  though its job has ended and another can start. The database is failing at that point anyway.

A running scan keeps its live counts in memory, and the `GET` endpoints overlay them on what's stored. Its progress
reaches the web app over the event stream (see "Events").

### Audits

| Method and path                   | Success                       | Errors                                           |
| --------------------------------- | ----------------------------- | ------------------------------------------------ |
| `GET /api/audits`                 | `Overview`                    |                                                  |
| `GET /api/audits/{slug}`          | `Audit`                       | `audit_not_found`                                |
| `GET /api/audits/{slug}/findings` | `Page<Finding>`, by file name | `audit_not_found`                                |
| `POST /api/audit-runs`            | 202 `AuditRun`, `Location`    | `scan_running`, `audit_running`, `shutting_down` |
| `GET /api/audit-runs/active`      | `AuditRun` or `null`          |                                                  |
| `GET /api/audit-runs/{id}`        | `AuditRun`                    | `audit_run_not_found`                            |

An audit is a fixed rule, in code (`server/src/audits/rules.rs`): `{ slug, name, description, severity,
findingCount }`, with `severity` one of `info`, `warning`, `error`, and `findingCount` `null` until a run has
completed. Slugs are kebab-case, since they're in URLs, and are the old app's. The `Overview` is `{ lastRun,
isOutdated, audits }`: the latest completed run (the one the findings are from), whether files have been added or
probed again since it started, and every audit, errors first. A `Finding` is `{ mediaFileId, fileName, path,
libraryId, libraryName }`. An `AuditRun` is `{ id, status, error, startedAt, finishedAt, findingCount }`, with
`status` one of `running`, `completed`, `failed`, and `findingCount` the findings a completed run made (a file once
per audit it breaks), `null` otherwise.

The user runs every audit at once, from the Audits page: never after a scan, never on a timer. A run is a job: it
takes the one slot, so it never runs alongside a scan, and neither starts while the other runs. It evaluates every
audit, replaces the findings and records itself completed in one write transaction, so the findings are always one
moment's, and a run that fails leaves the previous ones standing (the page says so). It takes a second or two on a
large library, during which other writes (saving a library) wait. A run can't be cancelled; SIGTERM stops one between
two audits, rolling it back, and one still `running` at startup is marked failed. Findings belong to media files: a
file that's removed takes its findings with it at once, but a file that changes keeps its findings until the next
run, which is what `isOutdated` is for.

The rules match on what the parser derived, never on ffprobe's strings. Two notions recur. A file's **main audio**
is its audio tracks marked default, or its first audio track if none is: what a player picks on its own. Its **main
video** is its first video track (cover art isn't video).

| Slug                             | Severity | Finds files whose…                                                                |
| -------------------------------- | -------- | --------------------------------------------------------------------------------- |
| `audio-7-1-without-eac3`         | error    | main audio is lossless with a 7.1 layout, and no E-AC-3 track of 768 kb/s or more |
| `dts-hd-ma-without-eac3`         | error    | main audio is DTS-HD MA (without DTS:X), and no track is E-AC-3                   |
| `dts-x-without-eac3`             | error    | main audio is DTS:X, and no track is E-AC-3                                       |
| `truehd-without-eac3`            | error    | main audio is TrueHD (Atmos or not), and no track is E-AC-3                       |
| `dv-profile-5`                   | error    | main video is Dolby Vision profile 5                                              |
| `low-1080p-bitrate`              | error    | main video is 1800–2999 pixels wide at a known bitrate of 5 Mb/s or less          |
| `low-2160p-bitrate`              | error    | main video is 3000 or more pixels wide at a known bitrate of 15 Mb/s or less      |
| `missing-audio-language`         | warning  | audio tracks include one without a language (`und` counts as none)                |
| `missing-subtitle-language`      | warning  | subtitle tracks include one without a language                                    |
| `multiple-default-audio-streams` | info     | audio tracks include more than one marked default                                 |
| `multiple-video-streams`         | info     | video tracks number more than one                                                 |

The thresholds and the "any E-AC-3 at all" fallback of the DTS and TrueHD audits are the old app's. Audits read only
the stream tables, and files whose probe failed have none, so they break no audit.

Deferred, with reasons:

- Findings name the file, not the track that broke the rule: the file's page (M8) shows its tracks.
- Audits are fixed, thresholds included. Making them settings was considered for M7 and declined: findings mean the
  same thing everywhere, and nothing has asked for it yet.

An audit's page fetches the audit and a page of its findings separately, and takes a response only if it answers
the latest request for it, so a late answer from another page of findings is dropped (and `Main` drops those from an
earlier visit). It fetches both again when a run completes, and when a scan finishes, since a removed file takes its
findings with it.

### Events

| Method and path   | Success                               | Errors |
| ----------------- | ------------------------------------- | ------ |
| `GET /api/events` | `text/event-stream`, until it's ended |        |

Jobs publish what they do on an in-process bus (`server/src/events.rs`), and `GET /api/events` streams it as
server-sent events. The stream opens with a comment, so the body starts at once (Firefox doesn't report a stream
open until some of it arrives), and a comment every 15 seconds keeps proxies from closing it. Each event's `data`
is one JSON object with a `type`:

| `type`                  | Fields                                           | When                                                     |
| ----------------------- | ------------------------------------------------ | -------------------------------------------------------- |
| `scan_started`          | `scanId`                                         | A scan has been recorded and starts                      |
| `library_scan_started`  | `scanId`, `libraryScanId`, `libraryId`           | A library's part of it starts                            |
| `scan_progress`         | `scan`, as `GET /api/scans/{id}` shows it        | Once a second while a scan runs, if anyone is listening  |
| `library_scan_finished` | `scanId`, `libraryScanId`, `libraryId`, `status` | Recorded, with the library's `lastScannedAt` if complete |
| `scan_finished`         | `scanId`, `status`                               | Recorded; another job can start                          |
| `audit_run_started`     | `auditRunId`                                     | A run has been recorded and starts                       |
| `audit_run_finished`    | `auditRunId`, `status`                           | Recorded, with its findings if it completed              |
| `resync`                |                                                  | This listener fell behind and missed some events         |

Events are hints: the snapshot endpoints are the record. A page that sees one fetches what it shows again, rather than
patching its copy; the exception is `scan_progress`, which carries the whole scan so that the Libraries page can show
it as it is. No `scan_progress` follows a scan's `scan_finished`. A listener more than 256 events behind gets
`resync`, and the web app fetches everything again, as it does whenever the stream (re)opens: whatever happened while
it was closed was missed.

Pages keep the latest scan or run they know of, and take in only newer news (`Freshness`: news of the same job is
newer only while it's known to be running; otherwise the job that started later is newer, since one runs at a time).
So a late answer can't take a finished job back to running, and dismissing a finished one only hides it. A page also
remembers the last job the stream said has ended, and drops news that it runs; it fetches that job to show how it
ended, whether or not it was following it, and the Audits page fetches the overview at once when a run completed.
Catching up starts a new epoch: answers about jobs asked for earlier are dropped, and the page asks for the job
running now, how the one it followed ended if that's no longer it, and how the last job heard to end did if that
isn't known. A start or cancel answered from an earlier epoch is asked about again by id. A failed request about a job
is retried after five seconds, since nothing else would ask again. A job's end is published only once its slot is
free, so a listener can start another job as soon as it hears.

Deferred, with reasons:

- Jobs are ordered by when they started, which assumes the clock doesn't step backwards between two of them (or two
  start in the same millisecond, which a request's round trip makes unlikely). If the NAS's clock is set back, a
  page can ignore the jobs after it until it's reloaded. A sequence number the server assigns to each job would fix
  it, at the cost of a migration; it hasn't been worth it yet.

The stream sends a comment every 15 seconds so that proxies don't close it, and isn't subject to the JSON endpoints'
30-second timeout. It ends when the server begins to stop, since the server waits for every response to finish
before it exits. In the browser, `main.js` opens it with `EventSource`, which retries a dropped stream by itself but
gives up for good when an attempt gets an answer that isn't a stream (a proxy's 502 while the server restarts); then
`main.js` reopens it, waiting from one second up to 30 between attempts. The shell says when the server can't be
reached.

### Media files

| Method and path                     | Success                         | Errors                                    |
| ----------------------------------- | ------------------------------- | ----------------------------------------- |
| `GET /api/media-files`              | `Page<MediaFileSummary>`        | `invalid_request`                         |
| `GET /api/media-files/{id}`         | `MediaFile`                     | `media_file_not_found`                    |
| `GET /api/media-files/{id}/ffprobe` | the report, as ffprobe wrote it | `media_file_not_found`, `probe_not_found` |

The list takes `?q=`, `?libraryId=` and `?probeFailed=` (`true` or `false`) beside the page. Without `q` it's by
file name, ignoring case, then path; with `q` it's best match first (FTS5's bm25, a match in the file name counting
ten times one elsewhere in the path). Every word of `q` must match as a prefix of a word in the path, accents and
case aside; FTS5's syntax is searched for as text. A blank `q` is no search, and one without letters or digits
finds nothing.

A `MediaFileSummary` is `{ id, libraryId, libraryName, name, displayName, path, sizeBytes, durationMs, probedAt,
probeError, video, audio }`: `displayName` is the name without its extension, `probeError` why the last probe
failed (`null` if it worked), `video` the main video track as `{ codec, codecLabel, width, height, resolution,
resolutionLabel, hdrFormat, hdrLabel }` and `audio` one main audio track (the first default, or the first) as `{
format, formatLabel, immersive, immersiveLabel, layout, layoutLabel, language }`, each `null` without one. A
`MediaFile` adds `modifiedAt`, `createdAt`, `updatedAt`, the `probe` (`{ ffprobeVersion, parserVersion, tookMs,
container, containerLabel, durationMs, bitRateBps, video, audio, subtitles }` with every track's raw and derived
values, or `null` after a failed probe) and `findings`, the audits it breaks as `{ slug, name, severity }`, in the
audits' order.

Every derived value comes with a `…Label` to show: "HEVC", "2160p" (by width: 3000 and up; 1800 for 1080p, 1200
for 720p, otherwise SD), "Dolby Vision", "DTS-HD MA", "Dolby Atmos", "7.1", "PGS". The web app shows labels and
groups by values, and doesn't know the rules behind either.

### History

| Method and path    | Success              | Errors            |
| ------------------ | -------------------- | ----------------- |
| `GET /api/history` | `Page<HistoryEntry>` | `invalid_request` |

The scans and audit runs together, newest first by when they started. Each entry is the job as its own endpoint
shows it (a running scan with its live counts), with `type`: `scan` or `audit_run`.

### Dashboard

| Method and path      | Success     | Errors |
| -------------------- | ----------- | ------ |
| `GET /api/dashboard` | `Dashboard` |        |

`{ totals, libraries, video, audio, audits, recentlyProbed }`. `totals` is `{ files, sizeBytes, durationMs,
probeFailures }`; each library has the same, with `libraryId`, `name`, `isEnabled` and `lastScan` (`{ scanId,
status, error, finishedAt }` of its latest finished library scan, or `null`). `video` is `{ resolutions,
hdrFormats, codecs }` and `audio` `{ formats, immersive, layouts }`, each a list of `{ key, label, files }`, most
files first, counting each file's main video and main audio track; files without one aren't counted, and the
layouts gather every unusual channel count under `other`. `audits` is `{ lastRun, isOutdated, files }`, with
`files` (`{ error, warning, info }`, `null` until a run has completed) counting each file that breaks an audit once,
under the most severe one. `recentlyProbed` is the ten files probed last, as summaries.

### Preferences

| Method and path        | Success       | Errors                                 |
| ---------------------- | ------------- | -------------------------------------- |
| `GET /api/preferences` | `Preferences` |                                        |
| `PUT /api/preferences` | `Preferences` | `validation_failed`, `invalid_request` |

`{ dateFormat, timeFormat, numberFormat, timeZone }`: `month_day_year` ("Dec 6, 2026"), `day_month_year` ("6 Dec
2026") or `year_month_day` ("2026-12-06"); `twenty_four_hour` ("14:05") or `twelve_hour` ("2:05 PM");
`comma_period` ("1,234.5"), `period_comma` ("1.234,5") or `space_comma` ("1 234,5"); and an IANA zone name, or
`null` for the browser's. One row, which `PUT` replaces whole. The server checks the zone's shape only (`Area/City`
in letters, digits and `_+-`); the browser does the formatting, and shows a zone it doesn't know in its own.

The web app formats times in the browser, with `Intl`, through the `<lux-time>` element in `main.js`: it knows
each zone's rules, so a July date shows summer time in December. (Elm's `Time.here` is today's offset, which was
an hour off for dates across a daylight-saving change.) Each time's full form and zone are in its tooltip.

`Main` makes every save, so its answer arrives even when the user has left the Settings page by then. Saves are
numbered and only the latest one's answer is taken, and the startup read is dropped once a save has been made, so an
older answer can't replace newer preferences. The form can't be changed while a save is on its way.

`<lux-time>`'s output (each format, summer and winter dates, midnight, an unknown zone) and the order in which `Main`
takes preference answers are covered by the end-to-end tests (`web/e2e/settings.spec.js`), not by unit tests: the
web app has no JavaScript test runner, and `Main` needs a `Browser.Navigation.Key`, which Elm tests can't make.

### Backup

| Method and path   | Success                     | Errors           |
| ----------------- | --------------------------- | ---------------- |
| `GET /api/backup` | the database, as a download | `backup_running` |

A consistent copy of the whole database (the libraries, every probe, the history, the preferences) as
`lux-YYYY-MM-DD.sqlite`, the date in UTC. It's made with `VACUUM INTO` in one read transaction, so a scan saving
files meanwhile doesn't tear it, into a temporary file beside the database, which is unlinked as soon as it's open:
nothing is left behind however the download ends. One copy is made at a time; the lock covers the copying, not the
sending. The copy runs in a task of its own that holds the lock and cleans up, since SQLite goes on copying when the
request is abandoned; a copy a stopped process left is deleted at the next start. A `GET`, so a plain link
downloads it, outside the JSON endpoints' timeout; the download is cut short when the server begins to stop, which
would otherwise wait for it. It needs free space beside the database as large as the database.

Restoring is by hand: stop Lūx, put the file where `LUX_DATABASE_PATH` points, delete the `-wal` and `-shm` files
beside it if there are any (they belong to the old database), and start Lūx. Migrations bring an older backup up to
date.

## Web app

- `Main` owns routing, the build and the preferences, and hosts one page at a time. A page with state is a
  `Page.*` module with its own `Model`, `Msg`, `init`, `update` and `view`; it's initialized when its route is
  entered. `Main` counts the pages entered and tags each page's messages with its visit, dropping those of an
  earlier one: a response that arrives after the user left a page and came back belongs to a page that's gone.
- `Api` holds the request helpers and `Api.Error` (`Rejected Problem | Unreachable | Unexpected`); `Api.*`
  modules hold each endpoint group's types, decoders, encoders and requests. Ids are opaque types.
- After a write succeeds, the page fetches its data again rather than patching its copy, so it shows what the
  server saved.
- Shared view code lives in `Ui.*`. Modals are `Ui.Dialog`: rendering it opens a native modal `<dialog>` (through
  the `<lux-modal>` custom element in `main.js`, since Elm can't call `showModal()`), and Escape or Cancel closes
  it.
- Times arrive as ISO-8601 strings and are decoded to `Time.Posix`. `Format` shows them through `<lux-time>`
  (see "Preferences"), and groups numbers, the way the preferences say. `Main` loads the preferences at start and
  uses the defaults until they arrive; the Settings page loads its own copy, so it can't save the defaults over
  them, and `Main` saves them.
- Pages that show what jobs change subscribe to `EventStream`, the ports `main.js` feeds from `GET /api/events`.
  Nothing polls.
- A page that changes the URL itself (the media files list, the search palette) returns a `Route.Navigation` from its
  `update`, `Push` or `Replace`, and `Main`, which holds the navigation key, goes there. `Main` hands the new URL
  back to the page (`Page.MediaFiles.changed`), and only then does the page fetch, so the URL is always what's
  shown. Keeping navigation out of the pages keeps their logic testable without `Main`.
- Lists that change under the user as jobs finish (the media files, the files probed last, the libraries' stats,
  History) are keyed by id (`Html.Keyed`), so a row added above doesn't take over the rows below it, and a focused
  link keeps pointing where it did.
- Sizes, durations and rates are formatted in the browser (`Format`), in decimal units (1 GB is 10⁹ bytes), with
  the number format's separators. Counts and labels come from the server.

### Media files pages

- **The list** (`/media`, in the sidebar) is by name, or best match first with `?q=`, narrowed by `?library=` and
  `?probeFailed=true|false`, 50 to a page (`?page=`). All of it is in the URL, so Back returns to the previous
  view. A filter or page is a new history entry. Typing a search adds one entry when the search starts (300 ms
  after the last keystroke, or on Enter), and replaces it as the search is refined, so Back doesn't step through
  each word. The page tells its own navigations from Back by remembering the query it asked for: the search box
  is left alone when the URL becomes that one (the user may be typing on), and shows the URL's search otherwise.
  What's shown stays, dimmed, until the next answer, and only the latest request's answer is taken; its pages
  aren't offered meanwhile, since they'd pair the old answer's page number with the new query. The libraries for
  the filter are fetched again when the page catches up with the event stream, or on "Try again".
- **A file's page** (`/media/{id}`) shows its summary, the audits it breaks (as of the last completed run, from
  `GET /api/audits`, or without a date if that can't be fetched), each video track, the audio and subtitle tracks as tables, and ffprobe's report. The report
  is fetched only when it's opened, and shown as ffprobe wrote it; "Open as JSON" opens the endpoint in a tab, and
  Copy goes through `<lux-copy>` in `main.js`, which falls back to `execCommand("copy")` where
  `navigator.clipboard` doesn't exist: on plain HTTP, which is how a NAS is often reached. An unknown or malformed
  id is "File not found".
- Both fetch again when a library's part of a scan or a scan finishes (files are probed and removed), and the
  file's page when an audit run completes. The list doesn't follow `scan_progress`: a long scan's new files appear
  as each library's part finishes.
- **Audit findings link to their files**, and a file's page links its library to the list, filtered to it.
- **The search palette** (`SearchPalette`) opens over any page with ⌘K (Ctrl K elsewhere), `/` outside a text
  field, or the sidebar's Search button. `main.js` catches the keys, so the browser doesn't act on them too, and
  ignores them while a modal is open. It searches `GET /api/media-files?q=` 200 ms after the last keystroke, shows
  eight results with their library and main video and audio, and links to the list for the rest. The arrow keys
  choose a result (stopping at the ends; none of the keys while an input method is composing), Enter opens it,
  Escape closes the palette, and so does any change of URL, which covers clicks on its links. A blank search asks
  for nothing, and a search that worked isn't repeated. While open, it searches again when a scan finishes part of
  its work or the stream catches up. Its keystrokes and searches are numbered across openings, so an answer from an
  earlier opening can't pass for the current one's.

### Dashboard and History pages

- **The Dashboard** (`/`) shows the totals as tiles (files, size, running time, probe failures), each library's
  totals and last scan (with why it failed), the files by severity as of the last audit run (and whether files have
  changed since), the main video and audio as ranked bars, and the ten files probed last. Each bar is a count's share
  of the files with a main video track, or a main audio one: the sum of the resolutions, or of the audio formats. The
  web app adds the counts up; which file counts where is the server's. Files, libraries and probe failures link to
  the media files list, filtered; files link to their pages. Without libraries, it points to the Libraries page.
  It fetches again when a library's scan, a scan or an audit run finishes, and on catch-up; it doesn't follow a
  scan's progress, which the Libraries page and History show.
- **History** (`/history?page=`) lists the scans and audit runs, 50 to a page, newest first: what each covered, its
  status, when it started and how long it took, each library's part of a scan (as the Libraries page's scan panel
  shows it, `Ui.Scan.libraries`), and an audit run's findings or error. A running scan's entry follows its
  `scan_progress` events, taking only newer news (`Freshness`), so a late event can't take a finished scan back to
  running. A job starting or finishing, a library's scan finishing, or catching up fetches the page again. Running
  jobs don't show a running time: that would need a clock ticking on the page.

`<lux-copy>` (with `navigator.clipboard` and without it, as on plain HTTP), the shortcut listener, the palette's
focus handling, and `Main`'s parts (closing the palette on a URL change, handing the list its new URL) are covered
by the end-to-end tests (`web/e2e/media-files.spec.js`, `search.spec.js`), for the same reasons.

Deferred, with reasons:

- Languages are shown as the tags files carry (`eng`, `jpn`). Names would need a table of ISO 639 codes, which
  belongs on the server; nothing has needed it yet.
- The Dashboard's counts (2160p, Dolby Vision, DTS-HD MA…) don't link to the matching files: the list would need a
  filter per value on `GET /api/media-files`. Decided against for now; libraries and failed probes, which the list
  can filter by, link.

## Testing

| Level       | Where                                         | What                                                                       |
| ----------- | --------------------------------------------- | -------------------------------------------------------------------------- |
| Server unit | `#[cfg(test)]` modules beside the code        | Parsing, validation, queries, handlers through the router                  |
| Server      | `server/tests/`                               | Real ffprobe on generated media, stand-in ffprobes for its failures, scans |
| Contract    | `contract/`, `web/tests/ContractFixtures.elm` | Every JSON shape, rendered by the server and decoded by the web app        |
| Web         | `web/tests/`                                  | Routes, formatting, decoders, and each page's `update` and `view`          |
| End to end  | `web/e2e/`                                    | The release binary in Chromium, Firefox and WebKit                         |
| Image       | `docker/smoke-test.sh`                        | The Docker image: a scan with its ffprobe, users, PID 1, `docker stop`     |

The end-to-end tests are Playwright's, run against the release binary (`just test-e2e` builds it), so they cover
the embedded assets and the server's real HTTP as well as the browser-only parts (the custom elements, the ports,
`Main`). Each test starts its own server (`web/e2e/lux.js`) on a free port (`LUX_PORT=0`; the log line says which),
with a temporary database, libraries in a temporary directory, and a stand-in ffprobe that answers with the
server's ffprobe fixtures: a file's content names the fixture, or says `broken`, and a file marked `gated` isn't
probed until the test opens the gate, so a test can watch a scan while it runs instead of racing it. Tests set up
through the API and check what the pages show. Each server is stopped with SIGTERM, and must exit cleanly within ten seconds
(what `docker stop` gives it), or it's killed and its test fails.

They're part of `just ci` and run in their own CI job, whose image has both toolchains and the browsers for the
Playwright version `web/package.json` pins (exactly, so the two can't drift). Not in `just test`: they need the
release build and the browsers (`just setup-e2e`). CI runs two workers, and waits up to ten seconds for what a
test expects: a container's CPU quota doesn't change the CPU count Playwright sizes its workers by, so it would
start more browsers than a small agent has CPUs. Playwright's downloaded browsers don't run on NixOS, which the
flake doesn't cater for yet.

They found four bugs, all fixed: WebKit reusing answers, twice over (see "API conventions"), Firefox not seeing
the event stream open until its first keep-alive (see "Events"), and, on macOS only, a quick probe waiting for a
slow one. On macOS the standard library makes a child's pipes and marks them close-on-exec in two steps, so an ffprobe started by another thread in between inherited the first one's pipes and
held them open; ffprobe is now started by one thread at a time.

## Deployment

Lūx ships as one Docker image, built from the `Dockerfile` at the root. It isn't published to a registry yet: the
README has users build it from a clone (`just docker-build` does the same, as `lux:local`).

**The build** has three stages and a runtime:

- **ffprobe**, compiled from FFmpeg's release tarball at the flake's version (9.0.2), fetched by `ADD --checksum`
  (the tarball's signature checks out against FFmpeg's release key; the Dockerfile notes which). Only FFmpeg's own
  demuxers, parsers and decoders, plus zlib and bzip2 for compressed Matroska tracks: no encoders, muxers, filters,
  devices, network or hardware acceleration, and nothing GPL, so the binary is LGPL. It's 16 MB and links only libc,
  zlib and bzip2; Debian's `ffmpeg` package would add 400 MB and 212 libraries. On 15 generated samples (H.264,
  10-bit HEVC with HDR10 and HLG, AV1 in MKV and MP4, VP9, MPEG-2, MJPEG; AAC, AC-3, E-AC-3, TrueHD, DTS, FLAC, Opus,
  PCM; SRT, ASS and mov_text subtitles; attachments, cover art, zlib-compressed tracks, two video tracks), its reports
  are byte for byte the flake's full ffprobe's, with the server's arguments. AV1 needs no decoder library: the
  parser gives what ffprobe reports. The stage takes about a minute on Apple silicon, a few under amd64 emulation,
  and is cached until its version changes.
- **The web app**, with the Node, pnpm and Elm of the CI web image.
- **The server**, with the CI server image's Rust. Dependencies are built in a layer of their own, against a
  stand-in crate, so a source change recompiles only Lūx. The build context has no `.git`, so the commit comes in
  as the `LUX_COMMIT` build argument; `build.rs` reads `/VERSION`.
- **The runtime**: `debian:trixie-slim`, `tini`, ffprobe and `lux` (about 110 MB on amd64). `.dockerignore`
  admits only what the build reads.

Versions in the Dockerfile must match the flake and the CI images, by hand: bumping FFmpeg means its version and
checksum in the Dockerfile too. Base images are tags, not digests, and Dependabot leaves Docker alone (see
`.github/dependabot.yml`), so the toolchain moves only when the flake does.

**In the container:**

- `LUX_HOST=0.0.0.0`, port 8040, the database at `/data/lux.db` on a volume, and `LUX_FFPROBE_PATH` pointing at
  the image's ffprobe. Media is mounted read-only wherever the user likes; `/media` in the examples.
- It runs as 1000:1000, which owns `/data` in the image, so a new named volume is writable. `--user` runs it as
  someone else (Unraid's appdata belongs to 99:100), with a `/data` that user owns; no passwd entry is needed. When
  the database can't be opened, the error names the uid and gid the process runs as (from `/proc/self/status`),
  since a volume owned by someone else is the usual cause. A PUID/PGID entrypoint that starts as root and changes
  ownership was considered and declined: the container never runs as root.
- **`tini` is PID 1** (`ENTRYPOINT ["/usr/bin/tini", "-s", "--"]`), and passes SIGTERM on to `lux`. The binary
  reaps its own children (tokio waits for each ffprobe, and kills one that's dropped), but as PID 1 it wouldn't reap
  processes it didn't start: an orphan (from a `docker exec`, say) stayed a zombie in a test without tini, and was
  reaped with it. `-s` keeps tini reaping when something else is PID 1 (`docker run --init`).
- `docker stop` sends SIGTERM, and kills the container if it hasn't exited after its stop timeout. Lūx cancels a
  running scan at once and exits within nine seconds whatever is open (see "Scans"); usually in well under one. The
  timeout is traditionally ten seconds, but Docker 29.7 made the default configurable (`default-stop-timeout`), and
  the Docker Desktop this was written on kills after about three, which would cut short a stop held up by a stuck
  request. An image can't set it, so the README's examples do (`--stop-timeout 10`, `stop_grace_period: 10s`), and
  so does the smoke test. A container killed anyway loses the scan it was running, which is marked failed at the next
  start.
- **`HEALTHCHECK` runs `lux healthcheck`**, a subcommand that sends one HTTP/1.1 `GET /api/health` over a plain
  socket to the address `LUX_HOST` and `LUX_PORT` name (loopback when listening everywhere) and exits 0 on a 200.
  The image has no curl or wget, and the subcommand needs no new dependency. With `LUX_PORT=0` there's no port to
  ask, and it fails.
- Logs are plain text on stdout, without colors unless stdout is a terminal.

**The smoke test** (`docker/smoke-test.sh`, `just docker-smoke`) runs the image as a user would. It generates
sample media with ffmpeg (testsrc and a sine; never real media) in a temp dir, mounted read-only, and gives the
database a volume of its own. It checks that the server answers on a published port with the image's ffprobe, runs
as 1000:1000 under tini as PID 1 (and as another user with `--user`), stops with the uid to fix when `/data` isn't
writable, and that Docker reports it healthy. It scans the samples through the API and checks what the image's
ffprobe found, including a failed probe. It checks that an orphan is reaped and that a cancelled scan leaves no
ffprobe behind. Then, with a scan running and a request whose body never arrives held open, it runs `docker stop`
(with a ten-second stop timeout), checks the exit code (0), the time (under ten seconds; the request makes it wait
out the seven) and that the request was dropped, starts the container again, and checks that the scan was recorded
as cancelled and the data kept. The scans it cancels and stops are of 2,000 links to a sample with 16 audio tracks,
probed one at a time: ten seconds or more of scanning, where the test acts within a second of the first probe.
That's a margin rather than a gate (a gate would take a stand-in ffprobe, and the point is the real one), and a
scan that finishes first fails the test with that reason. It removes the
container, the volume and the temp dir however it ends. It needs only Docker, curl and bash, and ffmpeg on `PATH`
or in an image (`LUX_SMOKE_FFMPEG_IMAGE`). JSON fields are picked out with `grep`, since the API's JSON is compact.

**CI** builds the image for linux/amd64 and smoke-tests it in its own job (`:docker: Image`), on the hosted agent's
own image, which has Docker, with ffmpeg from the CI server image. Layers are cached in the hosted registry
(`lux-image-cache`, every stage's, through a BuildKit container builder), so the ffprobe stage and the Rust
dependencies are rebuilt only when they change. Nothing is pushed anywhere else.

The image builds natively for whichever platform builds it. arm64 is built and smoke-tested on Apple silicon by
hand; CI builds only amd64, which is what Unraid runs.

Deferred, with reasons:

- **Publishing** (to GHCR, say, tagged with `/VERSION` and `latest`) waits for a first release; until then users
  build the image. It would need a registry token in Buildkite, and a rule for when a build publishes.
- **An Unraid template** needs a published image to point at. The README describes the fields to fill in instead.
- **arm64 in CI**: only by hand for now. Natively it would need an arm64 queue and a manifest that joins the two;
  under emulation, compiling ffprobe and Lūx is slow, and emulation can hide failures.
- **Security updates** reach the image only when it's rebuilt: Debian's when the build pulls a newer base image
  (`docker build --pull`, as the README's upgrade steps do; a plain rebuild reuses the cached base and package
  layers), ffprobe only when the Dockerfile's FFmpeg version is bumped, with the flake. ffprobe reads only headers, of files the user
  chose, so a timely FFmpeg bump on a security release is the commitment.
- The CI server image's ffmpeg is Debian's (7.1.6), not the flake's 9.0.2. It generates the server tests' and the
  smoke test's media, which any recent ffmpeg can do; the probing that matters runs on 9.0.2 everywhere else.

## Changes from the old app

Deliberate differences, so a comparison between the two doesn't flag them as bugs:

- Scans are manual only, and can target one library. Audits run on demand, not after every scan. A scan can be
  cancelled, and a crash no longer leaves one `running` forever.
- `.MKV` and `.MP4` count as media files, as well as `.mkv` and `.mp4`. Hidden files and directories are skipped
  (the old app probed macOS's `._` files, which always fail).
- A file whose probe failed is probed again on every scan, rather than only once it changes: the failure may have been
  a share that was slow to wake. Unchanged files are still never probed again.
- A library whose directory is missing or partly unreadable, or empty while files are stored from it, fails its part
  of the scan, with the reason, and keeps its files. The old app swept after a walk that found nothing.
- Probe failures are stored with their reason (exit code, stderr excerpt), not just logged.
- A zero bitrate is stored as unknown, so files without bitrate metadata no longer count as "low quality".
- The DTS:X audit works. The old query matched the exact string `DTS-X`, which ffprobe never reports. It also finds
  DTS:X over DTS-HD HRA.
- Audits take a file's main audio to be its default tracks, or its first track if none is default; the old app
  looked only at default tracks, so a file without any escaped every audio audit.
- The lossless 7.1 audit goes by layout rather than channel count: eight channels in another layout (octagonal)
  aren't 7.1, and a 7.1 bed with height channels is. Lossless is the parser's flag, so A-law and mu-law PCM aren't
  lossless, as before.
- The Dolby Vision profile 5 and low-bitrate audits look at the first video track. The old app looked at every video
  track for profile 5, and for bitrate at the stream at index 0, which missed files whose video isn't stream 0.
- An audit run replaces every finding at once, and a failed run changes nothing; the old app updated each audit on
  its own. A removed file's findings go with it, and the Audits page says when files have changed since the last
  run.
- An audit's findings come in pages, with their total; the old app showed the first 50.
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
- The Dashboard has no Scan button: scans start from the Libraries page, which follows them. It shows what's in the
  libraries (breakdowns, the audits' findings, the files probed last), which the old one didn't.
- History has the audit runs beside the scans, each library's part of a scan with its counts, and follows a running
  scan live; the old page listed scans only, ten to a page, without updating.
- Library paths may contain any characters; the old app accepted only ASCII letters, digits, spaces and `._-`. A
  trailing or doubled slash is normalized away instead of being an error.
- Libraries can't nest, library names are unique ignoring case, and an enabled library's directory must exist. The
  old app checked none of these.
- Libraries are listed by name, not by when they were added.
- There's a media files page, with search, filters and paging. The old app had only the palette.
- The search palette shows eight results, best match first, with their library and formats, and links to the
  rest; the old app showed up to 50 names, most recently probed first. It searches from the first character (the
  old app waited for two).
- A file's page shows the audits it breaks and its library by name, every track's derived values beside the raw
  ones, and the ffprobe report in a section that can be closed, copied or opened as JSON (the old app's dialog
  couldn't be closed, and lost the report's line breaks).

## Roadmap

One branch and pull request per milestone.

| #   | Milestone                                                                              | Status |
| --- | -------------------------------------------------------------------------------------- | ------ |
| M1  | Skeleton: server, web app, embedded assets, dev loop, tooling                          | done   |
| M2  | Probe: ffprobe parsing (adapted from lunayo), fixtures, parity with the old app        | done   |
| M3  | Persistence: schema, migrations, repositories, FTS5                                    | done   |
| M4  | Libraries end to end: API, page, contract fixtures; sets conventions for both sides    | done   |
| M5  | Scans: walk, reconcile, probe, job coordinator, events, cancellation[^m5]              | done   |
| M6  | Audits: the rules, rewritten against the typed audio format                            | done   |
| M7  | The rest of the API: dashboard, history, media files, search, preferences, backup, SSE | done   |
| M8a | Media files in the web app: the list, a file's page, links to files, search palette    | done   |
| M8b | The rest of the web app: the Dashboard and History pages                               | done   |
| M9a | End-to-end tests: Playwright against the release binary, in CI                         | done   |
| M9b | Docker image, README for running it                                                    | done   |

M7 shipped as two pull requests. M7a: the event stream and live updates on the existing pages. M7b: media files and
search, history, the dashboard, preferences with the Settings page, and backup. The web app has decoders for media
files, history and the dashboard, checked against the contract; their requests come with their pages in M8.

M8 ships as two pull requests too. M8a: the media files list (its own entry in the sidebar), a file's page with its
tracks, findings and raw ffprobe report, links to files from the audits' findings, and the search palette. M8b: the
Dashboard and History pages, which link into M8a's.

M9 ships as two pull requests as well. M9a: the end-to-end tests, and the server bugs they found. M9b: the Docker
image, its smoke test in CI, and a README for running Lūx (see "Deployment").

[^m5]: Includes deciding what editing or removing a library does while a scan of it is running: see "Endpoints".
