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

fn found(library_id: LibraryId, path: &str, size_bytes: i64) -> FoundFile<'_> {
    FoundFile {
        library_id,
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

    // All probed at 1000, by an earlier scan.
    let mut ids = Vec::new();
    for (library_id, path) in [
        (movies, "/media/movies/kept.mkv"),
        (movies, "/media/movies/gone.mkv"),
        (shows, "/media/shows/untouched.mkv"),
    ] {
        let id = save_probed(&pool, &found(library_id, path, 1), &probed(&output, 1_000))
            .await
            .unwrap();
        ids.push(id);
    }

    // A scan of Movies starts at 2000 and finds only `kept.mkv`, unchanged.
    let scan_started = Timestamp::from_millis(2_000);
    assert_eq!(
        mark_seen(&pool, &[ids[0]], Timestamp::from_millis(2_500))
            .await
            .unwrap(),
        1
    );
    assert_eq!(mark_seen(&pool, &[], scan_started).await.unwrap(), 0);

    let swept = sweep_unseen(&pool, movies, scan_started).await.unwrap();

    assert_eq!(swept, 1);
    let movies_left: Vec<String> = known_files(&pool, movies)
        .await
        .unwrap()
        .into_iter()
        .map(|file| file.path)
        .collect();
    assert_eq!(movies_left, ["/media/movies/kept.mkv"]);
    assert_eq!(known_files(&pool, shows).await.unwrap().len(), 1);
    // The deleted file's probe and streams went with it.
    assert_eq!(count(&pool, "probes", ids[1]).await, 0);
    assert_eq!(count(&pool, "audio_streams", ids[1]).await, 0);
    assert_search_index_matches(&pool).await;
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

#[tokio::test]
async fn test_a_path_claimed_by_another_library_moves_to_it() {
    let pool = db::open_in_memory().await.unwrap();
    let old = library(&pool, "Old").await;
    let new = library(&pool, "New").await;
    let output = fixture("h264_aac_mp4");
    let path = "/media/shared/movie.mkv";

    let id = save_probed(&pool, &found(old, path, 1), &probed(&output, 1_000))
        .await
        .unwrap();
    let again = save_probed(&pool, &found(new, path, 1), &probed(&output, 2_000))
        .await
        .unwrap();

    assert_eq!(again, id);
    assert!(known_files(&pool, old).await.unwrap().is_empty());
    assert_eq!(known_files(&pool, new).await.unwrap().len(), 1);
    assert_search_index_matches(&pool).await;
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

    let paths = |hits: Vec<SearchHit>| hits.into_iter().map(|hit| hit.path).collect::<Vec<_>>();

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
    assert_eq!(search(&pool, "mkv", 2).await.unwrap().len(), 2);

    let hit = &search(&pool, "heat", 10).await.unwrap()[0];
    assert_eq!(hit.name, "Heat.mkv");
    assert_eq!(hit.library_id, movies);
}
