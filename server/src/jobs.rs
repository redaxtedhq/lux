//! The job coordinator: runs scans in the background, one job at a time.
//!
//! A job starts only when the user asks for one; nothing here runs on a timer
//! or at startup. The one slot is taken before anything is recorded and
//! released only once the job has recorded how it ended, so two jobs can
//! never overlap. Audit runs will share the slot when they arrive.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use sqlx::SqlitePool;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::events::{Event, EventBus};
use crate::ids::ScanId;
use crate::probe::Ffprobe;
use crate::scans::run::{self, Context};
use crate::scans::{self, CreateError, Progress, Scan, ScanStatus, Target};
use crate::timestamp::Timestamp;

/// Cheap to clone: every clone is the same coordinator.
#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Inner>,
}

struct Inner {
    context: Context,
    current: Mutex<Option<Running>>,
    tasks: TaskTracker,
}

/// The job in the slot.
struct Running {
    scan_id: ScanId,
    cancel: CancellationToken,
    progress: Arc<Progress>,
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("another scan is running")]
    ScanRunning,

    #[error(transparent)]
    Create(#[from] CreateError),
}

impl From<sqlx::Error> for StartError {
    fn from(error: sqlx::Error) -> Self {
        Self::Create(CreateError::Database(error))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CancelError {
    #[error("no scan has this id")]
    NotFound,

    #[error("the scan has already finished")]
    Finished,

    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

impl Jobs {
    pub fn new(db: SqlitePool, ffprobe: Arc<Ffprobe>, probe_concurrency: usize) -> Self {
        Self {
            inner: Arc::new(Inner {
                context: Context {
                    db,
                    ffprobe,
                    probe_concurrency: probe_concurrency.max(1),
                    events: EventBus::new(),
                },
                current: Mutex::new(None),
                tasks: TaskTracker::new(),
            }),
        }
    }

    pub fn events(&self) -> &EventBus {
        &self.inner.context.events
    }

    /// Records a scan of `target` and starts it in the background. Returns it
    /// as it starts.
    pub async fn start_scan(&self, target: Target) -> Result<Scan, StartError> {
        let scan_id = ScanId::generate();
        let cancel = CancellationToken::new();
        let progress = Arc::new(Progress::default());

        {
            let mut current = self.lock();
            if current.is_some() {
                return Err(StartError::ScanRunning);
            }
            *current = Some(Running {
                scan_id,
                cancel: cancel.clone(),
                progress: progress.clone(),
            });
        }

        let plan =
            match scans::create(&self.inner.context.db, scan_id, target, Timestamp::now()).await {
                Ok(plan) => plan,
                Err(error) => {
                    self.release(scan_id);
                    return Err(error.into());
                }
            };
        self.events().publish(Event::ScanStarted { scan_id });

        let jobs = self.clone();
        self.inner.tasks.spawn(async move {
            let context = jobs.inner.context.clone();
            // A task of its own, so that if it panics, this one still records
            // the scan's end and frees the slot.
            let run = tokio::spawn(run::run(context.clone(), plan, cancel, progress));
            if let Err(error) = run.await {
                tracing::error!(scan = %scan_id, %error, "the scan stopped unexpectedly");
                let recorded = scans::finish(
                    &context.db,
                    scan_id,
                    ScanStatus::Failed,
                    Some("it stopped unexpectedly; the server's log has the details"),
                    Timestamp::now(),
                )
                .await;
                if let Err(error) = recorded {
                    tracing::error!(scan = %scan_id, %error, "couldn't record the end of the scan");
                }
                context.events.publish(Event::ScanFinished {
                    scan_id,
                    status: ScanStatus::Failed,
                });
            }
            jobs.release(scan_id);
        });

        // Only a library removed in the last few milliseconds (taking its
        // scan with it) leaves nothing to show.
        self.scan(scan_id)
            .await?
            .ok_or_else(|| StartError::from(sqlx::Error::RowNotFound))
    }

    /// Asks the scan to stop, and returns it as it stops. Cancelling one
    /// that's already stopping is fine.
    pub async fn cancel_scan(&self, id: ScanId) -> Result<Scan, CancelError> {
        let cancelled = match &*self.lock() {
            Some(running) if running.scan_id == id => {
                running.progress.set_cancelling();
                running.cancel.cancel();
                true
            }
            _ => false,
        };

        match self.scan(id).await? {
            None => Err(CancelError::NotFound),
            // It may have stopped because of this cancel, just now.
            Some(scan) if cancelled && scan.status == ScanStatus::Cancelled => Ok(scan),
            Some(scan) if scan.status.is_finished() => Err(CancelError::Finished),
            Some(scan) => Ok(scan),
        }
    }

    /// The scan, with its live counts while it runs.
    pub async fn scan(&self, id: ScanId) -> Result<Option<Scan>, sqlx::Error> {
        // Taken before reading the database: a scan that finishes in between
        // frees the slot, but what was read may still show it running, and
        // then needs these counts.
        let progress = self
            .lock()
            .as_ref()
            .filter(|running| running.scan_id == id)
            .map(|running| running.progress.clone());

        let Some(mut scan) = scans::find(&self.inner.context.db, id).await? else {
            return Ok(None);
        };
        if let Some(progress) = progress {
            progress.apply(&mut scan);
        }

        Ok(Some(scan))
    }

    /// The scan that's running, if there is one.
    pub async fn active_scan(&self) -> Result<Option<Scan>, sqlx::Error> {
        let Some(id) = self.lock().as_ref().map(|running| running.scan_id) else {
            return Ok(None);
        };

        // Not yet recorded, or recorded as finished and about to free the
        // slot: either way, not running.
        Ok(self
            .scan(id)
            .await?
            .filter(|scan| !scan.status.is_finished()))
    }

    /// Cancels the running job and waits up to `grace` for it to record how
    /// it ended. One that takes longer is marked failed at the next start.
    pub async fn shutdown(&self, grace: Duration) {
        if let Some(running) = &*self.lock() {
            running.progress.set_cancelling();
            running.cancel.cancel();
        }

        self.inner.tasks.close();
        if tokio::time::timeout(grace, self.inner.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!("the scan didn't stop in time");
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Running>> {
        // The slot is a plain value, valid even if a holder panicked.
        self.inner
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn release(&self, scan_id: ScanId) {
        let mut current = self.lock();
        if current
            .as_ref()
            .is_some_and(|running| running.scan_id == scan_id)
        {
            *current = None;
        }
    }
}
