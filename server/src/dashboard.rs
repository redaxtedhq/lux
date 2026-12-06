//! The dashboard: what's in the libraries, at a glance.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::SqlitePool;

use crate::audits::{self, AuditRun, RULES, Severity};
use crate::ids::{LibraryId, ScanId};
use crate::media::{self, MediaFileSummary, Resolution};
use crate::probe::{AudioFormat, ChannelLayout, HdrFormat, ImmersiveAudio};
use crate::scans::LibraryScanStatus;
use crate::timestamp::Timestamp;

/// How many recently probed files the dashboard lists.
const RECENT: u32 = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    /// Every library's files, added up.
    pub totals: Totals,
    /// By name, including the disabled ones.
    pub libraries: Vec<LibraryStats>,
    /// The files' main video tracks.
    pub video: VideoBreakdown,
    /// The files' main audio tracks.
    pub audio: AudioBreakdown,
    pub audits: AuditsSummary,
    /// Newest first.
    pub recently_probed: Vec<MediaFileSummary>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub files: u64,
    pub size_bytes: u64,
    /// Of the files probed successfully.
    pub duration_ms: u64,
    /// Files whose last probe failed.
    pub probe_failures: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryStats {
    pub library_id: LibraryId,
    pub name: String,
    pub is_enabled: bool,
    #[serde(flatten)]
    pub totals: Totals,
    /// How its latest finished scan went; `None` if it was never scanned.
    pub last_scan: Option<LastScan>,
}

/// A library's part of a scan, once it has finished.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastScan {
    pub scan_id: ScanId,
    pub status: LibraryScanStatus,
    /// Why it failed, as a clause that follows "Couldn't scan Movies: ".
    pub error: Option<String>,
    pub finished_at: Timestamp,
}

/// How many files have each value, most first. Files without a video (or an
/// audio) track aren't counted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Count {
    pub key: String,
    pub label: String,
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoBreakdown {
    pub resolutions: Vec<Count>,
    pub hdr_formats: Vec<Count>,
    pub codecs: Vec<Count>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioBreakdown {
    pub formats: Vec<Count>,
    /// Only the files that have it.
    pub immersive: Vec<Count>,
    pub layouts: Vec<Count>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditsSummary {
    /// The run the findings are from: the latest that completed.
    pub last_run: Option<AuditRun>,
    /// Files have changed since that run started.
    pub is_outdated: bool,
    /// `None` until a run has completed.
    pub files: Option<FilesBySeverity>,
}

/// Files that break an audit, each counted once, under the most severe audit
/// it breaks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesBySeverity {
    pub error: u64,
    pub warning: u64,
    pub info: u64,
}

#[derive(sqlx::FromRow)]
struct LibraryRow {
    library_id: LibraryId,
    name: String,
    is_enabled: bool,
    files: i64,
    size_bytes: i64,
    duration_ms: i64,
    probe_failures: i64,
}

#[derive(sqlx::FromRow)]
struct LastScanRow {
    library_id: LibraryId,
    scan_id: ScanId,
    #[sqlx(try_from = "String")]
    status: LibraryScanStatus,
    error: Option<String>,
    finished_at: Timestamp,
}

/// The file's main video track: its first. As in the audits.
macro_rules! main_video {
    () => {
        "JOIN video_streams AS v ON v.id = (\
             SELECT f.id FROM video_streams AS f WHERE f.media_file_id = m.id \
             ORDER BY f.stream_index, f.id LIMIT 1)"
    };
}

/// The file's main audio track, as one track: its first default track, or
/// its first. As in the file list.
macro_rules! main_audio {
    () => {
        "JOIN audio_streams AS a ON a.id = (\
             SELECT f.id FROM audio_streams AS f WHERE f.media_file_id = m.id \
             ORDER BY f.is_default DESC, f.stream_index, f.id LIMIT 1)"
    };
}

pub async fn get(pool: &SqlitePool) -> Result<Dashboard, sqlx::Error> {
    // One read transaction, so every number is from the same moment: the
    // findings are the last run's, and the files are the ones counted.
    let mut tx = pool.begin().await?;

    let (last_run, is_outdated) = audits::findings_state(&mut tx).await?;

    let library_rows: Vec<LibraryRow> = sqlx::query_as(
        "SELECT l.id AS library_id, l.name, l.is_enabled, COUNT(m.id) AS files, \
                COALESCE(SUM(m.size_bytes), 0) AS size_bytes, \
                COALESCE(SUM(p.duration_ms), 0) AS duration_ms, \
                COALESCE(SUM(m.probe_error IS NOT NULL), 0) AS probe_failures \
         FROM libraries AS l \
         LEFT JOIN media_files AS m ON m.library_id = l.id \
         LEFT JOIN probes AS p ON p.media_file_id = m.id \
         GROUP BY l.id \
         ORDER BY l.name",
    )
    .fetch_all(&mut *tx)
    .await?;

    // Once per library, through `library_scans_finished`: a library scanned
    // thousands of times costs one index lookup, not a pass over its history.
    let last_scans: Vec<LastScanRow> = sqlx::query_as(
        "SELECT l.id AS library_id, ls.scan_id, ls.status, ls.error, ls.finished_at \
         FROM libraries AS l \
         JOIN library_scans AS ls ON ls.id = (\
             SELECT x.id FROM library_scans AS x \
             WHERE x.library_id = l.id AND x.finished_at IS NOT NULL \
             ORDER BY x.finished_at DESC, x.id DESC LIMIT 1)",
    )
    .fetch_all(&mut *tx)
    .await?;

    let video: Vec<(i64, String, String, i64)> = sqlx::query_as(concat!(
        "SELECT v.width, v.hdr_format, v.codec, COUNT(*) FROM media_files AS m ",
        main_video!(),
        " GROUP BY v.width, v.hdr_format, v.codec"
    ))
    .fetch_all(&mut *tx)
    .await?;

    let audio: Vec<(String, Option<String>, String, i64)> = sqlx::query_as(concat!(
        "SELECT a.format, a.immersive, a.layout, COUNT(*) FROM media_files AS m ",
        main_audio!(),
        " GROUP BY a.format, a.immersive, a.layout"
    ))
    .fetch_all(&mut *tx)
    .await?;

    let findings: Vec<(String, String)> =
        sqlx::query_as("SELECT media_file_id, audit FROM audit_findings")
            .fetch_all(&mut *tx)
            .await?;

    let recently_probed = media::recently_probed(&mut tx, RECENT).await?;

    tx.commit().await?;

    let mut last_scans: HashMap<LibraryId, LastScan> = last_scans
        .into_iter()
        .map(|row| {
            let scan = LastScan {
                scan_id: row.scan_id,
                status: row.status,
                error: row.error,
                finished_at: row.finished_at,
            };
            (row.library_id, scan)
        })
        .collect();

    let libraries: Vec<LibraryStats> = library_rows
        .into_iter()
        .map(|row| LibraryStats {
            last_scan: last_scans.remove(&row.library_id),
            library_id: row.library_id,
            name: row.name,
            is_enabled: row.is_enabled,
            totals: Totals {
                files: count(row.files),
                size_bytes: count(row.size_bytes),
                duration_ms: count(row.duration_ms),
                probe_failures: count(row.probe_failures),
            },
        })
        .collect();

    let totals = libraries
        .iter()
        .fold(Totals::default(), |sum, library| Totals {
            files: sum.files + library.totals.files,
            size_bytes: sum.size_bytes + library.totals.size_bytes,
            duration_ms: sum.duration_ms + library.totals.duration_ms,
            probe_failures: sum.probe_failures + library.totals.probe_failures,
        });

    let mut resolutions = Tally::default();
    let mut hdr_formats = Tally::default();
    let mut codecs = Tally::default();
    for (width, hdr, codec, files) in video {
        let resolution = Resolution::of(u32::try_from(width).unwrap_or(0));
        resolutions.add(resolution.as_str(), || resolution.to_string(), files);
        let hdr_label = HdrFormat::from_stored(&hdr).map_or_else(|| hdr.clone(), |f| f.to_string());
        hdr_formats.add(&hdr, || hdr_label, files);
        codecs.add(&codec, || media::labels::video_codec(&codec), files);
    }

    let mut formats = Tally::default();
    let mut immersive = Tally::default();
    let mut layouts = Tally::default();
    for (format, kind, layout, files) in audio {
        formats.add(
            &format,
            || AudioFormat::from_stored(&format).to_string(),
            files,
        );
        if let Some(kind) = kind {
            let label =
                ImmersiveAudio::from_stored(&kind).map_or_else(|| kind.clone(), |i| i.to_string());
            immersive.add(&kind, || label, files);
        }
        layouts.add(&layout, || layout_label(&layout), files);
    }

    let audits = AuditsSummary {
        files: last_run.as_ref().map(|_| by_severity(&findings)),
        last_run,
        is_outdated,
    };

    Ok(Dashboard {
        totals,
        libraries,
        video: VideoBreakdown {
            resolutions: resolutions.into_counts(),
            hdr_formats: hdr_formats.into_counts(),
            codecs: codecs.into_counts(),
        },
        audio: AudioBreakdown {
            formats: formats.into_counts(),
            immersive: immersive.into_counts(),
            layouts: layouts.into_counts(),
        },
        audits,
        recently_probed,
    })
}

/// Counts by key, keeping each key's label.
#[derive(Default)]
struct Tally(HashMap<String, (String, u64)>);

impl Tally {
    fn add(&mut self, key: &str, label: impl FnOnce() -> String, files: i64) {
        let entry = self.0.entry(key.to_owned()).or_insert_with(|| (label(), 0));
        entry.1 += count(files);
    }

    /// Most files first; ties by label.
    fn into_counts(self) -> Vec<Count> {
        let mut counts: Vec<Count> = self
            .0
            .into_iter()
            .map(|(key, (label, files))| Count { key, label, files })
            .collect();
        counts.sort_by(|a, b| b.files.cmp(&a.files).then_with(|| a.label.cmp(&b.label)));
        counts
    }
}

/// A layout as a group of files: `"other"` gathers every unusual count.
fn layout_label(stored: &str) -> String {
    match stored {
        "other" => "Other".to_owned(),
        _ => ChannelLayout::from_stored(stored, None)
            .map_or_else(|| stored.to_owned(), |layout| layout.to_string()),
    }
}

fn by_severity(findings: &[(String, String)]) -> FilesBySeverity {
    let severity: HashMap<&str, Severity> = RULES
        .iter()
        .map(|rule| (rule.slug, rule.severity))
        .collect();

    let mut worst: HashMap<&str, Severity> = HashMap::new();
    for (file, audit) in findings {
        let Some(&found) = severity.get(audit.as_str()) else {
            continue;
        };
        worst
            .entry(file.as_str())
            .and_modify(|current| *current = (*current).max(found))
            .or_insert(found);
    }

    worst
        .into_values()
        .fold(FilesBySeverity::default(), |mut files, severity| {
            match severity {
                Severity::Error => files.error += 1,
                Severity::Warning => files.warning += 1,
                Severity::Info => files.info += 1,
            }
            files
        })
}

/// SQLite counts and sums are signed; they're never negative here.
fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::ids::{AuditRunId, LibraryScanId};
    use crate::libraries::{self, LibraryFields};
    use crate::media::{Fingerprint, FoundFile, Probed};
    use crate::probe::fixture;
    use crate::scans::StartScan;
    use crate::state::AppState;

    async fn save(
        pool: &SqlitePool,
        library_id: LibraryId,
        path: &str,
        report: Option<&str>,
        at: i64,
    ) {
        let file = FoundFile {
            library_id,
            scan_id: LibraryScanId::generate(),
            path,
            fingerprint: Fingerprint {
                size_bytes: 1_000,
                modified_at: Timestamp::from_millis(0),
            },
        };
        match report {
            Some(name) => {
                let output = fixture(name);
                let probed = Probed {
                    output: &output,
                    ffprobe_version: "7.1.1",
                    at: Timestamp::from_millis(at),
                    took: Duration::from_millis(10),
                };
                media::save_probed(pool, &file, &probed).await.unwrap();
            }
            None => {
                media::save_failed(pool, &file, "boom", Timestamp::from_millis(at))
                    .await
                    .unwrap();
            }
        }
    }

    fn keys(counts: &[Count]) -> Vec<(&str, &str, u64)> {
        counts
            .iter()
            .map(|count| (count.key.as_str(), count.label.as_str(), count.files))
            .collect()
    }

    #[tokio::test]
    async fn test_an_empty_dashboard() {
        let pool = crate::db::open_in_memory().await.unwrap();

        let dashboard = get(&pool).await.unwrap();

        assert_eq!(dashboard.totals, Totals::default());
        assert!(dashboard.libraries.is_empty());
        assert!(dashboard.video.resolutions.is_empty());
        assert!(dashboard.audio.formats.is_empty());
        assert_eq!(dashboard.audits.last_run, None);
        assert_eq!(dashboard.audits.files, None);
        assert!(dashboard.recently_probed.is_empty());
    }

    #[tokio::test]
    async fn test_the_libraries_at_a_glance() {
        let state = AppState::for_tests().await;
        let pool = state.db.clone();
        let dir = tempfile::tempdir().unwrap();
        let add = |name: &str, path: String| {
            let fields = LibraryFields {
                name: name.into(),
                path,
                is_enabled: true,
            };
            let pool = pool.clone();
            async move {
                libraries::insert(&pool, &fields, Timestamp::now())
                    .await
                    .unwrap()
                    .id
            }
        };
        let movies = add("Movies", dir.path().to_string_lossy().into_owned()).await;
        let shows = add("Shows", "/media/shows".into()).await;

        // Movies is scanned while its directory is empty, which completes.
        state
            .jobs
            .start_scan(
                StartScan {
                    library_id: Some(movies),
                }
                .target(),
            )
            .await
            .unwrap();
        while state.jobs.active_scan().await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        save(
            &pool,
            movies,
            "/m/dv.mkv",
            Some("h265_dv_hdr10_plus_truehd_7_1_eng"),
            1_000,
        )
        .await;
        save(
            &pool,
            movies,
            "/m/heat.mkv",
            Some("h264_ac3_5_1_eng"),
            3_000,
        )
        .await;
        save(&pool, movies, "/m/broken.mkv", None, 2_000).await;
        save(&pool, shows, "/s/a.mp4", Some("h264_aac_mp4"), 4_000).await;

        let before = get(&pool).await.unwrap();
        assert_eq!(before.audits.files, None);

        let run = AuditRunId::generate();
        audits::create(&pool, run, Timestamp::now()).await.unwrap();
        audits::evaluate(&pool, run, &CancellationToken::new())
            .await
            .unwrap();

        let dashboard = get(&pool).await.unwrap();

        assert_eq!(dashboard.totals.files, 4);
        assert_eq!(dashboard.totals.size_bytes, 4_000);
        assert_eq!(dashboard.totals.probe_failures, 1);
        assert!(dashboard.totals.duration_ms > 0);

        let names: Vec<&str> = dashboard
            .libraries
            .iter()
            .map(|library| library.name.as_str())
            .collect();
        assert_eq!(names, ["Movies", "Shows"]);
        let (movie_stats, show_stats) = (&dashboard.libraries[0], &dashboard.libraries[1]);
        assert_eq!(
            (movie_stats.totals.files, movie_stats.totals.probe_failures),
            (3, 1)
        );
        assert_eq!(show_stats.totals.files, 1);
        let last_scan = movie_stats.last_scan.as_ref().unwrap();
        assert_eq!(last_scan.status, LibraryScanStatus::Completed);
        assert_eq!(show_stats.last_scan, None);

        assert_eq!(
            keys(&dashboard.video.resolutions),
            [("1080p", "1080p", 2), ("2160p", "2160p", 1)]
        );
        assert_eq!(
            keys(&dashboard.video.hdr_formats),
            [("sdr", "SDR", 2), ("dolby_vision", "Dolby Vision", 1)]
        );
        assert_eq!(
            keys(&dashboard.video.codecs),
            [("h264", "H.264", 2), ("hevc", "HEVC", 1)]
        );
        assert_eq!(
            keys(&dashboard.audio.formats),
            [
                ("aac", "AAC", 1),
                ("ac3", "AC-3", 1),
                ("true_hd", "TrueHD", 1)
            ]
        );

        let files = dashboard.audits.files.unwrap();
        let flagged = files.error + files.warning + files.info;
        let distinct: i64 =
            sqlx::query_scalar("SELECT COUNT(DISTINCT media_file_id) FROM audit_findings")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(flagged, u64::try_from(distinct).unwrap());
        assert_eq!(dashboard.audits.last_run.unwrap().id, run);

        let recent: Vec<&str> = dashboard
            .recently_probed
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        assert_eq!(recent, ["a.mp4", "heat.mkv", "broken.mkv", "dv.mkv"]);
    }

    #[test]
    fn test_a_file_counts_once_under_its_worst_audit() {
        let error = RULES
            .iter()
            .find(|rule| rule.severity == Severity::Error)
            .unwrap()
            .slug;
        let warning = RULES
            .iter()
            .find(|rule| rule.severity == Severity::Warning)
            .unwrap()
            .slug;
        let info = RULES
            .iter()
            .find(|rule| rule.severity == Severity::Info)
            .unwrap()
            .slug;
        let findings: Vec<(String, String)> = [
            ("a", info),
            ("a", error),
            ("a", warning),
            ("b", warning),
            ("b", info),
            ("c", info),
        ]
        .iter()
        .map(|(file, audit)| ((*file).to_owned(), (*audit).to_owned()))
        .collect();

        assert_eq!(
            by_severity(&findings),
            FilesBySeverity {
                error: 1,
                warning: 1,
                info: 1
            }
        );
    }

    #[test]
    fn test_unusual_layouts_are_grouped() {
        assert_eq!(layout_label("other"), "Other");
        assert_eq!(layout_label("surround_51"), "5.1");
    }
}
