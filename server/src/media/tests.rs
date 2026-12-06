use std::path::Path;
use std::time::Duration;

use sqlx::SqlitePool;

use super::*;
use crate::db;
use crate::libraries::{self, LibraryFields};
use crate::probe::{self, ProbeOutput};

/// A real ffprobe report from the fixtures, parsed.
fn fixture(name: &str) -> ProbeOutput {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ffprobe")
        .join(format!("{name}.json"));
    let raw_json = std::fs::read_to_string(&path).unwrap();

    ProbeOutput {
        metadata: probe::parse(raw_json.as_bytes()).unwrap(),
        raw_json,
    }
}

async fn library(pool: &SqlitePool, name: &str) -> LibraryId {
    let fields = LibraryFields {
        name: name.into(),
        path: format!("/media/{}", name.to_lowercase()),
        is_enabled: true,
    };

    libraries::insert(pool, &fields, Timestamp::from_millis(0))
        .await
        .unwrap()
        .id
}

/// Found by a library scan nothing else shares, for tests that don't sweep.
fn found(library_id: LibraryId, path: &str, size_bytes: i64) -> FoundFile<'_> {
    found_by(LibraryScanId::generate(), library_id, path, size_bytes)
}

fn found_by(
    scan_id: LibraryScanId,
    library_id: LibraryId,
    path: &str,
    size_bytes: i64,
) -> FoundFile<'_> {
    FoundFile {
        library_id,
        scan_id,
        path,
        fingerprint: Fingerprint {
            size_bytes,
            modified_at: Timestamp::from_millis(500),
        },
    }
}

fn probed(output: &ProbeOutput, at: i64) -> Probed<'_> {
    Probed {
        output,
        ffprobe_version: "9.0.2",
        at: Timestamp::from_millis(at),
        took: Duration::from_millis(42),
    }
}

/// [`sweep_unseen`] in a transaction of its own.
async fn sweep_in_tx(
    pool: &SqlitePool,
    library_id: LibraryId,
    scan_id: LibraryScanId,
    found: u64,
) -> Result<Sweep, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let sweep = sweep_unseen(&mut tx, library_id, scan_id, found).await?;
    tx.commit().await?;

    Ok(sweep)
}

/// The first `limit` files [`list`] finds for `text`.
async fn search(
    pool: &SqlitePool,
    text: &str,
    limit: u32,
) -> Result<Vec<MediaFileSummary>, sqlx::Error> {
    let filter = Filter {
        text: Some(text.to_owned()),
        ..Filter::default()
    };
    let page = crate::pagination::PageRequest {
        page: 1,
        page_size: limit,
    };

    Ok(list(pool, &filter, page).await?.results)
}

async fn count(pool: &SqlitePool, table: &str, id: MediaFileId) -> i64 {
    let sql = match table {
        "probes" => "SELECT COUNT(*) FROM probes WHERE media_file_id = ?",
        "video_streams" => "SELECT COUNT(*) FROM video_streams WHERE media_file_id = ?",
        "audio_streams" => "SELECT COUNT(*) FROM audio_streams WHERE media_file_id = ?",
        "subtitle_streams" => "SELECT COUNT(*) FROM subtitle_streams WHERE media_file_id = ?",
        _ => panic!("unknown table {table}"),
    };

    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Fails if the search index has drifted from `media_files`: external-content
/// FTS5 indexes don't notice on their own, they just return wrong results.
async fn assert_search_index_matches(pool: &SqlitePool) {
    sqlx::query(
        "INSERT INTO media_files_search (media_files_search, rank) VALUES ('integrity-check', 1)",
    )
    .execute(pool)
    .await
    .expect("search index matches media_files");
}

#[tokio::test]
async fn test_a_probed_file_is_saved_with_its_derived_values() {
    let pool = db::open_in_memory().await.unwrap();
    let library_id = library(&pool, "Movies").await;
    let output = fixture("h265_dv_hdr10_plus_truehd_7_1_eng");
    let path = "/media/movies/Dune (2021)/Dune.2021.2160p.mkv";

    let id = save_probed(
        &pool,
        &found(library_id, path, 1234),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();

    let (container, duration_ms, parser_version, took_ms, raw_json): (
        String,
        Option<i64>,
        u32,
        i64,
        String,
    ) = sqlx::query_as(
        "SELECT container, duration_ms, parser_version, took_ms, raw_json \
         FROM probes WHERE media_file_id = ?",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(container, "mkv");
    assert_eq!(duration_ms, Some(7_588_320));
    assert_eq!(parser_version, PARSER_VERSION);
    assert_eq!(took_ms, 42);
    assert_eq!(raw_json, output.raw_json);

    let (hdr_format, dv_profile, bit_depth): (String, Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT hdr_format, dolby_vision_profile, bit_depth FROM video_streams \
         WHERE media_file_id = ?",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (hdr_format.as_str(), dv_profile, bit_depth),
        ("dolby_vision", Some(8), Some(10))
    );

    let audio: Vec<(i64, String, Option<String>, bool, String)> = sqlx::query_as(
        "SELECT stream_index, format, immersive, is_lossless, layout FROM audio_streams \
         WHERE media_file_id = ? ORDER BY stream_index",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        audio,
        [
            (1, "true_hd".into(), None, true, "surround_71".into()),
            (
                2,
                "eac3".into(),
                Some("dolby_atmos".into()),
                false,
                "surround_51".into()
            ),
        ]
    );

    assert_eq!(count(&pool, "subtitle_streams", id).await, 38);

    let known = known_files(&pool, library_id).await.unwrap();
    assert_eq!(
        known,
        [KnownFile {
            id,
            path: path.into(),
            fingerprint: Fingerprint {
                size_bytes: 1234,
                modified_at: Timestamp::from_millis(500),
            },
            parser_version: Some(PARSER_VERSION),
        }]
    );
}

#[tokio::test]
async fn test_a_reprobe_replaces_the_probe_and_streams_and_keeps_the_id() {
    let pool = db::open_in_memory().await.unwrap();
    let library_id = library(&pool, "Movies").await;
    let path = "/media/movies/movie.mkv";
    let first = fixture("h264_ac3_5_1_eng");
    let second = fixture("h264_aac_mp4");

    let id = save_probed(&pool, &found(library_id, path, 100), &probed(&first, 1_000))
        .await
        .unwrap();
    assert_eq!(count(&pool, "audio_streams", id).await, 4);
    assert_eq!(count(&pool, "subtitle_streams", id).await, 1);

    let again = save_probed(
        &pool,
        &found(library_id, path, 200),
        &probed(&second, 2_000),
    )
    .await
    .unwrap();

    assert_eq!(again, id);
    assert_eq!(count(&pool, "probes", id).await, 1);
    assert_eq!(count(&pool, "video_streams", id).await, 1);
    assert_eq!(count(&pool, "audio_streams", id).await, 1);
    assert_eq!(count(&pool, "subtitle_streams", id).await, 0);

    let (size_bytes, container, created_at, updated_at): (i64, String, i64, i64) = sqlx::query_as(
        "SELECT size_bytes, container, created_at, updated_at FROM media_files \
         JOIN probes ON probes.media_file_id = media_files.id WHERE id = ?",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((size_bytes, container.as_str()), (200, "mp4"));
    assert_eq!((created_at, updated_at), (1_000, 2_000));
    assert_search_index_matches(&pool).await;
}

#[tokio::test]
async fn test_a_failed_probe_keeps_the_reason_and_drops_stale_streams() {
    let pool = db::open_in_memory().await.unwrap();
    let library_id = library(&pool, "Movies").await;
    let path = "/media/movies/movie.mkv";
    let output = fixture("h264_ac3_5_1_eng");

    let id = save_probed(
        &pool,
        &found(library_id, path, 100),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();
    let failed = save_failed(
        &pool,
        &found(library_id, path, 200),
        "ffprobe took longer than 60s and was stopped",
        Timestamp::from_millis(2_000),
    )
    .await
    .unwrap();

    assert_eq!(failed, id);
    assert_eq!(count(&pool, "probes", id).await, 0);
    assert_eq!(count(&pool, "audio_streams", id).await, 0);

    let (probe_error, probed_at): (Option<String>, i64) =
        sqlx::query_as("SELECT probe_error, probed_at FROM media_files WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        probe_error.as_deref(),
        Some("ffprobe took longer than 60s and was stopped")
    );
    assert_eq!(probed_at, 2_000);

    let known = known_files(&pool, library_id).await.unwrap();
    assert_eq!(known[0].parser_version, None);

    // A later successful probe clears the error.
    save_probed(
        &pool,
        &found(library_id, path, 200),
        &probed(&output, 3_000),
    )
    .await
    .unwrap();
    let probe_error: Option<String> =
        sqlx::query_scalar("SELECT probe_error FROM media_files WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(probe_error, None);
}

/// If writing the new probe fails partway, the old one is still there, whole.
#[tokio::test]
async fn test_a_save_that_fails_partway_changes_nothing() {
    let pool = db::open_in_memory().await.unwrap();
    let library_id = library(&pool, "Movies").await;
    let path = "/media/movies/movie.mkv";
    let first = fixture("h264_ac3_5_1_eng");

    let id = save_probed(&pool, &found(library_id, path, 100), &probed(&first, 1_000))
        .await
        .unwrap();

    // Make the last write of the next save (a subtitle stream) fail.
    sqlx::query(
        "CREATE TRIGGER fail_subtitles BEFORE INSERT ON subtitle_streams \
         BEGIN SELECT RAISE(ABORT, 'disk on fire'); END",
    )
    .execute(&pool)
    .await
    .unwrap();

    let second = fixture("h264_eac3_2_0_eng");
    let error = save_probed(
        &pool,
        &found(library_id, path, 200),
        &probed(&second, 2_000),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("disk on fire"), "{error}");

    let known = known_files(&pool, library_id).await.unwrap();
    assert_eq!(known[0].fingerprint.size_bytes, 100);
    assert_eq!(count(&pool, "audio_streams", id).await, 4);
    assert_eq!(count(&pool, "subtitle_streams", id).await, 1);
}

#[tokio::test]
async fn test_sweeping_deletes_only_the_librarys_unseen_files() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let shows = library(&pool, "Shows").await;
    let output = fixture("h264_aac_mp4");

    // An earlier scan found all of these.
    let earlier = LibraryScanId::generate();
    let mut ids = Vec::new();
    for (library_id, path) in [
        (movies, "/media/movies/kept.mkv"),
        (movies, "/media/movies/changed.mkv"),
        (movies, "/media/movies/gone.mkv"),
        (shows, "/media/shows/untouched.mkv"),
    ] {
        let file = found_by(earlier, library_id, path, 1);
        ids.push(
            save_probed(&pool, &file, &probed(&output, 1_000))
                .await
                .unwrap(),
        );
    }

    // This scan of Movies finds `kept.mkv` unchanged and `changed.mkv`
    // changed, and doesn't find `gone.mkv`.
    let scan = LibraryScanId::generate();
    assert_eq!(mark_seen(&pool, scan, &[ids[0]]).await.unwrap(), 1);
    assert_eq!(mark_seen(&pool, scan, &[]).await.unwrap(), 0);
    let changed = found_by(scan, movies, "/media/movies/changed.mkv", 2);
    save_probed(&pool, &changed, &probed(&output, 2_000))
        .await
        .unwrap();

    let sweep = sweep_in_tx(&pool, movies, scan, 2).await.unwrap();

    assert_eq!(sweep, Sweep::Swept(1));
    let mut movies_left: Vec<String> = known_files(&pool, movies)
        .await
        .unwrap()
        .into_iter()
        .map(|file| file.path)
        .collect();
    movies_left.sort();
    assert_eq!(
        movies_left,
        ["/media/movies/changed.mkv", "/media/movies/kept.mkv"]
    );
    assert_eq!(known_files(&pool, shows).await.unwrap().len(), 1);
    // The deleted file's probe and streams went with it.
    assert_eq!(count(&pool, "probes", ids[2]).await, 0);
    assert_eq!(count(&pool, "audio_streams", ids[2]).await, 0);
    assert_search_index_matches(&pool).await;
}

/// An unmounted share looks like an empty directory: the walk completes and
/// finds nothing. That must not wipe the library.
#[tokio::test]
async fn test_a_walk_that_found_nothing_never_sweeps_stored_files() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_aac_mp4");
    for path in ["/media/movies/a.mkv", "/media/movies/b.mkv"] {
        save_probed(&pool, &found(movies, path, 1), &probed(&output, 1_000))
            .await
            .unwrap();
    }

    let sweep = sweep_in_tx(&pool, movies, LibraryScanId::generate(), 0)
        .await
        .unwrap();

    assert_eq!(sweep, Sweep::Skipped { stored: 2 });
    assert_eq!(known_files(&pool, movies).await.unwrap().len(), 2);

    // An empty library that's still empty is fine.
    let empty = library(&pool, "Empty").await;
    let sweep = sweep_in_tx(&pool, empty, LibraryScanId::generate(), 0)
        .await
        .unwrap();
    assert_eq!(sweep, Sweep::Swept(0));
}

/// What a scan marked is what it keeps, whatever the clock did in between.
#[tokio::test]
async fn test_a_file_seen_by_the_scan_is_kept_even_if_the_clock_went_backwards() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_aac_mp4");
    let path = "/media/movies/movie.mkv";
    save_probed(&pool, &found(movies, path, 1), &probed(&output, 5_000))
        .await
        .unwrap();

    let scan = LibraryScanId::generate();
    let file = found_by(scan, movies, path, 2);
    save_probed(&pool, &file, &probed(&output, 1_000))
        .await
        .unwrap();

    let sweep = sweep_in_tx(&pool, movies, scan, 1).await.unwrap();

    assert_eq!(sweep, Sweep::Swept(0));
    assert_eq!(known_files(&pool, movies).await.unwrap().len(), 1);
}

#[tokio::test]
async fn test_deleting_a_library_deletes_everything_under_it() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_ac3_5_1_eng");
    let id = save_probed(
        &pool,
        &found(movies, "/media/movies/Heat (1995).mkv", 1),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();

    assert!(libraries::delete(&pool, movies).await.unwrap());

    for table in [
        "probes",
        "video_streams",
        "audio_streams",
        "subtitle_streams",
    ] {
        assert_eq!(count(&pool, table, id).await, 0, "{table}");
    }
    assert!(search(&pool, "heat", 10).await.unwrap().is_empty());
    assert_search_index_matches(&pool).await;
}

/// A scan of one library never touches another's files.
#[tokio::test]
async fn test_a_path_owned_by_another_library_is_refused() {
    let pool = db::open_in_memory().await.unwrap();
    let owner = library(&pool, "Owner").await;
    let other = library(&pool, "Other").await;
    let output = fixture("h264_ac3_5_1_eng");
    let path = "/media/owner/movie.mkv";
    let id = save_probed(&pool, &found(owner, path, 1), &probed(&output, 1_000))
        .await
        .unwrap();

    let probed_error = save_probed(&pool, &found(other, path, 2), &probed(&output, 2_000))
        .await
        .unwrap_err();
    let failed_error = save_failed(
        &pool,
        &found(other, path, 2),
        "boom",
        Timestamp::from_millis(2_000),
    )
    .await
    .unwrap_err();

    for error in [probed_error, failed_error] {
        assert!(
            matches!(&error, SaveError::OwnedByAnotherLibrary { path: p } if p == path),
            "{error:?}"
        );
    }
    let owned = known_files(&pool, owner).await.unwrap();
    assert_eq!((owned[0].id, owned[0].fingerprint.size_bytes), (id, 1));
    assert_eq!(owned[0].parser_version, Some(PARSER_VERSION));
    assert_eq!(count(&pool, "audio_streams", id).await, 4);
    assert!(known_files(&pool, other).await.unwrap().is_empty());
}

#[tokio::test]
async fn test_a_library_that_moves_takes_its_files_with_it() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_aac_mp4");
    let id = save_probed(
        &pool,
        &found(movies, "/media/movies/Heat (1995)/Heat.mkv", 1),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();

    let fields = LibraryFields {
        name: "Movies".into(),
        path: "/mnt/nas/films".into(),
        is_enabled: true,
    };
    libraries::update(&pool, movies, &fields, Timestamp::from_millis(2_000))
        .await
        .unwrap()
        .unwrap();

    let known = known_files(&pool, movies).await.unwrap();
    assert_eq!(known[0].id, id);
    assert_eq!(known[0].path, "/mnt/nas/films/Heat (1995)/Heat.mkv");
    // Still probed, so an unchanged file isn't probed again.
    assert_eq!(known[0].parser_version, Some(PARSER_VERSION));
    assert_eq!(
        search(&pool, "films heat", 10).await.unwrap()[0].path,
        "/mnt/nas/films/Heat (1995)/Heat.mkv"
    );
    assert!(search(&pool, "movies heat", 10).await.unwrap().is_empty());
    assert_search_index_matches(&pool).await;
}

/// Moves library "Movies" (at `/media/movies`) to `path`, and returns its
/// files' paths afterwards.
async fn move_movies(pool: &SqlitePool, movies: LibraryId, path: &str) -> Vec<String> {
    let fields = LibraryFields {
        name: "Movies".into(),
        path: path.into(),
        is_enabled: true,
    };
    libraries::update(pool, movies, &fields, Timestamp::from_millis(2_000))
        .await
        .unwrap()
        .unwrap();

    let mut paths: Vec<String> = known_files(pool, movies)
        .await
        .unwrap()
        .into_iter()
        .map(|file| file.path)
        .collect();
    paths.sort();
    paths
}

/// Saved in this order, the first file's rebased path would be the second's
/// current one: rebasing would trip the unique index halfway through, and
/// would point the probe at a different file anyway.
#[tokio::test]
async fn test_a_library_that_narrows_keeps_only_the_files_inside() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_aac_mp4");
    for path in [
        "/media/movies/a.mkv",
        "/media/movies/4k/a.mkv",
        "/media/movies/4k-extras/b.mkv",
    ] {
        save_probed(&pool, &found(movies, path, 1), &probed(&output, 1_000))
            .await
            .unwrap();
    }

    let paths = move_movies(&pool, movies, "/media/movies/4k").await;

    assert_eq!(paths, ["/media/movies/4k/a.mkv"]);
    assert_search_index_matches(&pool).await;
}

#[tokio::test]
async fn test_a_library_that_widens_keeps_its_files_where_they_are() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_aac_mp4");
    save_probed(
        &pool,
        &found(movies, "/media/movies/sub/a.mkv", 1),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();

    let paths = move_movies(&pool, movies, "/media").await;

    assert_eq!(paths, ["/media/movies/sub/a.mkv"]);
}

#[tokio::test]
async fn test_search() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_aac_mp4");

    for path in [
        "/media/movies/Matrix Collection/Extras.mkv",
        "/media/movies/The.Matrix.1999.2160p.mkv",
        "/media/movies/Amélie (2001)/Amélie.mkv",
        "/media/movies/Heat (1995)/Heat.mkv",
    ] {
        save_probed(&pool, &found(movies, path, 1), &probed(&output, 1_000))
            .await
            .unwrap();
    }

    let paths =
        |hits: Vec<MediaFileSummary>| hits.into_iter().map(|hit| hit.path).collect::<Vec<_>>();

    // A match in the file name ranks above one only in the directory.
    assert_eq!(
        paths(search(&pool, "matrix", 10).await.unwrap()),
        [
            "/media/movies/The.Matrix.1999.2160p.mkv",
            "/media/movies/Matrix Collection/Extras.mkv",
        ]
    );
    // Every word must match, each as a prefix, in any order.
    assert_eq!(
        paths(search(&pool, "1999 matr", 10).await.unwrap()),
        ["/media/movies/The.Matrix.1999.2160p.mkv"]
    );
    // Accents and case don't matter.
    assert_eq!(
        paths(search(&pool, "AMELIE", 10).await.unwrap()),
        ["/media/movies/Amélie (2001)/Amélie.mkv"]
    );
    // FTS5 syntax is searched for, not interpreted.
    assert!(search(&pool, "heat NOT", 10).await.unwrap().is_empty());
    assert!(search(&pool, "name:heat", 10).await.unwrap().is_empty());
    assert!(search(&pool, "\"", 10).await.unwrap().is_empty());
    // NUL ends an FTS5 query; it separates words instead.
    assert_eq!(search(&pool, "\0heat\0", 10).await.unwrap().len(), 1);
    assert_eq!(search(&pool, "ma\0trix", 10).await.unwrap().len(), 0);
    assert!(search(&pool, "\0", 10).await.unwrap().is_empty());
    assert_eq!(search(&pool, "mkv", 2).await.unwrap().len(), 2);

    let hit = &search(&pool, "heat", 10).await.unwrap()[0];
    assert_eq!(hit.name, "Heat.mkv");
    assert_eq!(hit.library_id, movies);
}

fn page(page: u32, page_size: u32) -> crate::pagination::PageRequest {
    crate::pagination::PageRequest { page, page_size }
}

async fn names(
    pool: &SqlitePool,
    filter: &Filter,
    request: crate::pagination::PageRequest,
) -> (Vec<String>, u64) {
    let listed = list(pool, filter, request).await.unwrap();
    (
        listed.results.into_iter().map(|file| file.name).collect(),
        listed.total,
    )
}

#[tokio::test]
async fn test_files_are_listed_by_name_and_filtered() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let shows = library(&pool, "Shows").await;
    let output = fixture("h264_aac_mp4");
    for path in ["/media/movies/b.mkv", "/media/movies/A.mkv"] {
        save_probed(&pool, &found(movies, path, 1), &probed(&output, 1_000))
            .await
            .unwrap();
    }
    save_failed(
        &pool,
        &found(movies, "/media/movies/c.mkv", 1),
        "boom",
        Timestamp::from_millis(1_000),
    )
    .await
    .unwrap();
    save_probed(
        &pool,
        &found(shows, "/media/shows/d.mkv", 1),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();

    let all = Filter::default();
    assert_eq!(
        names(&pool, &all, page(1, 50)).await,
        (
            vec![
                "A.mkv".into(),
                "b.mkv".into(),
                "c.mkv".into(),
                "d.mkv".into()
            ],
            4
        )
    );
    assert_eq!(
        names(&pool, &all, page(2, 3)).await,
        (vec!["d.mkv".into()], 4)
    );
    assert_eq!(names(&pool, &all, page(3, 3)).await, (vec![], 4));

    let in_shows = Filter {
        library_id: Some(shows),
        ..Filter::default()
    };
    assert_eq!(
        names(&pool, &in_shows, page(1, 50)).await,
        (vec!["d.mkv".into()], 1)
    );

    let failed = Filter {
        probe_failed: Some(true),
        ..Filter::default()
    };
    assert_eq!(
        names(&pool, &failed, page(1, 50)).await,
        (vec!["c.mkv".into()], 1)
    );
    let probed_ok = Filter {
        probe_failed: Some(false),
        library_id: Some(movies),
        ..Filter::default()
    };
    assert_eq!(
        names(&pool, &probed_ok, page(1, 50)).await,
        (vec!["A.mkv".into(), "b.mkv".into()], 2)
    );

    // A search is filtered and paged the same way.
    let searched = Filter {
        text: Some("mkv".into()),
        library_id: Some(movies),
        probe_failed: Some(false),
    };
    let (found_names, total) = names(&pool, &searched, page(1, 1)).await;
    assert_eq!((found_names.len(), total), (1, 2));

    // Blank text is no search; text without words finds nothing.
    let blank = Filter {
        text: Some("  ".into()),
        ..Filter::default()
    };
    assert_eq!(names(&pool, &blank, page(1, 50)).await.1, 4);
    let wordless = Filter {
        text: Some("-".into()),
        ..Filter::default()
    };
    assert_eq!(names(&pool, &wordless, page(1, 50)).await, (vec![], 0));
}

#[tokio::test]
async fn test_a_summary_shows_the_main_tracks_with_labels() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_ac3_5_1_eng");
    save_probed(
        &pool,
        &found(movies, "/media/movies/Heat (1995).mkv", 7),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();
    save_failed(
        &pool,
        &found(movies, "/media/movies/Broken.mkv", 3),
        "boom",
        Timestamp::from_millis(2_000),
    )
    .await
    .unwrap();

    let listed = list(&pool, &Filter::default(), page(1, 50))
        .await
        .unwrap()
        .results;
    let (broken, heat) = (&listed[0], &listed[1]);

    assert_eq!(heat.display_name, "Heat (1995)");
    assert_eq!(heat.library_name, "Movies");
    assert_eq!(heat.size_bytes, 7);
    assert_eq!(heat.probed_at, Timestamp::from_millis(1_000));
    assert!(heat.duration_ms.is_some());
    assert_eq!(heat.probe_error, None);
    let video = heat.video.as_ref().unwrap();
    assert_eq!(
        (video.codec.as_str(), video.codec_label.as_str()),
        ("h264", "H.264")
    );
    assert_eq!(
        (video.resolution, video.resolution_label.as_str()),
        (Resolution::FullHd, "1080p")
    );
    assert_eq!(
        (video.hdr_format.as_str(), video.hdr_label.as_str()),
        ("sdr", "SDR")
    );
    // The default track, though the file has three more.
    let audio = heat.audio.as_ref().unwrap();
    assert_eq!(
        (audio.format.as_str(), audio.format_label.as_str()),
        ("ac3", "AC-3")
    );
    assert_eq!(
        (audio.layout.as_str(), audio.layout_label.as_str()),
        ("surround_51", "5.1")
    );
    assert_eq!(audio.language.as_deref(), Some("eng"));
    assert_eq!(audio.immersive, None);

    assert_eq!(broken.probe_error.as_deref(), Some("boom"));
    assert_eq!(
        (&broken.video, &broken.audio, broken.duration_ms),
        (&None, &None, None)
    );
}

#[tokio::test]
async fn test_dolby_vision_and_atmos_labels() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h265_dv_hdr10_plus_truehd_7_1_eng");
    let id = save_probed(
        &pool,
        &found(movies, "/media/movies/dv.mkv", 1),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();

    let file = find(&pool, id).await.unwrap().unwrap();

    let video = file.summary.video.as_ref().unwrap();
    assert_eq!(
        (video.codec_label.as_str(), video.resolution_label.as_str()),
        ("HEVC", "2160p")
    );
    assert_eq!(
        (video.hdr_format.as_str(), video.hdr_label.as_str()),
        ("dolby_vision", "Dolby Vision")
    );
    assert!(file.probe.as_ref().unwrap().video[0].dolby_vision.is_some());
    assert_eq!(file.summary.audio.as_ref().unwrap().format_label, "TrueHD");
    let atmos = &file.probe.as_ref().unwrap().audio[1];
    assert_eq!(
        (
            atmos.format_label.as_str(),
            atmos.immersive_label.as_deref()
        ),
        ("E-AC-3", Some("Dolby Atmos"))
    );
}

#[tokio::test]
async fn test_one_file_with_its_probe_and_findings() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_ac3_5_1_eng");
    let id = save_probed(
        &pool,
        &found(movies, "/media/movies/Heat.mkv", 7),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();
    let failed = save_failed(
        &pool,
        &found(movies, "/media/movies/Broken.mkv", 3),
        "boom",
        Timestamp::from_millis(2_000),
    )
    .await
    .unwrap();
    // In the reverse of the order the audits are listed.
    for audit in ["multiple-video-streams", "dv-profile-5"] {
        sqlx::query("INSERT INTO audit_findings (audit, media_file_id) VALUES (?, ?)")
            .bind(audit)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }

    let file = find(&pool, id).await.unwrap().unwrap();

    assert_eq!(file.summary.name, "Heat.mkv");
    assert_eq!(file.modified_at, Timestamp::from_millis(500));
    assert_eq!(
        (file.created_at, file.updated_at),
        (Timestamp::from_millis(1_000), Timestamp::from_millis(1_000))
    );
    let probe = file.probe.as_ref().unwrap();
    assert_eq!(
        (
            probe.ffprobe_version.as_str(),
            probe.parser_version,
            probe.took_ms
        ),
        ("9.0.2", PARSER_VERSION, 42)
    );
    assert_eq!(
        (probe.container.as_str(), probe.container_label.as_str()),
        ("mkv", "MKV")
    );
    assert_eq!(
        (probe.video.len(), probe.audio.len(), probe.subtitles.len()),
        (1, 4, 1)
    );
    assert_eq!(
        probe
            .audio
            .iter()
            .map(|track| track.index)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert!(probe.audio[0].disposition.default);
    assert_eq!(probe.audio[0].channel_layout.as_deref(), Some("5.1(side)"));
    assert_eq!(probe.subtitles[0].codec_label, "SRT");
    let slugs: Vec<&str> = file.findings.iter().map(|finding| finding.slug).collect();
    assert_eq!(slugs, ["dv-profile-5", "multiple-video-streams"]);

    let failed = find(&pool, failed).await.unwrap().unwrap();
    assert_eq!(failed.probe, None);
    assert!(failed.findings.is_empty());

    assert_eq!(find(&pool, MediaFileId::generate()).await.unwrap(), None);
}

#[tokio::test]
async fn test_the_ffprobe_report_is_kept_as_ffprobe_wrote_it() {
    let pool = db::open_in_memory().await.unwrap();
    let movies = library(&pool, "Movies").await;
    let output = fixture("h264_aac_mp4");
    let id = save_probed(
        &pool,
        &found(movies, "/media/movies/a.mkv", 1),
        &probed(&output, 1_000),
    )
    .await
    .unwrap();
    let failed = save_failed(
        &pool,
        &found(movies, "/media/movies/b.mkv", 1),
        "boom",
        Timestamp::from_millis(1_000),
    )
    .await
    .unwrap();

    assert_eq!(
        report(&pool, id).await.unwrap(),
        Report::Found(output.raw_json.clone())
    );
    assert_eq!(report(&pool, failed).await.unwrap(), Report::NotProbed);
    assert_eq!(
        report(&pool, MediaFileId::generate()).await.unwrap(),
        Report::NoFile
    );
}
