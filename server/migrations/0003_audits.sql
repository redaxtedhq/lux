-- Audits: named rules over the probed metadata, and the media files that
-- break them. The rules themselves are code (`server/src/audits/rules.rs`);
-- these tables hold their runs and findings.

-- One user-started run of every audit. A run evaluates them all in one
-- transaction, which also records it completed, so a run's findings are all
-- from the same moment, and a run that fails leaves the previous findings as
-- they were. Runs are never resumed: one left `running` by a stopped server
-- is marked failed at the next start.
CREATE TABLE audit_runs (
    id          TEXT    NOT NULL PRIMARY KEY,
    status      TEXT    NOT NULL CHECK (status IN ('running', 'completed', 'failed')),
    error       TEXT,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER,
    CHECK ((status = 'running') = (finished_at IS NULL)),
    CHECK ((status = 'failed') = (error IS NOT NULL))
) STRICT;

CREATE INDEX audit_runs_status_finished_at ON audit_runs (status, finished_at);

-- The media files that break each audit, as of the latest completed run.
-- `audit` is the audit's slug. A file that's removed takes its findings with
-- it; one that changes keeps them until the next run.
CREATE TABLE audit_findings (
    audit         TEXT NOT NULL,
    media_file_id TEXT NOT NULL REFERENCES media_files (id) ON DELETE CASCADE,
    PRIMARY KEY (audit, media_file_id)
) STRICT, WITHOUT ROWID;

-- For the cascade when a file is removed.
CREATE INDEX audit_findings_media_file_id ON audit_findings (media_file_id);
