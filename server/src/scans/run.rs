//! One scan, from start to finish.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use sqlx::SqlitePool;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use super::walk::{self, Unreadable, WalkError, WalkedFile};
use super::{Ending, LibraryProgress, LibraryScanStatus, Plan, Progress, ScanStatus};
use crate::events::{Event, EventBus};
use crate::ids::{LibraryId, LibraryScanId, MediaFileId, ScanId};
use crate::libraries::Library;
use crate::media::{self, FoundFile, KnownFile, Probed, SaveError};
use crate::probe::{Ffprobe, PARSER_VERSION};
use crate::timestamp::Timestamp;

/// Unchanged files are marked seen this many at a time, so that no one write
/// holds the database for long, and a cancel is noticed between them.
const MARK_SEEN_BATCH: usize = 1000;

/// For errors whose details only the log has. Reads after "Couldn't scan
/// Movies: " and "Couldn't finish the scan: ".
const SEE_THE_LOG: &str = "the database failed; the server's log has the details";

/// What a scan needs. Cheap to clone.
#[derive(Clone)]
pub struct Context {
    pub db: SqlitePool,
    pub ffprobe: Arc<Ffprobe>,
    /// How many files are probed at once.
    pub probe_concurrency: usize,
    pub events: EventBus,
}

/// Runs a scan that [`super::create`] recorded, until it's recorded as
/// finished. Its failures are recorded and logged rather than returned.
pub async fn run(
    context: Context,
    plan: Plan,
    cancel: CancellationToken,
    progress: Arc<Progress>,
) -> ScanStatus {
    let span = tracing::info_span!("scan", id = %plan.id);

    run_libraries(&context, &plan, &cancel, &progress)
        .instrument(span)
        .await
}

async fn run_libraries(
    context: &Context,
    plan: &Plan,
    cancel: &CancellationToken,
    progress: &Progress,
) -> ScanStatus {
    tracing::info!(libraries = plan.library_scans.len(), "scan started");

    let mut status = ScanStatus::Completed;
    let mut error = None;
    for &id in &plan.library_scans {
        if cancel.is_cancelled() {
            status = ScanStatus::Cancelled;
            break;
        }

        match scan_library(context, plan.id, id, cancel, progress).await {
            Ok(Some(LibraryScanStatus::Cancelled)) => {
                status = ScanStatus::Cancelled;
                break;
            }
            Ok(_) => {}
            Err(db_error) => {
                tracing::error!(error = %db_error, "database error; the scan stops");
                status = ScanStatus::Failed;
                error = Some(SEE_THE_LOG);
                break;
            }
        }
    }

    record_end(&context.db, plan.id, status, error).await;

    tracing::info!(status = status.as_str(), "scan finished");
    context.events.publish(Event::ScanFinished {
        scan_id: plan.id,
        status,
    });

    status
}

/// Writes against a busy or briefly failing database are tried this many
/// times, a second apart, before giving up.
const RECORD_END_ATTEMPTS: u32 = 5;

/// Records how the scan ended, trying again if the database fails. If it
/// never succeeds, the scan stays `running` in the database (and its library
/// scans with it) until the next start marks it failed.
pub async fn record_end(db: &SqlitePool, id: ScanId, status: ScanStatus, error: Option<&str>) {
    for attempt in 1..=RECORD_END_ATTEMPTS {
        match super::finish(db, id, status, error, Timestamp::now()).await {
            Ok(()) => return,
            Err(db_error) if attempt < RECORD_END_ATTEMPTS => {
                tracing::warn!(error = %db_error, attempt, "couldn't record the end of the scan; trying again");
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            Err(db_error) => {
                tracing::error!(error = %db_error, "couldn't record the end of the scan; giving up");
            }
        }
    }
}

/// Runs one library scan. `None` if its library was removed while it waited.
/// A database error ends it as failed, and is returned so the scan stops too.
async fn scan_library(
    context: &Context,
    scan_id: ScanId,
    id: LibraryScanId,
    cancel: &CancellationToken,
    progress: &Progress,
) -> Result<Option<LibraryScanStatus>, sqlx::Error> {
    let Some(library) = super::begin_library(&context.db, id, Timestamp::now()).await? else {
        tracing::info!(library_scan = %id, "skipped a library removed before its turn");
        return Ok(None);
    };

    let span = tracing::info_span!("library", name = library.name, path = library.path);
    async {
        tracing::info!("library scan started");
        let live = progress.start_library(id);
        context.events.publish(Event::LibraryScanStarted {
            scan_id,
            library_scan_id: id,
            library_id: library.id,
        });

        let (ending, db_error) = match scan_files(context, &library, id, cancel, &live).await {
            Ok(ending) => (ending, None),
            Err(db_error) => (Ending::Failed(SEE_THE_LOG.into()), Some(db_error)),
        };

        let (status, files) = super::finish_library(
            &context.db,
            id,
            library.id,
            ending,
            live.counts(),
            Timestamp::now(),
        )
        .await?;

        tracing::info!(
            status = status.as_str(),
            found = files.found,
            unchanged = files.unchanged,
            probed = files.probed,
            failed = files.failed,
            removed = files.removed,
            "library scan finished"
        );
        context.events.publish(Event::LibraryScanFinished {
            scan_id,
            library_scan_id: id,
            library_id: library.id,
            status,
        });

        match db_error {
            Some(db_error) => Err(db_error),
            None => Ok(Some(status)),
        }
    }
    .instrument(span)
    .await
}

/// Walks the library, sorts what it found, and probes what needs it.
async fn scan_files(
    context: &Context,
    library: &Library,
    id: LibraryScanId,
    cancel: &CancellationToken,
    live: &Arc<LibraryProgress>,
) -> Result<Ending, sqlx::Error> {
    let walking = tokio::task::spawn_blocking({
        let root = PathBuf::from(&library.path);
        let stop = cancel.clone();
        let live = live.clone();
        move || walk::walk(&root, &stop, || live.found_one())
    });

    let walked = tokio::select! {
        // Listing a directory on a stalled share can block for a long time,
        // and a cancel shouldn't wait for it. The walk stops by itself at its
        // next entry.
        () = cancel.cancelled() => return Ok(Ending::Cancelled),
        walked = walking => walked,
    };
    let walk = match walked {
        Ok(Ok(walk)) => walk,
        Ok(Err(WalkError::Cancelled)) => return Ok(Ending::Cancelled),
        Ok(Err(WalkError::Root(error))) => {
            tracing::warn!(%error, "couldn't read the library's directory");
            return Ok(Ending::Failed(describe_root(&error)));
        }
        Err(join_error) => {
            tracing::error!(error = %join_error, "the walk stopped unexpectedly");
            return Ok(Ending::Failed(
                "the search for its files stopped unexpectedly; the server's log has the details"
                    .into(),
            ));
        }
    };
    for unreadable in &walk.unreadable {
        tracing::warn!(path = %unreadable.path.display(), error = %unreadable.error, "couldn't read");
    }

    let known = media::known_files(&context.db, library.id).await?;
    let (unchanged, to_probe) = reconcile(walk.files, known);
    live.walked(count(unchanged.len()), count(to_probe.len()));

    for batch in unchanged.chunks(MARK_SEEN_BATCH) {
        if cancel.is_cancelled() {
            return Ok(Ending::Cancelled);
        }
        media::mark_seen(&context.db, id, batch).await?;
    }

    match probe_all(context, library.id, id, to_probe, cancel, live).await? {
        Probing::Finished => {}
        Probing::Cancelled => return Ok(Ending::Cancelled),
        Probing::Broken => {
            return Ok(Ending::Failed(
                "a probe stopped unexpectedly; the server's log has the details".into(),
            ));
        }
    }

    if let Some(ending) = describe_unreadable(&walk.unreadable) {
        return Ok(Ending::Failed(ending));
    }

    // A cancel that arrived during the last save. One that arrives after this
    // is too late, and the library scan completes: it found and handled every
    // file, so sweeping what it didn't find is still right.
    if cancel.is_cancelled() {
        return Ok(Ending::Cancelled);
    }

    Ok(Ending::Completed)
}

/// Splits the walk's files into the stored ones that are unchanged, by id,
/// and those to probe: new files, changed ones, ones probed under older
/// parsing rules, and ones whose last probe failed. A failure may have been a
/// share that was slow to wake, so it's worth another try.
fn reconcile(files: Vec<WalkedFile>, known: Vec<KnownFile>) -> (Vec<MediaFileId>, Vec<WalkedFile>) {
    let known: HashMap<String, KnownFile> = known
        .into_iter()
        .map(|file| (file.path.clone(), file))
        .collect();

    let mut unchanged = Vec::new();
    let mut to_probe = Vec::new();
    for file in files {
        match known.get(&file.path) {
            Some(stored)
                if stored.fingerprint == file.fingerprint
                    && stored.parser_version == Some(PARSER_VERSION) =>
            {
                unchanged.push(stored.id);
            }
            _ => to_probe.push(file),
        }
    }

    (unchanged, to_probe)
}

enum Probing {
    Finished,
    /// Some files weren't probed.
    Cancelled,
    /// A probe panicked, so its file is in an unknown state.
    Broken,
}

/// Probes `files`, a few at a time, saving each outcome as it arrives.
async fn probe_all(
    context: &Context,
    library_id: LibraryId,
    id: LibraryScanId,
    files: Vec<WalkedFile>,
    cancel: &CancellationToken,
    live: &Arc<LibraryProgress>,
) -> Result<Probing, sqlx::Error> {
    // Stops the probes on a cancel, and on a database error, which every
    // save after it would hit too.
    let stop = cancel.child_token();
    let mut waiting = files.into_iter();
    let mut running = JoinSet::new();
    let mut stopped_early = false;
    let mut broken = false;
    let mut db_error = None;

    loop {
        while running.len() < context.probe_concurrency && !stop.is_cancelled() {
            let Some(file) = waiting.next() else {
                break;
            };
            running.spawn(probe_one(
                context.clone(),
                library_id,
                id,
                file,
                stop.clone(),
                live.clone(),
            ));
        }

        let Some(joined) = running.join_next().await else {
            break;
        };
        match joined {
            Ok(Ok(Probe::Saved)) => {}
            Ok(Ok(Probe::Stopped)) => stopped_early = true,
            Ok(Err(error)) => {
                stop.cancel();
                db_error.get_or_insert(error);
            }
            Err(join_error) => {
                tracing::error!(error = %join_error, "a probe stopped unexpectedly");
                broken = true;
            }
        }
    }

    if let Some(error) = db_error {
        return Err(error);
    }
    if stopped_early || waiting.next().is_some() {
        return Ok(Probing::Cancelled);
    }
    if broken {
        return Ok(Probing::Broken);
    }

    Ok(Probing::Finished)
}

enum Probe {
    Saved,
    /// Stopped before ffprobe finished; nothing was saved.
    Stopped,
}

/// Probes one file and saves the outcome, a failure included.
async fn probe_one(
    context: Context,
    library_id: LibraryId,
    scan_id: LibraryScanId,
    file: WalkedFile,
    stop: CancellationToken,
    live: Arc<LibraryProgress>,
) -> Result<Probe, sqlx::Error> {
    let at = Timestamp::now();
    let started = Instant::now();

    let result = tokio::select! {
        biased;
        // Drops the probe, which kills its ffprobe.
        () = stop.cancelled() => return Ok(Probe::Stopped),
        result = context.ffprobe.probe(Path::new(&file.path)) => result,
    };
    let took = started.elapsed();

    let found = FoundFile {
        library_id,
        scan_id,
        path: &file.path,
        fingerprint: file.fingerprint,
    };
    let saved = match &result {
        Ok(output) => {
            let probed = Probed {
                output,
                ffprobe_version: context.ffprobe.version(),
                at,
                took,
            };
            media::save_probed(&context.db, &found, &probed).await
        }
        Err(error) => {
            tracing::warn!(path = file.path, %error, "probe failed");
            media::save_failed(&context.db, &found, &error.to_string(), at).await
        }
    };

    match saved {
        Ok(_) if result.is_ok() => live.probed_one(),
        Ok(_) => live.failed_one(),
        Err(SaveError::OwnedByAnotherLibrary { path }) => {
            // Libraries can't overlap, and one can't move while it's scanned,
            // so this shouldn't happen. The file stays with its library.
            tracing::warn!(path, "skipped a file stored for another library");
            live.failed_one();
        }
        Err(SaveError::Database(error)) => return Err(error),
    }

    Ok(Probe::Saved)
}

/// Reads after "Couldn't scan Movies: ".
fn describe_root(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "its directory doesn't exist. Is the share mounted?".into(),
        io::ErrorKind::PermissionDenied => {
            "Lūx doesn't have permission to read its directory".into()
        }
        io::ErrorKind::NotADirectory => "its path is a file, not a directory".into(),
        _ => format!("its directory can't be read ({error})"),
    }
}

/// Reads after "Couldn't scan Movies: ". `None` if everything was read.
fn describe_unreadable(unreadable: &[Unreadable]) -> Option<String> {
    let first = unreadable.first()?;
    let more = match unreadable.len() {
        1 => String::new(),
        n => format!(", and {} more", n - 1),
    };

    Some(format!(
        "part of its directory couldn't be read, so nothing was removed: {} ({}){more}",
        first.path.display(),
        first.error,
    ))
}

/// Counts of files fit: a library with four billion of them is not a thing.
fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::Fingerprint;

    fn walked(path: &str, size_bytes: i64) -> WalkedFile {
        WalkedFile {
            path: path.into(),
            fingerprint: Fingerprint {
                size_bytes,
                modified_at: Timestamp::from_millis(1_000),
            },
        }
    }

    fn known(path: &str, size_bytes: i64, parser_version: Option<u32>) -> KnownFile {
        KnownFile {
            id: MediaFileId::generate(),
            path: path.into(),
            fingerprint: walked(path, size_bytes).fingerprint,
            parser_version,
        }
    }

    #[test]
    fn test_reconcile() {
        let same = known("/m/same.mkv", 1, Some(PARSER_VERSION));
        let changed = known("/m/changed.mkv", 1, Some(PARSER_VERSION));
        let outdated = known("/m/outdated.mkv", 1, Some(PARSER_VERSION - 1));
        let failed = known("/m/failed.mkv", 1, None);
        let gone = known("/m/gone.mkv", 1, Some(PARSER_VERSION));

        let (unchanged, to_probe) = reconcile(
            vec![
                walked("/m/changed.mkv", 2),
                walked("/m/failed.mkv", 1),
                walked("/m/new.mkv", 1),
                walked("/m/outdated.mkv", 1),
                walked("/m/same.mkv", 1),
            ],
            vec![same.clone(), changed, outdated, failed, gone],
        );

        assert_eq!(unchanged, [same.id]);
        let to_probe: Vec<&str> = to_probe.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            to_probe,
            [
                "/m/changed.mkv",
                "/m/failed.mkv",
                "/m/new.mkv",
                "/m/outdated.mkv"
            ]
        );
    }

    #[test]
    fn test_describe_unreadable() {
        let unreadable = |path: &str| Unreadable {
            path: path.into(),
            error: io::Error::from(io::ErrorKind::PermissionDenied),
        };

        assert_eq!(describe_unreadable(&[]), None);

        let one = describe_unreadable(&[unreadable("/m/Locked")]).unwrap();
        assert!(one.contains("nothing was removed: /m/Locked ("), "{one}");
        assert!(!one.contains("more"), "{one}");

        let three =
            describe_unreadable(&[unreadable("/m/a"), unreadable("/m/b"), unreadable("/m/c")])
                .unwrap();
        assert!(three.ends_with(", and 2 more"), "{three}");
    }
}
