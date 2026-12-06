//! One audit run, from start to finish.

use std::time::Instant;

use sqlx::SqlitePool;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use super::{AuditRunStatus, Evaluation};
use crate::events::{Event, EventBus};
use crate::ids::AuditRunId;
use crate::timestamp::Timestamp;

/// Reads after "Couldn't run the audits: ".
const SEE_THE_LOG: &str = "the database failed; the server's log has the details";
const STOPPED: &str = "the server stopped before it finished";

/// Runs a run that [`super::create`] recorded, until it's recorded as
/// finished. `stop` is cancelled when the server stops; a run can't be
/// cancelled otherwise, since it takes a few seconds at most. Failures are
/// recorded and logged rather than returned.
pub async fn run(
    db: SqlitePool,
    events: EventBus,
    id: AuditRunId,
    stop: CancellationToken,
) -> AuditRunStatus {
    let span = tracing::info_span!("audit_run", %id);

    async {
        tracing::info!("audit run started");
        let started = Instant::now();

        let status = match super::evaluate(&db, id, &stop).await {
            Ok(Evaluation::Completed) => AuditRunStatus::Completed,
            Ok(Evaluation::Stopped) => {
                record_failure(&db, id, STOPPED).await;
                AuditRunStatus::Failed
            }
            Err(error) => {
                tracing::error!(%error, "database error; the audit run stops");
                record_failure(&db, id, SEE_THE_LOG).await;
                AuditRunStatus::Failed
            }
        };

        tracing::info!(
            status = status.as_str(),
            took_ms = started.elapsed().as_millis(),
            "audit run finished"
        );
        events.publish(Event::AuditRunFinished {
            audit_run_id: id,
            status,
        });

        status
    }
    .instrument(span)
    .await
}

/// Records the run failed, trying again if the database fails. If it never
/// succeeds, the run stays `running` in the database until the next start
/// marks it failed.
pub async fn record_failure(db: &SqlitePool, id: AuditRunId, error: &str) {
    crate::db::record_with_retries("the end of the audit run", || {
        super::record_failure(db, id, error, Timestamp::now())
    })
    .await;
}
