//! History: the scans and audit runs, newest first, in one list.

use serde::Serialize;
use sqlx::SqlitePool;

use crate::audits::{self, AuditRun};
use crate::ids::{AuditRunId, ScanId};
use crate::jobs::Jobs;
use crate::pagination::{Page, PageRequest};
use crate::scans::{self, Scan};

/// A job someone started. Tagged by `type`, beside the job's own fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HistoryEntry {
    Scan(Scan),
    AuditRun(AuditRun),
}

#[derive(sqlx::FromRow)]
struct EntryRow {
    kind: String,
    id: String,
}

/// A page of history, by when each job started, newest first. A running scan
/// has its live counts.
pub async fn list(
    db: &SqlitePool,
    jobs: &Jobs,
    page: PageRequest,
) -> Result<Page<HistoryEntry>, sqlx::Error> {
    // Taken before reading, as `Jobs::scan` does.
    let live = jobs.live_scan();

    // One read transaction for the total, the page and each of its jobs:
    // removing a library removes the scans of it alone, so read separately,
    // the page could come up short of what the total counts.
    let mut tx = db.begin().await?;

    let total: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM scans) + (SELECT COUNT(*) FROM audit_runs)",
    )
    .fetch_one(&mut *tx)
    .await?;

    let rows: Vec<EntryRow> = sqlx::query_as(
        "SELECT 'scan' AS kind, id, started_at FROM scans \
         UNION ALL \
         SELECT 'audit_run' AS kind, id, started_at FROM audit_runs \
         ORDER BY started_at DESC, id DESC \
         LIMIT ? OFFSET ?",
    )
    .bind(page.limit())
    .bind(page.offset())
    .fetch_all(&mut *tx)
    .await?;

    let mut results = Vec::with_capacity(rows.len());
    for row in rows {
        let entry = match row.kind.as_str() {
            "scan" => {
                let id: ScanId = row
                    .id
                    .parse()
                    .map_err(|error: uuid::Error| sqlx::Error::Decode(error.into()))?;
                scans::find_in(&mut tx, id).await?.map(|mut scan| {
                    if let Some((_, progress)) = live.as_ref().filter(|(running, _)| *running == id)
                    {
                        progress.apply(&mut scan);
                    }
                    HistoryEntry::Scan(scan)
                })
            }
            _ => {
                let id: AuditRunId = row
                    .id
                    .parse()
                    .map_err(|error: uuid::Error| sqlx::Error::Decode(error.into()))?;
                audits::find_run(&mut *tx, id)
                    .await?
                    .map(HistoryEntry::AuditRun)
            }
        };
        // In the same transaction as the page, so each is there.
        results.extend(entry);
    }

    tx.commit().await?;

    Ok(Page::new(page, results, u64::try_from(total).unwrap_or(0)))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::libraries::{self, LibraryFields};
    use crate::scans::StartScan;
    use crate::state::AppState;
    use crate::timestamp::Timestamp;

    fn page(page: u32, page_size: u32) -> PageRequest {
        PageRequest { page, page_size }
    }

    #[tokio::test]
    async fn test_scans_and_audit_runs_newest_first() {
        let state = AppState::for_tests().await;
        let dir = tempfile::tempdir().unwrap();
        let fields = LibraryFields {
            name: "Movies".into(),
            path: dir.path().to_string_lossy().into_owned(),
            is_enabled: true,
        };
        let library = libraries::insert(&state.db, &fields, Timestamp::now())
            .await
            .unwrap();

        assert_eq!(
            list(&state.db, &state.jobs, page(1, 50)).await.unwrap(),
            Page::new(page(1, 50), Vec::new(), 0)
        );

        let scan = state
            .jobs
            .start_scan(
                StartScan {
                    library_id: Some(library.id),
                }
                .target(),
            )
            .await
            .unwrap();
        while state.jobs.active_scan().await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // Wait for the slot, which frees just after the scan records its end.
        let run = loop {
            match state.jobs.start_audit_run().await {
                Ok(run) => break run,
                Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        };
        while state.jobs.active_audit_run().await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        let history = list(&state.db, &state.jobs, page(1, 50)).await.unwrap();
        assert_eq!(history.total, 2);
        let finished_run = state.jobs.audit_run(run.id).await.unwrap().unwrap();
        let finished_scan = state.jobs.scan(scan.id).await.unwrap().unwrap();
        assert_eq!(
            history.results,
            [
                HistoryEntry::AuditRun(finished_run.clone()),
                HistoryEntry::Scan(finished_scan),
            ]
        );
        assert_eq!(finished_run.finding_count, Some(0));

        let second = list(&state.db, &state.jobs, page(2, 1)).await.unwrap();
        assert_eq!((second.results.len(), second.total), (1, 2));
        assert!(matches!(second.results[0], HistoryEntry::Scan(_)));

        let json = serde_json::to_value(&history.results[0]).unwrap();
        assert_eq!(json["type"], "audit_run");
        assert_eq!(json["id"], run.id.to_string());
    }

    /// Removing a library removes the scans of it alone; the total and the
    /// page agree that they've gone.
    #[tokio::test]
    async fn test_a_removed_library_takes_its_scans_with_it() {
        let state = AppState::for_tests().await;
        let dir = tempfile::tempdir().unwrap();
        let fields = LibraryFields {
            name: "Movies".into(),
            path: dir.path().to_string_lossy().into_owned(),
            is_enabled: true,
        };
        let library = libraries::insert(&state.db, &fields, Timestamp::now())
            .await
            .unwrap();
        state
            .jobs
            .start_scan(
                StartScan {
                    library_id: Some(library.id),
                }
                .target(),
            )
            .await
            .unwrap();
        while state.jobs.active_scan().await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(
            list(&state.db, &state.jobs, page(1, 50))
                .await
                .unwrap()
                .total,
            1
        );

        assert!(libraries::delete(&state.db, library.id).await.unwrap());

        assert_eq!(
            list(&state.db, &state.jobs, page(1, 50)).await.unwrap(),
            Page::new(page(1, 50), Vec::new(), 0)
        );
    }
}
