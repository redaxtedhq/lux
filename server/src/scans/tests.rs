use sqlx::SqlitePool;

use super::*;
use crate::db;
use crate::ids::LibraryId;
use crate::libraries::{self, LibraryFields};
use crate::media::{self, Fingerprint, FoundFile};

const NOW: Timestamp = Timestamp::from_millis(10_000);

async fn library(pool: &SqlitePool, name: &str, is_enabled: bool) -> LibraryId {
    let fields = LibraryFields {
        name: name.into(),
        path: format!("/media/{}", name.to_lowercase()),
        is_enabled,
    };

    libraries::insert(pool, &fields, Timestamp::from_millis(0))
        .await
        .unwrap()
        .id
}

/// Stores a file as found by some earlier library scan.
async fn stored_file(pool: &SqlitePool, library_id: LibraryId, path: &str) {
    let file = FoundFile {
        library_id,
        scan_id: LibraryScanId::generate(),
        path,
        fingerprint: Fingerprint {
            size_bytes: 1,
            modified_at: Timestamp::from_millis(1),
        },
    };
    media::save_failed(pool, &file, "test", Timestamp::from_millis(1))
        .await
        .unwrap();
}

async fn last_scanned_at(pool: &SqlitePool, id: LibraryId) -> Option<Timestamp> {
    libraries::find(pool, id)
        .await
        .unwrap()
        .unwrap()
        .last_scanned_at
}

async fn stored_paths(pool: &SqlitePool, id: LibraryId) -> Vec<String> {
    let mut paths: Vec<String> = media::known_files(pool, id)
        .await
        .unwrap()
        .into_iter()
        .map(|file| file.path)
        .collect();
    paths.sort();
    paths
}

fn statuses(scan: &Scan) -> Vec<(&str, LibraryScanStatus)> {
    scan.libraries
        .iter()
        .map(|library| (library.library_name.as_str(), library.status))
        .collect()
}

#[tokio::test]
async fn test_a_scan_of_all_covers_the_enabled_libraries_by_name() {
    let pool = db::open_in_memory().await.unwrap();
    library(&pool, "TV", true).await;
    library(&pool, "Music", false).await;
    library(&pool, "anime", true).await;
    let id = ScanId::generate();

    let plan = create(&pool, id, Target::All, NOW).await.unwrap();

    assert_eq!(plan.id, id);
    assert_eq!(plan.library_scans.len(), 2);
    let scan = find(&pool, id).await.unwrap().unwrap();
    assert_eq!(scan.library_id, None);
    assert_eq!(scan.status, ScanStatus::Running);
    assert_eq!(scan.started_at, NOW);
    assert_eq!(scan.finished_at, None);
    assert_eq!(
        statuses(&scan),
        [
            ("anime", LibraryScanStatus::Pending),
            ("TV", LibraryScanStatus::Pending)
        ]
    );
    assert_eq!(
        scan.libraries
            .iter()
            .map(|library| library.id)
            .collect::<Vec<_>>(),
        plan.library_scans
    );
    assert_eq!(scan.libraries[0].files, FileCounts::default());
}

#[tokio::test]
async fn test_what_a_scan_cant_cover() {
    let pool = db::open_in_memory().await.unwrap();

    let none_enabled = create(&pool, ScanId::generate(), Target::All, NOW).await;
    assert!(
        matches!(none_enabled, Err(CreateError::NoEnabledLibraries)),
        "{none_enabled:?}"
    );

    let disabled = library(&pool, "Music", false).await;
    let result = create(&pool, ScanId::generate(), Target::Library(disabled), NOW).await;
    assert!(
        matches!(result, Err(CreateError::LibraryDisabled)),
        "{result:?}"
    );

    let unknown = Target::Library(LibraryId::generate());
    let result = create(&pool, ScanId::generate(), unknown, NOW).await;
    assert!(
        matches!(result, Err(CreateError::LibraryNotFound)),
        "{result:?}"
    );

    // Nothing was recorded for any of them.
    let scans: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM scans")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(scans, 0);
}

#[tokio::test]
async fn test_a_library_scan_starts_with_the_library_as_it_is_then() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies", true).await;
    let id = ScanId::generate();
    let plan = create(&pool, id, Target::Library(movies), NOW)
        .await
        .unwrap();

    // Moved while its scan waited.
    let moved = LibraryFields {
        name: "Movies".into(),
        path: "/mnt/films".into(),
        is_enabled: true,
    };
    libraries::update(&pool, movies, &moved, NOW).await.unwrap();

    let started = begin_library(&pool, plan.library_scans[0], NOW)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(started.path, "/mnt/films");
    let scan = find(&pool, id).await.unwrap().unwrap();
    assert_eq!(scan.libraries[0].status, LibraryScanStatus::Running);
    assert_eq!(scan.libraries[0].started_at, Some(NOW));

    // It only starts once.
    let again = begin_library(&pool, plan.library_scans[0], NOW)
        .await
        .unwrap();
    assert_eq!(again, None);
}

#[tokio::test]
async fn test_a_library_removed_before_its_turn_drops_out() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies", true).await;
    let tv = library(&pool, "TV", true).await;
    let id = ScanId::generate();
    let plan = create(&pool, id, Target::All, NOW).await.unwrap();

    libraries::delete(&pool, tv).await.unwrap();

    assert!(
        begin_library(&pool, plan.library_scans[0], NOW)
            .await
            .unwrap()
            .is_some_and(|library| library.id == movies)
    );
    assert_eq!(
        begin_library(&pool, plan.library_scans[1], NOW)
            .await
            .unwrap(),
        None
    );
    let scan = find(&pool, id).await.unwrap().unwrap();
    assert_eq!(statuses(&scan), [("Movies", LibraryScanStatus::Running)]);
}

#[tokio::test]
async fn test_completing_sweeps_only_its_library_and_records_when() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies", true).await;
    let tv = library(&pool, "TV", true).await;
    stored_file(&pool, movies, "/media/movies/gone.mkv").await;
    stored_file(&pool, tv, "/media/tv/untouched.mkv").await;
    let plan = create(&pool, ScanId::generate(), Target::Library(movies), NOW)
        .await
        .unwrap();
    let id = plan.library_scans[0];
    begin_library(&pool, id, NOW).await.unwrap();

    let files = FileCounts {
        found: 3,
        unchanged: 1,
        to_probe: Some(2),
        probed: 1,
        failed: 1,
        removed: 0,
    };
    let (status, recorded) = finish_library(&pool, id, movies, Ending::Completed, files, NOW)
        .await
        .unwrap();

    assert_eq!(status, LibraryScanStatus::Completed);
    assert_eq!(
        recorded,
        FileCounts {
            removed: 1,
            ..files
        }
    );
    assert!(stored_paths(&pool, movies).await.is_empty());
    assert_eq!(stored_paths(&pool, tv).await, ["/media/tv/untouched.mkv"]);
    assert_eq!(last_scanned_at(&pool, movies).await, Some(NOW));
    assert_eq!(last_scanned_at(&pool, tv).await, None);
    // Bookkeeping doesn't count as an edit.
    let library = libraries::find(&pool, movies).await.unwrap().unwrap();
    assert_eq!(library.updated_at, Timestamp::from_millis(0));

    let scan = find(&pool, plan.id).await.unwrap().unwrap();
    assert_eq!(scan.libraries[0].files, recorded);
    assert_eq!(scan.libraries[0].finished_at, Some(NOW));
}

/// An unmounted share is an empty directory: it mustn't wipe the library,
/// and the library scan mustn't look like it worked.
#[tokio::test]
async fn test_an_empty_walk_over_stored_files_fails_and_keeps_them() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies", true).await;
    stored_file(&pool, movies, "/media/movies/a.mkv").await;
    stored_file(&pool, movies, "/media/movies/b.mkv").await;
    let plan = create(&pool, ScanId::generate(), Target::Library(movies), NOW)
        .await
        .unwrap();
    let id = plan.library_scans[0];
    begin_library(&pool, id, NOW).await.unwrap();

    let files = FileCounts {
        to_probe: Some(0),
        ..FileCounts::default()
    };
    let (status, _) = finish_library(&pool, id, movies, Ending::Completed, files, NOW)
        .await
        .unwrap();

    assert_eq!(status, LibraryScanStatus::Failed);
    assert_eq!(stored_paths(&pool, movies).await.len(), 2);
    assert_eq!(last_scanned_at(&pool, movies).await, None);
    let scan = find(&pool, plan.id).await.unwrap().unwrap();
    let error = scan.libraries[0].error.as_deref().unwrap();
    assert!(error.contains("2 are stored"), "{error}");
    assert!(error.contains("mounted"), "{error}");
}

#[tokio::test]
async fn test_a_cancelled_or_failed_library_scan_sweeps_nothing() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies", true).await;
    stored_file(&pool, movies, "/media/movies/unseen.mkv").await;

    for ending in [Ending::Cancelled, Ending::Failed("broke".into())] {
        let plan = create(&pool, ScanId::generate(), Target::Library(movies), NOW)
            .await
            .unwrap();
        let id = plan.library_scans[0];
        begin_library(&pool, id, NOW).await.unwrap();
        let files = FileCounts {
            found: 5,
            ..FileCounts::default()
        };

        finish_library(&pool, id, movies, ending.clone(), files, NOW)
            .await
            .unwrap();
        finish(&pool, plan.id, ScanStatus::Completed, None, NOW)
            .await
            .unwrap();

        assert_eq!(stored_paths(&pool, movies).await.len(), 1, "{ending:?}");
        assert_eq!(last_scanned_at(&pool, movies).await, None, "{ending:?}");
    }
}

#[tokio::test]
async fn test_finishing_a_scan_ends_the_library_scans_it_didnt_reach() {
    let pool = db::open_in_memory().await.unwrap();
    library(&pool, "Anime", true).await;
    library(&pool, "Movies", true).await;
    library(&pool, "TV", true).await;

    let cancelled = create(&pool, ScanId::generate(), Target::All, NOW)
        .await
        .unwrap();
    begin_library(&pool, cancelled.library_scans[0], NOW)
        .await
        .unwrap();
    finish(&pool, cancelled.id, ScanStatus::Cancelled, None, NOW)
        .await
        .unwrap();

    let scan = find(&pool, cancelled.id).await.unwrap().unwrap();
    assert_eq!(scan.status, ScanStatus::Cancelled);
    assert_eq!(scan.finished_at, Some(NOW));
    assert!(
        scan.libraries
            .iter()
            .all(|library| library.status == LibraryScanStatus::Cancelled
                && library.finished_at == Some(NOW))
    );

    let failed = create(&pool, ScanId::generate(), Target::All, NOW)
        .await
        .unwrap();
    finish(&pool, failed.id, ScanStatus::Failed, Some("broke"), NOW)
        .await
        .unwrap();

    let scan = find(&pool, failed.id).await.unwrap().unwrap();
    assert_eq!(scan.error.as_deref(), Some("broke"));
    assert!(
        scan.libraries.iter().all(|library| {
            library.status == LibraryScanStatus::Failed && library.error.is_some()
        })
    );
}

#[tokio::test]
async fn test_leftovers_from_an_earlier_process_are_marked_failed() {
    let pool = db::open_in_memory().await.unwrap();
    library(&pool, "Movies", true).await;
    library(&pool, "TV", true).await;
    let finished = create(&pool, ScanId::generate(), Target::All, NOW)
        .await
        .unwrap();
    finish(&pool, finished.id, ScanStatus::Cancelled, None, NOW)
        .await
        .unwrap();
    let interrupted = create(&pool, ScanId::generate(), Target::All, NOW)
        .await
        .unwrap();
    begin_library(&pool, interrupted.library_scans[0], NOW)
        .await
        .unwrap();

    let later = Timestamp::from_millis(20_000);
    assert_eq!(mark_interrupted(&pool, later).await.unwrap(), 1);

    let scan = find(&pool, interrupted.id).await.unwrap().unwrap();
    assert_eq!(scan.status, ScanStatus::Failed);
    assert_eq!(scan.finished_at, Some(later));
    assert!(scan.error.as_deref().unwrap().contains("stopped"));
    assert_eq!(
        statuses(&scan),
        [
            ("Movies", LibraryScanStatus::Failed),
            ("TV", LibraryScanStatus::Failed)
        ]
    );

    // Finished scans are left alone, and there's nothing left to mark.
    let scan = find(&pool, finished.id).await.unwrap().unwrap();
    assert_eq!(scan.status, ScanStatus::Cancelled);
    assert_eq!(mark_interrupted(&pool, later).await.unwrap(), 0);
}

#[tokio::test]
async fn test_removing_a_library_removes_its_scans() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies", true).await;
    let plan = create(&pool, ScanId::generate(), Target::Library(movies), NOW)
        .await
        .unwrap();

    libraries::delete(&pool, movies).await.unwrap();

    assert_eq!(find(&pool, plan.id).await.unwrap(), None);
}

#[test]
fn test_statuses_round_trip_through_text() {
    for status in [
        LibraryScanStatus::Pending,
        LibraryScanStatus::Running,
        LibraryScanStatus::Completed,
        LibraryScanStatus::Cancelled,
        LibraryScanStatus::Failed,
    ] {
        assert_eq!(
            LibraryScanStatus::try_from(status.as_str().to_owned()).unwrap(),
            status
        );
        assert_eq!(
            serde_json::to_value(status).unwrap(),
            serde_json::json!(status.as_str())
        );
    }
    assert!(ScanStatus::try_from("pending".to_owned()).is_err());
    assert!(!ScanStatus::Running.is_finished());
    assert!(ScanStatus::Cancelled.is_finished());
}
