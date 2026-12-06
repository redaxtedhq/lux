-- Libraries, the media files found in them, and what ffprobe said about each.
--
-- Conventions for this file and every one after it:
--
-- - Tables are STRICT: a value of the wrong type is an error, not a silent
--   conversion.
-- - Ids are UUIDv7 strings. Timestamps are epoch milliseconds (UTC), and
--   durations integer milliseconds. Booleans are 0 or 1.
-- - `created_at` and `updated_at` are set by the application, not by
--   triggers: every UPDATE that changes a row's content sets `updated_at`.
-- - Enum columns hold the same snake_case strings as the API.

-- A directory the user wants scanned. Libraries can't nest; that's checked by
-- the application, which also normalizes `path` (absolute, no trailing slash).
-- NOCASE folds ASCII letters only, so "Été" and "été" are different names
-- here; the application compares names with full Unicode case folding.
CREATE TABLE libraries (
    id              TEXT    NOT NULL PRIMARY KEY,
    name            TEXT    NOT NULL COLLATE NOCASE UNIQUE,
    path            TEXT    NOT NULL UNIQUE,
    is_enabled      INTEGER NOT NULL CHECK (is_enabled IN (0, 1)),
    last_scanned_at INTEGER,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
) STRICT;

-- A file found under a library. Its path is its identity: a moved file is a
-- deletion plus a new file. A row is written only once the file has been
-- probed, so every file has either a probe or a `probe_error`.
--
-- - `seq` is the rowid, declared so that it stays stable (VACUUM may renumber
--   an implicit rowid); the search index refers to files by it.
-- - `name` is the last component of `path`.
-- - `size_bytes` and `modified_at` (the file's mtime) are its fingerprint:
--   when either changes, the file is probed again.
-- - `probed_at` is the latest probe attempt, successful or not.
-- - `last_seen_scan_id` is the library scan that last found the file. Once a
--   library scan completes, the library's files it didn't mark are gone, and
--   are deleted. A marker rather than a time, so a clock that steps backwards
--   can't make a file just seen look stale. It's bookkeeping, so setting it
--   doesn't touch `updated_at`.
CREATE TABLE media_files (
    seq               INTEGER PRIMARY KEY,
    id                TEXT    NOT NULL UNIQUE,
    library_id        TEXT    NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    path              TEXT    NOT NULL UNIQUE,
    name              TEXT    GENERATED ALWAYS AS (substr(path, length(rtrim(path, replace(path, '/', ''))) + 1)) VIRTUAL,
    size_bytes        INTEGER NOT NULL CHECK (size_bytes >= 0),
    modified_at       INTEGER NOT NULL,
    probe_error       TEXT,
    probed_at         INTEGER NOT NULL,
    last_seen_scan_id TEXT    NOT NULL,
    created_at        INTEGER NOT NULL,
    updated_at        INTEGER NOT NULL
) STRICT;

CREATE INDEX media_files_library_id_last_seen_scan_id ON media_files (library_id, last_seen_scan_id);

-- What the latest successful probe of a media file found. Only the latest is
-- kept: a re-probe replaces it, and a failed probe removes it. Deleting a
-- probe deletes its streams.
--
-- `parser_version` is the version of the parsing rules the derived columns
-- (here and in the stream tables) came from. `raw_json` is ffprobe's report,
-- verbatim, so they can be derived again without running ffprobe.
CREATE TABLE probes (
    media_file_id   TEXT    NOT NULL PRIMARY KEY REFERENCES media_files (id) ON DELETE CASCADE,
    ffprobe_version TEXT    NOT NULL,
    parser_version  INTEGER NOT NULL,
    took_ms         INTEGER NOT NULL CHECK (took_ms >= 0),
    container       TEXT    NOT NULL,
    duration_ms     INTEGER,
    bit_rate_bps    INTEGER,
    raw_json        TEXT    NOT NULL
) STRICT;

-- Streams are numbered by `stream_index`, ffprobe's position among all of the
-- file's streams. It isn't a key: a broken file can repeat one.

CREATE TABLE video_streams (
    id                                INTEGER PRIMARY KEY,
    media_file_id                     TEXT    NOT NULL REFERENCES probes (media_file_id) ON DELETE CASCADE,
    stream_index                      INTEGER NOT NULL,
    codec                             TEXT    NOT NULL,
    profile                           TEXT,
    width                             INTEGER NOT NULL,
    height                            INTEGER NOT NULL,
    bit_depth                         INTEGER,
    frame_rate                        REAL,
    bit_rate_bps                      INTEGER,
    pixel_format                      TEXT,
    color_primaries                   TEXT,
    color_space                       TEXT,
    color_transfer                    TEXT,
    hdr_format                        TEXT    NOT NULL CHECK (hdr_format IN ('dolby_vision', 'hdr10', 'hlg', 'sdr')),
    dolby_vision_profile              INTEGER,
    dolby_vision_level                INTEGER,
    dolby_vision_compatibility_id     INTEGER,
    dolby_vision_has_rpu              INTEGER CHECK (dolby_vision_has_rpu IN (0, 1)),
    dolby_vision_has_enhancement_layer INTEGER CHECK (dolby_vision_has_enhancement_layer IN (0, 1)),
    dolby_vision_has_base_layer       INTEGER CHECK (dolby_vision_has_base_layer IN (0, 1)),
    language                          TEXT,
    title                             TEXT,
    is_default                        INTEGER NOT NULL CHECK (is_default IN (0, 1)),
    is_forced                         INTEGER NOT NULL CHECK (is_forced IN (0, 1)),
    is_hearing_impaired               INTEGER NOT NULL CHECK (is_hearing_impaired IN (0, 1)),
    is_visual_impaired                INTEGER NOT NULL CHECK (is_visual_impaired IN (0, 1)),
    is_captions                       INTEGER NOT NULL CHECK (is_captions IN (0, 1)),
    is_dub                            INTEGER NOT NULL CHECK (is_dub IN (0, 1)),
    is_original                       INTEGER NOT NULL CHECK (is_original IN (0, 1)),
    CHECK ((dolby_vision_profile IS NULL) = (dolby_vision_level IS NULL))
) STRICT;

CREATE INDEX video_streams_media_file_id ON video_streams (media_file_id);

-- `format`, `immersive`, `is_lossless` and `layout` are derived; the raw
-- `codec`, `profile`, `channels` and `channel_layout` they came from are kept
-- next to them. `format` is an open set: a known format, or ffprobe's codec
-- name. `layout` is 'other' for a channel count without a known layout.
CREATE TABLE audio_streams (
    id                  INTEGER PRIMARY KEY,
    media_file_id       TEXT    NOT NULL REFERENCES probes (media_file_id) ON DELETE CASCADE,
    stream_index        INTEGER NOT NULL,
    codec               TEXT    NOT NULL,
    profile             TEXT,
    format              TEXT    NOT NULL,
    immersive           TEXT    CHECK (immersive IN ('dolby_atmos', 'dts_x')),
    is_lossless         INTEGER NOT NULL CHECK (is_lossless IN (0, 1)),
    channels            INTEGER,
    channel_layout      TEXT,
    layout              TEXT    NOT NULL CHECK (layout IN ('mono', 'stereo', 'surround_30', 'surround_51', 'surround_71', 'surround_91', 'other', 'unknown')),
    sample_rate_hz      INTEGER,
    bit_rate_bps        INTEGER,
    language            TEXT,
    title               TEXT,
    is_default          INTEGER NOT NULL CHECK (is_default IN (0, 1)),
    is_forced           INTEGER NOT NULL CHECK (is_forced IN (0, 1)),
    is_hearing_impaired INTEGER NOT NULL CHECK (is_hearing_impaired IN (0, 1)),
    is_visual_impaired  INTEGER NOT NULL CHECK (is_visual_impaired IN (0, 1)),
    is_captions         INTEGER NOT NULL CHECK (is_captions IN (0, 1)),
    is_dub              INTEGER NOT NULL CHECK (is_dub IN (0, 1)),
    is_original         INTEGER NOT NULL CHECK (is_original IN (0, 1))
) STRICT;

CREATE INDEX audio_streams_media_file_id ON audio_streams (media_file_id);

CREATE TABLE subtitle_streams (
    id                  INTEGER PRIMARY KEY,
    media_file_id       TEXT    NOT NULL REFERENCES probes (media_file_id) ON DELETE CASCADE,
    stream_index        INTEGER NOT NULL,
    codec               TEXT    NOT NULL,
    language            TEXT,
    title               TEXT,
    is_default          INTEGER NOT NULL CHECK (is_default IN (0, 1)),
    is_forced           INTEGER NOT NULL CHECK (is_forced IN (0, 1)),
    is_hearing_impaired INTEGER NOT NULL CHECK (is_hearing_impaired IN (0, 1)),
    is_visual_impaired  INTEGER NOT NULL CHECK (is_visual_impaired IN (0, 1)),
    is_captions         INTEGER NOT NULL CHECK (is_captions IN (0, 1)),
    is_dub              INTEGER NOT NULL CHECK (is_dub IN (0, 1)),
    is_original         INTEGER NOT NULL CHECK (is_original IN (0, 1))
) STRICT;

CREATE INDEX subtitle_streams_media_file_id ON subtitle_streams (media_file_id);

-- Full-text search over file names and paths. The text lives in media_files
-- (external content), the index refers to rows by `seq`, and the triggers
-- below keep the two in step. Punctuation separates words, so
-- "The.Matrix.1999.mkv" is found by "matrix 1999".
CREATE VIRTUAL TABLE media_files_search USING fts5 (
    name,
    path,
    content = 'media_files',
    content_rowid = 'seq',
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER media_files_search_insert AFTER INSERT ON media_files BEGIN
    INSERT INTO media_files_search (rowid, name, path) VALUES (new.seq, new.name, new.path);
END;

CREATE TRIGGER media_files_search_delete AFTER DELETE ON media_files BEGIN
    INSERT INTO media_files_search (media_files_search, rowid, name, path)
    VALUES ('delete', old.seq, old.name, old.path);
END;

CREATE TRIGGER media_files_search_update AFTER UPDATE OF path ON media_files BEGIN
    INSERT INTO media_files_search (media_files_search, rowid, name, path)
    VALUES ('delete', old.seq, old.name, old.path);
    INSERT INTO media_files_search (rowid, name, path) VALUES (new.seq, new.name, new.path);
END;
