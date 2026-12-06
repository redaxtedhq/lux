//! The rules are tested on files saved the way a scan saves them: an
//! ffprobe-shaped report, through the real parser and `media::save_probed`, so
//! the derived columns they match on come from the code that writes them.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use sqlx::SqlitePool;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::db;
use crate::ids::LibraryScanId;
use crate::libraries::{self, LibraryFields};
use crate::media::{self, Fingerprint, FoundFile, Probed};
use crate::pagination::PageRequest;
use crate::probe::{self, ProbeOutput};

struct Library {
    pool: SqlitePool,
    id: LibraryId,
    path: String,
}

impl Library {
    async fn new(pool: &SqlitePool, name: &str) -> Self {
        let path = format!("/media/{}", name.to_lowercase());
        let fields = LibraryFields {
            name: name.into(),
            path: path.clone(),
            is_enabled: true,
        };
        let id = libraries::insert(pool, &fields, Timestamp::from_millis(0))
            .await
            .unwrap()
            .id;

        Self {
            pool: pool.clone(),
            id,
            path,
        }
    }

    /// Saves `name` with these streams, numbered in order, as probed at
    /// `at`. Saving a name again replaces its streams, like a re-probe.
    async fn save_at(&self, name: &str, streams: &[Value], at: Timestamp) -> MediaFileId {
        let streams: Vec<Value> = streams
            .iter()
            .enumerate()
            .map(|(index, stream)| with(stream, "index", json!(index)))
            .collect();
        let raw_json = json!({
            "format": { "format_name": "matroska,webm" },
            "streams": streams,
        })
        .to_string();
        let output = ProbeOutput {
            metadata: probe::parse(raw_json.as_bytes()).unwrap(),
            raw_json,
        };
        let path = format!("{}/{name}", self.path);
        let file = FoundFile {
            library_id: self.id,
            scan_id: LibraryScanId::generate(),
            path: &path,
            fingerprint: Fingerprint {
                size_bytes: 1,
                modified_at: Timestamp::from_millis(1),
            },
        };
        let probed = Probed {
            output: &output,
            ffprobe_version: "7.1.1",
            at,
            took: Duration::ZERO,
        };

        media::save_probed(&self.pool, &file, &probed)
            .await
            .unwrap()
    }

    async fn save(&self, name: &str, streams: &[Value]) -> MediaFileId {
        self.save_at(name, streams, Timestamp::from_millis(1)).await
    }
}

async fn database() -> SqlitePool {
    db::open_in_memory().await.unwrap()
}

/// Runs every audit, and returns each one's findings, sorted. Audits without
/// findings are left out.
async fn audit(pool: &SqlitePool) -> BTreeMap<String, Vec<MediaFileId>> {
    let id = AuditRunId::generate();
    create(pool, id, Timestamp::now()).await.unwrap();
    let evaluation = evaluate(pool, id, &CancellationToken::new()).await.unwrap();
    assert_eq!(evaluation, Evaluation::Completed);

    stored_findings(pool).await
}

async fn stored_findings(pool: &SqlitePool) -> BTreeMap<String, Vec<MediaFileId>> {
    let rows: Vec<(String, MediaFileId)> = sqlx::query_as(
        "SELECT audit, media_file_id FROM audit_findings ORDER BY audit, media_file_id",
    )
    .fetch_all(pool)
    .await
    .unwrap();

    let mut findings: BTreeMap<String, Vec<MediaFileId>> = BTreeMap::new();
    for (audit, file) in rows {
        findings.entry(audit).or_default().push(file);
    }

    findings
}

/// The files `slug` found, after a run.
async fn found_by(pool: &SqlitePool, slug: &str) -> Vec<MediaFileId> {
    audit(pool).await.remove(slug).unwrap_or_default()
}

fn with(value: &Value, key: &str, field: Value) -> Value {
    let mut value = value.clone();
    value[key] = field;
    value
}

/// An English audio track with `channels` and no named layout.
fn audio(codec: &str, profile: Option<&str>, channels: u8, default: bool) -> Value {
    json!({
        "codec_type": "audio",
        "codec_name": codec,
        "profile": profile,
        "channels": channels,
        "disposition": { "default": u8::from(default) },
        "tags": { "language": "eng" },
    })
}

/// A non-default E-AC-3 5.1 track at `bit_rate` (`None` for unknown).
fn eac3(bit_rate: Option<u64>) -> Value {
    let track = audio("eac3", None, 6, false);
    match bit_rate {
        Some(bps) => with(&track, "bit_rate", json!(bps.to_string())),
        None => track,
    }
}

fn truehd_7_1() -> Value {
    audio("truehd", None, 8, true)
}

fn video(width: u32, bit_rate: Option<u64>) -> Value {
    let track = json!({
        "codec_type": "video",
        "codec_name": "hevc",
        "width": width,
        "height": width * 9 / 16,
        "disposition": { "default": 1 },
    });
    match bit_rate {
        Some(bps) => with(&track, "bit_rate", json!(bps.to_string())),
        None => track,
    }
}

fn dolby_vision(profile: u8) -> Value {
    with(
        &video(3840, None),
        "side_data_list",
        json!([{
            "side_data_type": "DOVI configuration record",
            "dv_profile": profile, "dv_level": 6,
        }]),
    )
}

/// ffprobe leaves a missing tag out, rather than writing `null`.
fn subtitle(language: Option<&str>) -> Value {
    let tags = match language {
        Some(language) => json!({ "language": language }),
        None => json!({}),
    };

    json!({ "codec_type": "subtitle", "codec_name": "subrip", "tags": tags })
}

#[test]
fn test_rules_have_unique_slugs_and_are_listed_errors_first() {
    let mut slugs: Vec<&str> = RULES.iter().map(|rule| rule.slug).collect();
    slugs.sort_unstable();
    slugs.dedup();
    assert_eq!(slugs.len(), RULES.len());

    let rank = |severity: Severity| match severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    };
    assert!(
        RULES
            .windows(2)
            .all(|pair| rank(pair[0].severity) <= rank(pair[1].severity))
    );

    assert_eq!(
        rules::find("dv-profile-5").map(|rule| rule.slug),
        Some("dv-profile-5")
    );
    assert_eq!(rules::find("nope"), None);
}

/// The real reports in `tests/fixtures/ffprobe`, as a scan would save them.
#[tokio::test]
async fn test_what_the_fixtures_break() {
    let pool = database().await;
    let library = Library::new(&pool, "Movies").await;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ffprobe");

    let mut names = BTreeMap::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let raw_json = std::fs::read_to_string(&path).unwrap();
        let output = ProbeOutput {
            metadata: probe::parse(raw_json.as_bytes()).unwrap(),
            raw_json,
        };
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        let file_path = format!("{}/{name}.mkv", library.path);
        let file = FoundFile {
            library_id: library.id,
            scan_id: LibraryScanId::generate(),
            path: &file_path,
            fingerprint: Fingerprint {
                size_bytes: 1,
                modified_at: Timestamp::from_millis(1),
            },
        };
        let probed = Probed {
            output: &output,
            ffprobe_version: "7.1.1",
            at: Timestamp::from_millis(1),
            took: Duration::ZERO,
        };
        let id = media::save_probed(&pool, &file, &probed).await.unwrap();
        names.insert(id, name);
    }

    let found: BTreeMap<String, Vec<&str>> = audit(&pool)
        .await
        .into_iter()
        .map(|(audit, files)| {
            let mut files: Vec<&str> = files.iter().map(|id| names[id].as_str()).collect();
            files.sort_unstable();
            (audit, files)
        })
        .collect();

    assert_eq!(
        found,
        BTreeMap::from([
            ("low-1080p-bitrate".to_owned(), vec!["h264_aac_mp4"]),
            (
                "low-2160p-bitrate".to_owned(),
                vec!["h265_dv_hdr10_plus_truehd_7_1_eng"]
            ),
            (
                "multiple-default-audio-streams".to_owned(),
                vec!["h264_dtshdma_7_1_eng", "h265_dv_hdr10_dtshdma_5_1_kor"]
            ),
        ])
    );
}

#[tokio::test]
async fn test_lossless_7_1_main_audio_without_a_fallback_is_found() {
    let lossless = [
        ("truehd", None),
        ("mlp", None),
        ("dts", Some("DTS-HD MA")),
        ("dts", Some("DTS-HD MA + DTS:X")),
        ("dts", Some("DTS-HD MA + DTS:X IMAX")),
        ("flac", None),
        ("alac", None),
        ("ape", None),
        ("tta", None),
        ("tak", None),
        ("shorten", None),
        ("pcm_bluray", None),
        ("pcm_dvd", None),
        ("pcm_s24le", None),
        ("pcm_u8", None),
        ("pcm_f32le", None),
        ("pcm_s16le_planar", None),
    ];
    let lossy = [
        ("aac", None),
        ("ac3", None),
        ("eac3", None),
        ("eac3", Some("Dolby Digital Plus + Dolby Atmos")),
        ("opus", None),
        ("mp3", None),
        ("dts", Some("DTS")),
        ("dts", Some("DTS-ES")),
        ("dts", Some("DTS 96/24")),
        ("dts", Some("DTS-HD HRA")),
        ("dts", Some("DTS-HD HRA + DTS:X")),
        ("dts", None),
        ("pcm_alaw", None),
        ("pcm_mulaw", None),
        ("unknown", None),
    ];

    for (codec, profile) in lossless {
        let pool = database().await;
        let movies = Library::new(&pool, "Movies").await;
        let file = movies
            .save("a.mkv", &[audio(codec, profile, 8, true)])
            .await;
        assert_eq!(
            found_by(&pool, "audio-7-1-without-eac3").await,
            vec![file],
            "{codec} {profile:?}"
        );
    }

    for (codec, profile) in lossy {
        let pool = database().await;
        let movies = Library::new(&pool, "Movies").await;
        movies
            .save("a.mkv", &[audio(codec, profile, 8, true)])
            .await;
        assert_eq!(
            found_by(&pool, "audio-7-1-without-eac3").await,
            vec![],
            "{codec} {profile:?}"
        );
    }
}

#[tokio::test]
async fn test_a_7_1_fallback_must_be_e_ac_3_at_768_kbps_or_more() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;

    let mut expected = Vec::new();
    for (name, fallback) in [
        ("none.mkv", None),
        ("unknown.mkv", Some(eac3(None))),
        ("zero.mkv", Some(eac3(Some(0)))),
        ("640k.mkv", Some(eac3(Some(640_000)))),
        ("767999.mkv", Some(eac3(Some(767_999)))),
        (
            "ac3.mkv",
            Some(with(
                &audio("ac3", None, 6, false),
                "bit_rate",
                json!("1536000"),
            )),
        ),
        (
            "aac.mkv",
            Some(with(
                &audio("aac", None, 6, false),
                "bit_rate",
                json!("1536000"),
            )),
        ),
    ] {
        let streams: Vec<Value> = std::iter::once(truehd_7_1()).chain(fallback).collect();
        expected.push(movies.save(name, &streams).await);
    }
    for (name, streams) in [
        ("768k.mkv", vec![truehd_7_1(), eac3(Some(768_000))]),
        ("1536k.mkv", vec![truehd_7_1(), eac3(Some(1_536_000))]),
        (
            "default-fallback.mkv",
            vec![
                truehd_7_1(),
                with(&eac3(Some(768_000)), "disposition", json!({ "default": 1 })),
            ],
        ),
        (
            "one-of-two.mkv",
            vec![truehd_7_1(), eac3(Some(640_000)), eac3(Some(768_000))],
        ),
        ("eac3-only.mkv", vec![audio("eac3", None, 8, true)]),
    ] {
        movies.save(name, &streams).await;
    }
    // Another file's fallback doesn't count.
    let tv = Library::new(&pool, "TV").await;
    tv.save("b.mkv", &[truehd_7_1(), eac3(Some(768_000))]).await;

    expected.sort_unstable();
    assert_eq!(found_by(&pool, "audio-7-1-without-eac3").await, expected);
}

#[tokio::test]
async fn test_7_1_is_the_layout_not_the_channel_count() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    let layout = |name: &str| with(&truehd_7_1(), "channel_layout", json!(name));

    let mut expected = vec![
        movies.save("wide.mkv", &[layout("7.1(wide)")]).await,
        movies
            .save("wide-side.mkv", &[layout("7.1(wide-side)")])
            .await,
        movies.save("unnamed.mkv", &[truehd_7_1()]).await,
    ];
    movies.save("octagonal.mkv", &[layout("octagonal")]).await;
    movies
        .save("5.1.mkv", &[audio("truehd", None, 6, true)])
        .await;
    movies
        .save("stereo.mkv", &[audio("truehd", None, 2, true)])
        .await;

    expected.sort_unstable();
    assert_eq!(found_by(&pool, "audio-7-1-without-eac3").await, expected);
}

/// The default tracks, or the first if none is default.
#[tokio::test]
async fn test_only_the_main_audio_counts() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    let not_default = |track: Value| with(&track, "disposition", json!({ "default": 0 }));

    movies
        .save(
            "default-aac.mkv",
            &[audio("aac", None, 6, true), not_default(truehd_7_1())],
        )
        .await;
    movies
        .save(
            "first-aac.mkv",
            &[audio("aac", None, 6, false), not_default(truehd_7_1())],
        )
        .await;
    let first = movies
        .save(
            "first-truehd.mkv",
            &[not_default(truehd_7_1()), audio("aac", None, 6, false)],
        )
        .await;
    // Two default 7.1 tracks: one finding, not two.
    let both = movies
        .save(
            "both.mkv",
            &[truehd_7_1(), audio("dts", Some("DTS-HD MA"), 8, true)],
        )
        .await;

    let mut expected = vec![first, both];
    expected.sort_unstable();
    assert_eq!(found_by(&pool, "audio-7-1-without-eac3").await, expected);
}

#[tokio::test]
async fn test_dts_and_truehd_without_any_e_ac_3() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    let main = |codec: &str, profile: Option<&str>| audio(codec, profile, 6, true);

    let ma = movies
        .save("ma.mkv", &[main("dts", Some("DTS-HD MA"))])
        .await;
    let x = movies
        .save("x.mkv", &[main("dts", Some("DTS-HD MA + DTS:X"))])
        .await;
    // The old app looked for exactly "DTS-X", and never found DTS:X.
    let hra_x = movies
        .save("hra-x.mkv", &[main("dts", Some("DTS-HD HRA + DTS:X"))])
        .await;
    let truehd = movies.save("truehd.mkv", &[main("truehd", None)]).await;
    let atmos = movies
        .save(
            "atmos.mkv",
            &[main("truehd", Some("Dolby TrueHD + Dolby Atmos"))],
        )
        .await;

    // Any E-AC-3 at all is a fallback here, whatever its rate.
    movies
        .save("ma-eac3.mkv", &[main("dts", Some("DTS-HD MA")), eac3(None)])
        .await;
    movies
        .save(
            "x-eac3.mkv",
            &[main("dts", Some("DTS-HD MA + DTS:X")), eac3(Some(640_000))],
        )
        .await;
    movies
        .save("truehd-eac3.mkv", &[main("truehd", None), eac3(None)])
        .await;
    // Not the main audio.
    movies
        .save(
            "secondary.mkv",
            &[main("aac", None), audio("dts", Some("DTS-HD MA"), 6, false)],
        )
        .await;
    movies.save("core.mkv", &[main("dts", Some("DTS"))]).await;

    let found = audit(&pool).await;
    let sorted = |mut ids: Vec<MediaFileId>| {
        ids.sort_unstable();
        ids
    };
    assert_eq!(found["dts-hd-ma-without-eac3"], vec![ma]);
    assert_eq!(found["dts-x-without-eac3"], sorted(vec![x, hra_x]));
    assert_eq!(found["truehd-without-eac3"], sorted(vec![truehd, atmos]));
}

#[tokio::test]
async fn test_dolby_vision_profile_5_in_the_main_video() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;

    let five = movies.save("five.mkv", &[dolby_vision(5)]).await;
    movies.save("eight.mkv", &[dolby_vision(8)]).await;
    movies.save("hdr10.mkv", &[video(3840, None)]).await;
    movies
        .save("second.mkv", &[video(3840, None), dolby_vision(5)])
        .await;

    assert_eq!(found_by(&pool, "dv-profile-5").await, vec![five]);
}

/// A broken file can repeat a stream index; the first track is still one.
#[tokio::test]
async fn test_a_repeated_stream_index_still_means_one_first_track() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    let raw_json = json!({
        "format": { "format_name": "matroska,webm" },
        "streams": [
            with(&video(3840, None), "index", json!(0)),
            with(&dolby_vision(5), "index", json!(0)),
            with(&audio("aac", None, 2, false), "index", json!(1)),
            with(&with(&truehd_7_1(), "disposition", json!({ "default": 0 })), "index", json!(1)),
        ],
    })
    .to_string();
    let output = ProbeOutput {
        metadata: probe::parse(raw_json.as_bytes()).unwrap(),
        raw_json,
    };
    let path = format!("{}/a.mkv", movies.path);
    let file = FoundFile {
        library_id: movies.id,
        scan_id: LibraryScanId::generate(),
        path: &path,
        fingerprint: Fingerprint {
            size_bytes: 1,
            modified_at: Timestamp::from_millis(1),
        },
    };
    let probed = Probed {
        output: &output,
        ffprobe_version: "7.1.1",
        at: Timestamp::from_millis(1),
        took: Duration::ZERO,
    };
    media::save_probed(&pool, &file, &probed).await.unwrap();

    let found = audit(&pool).await;
    assert!(!found.contains_key("dv-profile-5"), "{found:?}");
    assert!(!found.contains_key("audio-7-1-without-eac3"), "{found:?}");
    assert!(!found.contains_key("truehd-without-eac3"), "{found:?}");
}

#[tokio::test]
async fn test_low_bitrate_video() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;

    let hd = movies.save("hd.mkv", &[video(1920, Some(5_000_000))]).await;
    let narrow_hd = movies
        .save("narrow.mkv", &[video(1800, Some(4_000_000))])
        .await;
    let wide_hd = movies
        .save("wide.mkv", &[video(2999, Some(1_000_000))])
        .await;
    movies
        .save("hd-ok.mkv", &[video(1920, Some(5_000_001))])
        .await;
    movies.save("hd-unknown.mkv", &[video(1920, None)]).await;
    movies
        .save("720p.mkv", &[video(1280, Some(1_000_000))])
        .await;
    movies
        .save("1799.mkv", &[video(1799, Some(1_000_000))])
        .await;

    let uhd = movies
        .save("uhd.mkv", &[video(3840, Some(15_000_000))])
        .await;
    movies
        .save("uhd-ok.mkv", &[video(3840, Some(15_000_001))])
        .await;
    movies.save("uhd-unknown.mkv", &[video(3840, None)]).await;
    // Only the main video counts.
    movies
        .save(
            "second.mkv",
            &[video(3840, Some(40_000_000)), video(1920, Some(1_000))],
        )
        .await;

    let found = audit(&pool).await;
    let mut expected_hd = vec![hd, narrow_hd, wide_hd];
    expected_hd.sort_unstable();
    assert_eq!(found["low-1080p-bitrate"], expected_hd);
    assert_eq!(found["low-2160p-bitrate"], vec![uhd]);
}

#[tokio::test]
async fn test_tracks_without_a_language() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    let untagged = |track: &Value| with(track, "tags", json!({}));
    let main = audio("aac", None, 2, true);

    let audio_none = movies.save("a.mkv", &[untagged(&main)]).await;
    let audio_und = movies
        .save(
            "b.mkv",
            &[with(&main, "tags", json!({ "language": "und" }))],
        )
        .await;
    let subtitle_none = movies.save("c.mkv", &[main.clone(), subtitle(None)]).await;
    let subtitle_und = movies
        .save("d.mkv", &[main.clone(), subtitle(Some("und"))])
        .await;
    movies
        .save("e.mkv", &[main.clone(), subtitle(Some("eng"))])
        .await;

    let found = audit(&pool).await;
    let sorted = |mut ids: Vec<MediaFileId>| {
        ids.sort_unstable();
        ids
    };
    assert_eq!(
        found["missing-audio-language"],
        sorted(vec![audio_none, audio_und])
    );
    assert_eq!(
        found["missing-subtitle-language"],
        sorted(vec![subtitle_none, subtitle_und])
    );
}

#[tokio::test]
async fn test_more_than_one_default_audio_or_video_track() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    let main = audio("aac", None, 2, true);

    let defaults = movies.save("a.mkv", &[main.clone(), main.clone()]).await;
    movies
        .save("b.mkv", &[main.clone(), audio("aac", None, 2, false)])
        .await;
    let videos = movies
        .save("c.mkv", &[video(1920, None), video(1920, None)])
        .await;
    let cover_art = with(
        &json!({ "codec_type": "video", "codec_name": "mjpeg" }),
        "disposition",
        json!({ "attached_pic": 1 }),
    );
    movies.save("d.mkv", &[video(1920, None), cover_art]).await;

    let found = audit(&pool).await;
    assert_eq!(found["multiple-default-audio-streams"], vec![defaults]);
    assert_eq!(found["multiple-video-streams"], vec![videos]);
}

#[tokio::test]
async fn test_a_run_replaces_the_findings_and_a_stopped_one_keeps_them() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    let file = movies.save("a.mkv", &[truehd_7_1()]).await;

    assert_eq!(found_by(&pool, "truehd-without-eac3").await, vec![file]);

    // Fixed, and probed again.
    movies
        .save("a.mkv", &[truehd_7_1(), eac3(Some(768_000))])
        .await;

    // A run that stops partway writes nothing, and stays running for the
    // caller to record.
    let id = AuditRunId::generate();
    create(&pool, id, Timestamp::now()).await.unwrap();
    let stop = CancellationToken::new();
    stop.cancel();
    assert_eq!(
        evaluate(&pool, id, &stop).await.unwrap(),
        Evaluation::Stopped
    );
    assert_eq!(
        stored_findings(&pool).await["truehd-without-eac3"],
        vec![file]
    );
    let run = find_run(&pool, id).await.unwrap().unwrap();
    assert_eq!(run.status, AuditRunStatus::Running);

    record_failure(&pool, id, "the server stopped", Timestamp::now())
        .await
        .unwrap();
    let run = find_run(&pool, id).await.unwrap().unwrap();
    assert_eq!(run.status, AuditRunStatus::Failed);
    assert_eq!(run.error.as_deref(), Some("the server stopped"));
    assert!(run.finished_at.is_some());

    assert_eq!(audit(&pool).await, BTreeMap::new());
}

#[tokio::test]
async fn test_removed_files_take_their_findings_with_them() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    movies.save("a.mkv", &[truehd_7_1()]).await;
    assert!(!audit(&pool).await.is_empty());

    libraries::delete(&pool, movies.id).await.unwrap();

    assert_eq!(stored_findings(&pool).await, BTreeMap::new());
}

#[tokio::test]
async fn test_the_overview_counts_findings_once_a_run_has_completed() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    movies.save("a.mkv", &[truehd_7_1()]).await;

    let before = overview(&pool).await.unwrap();
    assert_eq!(before.last_run, None);
    assert!(!before.is_outdated);
    assert_eq!(before.audits.len(), RULES.len());
    assert!(
        before
            .audits
            .iter()
            .all(|audit| audit.finding_count.is_none())
    );
    let rule = rules::find("truehd-without-eac3").unwrap();
    assert_eq!(summary(&pool, rule).await.unwrap().finding_count, None);

    audit(&pool).await;

    let after = overview(&pool).await.unwrap();
    let last_run = after.last_run.clone().unwrap();
    assert_eq!(last_run.status, AuditRunStatus::Completed);
    assert!(!after.is_outdated);
    let count = |slug: &str| {
        after
            .audits
            .iter()
            .find(|audit| audit.slug == slug)
            .unwrap()
            .finding_count
    };
    assert_eq!(count("truehd-without-eac3"), Some(1));
    assert_eq!(count("dv-profile-5"), Some(0));
    assert_eq!(summary(&pool, rule).await.unwrap().finding_count, Some(1));
    // The run records how many findings it made, across every audit.
    let total: u64 = after
        .audits
        .iter()
        .filter_map(|audit| audit.finding_count)
        .sum();
    assert!(total > 0);
    assert_eq!(last_run.finding_count.map(u64::from), Some(total));

    // A failed run after it doesn't change which run the findings are from.
    let failed = AuditRunId::generate();
    create(&pool, failed, Timestamp::now()).await.unwrap();
    record_failure(&pool, failed, "it broke", Timestamp::now())
        .await
        .unwrap();
    assert_eq!(
        find_run(&pool, failed)
            .await
            .unwrap()
            .unwrap()
            .finding_count,
        None
    );
    assert_eq!(
        overview(&pool).await.unwrap().last_run,
        Some(last_run.clone())
    );

    // A file probed since the run makes its findings out of date.
    let later = Timestamp::from_millis(last_run.started_at.as_millis() + 1000);
    movies
        .save_at("b.mkv", &[audio("aac", None, 2, true)], later)
        .await;
    assert!(overview(&pool).await.unwrap().is_outdated);
}

#[tokio::test]
async fn test_findings_come_in_pages_by_file_name() {
    let pool = database().await;
    let movies = Library::new(&pool, "Movies").await;
    let tv = Library::new(&pool, "TV").await;
    for name in ["b.mkv", "C.mkv", "a.mkv"] {
        movies.save(name, &[truehd_7_1()]).await;
    }
    tv.save("a.mkv", &[truehd_7_1()]).await;
    audit(&pool).await;
    let rule = rules::find("truehd-without-eac3").unwrap();

    let first = findings(
        &pool,
        rule,
        PageRequest {
            page: 1,
            page_size: 3,
        },
    )
    .await
    .unwrap();
    assert_eq!(first.total, 4);
    assert_eq!((first.page, first.page_size), (1, 3));
    let shown: Vec<(&str, &str, &str)> = first
        .results
        .iter()
        .map(|finding| {
            (
                finding.file_name.as_str(),
                finding.path.as_str(),
                finding.library_name.as_str(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        vec![
            ("a.mkv", "/media/movies/a.mkv", "Movies"),
            ("a.mkv", "/media/tv/a.mkv", "TV"),
            ("b.mkv", "/media/movies/b.mkv", "Movies"),
        ]
    );
    assert_eq!(first.results[1].library_id, tv.id);

    let second = findings(
        &pool,
        rule,
        PageRequest {
            page: 2,
            page_size: 3,
        },
    )
    .await
    .unwrap();
    assert_eq!(second.results.len(), 1);
    assert_eq!(second.results[0].file_name, "C.mkv");

    let past = findings(
        &pool,
        rule,
        PageRequest {
            page: 3,
            page_size: 3,
        },
    )
    .await
    .unwrap();
    assert!(past.results.is_empty());
    assert_eq!(past.total, 4);
}

#[tokio::test]
async fn test_runs_left_running_are_marked_failed() {
    let pool = database().await;
    let left = AuditRunId::generate();
    create(&pool, left, Timestamp::from_millis(10))
        .await
        .unwrap();
    let done = AuditRunId::generate();
    create(&pool, done, Timestamp::from_millis(20))
        .await
        .unwrap();
    evaluate(&pool, done, &CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(
        mark_interrupted(&pool, Timestamp::from_millis(30))
            .await
            .unwrap(),
        1
    );

    let left = find_run(&pool, left).await.unwrap().unwrap();
    assert_eq!(left.status, AuditRunStatus::Failed);
    assert_eq!(left.finished_at, Some(Timestamp::from_millis(30)));
    assert_eq!(
        find_run(&pool, done).await.unwrap().unwrap().status,
        AuditRunStatus::Completed
    );
}
