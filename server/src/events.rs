//! What happens in the background that the web app may want to know about.
//!
//! Jobs publish their milestones here as they go. Events are hints, not the
//! record: a listener that sees one fetches the snapshot (such as
//! `GET /api/scans/{id}`) for the truth, so one that misses some, or connects
//! late, loses nothing. Progress isn't an event: the snapshot has it live.
//!
//! Nothing outside the server listens yet. `GET /api/events` will stream these
//! to the web app as server-sent events.

use tokio::sync::broadcast;

use crate::audits::AuditRunStatus;
use crate::ids::{AuditRunId, LibraryId, LibraryScanId, ScanId};
use crate::scans::{LibraryScanStatus, ScanStatus};

/// A listener that falls this far behind skips ahead, rather than holding up
/// a scan. Missed events cost it nothing but a refetch.
const CAPACITY: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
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
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}
