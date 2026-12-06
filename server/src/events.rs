//! What happens in the background that the web app may want to know about.
//!
//! Jobs publish their milestones here as they go, and a running scan its live
//! state once a second ([`Event::ScanProgress`]). Events are hints, not the
//! record: a listener that sees one fetches the snapshot (such as
//! `GET /api/scans/{id}`) for the truth, so one that misses some, or connects
//! late, loses nothing.
//!
//! `GET /api/events` streams them to the web app as server-sent events, each
//! one JSON object with a `type` (`"scan_started"`, …).

use serde::Serialize;
use tokio::sync::broadcast;

use crate::audits::AuditRunStatus;
use crate::ids::{AuditRunId, LibraryId, LibraryScanId, ScanId};
use crate::scans::{LibraryScanStatus, Scan, ScanStatus};

/// A listener that falls this far behind skips ahead, rather than holding up
/// a scan. Missed events cost it nothing but a refetch.
const CAPACITY: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    ScanStarted {
        scan_id: ScanId,
    },
    LibraryScanStarted {
        scan_id: ScanId,
        library_scan_id: LibraryScanId,
        library_id: LibraryId,
    },
    /// Recorded, with the library's `lastScannedAt` if it completed.
    LibraryScanFinished {
        scan_id: ScanId,
        library_scan_id: LibraryScanId,
        library_id: LibraryId,
        status: LibraryScanStatus,
    },
    /// The running scan as `GET /api/scans/{id}` shows it, with its live
    /// counts. Published once a second while it runs, and only while someone
    /// listens. Never after its [`Event::ScanFinished`].
    ScanProgress {
        scan: Box<Scan>,
    },
    /// Recorded; another job can start.
    ScanFinished {
        scan_id: ScanId,
        status: ScanStatus,
    },
    AuditRunStarted {
        audit_run_id: AuditRunId,
    },
    /// Recorded, with its findings if it completed; another job can start.
    AuditRunFinished {
        audit_run_id: AuditRunId,
        status: AuditRunStatus,
    },
}

/// Cheap to clone: every clone publishes to the same listeners.
#[derive(Debug, Clone)]
pub struct EventBus(broadcast::Sender<Event>);

impl EventBus {
    pub fn new() -> Self {
        Self(broadcast::channel(CAPACITY).0)
    }

    pub fn publish(&self, event: Event) {
        // An error only means nobody is listening, which is fine.
        self.0.send(event).ok();
    }

    /// Receives the events published from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.subscribe()
    }

    /// How many receivers there are, so work done only for listeners can be
    /// skipped when there are none.
    pub fn listeners(&self) -> usize {
        self.0.receiver_count()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}
