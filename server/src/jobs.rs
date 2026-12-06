//! The job coordinator: runs scans and audit runs in the background, one job
//! at a time.
//!
//! A job starts only when the user asks for one; nothing here runs on a timer
//! or at startup. The one slot is taken before anything is recorded and
//! released only once the job has recorded how it ended, so two jobs (a scan
//! and an audit run, or two of either) can never overlap.

use std::convert::Infallible;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use sqlx::SqlitePool;
use tokio::sync::oneshot;
use tokio::time::MissedTickBehavior;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};
use tokio_util::task::TaskTracker;

use crate::audits::{self, AuditRun, AuditRunStatus};
use crate::events::{Event, EventBus};
use crate::ids::{AuditRunId, ScanId};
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
    /// Cancelled once shutdown begins: no job starts after it, and event
    /// streams end.
    stopping: CancellationToken,
}

/// Recorded as a job's error when its task panicked.
const UNEXPECTED: &str = "it stopped unexpectedly; the server's log has the details";

/// How often a running scan's live state is published.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);

/// The job in the slot.
struct Running {
    job: JobId,
    cancel: CancellationToken,
    /// A scan's live counts.
    progress: Option<Arc<Progress>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobId {
    Scan(ScanId),
    AuditRun(AuditRunId),
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("a scan is running")]
    ScanRunning,

    #[error("the audits are running")]
    AuditRunning,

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
                stopping: CancellationToken::new(),
            }),
        }
    }

    pub fn events(&self) -> &EventBus {
        &self.inner.context.events
    }

    /// Resolves once shutdown begins. Long-lived responses (event streams)
    /// end then, since the server waits for every response to finish before
    /// it exits.
    pub fn stopping(&self) -> WaitForCancellationFutureOwned {
        self.inner.stopping.clone().cancelled_owned()
    }

    /// Records a scan of `target` and starts it in the background. Returns it
    /// as it starts.
    pub async fn start_scan(&self, target: Target) -> Result<Scan, StartError> {
        let scan_id = ScanId::generate();
        let progress = Arc::new(Progress::default());
        let cancel = self.claim(JobId::Scan(scan_id), Some(progress.clone()))?;

        let context = self.inner.context.clone();
        let db = context.db.clone();
        let recovery = context.clone();
        let jobs = self.clone();
        self.launch(
            JobId::Scan(scan_id),
            async move {
                scans::create(&db, scan_id, target, Timestamp::now())
                    .await
                    .map_err(StartError::from)
            },
            move |plan| async move {
                context.events.publish(Event::ScanStarted { scan_id });
                // The ticks stop when the scan does, before its end is
                // published: none comes after it.
                let status = tokio::select! {
                    biased;
                    status = run::run(context, plan, cancel, progress) => status,
                    never = jobs.publish_progress(scan_id) => match never {},
                };
                Event::ScanFinished { scan_id, status }
            },
            async move {
                run::record_end(&recovery.db, scan_id, ScanStatus::Failed, Some(UNEXPECTED)).await;
                Event::ScanFinished {
                    scan_id,
                    status: ScanStatus::Failed,
                }
            },
        )
        .await?;

        // Only a library removed in the last few milliseconds (taking its
        // scan with it) leaves nothing to show.
        self.scan(scan_id)
            .await?
            .ok_or_else(|| StartError::from(sqlx::Error::RowNotFound))
    }

    /// Records a run of every audit and starts it in the background. Returns
    /// it as it is by then, which may be finished: a run is quick.
    pub async fn start_audit_run(&self) -> Result<AuditRun, StartError> {
        let id = AuditRunId::generate();
        let cancel = self.claim(JobId::AuditRun(id), None)?;

        let db = self.inner.context.db.clone();
        let events = self.inner.context.events.clone();
        let (create_db, recovery_db) = (db.clone(), db.clone());
        self.launch(
            JobId::AuditRun(id),
            async move {
                audits::create(&create_db, id, Timestamp::now())
                    .await
                    .map_err(StartError::from)
            },
            move |_| async move {
                events.publish(Event::AuditRunStarted { audit_run_id: id });
                let status = audits::run::run(db, id, cancel).await;
                Event::AuditRunFinished {
                    audit_run_id: id,
                    status,
                }
            },
            async move {
                audits::run::record_failure(&recovery_db, id, UNEXPECTED).await;
                Event::AuditRunFinished {
                    audit_run_id: id,
                    status: AuditRunStatus::Failed,
                }
            },
        )
        .await?;

        audits::find_run(&self.inner.context.db, id)
            .await?
            .ok_or_else(|| StartError::from(sqlx::Error::RowNotFound))
    }

    /// Takes the slot for `job`, unless another job has it or the server is
    /// stopping. Returns the token that stops the job.
    fn claim(
        &self,
        job: JobId,
        progress: Option<Arc<Progress>>,
    ) -> Result<CancellationToken, StartError> {
        let mut current = self.lock();
        // Read under the lock: [`Self::begin_shutdown`] sets it before taking
        // the lock, so either this sees it, or shutdown sees this job and
        // stops it.
        if self.inner.stopping.is_cancelled() {
            return Err(StartError::ShuttingDown);
        }
        match current.as_ref().map(|running| running.job) {
            Some(JobId::Scan(_)) => return Err(StartError::ScanRunning),
            Some(JobId::AuditRun(_)) => return Err(StartError::AuditRunning),
            None => {}
        }

        let cancel = CancellationToken::new();
        *current = Some(Running {
            job,
            cancel: cancel.clone(),
            progress,
        });

        Ok(cancel)
    }

    /// Runs the job that has claimed the slot, in a tracked background task:
    /// `create` records it, then `run` runs it until it has recorded how it
    /// ended, the slot is freed, and the event `run` returns (its end) is
    /// published. If `run` panics, `recover` records that and returns the
    /// event instead. Returns once `create` has finished, with its error if it
    /// failed.
    ///
    /// The end is published only once the slot is free, so a listener that
    /// starts another job as soon as it hears can.
    ///
    /// Recording happens in the background task, so a request that's dropped
    /// while waiting (its client gone, its timeout reached) can't leave the
    /// slot taken with nothing running in it.
    async fn launch<T, Create, Run, RunFuture, Recover>(
        &self,
        job: JobId,
        create: Create,
        run: Run,
        recover: Recover,
    ) -> Result<(), StartError>
    where
        T: Send + 'static,
        Create: Future<Output = Result<T, StartError>> + Send + 'static,
        Run: FnOnce(T) -> RunFuture + Send + 'static,
        RunFuture: Future<Output = Event> + Send + 'static,
        Recover: Future<Output = Event> + Send + 'static,
    {
        let (created, was_created) = oneshot::channel();
        let jobs = self.clone();
        self.inner.tasks.spawn(async move {
            // Frees the slot however this ends, a panic included.
            let _release = Release {
                jobs: jobs.clone(),
                job,
            };

            let recorded = match create.await {
                Ok(recorded) => recorded,
                Err(error) => {
                    // Freed first, so the caller can try again at once.
                    jobs.release(job);
                    created.send(Err(error)).ok();
                    return;
                }
            };
            created.send(Ok(())).ok();

            // A task of its own, so that if it panics, this one still records
            // the job's end.
            let end = match tokio::spawn(run(recorded)).await {
                Ok(end) => end,
                Err(error) => {
                    tracing::error!(?job, %error, "the job stopped unexpectedly");
                    recover.await
                }
            };
            jobs.release(job);
            jobs.events().publish(end);
        });

        match was_created.await {
            Ok(result) => result,
            // The task was dropped first: the runtime is shutting down.
            Err(_) => Err(StartError::ShuttingDown),
        }
    }

    /// Asks the scan to stop, and returns it as it stops. Cancelling one
    /// that's already stopping is fine.
    pub async fn cancel_scan(&self, id: ScanId) -> Result<Scan, CancelError> {
        let cancelled = match &*self.lock() {
            Some(running) if running.job == JobId::Scan(id) => {
                if let Some(progress) = &running.progress {
                    progress.set_cancelling();
                }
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

    /// The running scan's live counts, to lay over it as stored: what
    /// [`Jobs::scan`] does for one scan. Take it before reading the database:
    /// a scan that finishes in between frees the slot, but what was read may
    /// still show it running, and then needs these counts.
    pub fn live_scan(&self) -> Option<(ScanId, Arc<Progress>)> {
        self.lock().as_ref().and_then(|running| match running.job {
            JobId::Scan(id) => running.progress.clone().map(|progress| (id, progress)),
            JobId::AuditRun(_) => None,
        })
    }

    /// The scan, with its live counts while it runs.
    pub async fn scan(&self, id: ScanId) -> Result<Option<Scan>, sqlx::Error> {
        let progress = self
            .live_scan()
            .filter(|(running, _)| *running == id)
            .map(|(_, progress)| progress);

        let Some(mut scan) = scans::find(&self.inner.context.db, id).await? else {
            return Ok(None);
        };
        if let Some(progress) = progress {
            progress.apply(&mut scan);
        }

        Ok(Some(scan))
    }

    /// Publishes scan `id`'s live state every [`PROGRESS_INTERVAL`] while
    /// anyone listens. Never ends: it's dropped once the scan has.
    async fn publish_progress(&self, id: ScanId) -> Infallible {
        let mut ticks = tokio::time::interval(PROGRESS_INTERVAL);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // The first tick is immediate, and the scan has only just started.
        ticks.tick().await;

        loop {
            ticks.tick().await;
            if self.events().listeners() == 0 {
                continue;
            }

            match self.scan(id).await {
                Ok(Some(scan)) if !scan.status.is_finished() => {
                    self.events().publish(Event::ScanProgress {
                        scan: Box::new(scan),
                    });
                }
                Ok(_) => {}
                // Listeners get the next tick, or the scan's end.
                Err(error) => tracing::warn!(%error, "couldn't read the scan's progress"),
            }
        }
    }

    /// The scan that's running, if there is one.
    pub async fn active_scan(&self) -> Result<Option<Scan>, sqlx::Error> {
        let Some(JobId::Scan(id)) = self.lock().as_ref().map(|running| running.job) else {
            return Ok(None);
        };

        // Not yet recorded, or recorded as finished and about to free the
        // slot: either way, not running.
        Ok(self
            .scan(id)
            .await?
            .filter(|scan| !scan.status.is_finished()))
    }

    pub async fn audit_run(&self, id: AuditRunId) -> Result<Option<AuditRun>, sqlx::Error> {
        audits::find_run(&self.inner.context.db, id).await
    }

    /// The audit run that's running, if there is one.
    pub async fn active_audit_run(&self) -> Result<Option<AuditRun>, sqlx::Error> {
        let Some(JobId::AuditRun(id)) = self.lock().as_ref().map(|running| running.job) else {
            return Ok(None);
        };

        // As with scans: not yet recorded, or about to free the slot.
        Ok(self
            .audit_run(id)
            .await?
            .filter(|run| !run.status.is_finished()))
    }

    /// Refuses new jobs and cancels the running one, without waiting. Called
    /// as soon as the process is asked to stop, while requests still drain.
    pub fn begin_shutdown(&self) {
        self.inner.stopping.cancel();
        if let Some(running) = &*self.lock() {
            if let Some(progress) = &running.progress {
                progress.set_cancelling();
            }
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

    /// Frees the slot if `job` still holds it.
    fn release(&self, job: JobId) {
        let mut current = self.lock();
        if current.as_ref().is_some_and(|running| running.job == job) {
            *current = None;
        }
    }
}

/// Frees the slot when dropped.
struct Release {
    jobs: Jobs,
    job: JobId,
}

impl Drop for Release {
    fn drop(&mut self) {
        self.jobs.release(self.job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;

    /// Whoever hears that a job ended can start another at once: its end is
    /// published only after its slot is free. On several threads, as the
    /// server runs, where the listener can wake while the job's task is still
    /// finishing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn test_a_jobs_end_is_published_once_its_slot_is_free() {
        let jobs = AppState::for_tests().await.jobs;
        let mut events = jobs.events().subscribe();

        for _ in 0..50 {
            jobs.start_audit_run().await.unwrap();
            loop {
                if let Event::AuditRunFinished { .. } = events.recv().await.unwrap() {
                    break;
                }
            }

            assert!(jobs.lock().is_none(), "the slot is still taken");
        }
    }
}
