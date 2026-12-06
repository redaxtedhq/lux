-- Preferences, how many findings each audit run recorded, and indexes for the
-- read models (the file list, the recently probed files, history).

-- How the web app shows dates, times and numbers. One row, always: it's
-- created here, and only ever updated. Formatting happens in the browser;
-- these are the choices it formats with.
--
-- `time_zone` is an IANA name ("Europe/Berlin"), or NULL for the browser's.
CREATE TABLE preferences (
    id            INTEGER NOT NULL PRIMARY KEY CHECK (id = 1),
    date_format   TEXT    NOT NULL CHECK (date_format IN ('month_day_year', 'day_month_year', 'year_month_day')),
    time_format   TEXT    NOT NULL CHECK (time_format IN ('twenty_four_hour', 'twelve_hour')),
    number_format TEXT    NOT NULL CHECK (number_format IN ('comma_period', 'period_comma', 'space_comma')),
    time_zone     TEXT
) STRICT;

INSERT INTO preferences (id, date_format, time_format, number_format, time_zone)
VALUES (1, 'month_day_year', 'twenty_four_hour', 'comma_period', NULL);

-- How many findings a completed run recorded (files times the audits they
-- break), for history. NULL until it completes, and for runs recorded before
-- this column existed.
ALTER TABLE audit_runs ADD COLUMN finding_count INTEGER CHECK (finding_count >= 0);

-- The file list, by name.
CREATE INDEX media_files_name ON media_files (name COLLATE NOCASE, path);

-- The files probed most recently, for the dashboard.
CREATE INDEX media_files_probed_at ON media_files (probed_at);

-- Each library's latest finished scan, for the dashboard.
CREATE INDEX library_scans_finished ON library_scans (library_id, finished_at, id)
    WHERE finished_at IS NOT NULL;

-- History lists scans and audit runs together, newest first.
CREATE INDEX scans_started_at ON scans (started_at);
CREATE INDEX audit_runs_started_at ON audit_runs (started_at);
