//! The job coordinator: runs scans in the background, one job at a time.
//!
//! A job starts only when the user asks for one; nothing here runs on a timer
//! or at startup. The one slot is taken before anything is recorded and
//! released only once the job has recorded how it ended, so two jobs can
//! never overlap. Audit runs will share the slot when they arrive.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use sqlx::SqlitePool;
use tokio::sync::oneshot;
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
    /// Set once shutdown begins: no job starts after it.
    stopping: AtomicBool,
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

    #[error("the server is shutting down")]
    ShuttingDown,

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
                stopping: AtomicBool::new(false),
            }),
        }
    }

    pub fn events(&self) -> &EventBus {
        &self.inner.context.events
    }

    /// Records a scan of `target` and starts it in the background. Returns it
    /// as it starts.
    ///
    /// Recording happens in the background task too, so a request that's
    /// dropped while waiting (its client gone, its timeout reached) can't
    /// leave the slot taken with nothing running in it.
    pub async fn start_scan(&self, target: Target) -> Result<Scan, StartError> {
        if self.inner.stopping.load(Ordering::Relaxed) {
            return Err(StartError::ShuttingDown);
        }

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

        let (created, was_created) = oneshot::channel();
        let jobs = self.clone();
        self.inner.tasks.spawn(async move {
            // Frees the slot however this ends, a panic included.
            let _release = Release {
                jobs: jobs.clone(),
                scan_id,
            };
            let context = jobs.inner.context.clone();

            let plan = match scans::create(&context.db, scan_id, target, Timestamp::now()).await {
                Ok(plan) => plan,
                Err(error) => {
                    // Freed first, so the caller can try again at once.
                    jobs.release(scan_id);
                    created.send(Err(error)).ok();
                    return;
                }
            };
            created.send(Ok(())).ok();
            context.events.publish(Event::ScanStarted { scan_id });

            // A task of its own, so that if it panics, this one still records
            // the scan's end.
            let run = tokio::spawn(run::run(context.clone(), plan, cancel, progress));
            if let Err(error) = run.await {
                tracing::error!(scan = %scan_id, %error, "the scan stopped unexpectedly");
                run::record_end(
                    &context.db,
                    scan_id,
                    ScanStatus::Failed,
                    Some("it stopped unexpectedly; the server's log has the details"),
                )
                .await;
                context.events.publish(Event::ScanFinished {
                    scan_id,
                    status: ScanStatus::Failed,
                });
            }
        });

        match was_created.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(error.into()),
            // The task was dropped first: the runtime is shutting down.
            Err(_) => return Err(StartError::ShuttingDown),
        }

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

    /// Refuses new jobs and cancels the running one, without waiting. Called
    /// as soon as the process is asked to stop, while requests still drain.
    pub fn begin_shutdown(&self) {
        self.inner.stopping.store(true, Ordering::Relaxed);
        if let Some(running) = &*self.lock() {
            running.progress.set_cancelling();
            running.cancel.cancel();
        }
    }

    /// [`Self::begin_shutdown`], then waits up to `grace` for the running job
    /// to record how it ended. One that takes longer is marked failed at the
    /// next start.
    pub async fn shutdown(&self, grace: Duration) {
        self.begin_shutdown();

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

    /// Frees the slot if `scan_id` still holds it.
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

/// Frees the slot when dropped.
struct Release {
    jobs: Jobs,
    scan_id: ScanId,
}

impl Drop for Release {
    fn drop(&mut self) {
        self.jobs.release(self.scan_id);
    }
}
