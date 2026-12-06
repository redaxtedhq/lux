//! A running scan's live state. Counts are written to the database when each
//! library scan finishes; until then they're here, and the API overlays them
//! on what's stored.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::{FileCounts, LibraryScanStatus, Scan, ScanStatus};
use crate::ids::LibraryScanId;

/// One running scan.
#[derive(Debug, Default)]
pub struct Progress {
    cancelling: AtomicBool,
    /// Every library scan that has started. Earlier ones are kept, since a
    /// read of the database can still show one running just after it ended.
    libraries: Mutex<Vec<(LibraryScanId, Arc<LibraryProgress>)>>,
}

impl Progress {
    pub fn set_cancelling(&self) {
        self.cancelling.store(true, Ordering::Relaxed);
    }

    /// Starts counting for the library scan that's starting.
    pub fn start_library(&self, id: LibraryScanId) -> Arc<LibraryProgress> {
        let library = Arc::new(LibraryProgress::default());
        self.libraries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, library.clone()));

        library
    }

    /// Puts the live state on `scan`, which was read from the database.
    pub fn apply(&self, scan: &mut Scan) {
        scan.is_cancelling =
            scan.status == ScanStatus::Running && self.cancelling.load(Ordering::Relaxed);

        let live = self
            .libraries
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for library in &mut scan.libraries {
            if library.status == LibraryScanStatus::Running
                && let Some((_, counts)) = live.iter().find(|(id, _)| *id == library.id)
            {
                library.files = counts.counts();
            }
        }
    }
}

/// One running library scan.
#[derive(Debug, Default)]
pub struct LibraryProgress {
    found: AtomicU32,
    walked: AtomicBool,
    unchanged: AtomicU32,
    to_probe: AtomicU32,
    probed: AtomicU32,
    failed: AtomicU32,
}

impl LibraryProgress {
    pub fn found_one(&self) {
        self.found.fetch_add(1, Ordering::Relaxed);
    }

    /// The walk has finished, and its files have been sorted.
    pub fn walked(&self, unchanged: u32, to_probe: u32) {
        self.unchanged.store(unchanged, Ordering::Relaxed);
        self.to_probe.store(to_probe, Ordering::Relaxed);
        self.walked.store(true, Ordering::Release);
    }

    pub fn probed_one(&self) {
        self.probed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn failed_one(&self) {
        self.failed.fetch_add(1, Ordering::Relaxed);
    }

    /// Nothing is removed until the library scan is recorded as completed.
    pub fn counts(&self) -> FileCounts {
        let walked = self.walked.load(Ordering::Acquire);

        FileCounts {
            found: self.found.load(Ordering::Relaxed),
            unchanged: self.unchanged.load(Ordering::Relaxed),
            to_probe: walked.then(|| self.to_probe.load(Ordering::Relaxed)),
            probed: self.probed.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
            removed: 0,
        }
    }
}
