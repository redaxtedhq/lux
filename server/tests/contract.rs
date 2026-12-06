//! Contract fixtures: the JSON the API sends and accepts, rendered with fixed
//! data from the same types and code its handlers use.
//!
//! They're written twice: to `contract/*.json`, for people to read, and as
//! string constants in `web/tests/ContractFixtures.elm`, where the web app's
//! tests check that its hand-written decoders accept them and its encoders
//! produce them. A change to the API's shape changes these files, so it shows
//! up in review.
//!
//! This test fails when the files are out of date. `just contract-update`
//! rewrites them; then update the Elm decoders to match.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use axum::response::IntoResponse;
use http_body_util::BodyExt;
use lux::audits::{Audit, AuditRun, AuditRunStatus, Finding, Overview, RULES};
use lux::dashboard::{
    AudioBreakdown, AuditsSummary, Count, Dashboard, FilesBySeverity, LastScan, LibraryStats,
    Totals, VideoBreakdown,
};
use lux::events::Event;
use lux::history::HistoryEntry;
use lux::http::events::{Message, Resync};
use lux::http::{ApiError, Health};
use lux::libraries::{Library, LibraryFields};
use lux::media::{
    AudioSummary, AudioTrack, FileFinding, MediaFile, MediaFileSummary, Probe, Resolution,
    SubtitleTrack, VideoSummary, VideoTrack,
};
use lux::pagination::Page;
use lux::preferences::{DateFormat, NumberFormat, Preferences, TimeFormat};
use lux::probe::{Disposition, DolbyVision};
use lux::scans::{FileCounts, LibraryScan, LibraryScanStatus, Scan, ScanStatus, StartScan};
use lux::timestamp::Timestamp;
use lux::validation::FieldErrors;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

const UPDATE_VAR: &str = "LUX_UPDATE_CONTRACT";

struct Fixture {
    /// kebab-case: the file is `contract/<name>.json`, and the Elm constant is
    /// the camelCase of it.
    name: &'static str,
    json: Value,
}

async fn fixtures() -> Vec<Fixture> {
    let mut fields = FieldErrors::new();
    fields.add("name", "Another library is already named “Movies”.");
    fields.add(
        "path",
        "No directory exists at this path. Is the share mounted?",
    );

    vec![
        response(
            "health",
            &Health {
                version: "2026.12.06-1".into(),
                commit: "8e17fbf".into(),
                ffprobe_version: "7.1.1".into(),
            },
        ),
        response(
            "libraries",
            &vec![
                Library {
                    id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"),
                    name: "Movies".into(),
                    path: "/media/movies".into(),
                    is_enabled: true,
                    last_scanned_at: Some(Timestamp::from_millis(1_765_012_345_678)),
                    created_at: Timestamp::from_millis(1_764_000_000_000),
                    updated_at: Timestamp::from_millis(1_764_500_000_000),
                },
                Library {
                    id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a52"),
                    name: "TV shows".into(),
                    path: "/media/tv".into(),
                    is_enabled: false,
                    last_scanned_at: None,
                    created_at: Timestamp::from_millis(1_764_000_000_000),
                    updated_at: Timestamp::from_millis(1_764_000_000_000),
                },
            ],
        ),
        request(
            "library-fields",
            &LibraryFields {
                name: "Movies".into(),
                path: "/media/movies".into(),
                is_enabled: true,
            },
        ),
        response("scan-running", &running_scan()),
        response("scan-finished", &finished_scan()),
        response("no-active-scan", &None::<Scan>),
        request("start-scan-all", &StartScan { library_id: None }),
        request(
            "start-scan-library",
            &StartScan {
                library_id: Some(id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51")),
            },
        ),
        response("audits", &audits()),
        response(
            "audits-never-run",
            &Overview {
                last_run: None,
                is_outdated: false,
                audits: RULES.iter().map(|rule| audit(rule.slug, None)).collect(),
            },
        ),
        response("audit", &audit("truehd-without-eac3", Some(2))),
        response("audit-findings", &findings()),
        response("audit-run-running", &running_audit_run()),
        response("audit-run-failed", &failed_audit_run()),
        response("no-active-audit-run", &None::<AuditRun>),
        event(
            "event-scan-started",
            Event::ScanStarted {
                scan_id: running_scan().id,
            },
        ),
        event(
            "event-library-scan-started",
            Event::LibraryScanStarted {
                scan_id: running_scan().id,
                library_scan_id: running_scan().libraries[1].id,
                library_id: running_scan().libraries[1].library_id,
            },
        ),
        event(
            "event-scan-progress",
            Event::ScanProgress {
                scan: Box::new(running_scan()),
            },
        ),
        event(
            "event-library-scan-finished",
            Event::LibraryScanFinished {
                scan_id: finished_scan().id,
                library_scan_id: finished_scan().libraries[0].id,
                library_id: finished_scan().libraries[0].library_id,
                status: LibraryScanStatus::Failed,
            },
        ),
        event(
            "event-scan-finished",
            Event::ScanFinished {
                scan_id: finished_scan().id,
                status: ScanStatus::Completed,
            },
        ),
        event(
            "event-audit-run-started",
            Event::AuditRunStarted {
                audit_run_id: running_audit_run().id,
            },
        ),
        event(
            "event-audit-run-finished",
            Event::AuditRunFinished {
                audit_run_id: failed_audit_run().id,
                status: AuditRunStatus::Failed,
            },
        ),
        response("event-resync", &Message::Resync(Resync {})),
        request(
            "preferences",
            &Preferences {
                date_format: DateFormat::MonthDayYear,
                time_format: TimeFormat::TwentyFourHour,
                number_format: NumberFormat::CommaPeriod,
                time_zone: None,
            },
        ),
        request(
            "preferences-chosen",
            &Preferences {
                date_format: DateFormat::DayMonthYear,
                time_format: TimeFormat::TwelveHour,
                number_format: NumberFormat::SpaceComma,
                time_zone: Some("Europe/Berlin".into()),
            },
        ),
        response(
            "media-files",
            &Page {
                results: vec![dune_summary(), broken_summary()],
                total: 1342,
                page: 1,
                page_size: 50,
            },
        ),
        response("media-file", &dune()),
        response("dashboard", &dashboard()),
        response(
            "media-file-not-probed",
            &MediaFile {
                summary: broken_summary(),
                modified_at: Timestamp::from_millis(1_764_900_000_000),
                created_at: Timestamp::from_millis(1_765_012_345_000),
                updated_at: Timestamp::from_millis(1_765_012_345_000),
                probe: None,
                findings: vec![],
            },
        ),
        response(
            "history",
            &Page {
                results: vec![
                    HistoryEntry::AuditRun(failed_audit_run()),
                    HistoryEntry::Scan(finished_scan()),
                    HistoryEntry::Scan(running_scan()),
                ],
                total: 3,
                page: 1,
                page_size: 50,
            },
        ),
        error("error-library-not-found", ApiError::LibraryNotFound).await,
        error("error-scan-running", ApiError::ScanRunning).await,
        error("error-audit-running", ApiError::AuditRunning).await,
        error("error-audit-not-found", ApiError::AuditNotFound).await,
        error("error-media-file-not-found", ApiError::MediaFileNotFound).await,
        error("error-probe-not-found", ApiError::ProbeNotFound).await,
        error("error-backup-running", ApiError::BackupRunning).await,
        error(
            "error-validation-failed",
            ApiError::ValidationFailed(fields),
        )
        .await,
    ]
}

/// A scan of every enabled library, partway through: one library done, one
/// being probed, one waiting.
fn running_scan() -> Scan {
    Scan {
        id: id("01938f2b-0000-7000-8000-000000000001"),
        library_id: None,
        status: ScanStatus::Running,
        is_cancelling: false,
        error: None,
        started_at: Timestamp::from_millis(1_765_012_300_000),
        finished_at: None,
        libraries: vec![
            LibraryScan {
                id: id("01938f2b-0000-7000-8000-000000000011"),
                library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a50"),
                library_name: "Anime".into(),
                status: LibraryScanStatus::Completed,
                error: None,
                started_at: Some(Timestamp::from_millis(1_765_012_300_010)),
                finished_at: Some(Timestamp::from_millis(1_765_012_345_678)),
                files: FileCounts {
                    found: 1204,
                    unchanged: 1190,
                    to_probe: Some(14),
                    probed: 13,
                    failed: 1,
                    removed: 2,
                },
            },
            LibraryScan {
                id: id("01938f2b-0000-7000-8000-000000000012"),
                library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"),
                library_name: "Movies".into(),
                status: LibraryScanStatus::Running,
                error: None,
                started_at: Some(Timestamp::from_millis(1_765_012_345_700)),
                finished_at: None,
                files: FileCounts {
                    found: 812,
                    unchanged: 790,
                    to_probe: Some(22),
                    probed: 5,
                    failed: 0,
                    removed: 0,
                },
            },
            LibraryScan {
                id: id("01938f2b-0000-7000-8000-000000000013"),
                library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a52"),
                library_name: "TV shows".into(),
                status: LibraryScanStatus::Pending,
                error: None,
                started_at: None,
                finished_at: None,
                files: FileCounts::default(),
            },
        ],
    }
}

/// A scan of one library, whose share wasn't mounted.
fn finished_scan() -> Scan {
    Scan {
        id: id("01938f2b-0000-7000-8000-000000000002"),
        library_id: Some(id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a52")),
        status: ScanStatus::Completed,
        is_cancelling: false,
        error: None,
        started_at: Timestamp::from_millis(1_765_012_400_000),
        finished_at: Some(Timestamp::from_millis(1_765_012_400_500)),
        libraries: vec![LibraryScan {
            id: id("01938f2b-0000-7000-8000-000000000021"),
            library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a52"),
            library_name: "TV shows".into(),
            status: LibraryScanStatus::Failed,
            error: Some(
                "its directory has no media files, but 3 are stored from earlier scans. \
                 Is the share mounted? Nothing was removed"
                    .into(),
            ),
            started_at: Some(Timestamp::from_millis(1_765_012_400_001)),
            finished_at: Some(Timestamp::from_millis(1_765_012_400_499)),
            files: FileCounts {
                to_probe: Some(0),
                ..FileCounts::default()
            },
        }],
    }
}

/// Every audit, after a run that found some files, with files probed since.
fn audits() -> Overview {
    Overview {
        last_run: Some(AuditRun {
            id: id("01938f2c-0000-7000-8000-000000000001"),
            status: AuditRunStatus::Completed,
            error: None,
            started_at: Timestamp::from_millis(1_765_012_500_000),
            finished_at: Some(Timestamp::from_millis(1_765_012_501_234)),
            // The audits' counts below, added up.
            finding_count: Some(28),
        }),
        is_outdated: true,
        audits: RULES
            .iter()
            .zip([0, 0, 1, 2, 0, 14, 3, 0, 5, 2, 1])
            .map(|(rule, count)| audit(rule.slug, Some(count)))
            .collect(),
    }
}

/// The audit with this slug, as the server describes it.
fn audit(slug: &str, finding_count: Option<u64>) -> Audit {
    let rule = RULES
        .iter()
        .find(|rule| rule.slug == slug)
        .expect("a known audit");

    Audit {
        slug: rule.slug,
        name: rule.name,
        description: rule.description,
        severity: rule.severity,
        finding_count,
    }
}

fn findings() -> Page<Finding> {
    Page {
        results: vec![
            Finding {
                media_file_id: id("01938f2d-0000-7000-8000-000000000001"),
                file_name: "Blade Runner 2049 (2017).mkv".into(),
                path: "/media/movies/Blade Runner 2049 (2017)/Blade Runner 2049 (2017).mkv".into(),
                library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"),
                library_name: "Movies".into(),
            },
            Finding {
                media_file_id: id("01938f2d-0000-7000-8000-000000000002"),
                file_name: "Dune (2021).mkv".into(),
                path: "/media/movies/Dune (2021)/Dune (2021).mkv".into(),
                library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"),
                library_name: "Movies".into(),
            },
        ],
        total: 2,
        page: 1,
        page_size: 50,
    }
}

fn running_audit_run() -> AuditRun {
    AuditRun {
        id: id("01938f2c-0000-7000-8000-000000000002"),
        status: AuditRunStatus::Running,
        error: None,
        started_at: Timestamp::from_millis(1_765_012_600_000),
        finished_at: None,
        finding_count: None,
    }
}

fn failed_audit_run() -> AuditRun {
    AuditRun {
        id: id("01938f2c-0000-7000-8000-000000000003"),
        status: AuditRunStatus::Failed,
        error: Some("the database failed; the server's log has the details".into()),
        started_at: Timestamp::from_millis(1_765_012_700_000),
        finished_at: Some(Timestamp::from_millis(1_765_012_700_042)),
        finding_count: None,
    }
}

fn dashboard() -> Dashboard {
    let count = |key: &str, label: &str, files: u64| Count {
        key: key.into(),
        label: label.into(),
        files,
    };
    let movies = Totals {
        files: 812,
        size_bytes: 14_302_000_000_000,
        duration_ms: 5_437_000_000,
        probe_failures: 1,
    };
    let tv = Totals {
        files: 530,
        size_bytes: 1_250_000_000_000,
        duration_ms: 1_470_000_000,
        probe_failures: 0,
    };

    Dashboard {
        totals: Totals {
            files: movies.files + tv.files,
            size_bytes: movies.size_bytes + tv.size_bytes,
            duration_ms: movies.duration_ms + tv.duration_ms,
            probe_failures: movies.probe_failures + tv.probe_failures,
        },
        libraries: vec![
            LibraryStats {
                library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"),
                name: "Movies".into(),
                is_enabled: true,
                totals: movies,
                last_scan: Some(LastScan {
                    scan_id: running_scan().id,
                    status: LibraryScanStatus::Completed,
                    error: None,
                    finished_at: Timestamp::from_millis(1_765_012_345_678),
                }),
            },
            LibraryStats {
                library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a52"),
                name: "TV shows".into(),
                is_enabled: false,
                totals: tv,
                last_scan: Some(LastScan {
                    scan_id: finished_scan().id,
                    status: LibraryScanStatus::Failed,
                    error: finished_scan().libraries[0].error.clone(),
                    finished_at: Timestamp::from_millis(1_765_012_400_499),
                }),
            },
        ],
        video: VideoBreakdown {
            resolutions: vec![
                count("1080p", "1080p", 901),
                count("2160p", "2160p", 402),
                count("sd", "SD", 38),
            ],
            hdr_formats: vec![
                count("sdr", "SDR", 940),
                count("dolby_vision", "Dolby Vision", 251),
                count("hdr10", "HDR10", 150),
            ],
            codecs: vec![count("h264", "H.264", 760), count("hevc", "HEVC", 581)],
        },
        audio: AudioBreakdown {
            formats: vec![
                count("eac3", "E-AC-3", 610),
                count("true_hd", "TrueHD", 288),
                count("dts_hd_ma", "DTS-HD MA", 240),
                count("aac", "AAC", 203),
            ],
            immersive: vec![
                count("dolby_atmos", "Dolby Atmos", 301),
                count("dts_x", "DTS:X", 12),
            ],
            layouts: vec![
                count("surround_51", "5.1", 870),
                count("surround_71", "7.1", 300),
                count("stereo", "Stereo", 170),
                count("other", "Other", 1),
            ],
        },
        audits: AuditsSummary {
            last_run: audits().last_run,
            is_outdated: true,
            files: Some(FilesBySeverity {
                error: 3,
                warning: 17,
                info: 6,
            }),
        },
        recently_probed: vec![dune_summary(), broken_summary()],
    }
}

const DUNE_PATH: &str = "/media/movies/Dune (2021)/Dune (2021).mkv";

/// A 4K Dolby Vision film with TrueHD Atmos and an E-AC-3 fallback.
fn dune_summary() -> MediaFileSummary {
    MediaFileSummary {
        id: id("01938f2d-0000-7000-8000-000000000002"),
        library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"),
        library_name: "Movies".into(),
        name: "Dune (2021).mkv".into(),
        display_name: "Dune (2021)".into(),
        path: DUNE_PATH.into(),
        size_bytes: 61_234_567_890,
        duration_ms: Some(9_351_040),
        probed_at: Timestamp::from_millis(1_765_012_340_000),
        probe_error: None,
        video: Some(VideoSummary {
            codec: "hevc".into(),
            codec_label: "HEVC".into(),
            width: 3840,
            height: 1606,
            resolution: Resolution::Uhd,
            resolution_label: "2160p".into(),
            hdr_format: "dolby_vision".into(),
            hdr_label: "Dolby Vision".into(),
        }),
        audio: Some(AudioSummary {
            format: "true_hd".into(),
            format_label: "TrueHD".into(),
            immersive: Some("dolby_atmos".into()),
            immersive_label: Some("Dolby Atmos".into()),
            layout: "surround_71".into(),
            layout_label: "7.1".into(),
            language: Some("eng".into()),
        }),
    }
}

/// A file ffprobe couldn't read.
fn broken_summary() -> MediaFileSummary {
    MediaFileSummary {
        id: id("01938f2d-0000-7000-8000-000000000003"),
        library_id: id("01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"),
        library_name: "Movies".into(),
        name: "Half downloaded.mkv".into(),
        display_name: "Half downloaded".into(),
        path: "/media/movies/Half downloaded.mkv".into(),
        size_bytes: 1_048_576,
        duration_ms: None,
        probed_at: Timestamp::from_millis(1_765_012_345_000),
        probe_error: Some(
            "ffprobe couldn't read it: Invalid data found when processing input".into(),
        ),
        video: None,
        audio: None,
    }
}

fn dune() -> MediaFile {
    let default = Disposition {
        default: true,
        ..Disposition::default()
    };

    MediaFile {
        summary: dune_summary(),
        modified_at: Timestamp::from_millis(1_700_000_000_000),
        created_at: Timestamp::from_millis(1_764_000_000_000),
        updated_at: Timestamp::from_millis(1_765_012_340_000),
        probe: Some(Probe {
            ffprobe_version: "7.1.1".into(),
            parser_version: 1,
            took_ms: 184,
            container: "mkv".into(),
            container_label: "MKV".into(),
            duration_ms: Some(9_351_040),
            bit_rate_bps: Some(52_386_000),
            video: vec![VideoTrack {
                index: 0,
                codec: "hevc".into(),
                codec_label: "HEVC".into(),
                profile: Some("Main 10".into()),
                width: 3840,
                height: 1606,
                resolution: Resolution::Uhd,
                resolution_label: "2160p".into(),
                bit_depth: Some(10),
                frame_rate: Some(23.976),
                bit_rate_bps: None,
                pixel_format: Some("yuv420p10le".into()),
                color_primaries: Some("bt2020".into()),
                color_space: Some("bt2020nc".into()),
                color_transfer: Some("smpte2084".into()),
                hdr_format: "dolby_vision".into(),
                hdr_label: "Dolby Vision".into(),
                dolby_vision: Some(DolbyVision {
                    profile: 8,
                    level: 6,
                    compatibility_id: Some(1),
                    has_rpu: Some(true),
                    has_enhancement_layer: Some(false),
                    has_base_layer: Some(true),
                }),
                language: None,
                title: None,
                disposition: default,
            }],
            audio: vec![
                AudioTrack {
                    index: 1,
                    codec: "truehd".into(),
                    profile: None,
                    format: "true_hd".into(),
                    format_label: "TrueHD".into(),
                    immersive: Some("dolby_atmos".into()),
                    immersive_label: Some("Dolby Atmos".into()),
                    is_lossless: true,
                    channels: Some(8),
                    channel_layout: Some("7.1".into()),
                    layout: "surround_71".into(),
                    layout_label: "7.1".into(),
                    sample_rate_hz: Some(48_000),
                    bit_rate_bps: None,
                    language: Some("eng".into()),
                    title: Some("TrueHD Atmos 7.1".into()),
                    disposition: default,
                },
                AudioTrack {
                    index: 2,
                    codec: "eac3".into(),
                    profile: Some("Dolby Digital Plus + Dolby Atmos".into()),
                    format: "eac3".into(),
                    format_label: "E-AC-3".into(),
                    immersive: Some("dolby_atmos".into()),
                    immersive_label: Some("Dolby Atmos".into()),
                    is_lossless: false,
                    channels: Some(6),
                    channel_layout: Some("5.1(side)".into()),
                    layout: "surround_51".into(),
                    layout_label: "5.1".into(),
                    sample_rate_hz: Some(48_000),
                    bit_rate_bps: Some(768_000),
                    language: Some("eng".into()),
                    title: None,
                    disposition: Disposition::default(),
                },
            ],
            subtitles: vec![SubtitleTrack {
                index: 3,
                codec: "hdmv_pgs_subtitle".into(),
                codec_label: "PGS".into(),
                language: Some("eng".into()),
                title: Some("SDH".into()),
                disposition: Disposition {
                    hearing_impaired: true,
                    ..Disposition::default()
                },
            }],
        }),
        findings: ["low-2160p-bitrate"]
            .iter()
            .map(|slug| {
                let rule = RULES
                    .iter()
                    .find(|rule| rule.slug == *slug)
                    .expect("a known audit");
                FileFinding {
                    slug: rule.slug,
                    name: rule.name,
                    severity: rule.severity,
                }
            })
            .collect(),
    }
}

/// Any typed id.
fn id<T: std::str::FromStr<Err = uuid::Error>>(text: &str) -> T {
    text.parse().expect("fixture ids are valid")
}

fn response(name: &'static str, value: &impl Serialize) -> Fixture {
    Fixture {
        name,
        json: serde_json::to_value(value).expect("serializes"),
    }
}

/// One message on `GET /api/events`: its `data`, as the stream sends it.
fn event(name: &'static str, event: Event) -> Fixture {
    response(name, &Message::Event(event))
}

/// A request body the web app sends. Rendering it from the type the handler
/// deserializes, then reading it back, proves the server accepts it.
fn request<T>(name: &'static str, value: &T) -> Fixture
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_value(value).expect("serializes");
    let read_back: T = serde_json::from_value(json.clone()).expect("the server accepts it");
    assert_eq!(&read_back, value, "{name} doesn't survive a round trip");

    Fixture { name, json }
}

async fn error(name: &'static str, error: ApiError) -> Fixture {
    let body = error.into_response().into_body();
    let bytes = body.collect().await.expect("in memory").to_bytes();

    Fixture {
        name,
        json: serde_json::from_slice(&bytes).expect("error bodies are JSON"),
    }
}

#[tokio::test]
async fn test_contract_fixtures_are_up_to_date() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let contract_dir = root.join("contract");
    let elm_module = root.join("web/tests/ContractFixtures.elm");
    let fixtures = fixtures().await;

    let mut expected: BTreeMap<PathBuf, String> = fixtures
        .iter()
        .map(|fixture| {
            (
                contract_dir.join(format!("{}.json", fixture.name)),
                pretty(&fixture.json),
            )
        })
        .collect();
    expected.insert(elm_module, elm(&fixtures));

    // Fixtures that are no longer produced would otherwise linger.
    let stale: Vec<PathBuf> = std::fs::read_dir(&contract_dir)
        .map(|entries| {
            entries
                .map(|entry| entry.expect("readable").path())
                .filter(|path| !expected.contains_key(path))
                .collect()
        })
        .unwrap_or_default();

    if std::env::var_os(UPDATE_VAR).is_some_and(|value| !value.is_empty()) {
        std::fs::create_dir_all(&contract_dir).expect("contract/ is writable");
        for (path, contents) in &expected {
            std::fs::write(path, contents).expect("writable");
        }
        for path in &stale {
            std::fs::remove_file(path).expect("removable");
        }
        return;
    }

    let mut problems: Vec<String> = expected
        .iter()
        .filter(|(path, contents)| std::fs::read_to_string(path).ok().as_ref() != Some(*contents))
        .map(|(path, _)| format!("out of date: {}", display(&root, path)))
        .collect();
    problems.extend(
        stale
            .iter()
            .map(|path| format!("no longer produced: {}", display(&root, path))),
    );

    assert!(
        problems.is_empty(),
        "{}\n\nRun `just contract-update`, review the diff, and update the Elm decoders to match.",
        problems.join("\n")
    );
}

fn pretty(json: &Value) -> String {
    let mut text = serde_json::to_string_pretty(json).expect("serializes");
    text.push('\n');
    text
}

fn display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// An Elm module with each fixture as a `String` constant, laid out the way
/// `elm-format` would.
fn elm(fixtures: &[Fixture]) -> String {
    let mut names: Vec<(String, &Fixture)> = fixtures
        .iter()
        .map(|fixture| (camel_case(fixture.name), fixture))
        .collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));

    let exposing = names
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join("\n    , ");

    let mut module = format!(
        "module ContractFixtures exposing\n    ( {exposing}\n    )\n\n\
         {{-| The JSON the server sends and accepts, from `contract/`.\n\n\
         Generated by `server/tests/contract.rs`: run `just contract-update`\n\
         instead of editing this file.\n\n\
         -}}\n"
    );

    for (name, fixture) in names {
        let json = pretty(&fixture.json);
        // Elm's string escapes are a superset of JSON's, so only the backslash
        // needs escaping. Pretty JSON never contains three quotes in a row.
        let json = json.trim_end().replace('\\', "\\\\");
        assert!(
            !json.contains("\"\"\""),
            "{} can't be an Elm string",
            fixture.name
        );

        module.push_str(&format!(
            "\n\n{name} : String\n{name} =\n    \"\"\"{json}\"\"\"\n"
        ));
    }

    module
}

fn camel_case(kebab: &str) -> String {
    let mut words = kebab.split('-');
    let mut name = words.next().unwrap_or_default().to_owned();
    for word in words {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            name.extend(first.to_uppercase());
            name.push_str(chars.as_str());
        }
    }
    name
}
