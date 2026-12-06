-- Scans: what the user started, and what each part of it did.
--
-- A scan covers every enabled library, or one the user chose. It has a
-- library scan for each library it covers, created up front as `pending` and
-- run one at a time, in `position` order. These are records of what happened,
-- so they have `started_at` and `finished_at` rather than `created_at` and
-- `updated_at`.
--
-- At startup, rows still `pending` or `running` belong to a process that
-- stopped without finishing them; they're marked `failed` and never resumed.

-- `library_id` is the library the user chose, or NULL for every enabled one.
-- `error` says why a scan failed; it's NULL otherwise. A scan whose library is
-- removed goes with it.
CREATE TABLE scans (
    id          TEXT    NOT NULL PRIMARY KEY,
    library_id  TEXT    REFERENCES libraries (id) ON DELETE CASCADE,
    status      TEXT    NOT NULL CHECK (status IN ('running', 'completed', 'cancelled', 'failed')),
    error       TEXT,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER,
    CHECK ((status = 'running') = (finished_at IS NULL))
) STRICT;

CREATE INDEX scans_status ON scans (status);

-- One library's part of a scan. Its id is what `media_files.last_seen_scan_id`
-- holds for the files it found.
--
-- The counters describe its files:
--
-- - `found`: media files the walk found.
-- - `unchanged`: found files whose fingerprint and parser version matched, so
--   they weren't probed again.
-- - `to_probe`: found files that were new, changed, or failed their last
--   probe. NULL until the walk has finished.
-- - `probed` and `failed`: probes that succeeded and failed so far.
-- - `removed`: stored files the walk didn't find, deleted once it completed.
--
-- Counters are written when the library scan finishes; while it runs, the
-- live numbers are in the server's memory.
CREATE TABLE library_scans (
    id          TEXT    NOT NULL PRIMARY KEY,
    scan_id     TEXT    NOT NULL REFERENCES scans (id) ON DELETE CASCADE,
    library_id  TEXT    NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    position    INTEGER NOT NULL CHECK (position >= 0),
    status      TEXT    NOT NULL CHECK (status IN ('pending', 'running', 'completed', 'cancelled', 'failed')),
    error       TEXT,
    started_at  INTEGER,
    finished_at INTEGER,
    found       INTEGER NOT NULL DEFAULT 0 CHECK (found >= 0),
    unchanged   INTEGER NOT NULL DEFAULT 0 CHECK (unchanged >= 0),
    to_probe    INTEGER CHECK (to_probe >= 0),
    probed      INTEGER NOT NULL DEFAULT 0 CHECK (probed >= 0),
    failed      INTEGER NOT NULL DEFAULT 0 CHECK (failed >= 0),
    removed     INTEGER NOT NULL DEFAULT 0 CHECK (removed >= 0),
    UNIQUE (scan_id, position),
    UNIQUE (scan_id, library_id),
    -- One cancelled or failed before its turn came never started.
    CHECK (status <> 'pending' OR started_at IS NULL),
    CHECK (status NOT IN ('running', 'completed') OR started_at IS NOT NULL),
    CHECK ((status IN ('pending', 'running')) = (finished_at IS NULL))
) STRICT;

-- Finds the library scan running in a library, which blocks moving or
-- removing it.
CREATE INDEX library_scans_library_id_status ON library_scans (library_id, status);
