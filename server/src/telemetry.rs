//! Logging setup.
//!
//! Output is plain text on stdout. These logs get read in the log pane of an
//! Unraid/Docker UI, where JSON would be worse and there's no log aggregator to
//! justify it.

use std::io::{IsTerminal, stdout};

use tracing_subscriber::EnvFilter;

/// Installs the global subscriber. Call once, first thing in `main`.
///
/// `filter` is expected to be valid already ([`crate::config`] checks it).
/// Invalid directives would be skipped, not fatal.
pub fn init(filter: &str) {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new(filter))
        // The module path rarely earns its width once the span names the request
        // or job a line belongs to.
        .with_target(false)
        // Colors in a terminal; plain text in `docker logs`, where escape codes
        // would show up as noise.
        .with_ansi(stdout().is_terminal())
        .init();
}
