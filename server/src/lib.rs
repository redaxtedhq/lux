//! Lūx: insight into the media files in your libraries.
//!
//! A single binary that probes media files with `ffprobe`, stores what it learns
//! in SQLite, and serves a JSON API plus the web app that reads it.

pub mod audits;
pub mod backup;
pub mod config;
pub mod dashboard;
pub mod db;
pub mod events;
pub mod healthcheck;
pub mod history;
pub mod http;
pub mod ids;
pub mod jobs;
pub mod libraries;
pub mod media;
pub mod pagination;
pub mod preferences;
pub mod probe;
pub mod scans;
pub mod server;
pub mod state;
pub mod telemetry;
pub mod text_enum;
pub mod timestamp;
pub mod validation;

/// The release version, read from `/VERSION` at build time.
pub const VERSION: &str = env!("LUX_VERSION");

/// The commit this binary was built from, or `"unknown"`.
pub const COMMIT: &str = env!("LUX_COMMIT");
