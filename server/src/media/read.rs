//! Reading media files for the API: the list (by name, or ranked by a
//! search), one file with its probe and the audits it breaks, and its raw
//! ffprobe report.
//!
//! Every value the web app shows comes with its label, so the app doesn't
//! need to know that `dts_hd_ma` is "DTS-HD MA" or that 1920 wide is 1080p.

use serde::Serialize;
use sqlx::{SqliteConnection, SqlitePool};

use super::labels::{self, Resolution};
use super::search::{NAME_WEIGHT, match_expression};
use crate::audits::{RULES, Severity};
use crate::ids::{LibraryId, MediaFileId};
use crate::pagination::{Page, PageRequest};
use crate::probe::{
    AudioFormat, ChannelLayout, Container, Disposition, DolbyVision, HdrFormat, ImmersiveAudio,
};
use crate::timestamp::Timestamp;

/// A media file in a list: enough to tell files apart and see what each is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFileSummary {
    pub id: MediaFileId,
    pub library_id: LibraryId,
    pub library_name: String,
    /// The last component of `path`.
    pub name: String,
    /// `name` without its extension: what the file is called.
    pub display_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub duration_ms: Option<u64>,
    /// When it was last probed, whether or not that worked.
    pub probed_at: Timestamp,
    /// Why its last probe failed; `None` if it worked.
    pub probe_error: Option<String>,
    /// Its main video: the first video track.
    pub video: Option<VideoSummary>,
    /// Its main audio: the first default track, or the first track if none is.
    pub audio: Option<AudioSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoSummary {
    pub codec: String,
    pub codec_label: String,
    pub width: u32,
    pub height: u32,
    pub resolution: Resolution,
    pub resolution_label: String,
    pub hdr_format: String,
    pub hdr_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSummary {
    pub format: String,
    pub format_label: String,
    pub immersive: Option<String>,
    pub immersive_label: Option<String>,
    pub layout: String,
    pub layout_label: String,
    /// The language tag the file carries (`"eng"`), if any.
    pub language: Option<String>,
}

/// One media file, with everything its probe found.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFile {
    #[serde(flatten)]
    pub summary: MediaFileSummary,
    /// The file's mtime.
    pub modified_at: Timestamp,
    /// When a scan first found it.
    pub created_at: Timestamp,
    /// When it was last saved: found, or probed again.
    pub updated_at: Timestamp,
    /// `None` if its last probe failed.
    pub probe: Option<Probe>,
    /// The audits it breaks, as of the last completed run, in the order the
    /// audits are listed.
    pub findings: Vec<FileFinding>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub ffprobe_version: String,
    pub parser_version: u32,
    pub took_ms: u64,
    pub container: String,
    pub container_label: String,
    pub duration_ms: Option<u64>,
    /// Overall bit rate.
    pub bit_rate_bps: Option<u64>,
    pub video: Vec<VideoTrack>,
    pub audio: Vec<AudioTrack>,
    pub subtitles: Vec<SubtitleTrack>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoTrack {
    /// Position among all of the file's streams, as ffprobe numbers them.
    pub index: u32,
    pub codec: String,
    pub codec_label: String,
    pub profile: Option<String>,
    pub width: u32,
    pub height: u32,
    pub resolution: Resolution,
    pub resolution_label: String,
    pub bit_depth: Option<u8>,
    pub frame_rate: Option<f64>,
    pub bit_rate_bps: Option<u64>,
    pub pixel_format: Option<String>,
    pub color_primaries: Option<String>,
    pub color_space: Option<String>,
    pub color_transfer: Option<String>,
    pub hdr_format: String,
    pub hdr_label: String,
    pub dolby_vision: Option<DolbyVision>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub disposition: Disposition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrack {
    pub index: u32,
    /// ffprobe's codec name (`"truehd"`); `format` is what's derived from it.
    pub codec: String,
    pub profile: Option<String>,
    pub format: String,
    pub format_label: String,
    pub immersive: Option<String>,
    pub immersive_label: Option<String>,
    pub is_lossless: bool,
    pub channels: Option<u8>,
    /// ffprobe's layout name (`"5.1(side)"`); `layout` is what's derived.
    pub channel_layout: Option<String>,
    pub layout: String,
    pub layout_label: String,
    pub sample_rate_hz: Option<u32>,
    pub bit_rate_bps: Option<u64>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub disposition: Disposition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleTrack {
    pub index: u32,
    pub codec: String,
    pub codec_label: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub disposition: Disposition,
}

/// An audit a file breaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileFinding {
    pub slug: &'static str,
    pub name: &'static str,
    pub severity: Severity,
}

/// Which files to list. Every part is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// What someone typed in the search box. Blank means no search; text with
    /// no words in it (`"-"`) matches nothing.
    pub text: Option<String>,
    pub library_id: Option<LibraryId>,
    /// Only the files whose last probe failed (`true`), or worked (`false`).
    pub probe_failed: Option<bool>,
}

/// The [`MediaFileSummary`] columns, joined to each file's main video and
/// main audio track, followed by `$rest`. Static SQL, as sqlx wants.
macro_rules! summaries {
    ($($rest:expr),* $(,)?) => {
        concat!(
            "SELECT m.id, m.library_id, l.name AS library_name, m.name, m.path, m.size_bytes, \
                    p.duration_ms, m.probed_at, m.probe_error, \
                    v.codec AS video_codec, v.width AS video_width, v.height AS video_height, \
                    v.hdr_format AS video_hdr_format, \
                    a.format AS audio_format, a.immersive AS audio_immersive, \
                    a.layout AS audio_layout, a.channels AS audio_channels, \
                    a.language AS audio_language \
             FROM media_files AS m \
             JOIN libraries AS l ON l.id = m.library_id \
             LEFT JOIN probes AS p ON p.media_file_id = m.id \
             LEFT JOIN video_streams AS v ON v.id = (\
                 SELECT f.id FROM video_streams AS f WHERE f.media_file_id = m.id \
                 ORDER BY f.stream_index, f.id LIMIT 1) \
             LEFT JOIN audio_streams AS a ON a.id = (\
                 SELECT f.id FROM audio_streams AS f WHERE f.media_file_id = m.id \
                 ORDER BY f.is_default DESC, f.stream_index, f.id LIMIT 1) ",
            $($rest),*
        )
    };
}

/// The filter's library and probe outcome, as parameters `?2` and `?3`. `?1`
/// is the search expression; the queries that don't search bind it to NULL,
/// so every query numbers its parameters the same way.
macro_rules! filtered {
    () => {
        "(?2 IS NULL OR m.library_id = ?2) \
         AND (?3 IS NULL OR (m.probe_error IS NOT NULL) = ?3)"
    };
}

/// A page of the files `filter` picks: by name (then path), or best match
/// first when it searches.
pub async fn list(
    pool: &SqlitePool,
    filter: &Filter,
    page: PageRequest,
) -> Result<Page<MediaFileSummary>, sqlx::Error> {
    let text = filter
        .text
        .as_deref()
        .filter(|text| !text.trim().is_empty());
    let expression = match text {
        Some(text) => match match_expression(text) {
            Some(expression) => Some(expression),
            None => return Ok(Page::new(page, Vec::new(), 0)),
        },
        None => None,
    };

    // One read transaction, so the total counts the same files the page lists.
    let mut tx = pool.begin().await?;

    let (total, rows): (i64, Vec<SummaryRow>) = match expression {
        None => {
            let total = sqlx::query_scalar(concat!(
                "SELECT COUNT(*) FROM media_files AS m WHERE ?1 IS NULL AND ",
                filtered!()
            ))
            .bind(None::<String>)
            .bind(filter.library_id)
            .bind(filter.probe_failed)
            .fetch_one(&mut *tx)
            .await?;
            let rows = sqlx::query_as(summaries!(
                "WHERE ?1 IS NULL AND ",
                filtered!(),
                " ORDER BY m.name COLLATE NOCASE, m.path LIMIT ?4 OFFSET ?5"
            ))
            .bind(None::<String>)
            .bind(filter.library_id)
            .bind(filter.probe_failed)
            .bind(page.limit())
            .bind(page.offset())
            .fetch_all(&mut *tx)
            .await?;
            (total, rows)
        }
        Some(expression) => {
            let total = sqlx::query_scalar(concat!(
                "SELECT COUNT(*) FROM media_files_search \
                 JOIN media_files AS m ON m.seq = media_files_search.rowid \
                 WHERE media_files_search MATCH ?1 AND ",
                filtered!()
            ))
            .bind(&expression)
            .bind(filter.library_id)
            .bind(filter.probe_failed)
            .fetch_one(&mut *tx)
            .await?;
            let rows = sqlx::query_as(summaries!(
                "JOIN media_files_search ON media_files_search.rowid = m.seq \
                 WHERE media_files_search MATCH ?1 AND ",
                filtered!(),
                " ORDER BY bm25(media_files_search, ?6, 1.0), m.path LIMIT ?4 OFFSET ?5"
            ))
            .bind(&expression)
            .bind(filter.library_id)
            .bind(filter.probe_failed)
            .bind(page.limit())
            .bind(page.offset())
            .bind(NAME_WEIGHT)
            .fetch_all(&mut *tx)
            .await?;
            (total, rows)
        }
    };

    tx.commit().await?;

    let results = rows.into_iter().map(SummaryRow::into_summary).collect();

    Ok(Page::new(page, results, unsigned(total).unwrap_or(0)))
}

/// The `limit` files probed most recently, newest first.
pub async fn recently_probed(
    conn: &mut SqliteConnection,
    limit: u32,
) -> Result<Vec<MediaFileSummary>, sqlx::Error> {
    let rows: Vec<SummaryRow> =
        sqlx::query_as(summaries!("ORDER BY m.probed_at DESC, m.id DESC LIMIT ?"))
            .bind(limit)
            .fetch_all(conn)
            .await?;

    Ok(rows.into_iter().map(SummaryRow::into_summary).collect())
}

/// One file, or `None` if there's none with this id.
pub async fn find(pool: &SqlitePool, id: MediaFileId) -> Result<Option<MediaFile>, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let Some(row) = sqlx::query_as::<_, SummaryRow>(summaries!("WHERE m.id = ?"))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(None);
    };

    let (modified_at, created_at, updated_at): (Timestamp, Timestamp, Timestamp) =
        sqlx::query_as("SELECT modified_at, created_at, updated_at FROM media_files WHERE id = ?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;

    let probe = probe(&mut tx, id).await?;

    let broken: Vec<String> =
        sqlx::query_scalar("SELECT audit FROM audit_findings WHERE media_file_id = ?")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;

    tx.commit().await?;

    let findings = RULES
        .iter()
        .filter(|rule| broken.iter().any(|slug| slug == rule.slug))
        .map(|rule| FileFinding {
            slug: rule.slug,
            name: rule.name,
            severity: rule.severity,
        })
        .collect();

    Ok(Some(MediaFile {
        summary: row.into_summary(),
        modified_at,
        created_at,
        updated_at,
        probe,
        findings,
    }))
}

/// A file's ffprobe report, as ffprobe wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    Found(String),
    /// The file's last probe failed.
    NotProbed,
    /// There's no file with this id.
    NoFile,
}

pub async fn report(pool: &SqlitePool, id: MediaFileId) -> Result<Report, sqlx::Error> {
    let row: Option<(Option<String>,)> = sqlx::query_as(
        "SELECT probes.raw_json FROM media_files \
         LEFT JOIN probes ON probes.media_file_id = media_files.id \
         WHERE media_files.id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;

    Ok(match row {
        None => Report::NoFile,
        Some((None,)) => Report::NotProbed,
        Some((Some(json),)) => Report::Found(json),
    })
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: MediaFileId,
    library_id: LibraryId,
    library_name: String,
    name: String,
    path: String,
    size_bytes: i64,
    duration_ms: Option<i64>,
    probed_at: Timestamp,
    probe_error: Option<String>,
    video_codec: Option<String>,
    video_width: Option<i64>,
    video_height: Option<i64>,
    video_hdr_format: Option<String>,
    audio_format: Option<String>,
    audio_immersive: Option<String>,
    audio_layout: Option<String>,
    audio_channels: Option<i64>,
    audio_language: Option<String>,
}

impl SummaryRow {
    fn into_summary(self) -> MediaFileSummary {
        let video = match (self.video_codec, self.video_width, self.video_height) {
            (Some(codec), Some(width), Some(height)) => {
                let width = unsigned(width).unwrap_or(0);
                let (hdr_format, hdr_label) = hdr(self.video_hdr_format.as_deref());
                Some(VideoSummary {
                    codec_label: labels::video_codec(&codec),
                    codec,
                    width,
                    height: unsigned(height).unwrap_or(0),
                    resolution: Resolution::of(width),
                    resolution_label: Resolution::of(width).to_string(),
                    hdr_format,
                    hdr_label,
                })
            }
            _ => None,
        };

        let audio = self.audio_format.map(|format| {
            let channels = self.audio_channels.and_then(unsigned);
            let (immersive, immersive_label) = immersive(self.audio_immersive.as_deref());
            let (layout, layout_label) = layout(self.audio_layout.as_deref(), channels);
            AudioSummary {
                format_label: AudioFormat::from_stored(&format).to_string(),
                format,
                immersive,
                immersive_label,
                layout,
                layout_label,
                language: self.audio_language,
            }
        });

        MediaFileSummary {
            display_name: display_name(&self.name).to_owned(),
            id: self.id,
            library_id: self.library_id,
            library_name: self.library_name,
            name: self.name,
            path: self.path,
            size_bytes: unsigned(self.size_bytes).unwrap_or(0),
            duration_ms: self.duration_ms.and_then(unsigned),
            probed_at: self.probed_at,
            probe_error: self.probe_error,
            video,
            audio,
        }
    }
}

#[derive(sqlx::FromRow)]
struct ProbeRow {
    ffprobe_version: String,
    parser_version: i64,
    took_ms: i64,
    container: String,
    duration_ms: Option<i64>,
    bit_rate_bps: Option<i64>,
}

/// A stream's disposition columns.
#[derive(sqlx::FromRow)]
struct DispositionRow {
    is_default: bool,
    is_forced: bool,
    is_hearing_impaired: bool,
    is_visual_impaired: bool,
    is_captions: bool,
    is_dub: bool,
    is_original: bool,
}

impl From<DispositionRow> for Disposition {
    fn from(row: DispositionRow) -> Self {
        Self {
            default: row.is_default,
            forced: row.is_forced,
            hearing_impaired: row.is_hearing_impaired,
            visual_impaired: row.is_visual_impaired,
            captions: row.is_captions,
            dub: row.is_dub,
            original: row.is_original,
        }
    }
}

#[derive(sqlx::FromRow)]
struct VideoRow {
    stream_index: i64,
    codec: String,
    profile: Option<String>,
    width: i64,
    height: i64,
    bit_depth: Option<i64>,
    frame_rate: Option<f64>,
    bit_rate_bps: Option<i64>,
    pixel_format: Option<String>,
    color_primaries: Option<String>,
    color_space: Option<String>,
    color_transfer: Option<String>,
    hdr_format: String,
    dolby_vision_profile: Option<i64>,
    dolby_vision_level: Option<i64>,
    dolby_vision_compatibility_id: Option<i64>,
    dolby_vision_has_rpu: Option<bool>,
    dolby_vision_has_enhancement_layer: Option<bool>,
    dolby_vision_has_base_layer: Option<bool>,
    language: Option<String>,
    title: Option<String>,
    #[sqlx(flatten)]
    disposition: DispositionRow,
}

#[derive(sqlx::FromRow)]
struct AudioRow {
    stream_index: i64,
    codec: String,
    profile: Option<String>,
    format: String,
    immersive: Option<String>,
    is_lossless: bool,
    channels: Option<i64>,
    channel_layout: Option<String>,
    layout: String,
    sample_rate_hz: Option<i64>,
    bit_rate_bps: Option<i64>,
    language: Option<String>,
    title: Option<String>,
    #[sqlx(flatten)]
    disposition: DispositionRow,
}

#[derive(sqlx::FromRow)]
struct SubtitleRow {
    stream_index: i64,
    codec: String,
    language: Option<String>,
    title: Option<String>,
    #[sqlx(flatten)]
    disposition: DispositionRow,
}

async fn probe(conn: &mut SqliteConnection, id: MediaFileId) -> Result<Option<Probe>, sqlx::Error> {
    let Some(row) = sqlx::query_as::<_, ProbeRow>(
        "SELECT ffprobe_version, parser_version, took_ms, container, duration_ms, bit_rate_bps \
         FROM probes WHERE media_file_id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };

    let video: Vec<VideoRow> = sqlx::query_as(
        "SELECT stream_index, codec, profile, width, height, bit_depth, frame_rate, bit_rate_bps, \
                pixel_format, color_primaries, color_space, color_transfer, hdr_format, \
                dolby_vision_profile, dolby_vision_level, dolby_vision_compatibility_id, \
                dolby_vision_has_rpu, dolby_vision_has_enhancement_layer, \
                dolby_vision_has_base_layer, language, title, is_default, is_forced, \
                is_hearing_impaired, is_visual_impaired, is_captions, is_dub, is_original \
         FROM video_streams WHERE media_file_id = ? ORDER BY stream_index, id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;

    let audio: Vec<AudioRow> = sqlx::query_as(
        "SELECT stream_index, codec, profile, format, immersive, is_lossless, channels, \
                channel_layout, layout, sample_rate_hz, bit_rate_bps, language, title, \
                is_default, is_forced, is_hearing_impaired, is_visual_impaired, is_captions, \
                is_dub, is_original \
         FROM audio_streams WHERE media_file_id = ? ORDER BY stream_index, id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;

    let subtitles: Vec<SubtitleRow> = sqlx::query_as(
        "SELECT stream_index, codec, language, title, is_default, is_forced, \
                is_hearing_impaired, is_visual_impaired, is_captions, is_dub, is_original \
         FROM subtitle_streams WHERE media_file_id = ? ORDER BY stream_index, id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;

    Ok(Some(Probe {
        ffprobe_version: row.ffprobe_version,
        parser_version: unsigned(row.parser_version).unwrap_or(0),
        took_ms: unsigned(row.took_ms).unwrap_or(0),
        container_label: Container::from_stored(&row.container).to_string(),
        container: row.container,
        duration_ms: row.duration_ms.and_then(unsigned),
        bit_rate_bps: row.bit_rate_bps.and_then(unsigned),
        video: video.into_iter().map(video_track).collect(),
        audio: audio.into_iter().map(audio_track).collect(),
        subtitles: subtitles.into_iter().map(subtitle_track).collect(),
    }))
}

fn video_track(row: VideoRow) -> VideoTrack {
    let width = unsigned(row.width).unwrap_or(0);
    let (hdr_format, hdr_label) = hdr(Some(&row.hdr_format));
    let dolby_vision = match (row.dolby_vision_profile, row.dolby_vision_level) {
        (Some(profile), Some(level)) => Some(DolbyVision {
            profile: unsigned(profile).unwrap_or(0),
            level: unsigned(level).unwrap_or(0),
            compatibility_id: row.dolby_vision_compatibility_id.and_then(unsigned),
            has_rpu: row.dolby_vision_has_rpu,
            has_enhancement_layer: row.dolby_vision_has_enhancement_layer,
            has_base_layer: row.dolby_vision_has_base_layer,
        }),
        _ => None,
    };

    VideoTrack {
        index: unsigned(row.stream_index).unwrap_or(0),
        codec_label: labels::video_codec(&row.codec),
        codec: row.codec,
        profile: row.profile,
        width,
        height: unsigned(row.height).unwrap_or(0),
        resolution: Resolution::of(width),
        resolution_label: Resolution::of(width).to_string(),
        bit_depth: row.bit_depth.and_then(unsigned),
        frame_rate: row.frame_rate,
        bit_rate_bps: row.bit_rate_bps.and_then(unsigned),
        pixel_format: row.pixel_format,
        color_primaries: row.color_primaries,
        color_space: row.color_space,
        color_transfer: row.color_transfer,
        hdr_format,
        hdr_label,
        dolby_vision,
        language: row.language,
        title: row.title,
        disposition: row.disposition.into(),
    }
}

fn audio_track(row: AudioRow) -> AudioTrack {
    let channels = row.channels.and_then(unsigned);
    let (immersive, immersive_label) = immersive(row.immersive.as_deref());
    let (layout, layout_label) = layout(Some(&row.layout), channels);

    AudioTrack {
        index: unsigned(row.stream_index).unwrap_or(0),
        codec: row.codec,
        profile: row.profile,
        format_label: AudioFormat::from_stored(&row.format).to_string(),
        format: row.format,
        immersive,
        immersive_label,
        is_lossless: row.is_lossless,
        channels,
        channel_layout: row.channel_layout,
        layout,
        layout_label,
        sample_rate_hz: row.sample_rate_hz.and_then(unsigned),
        bit_rate_bps: row.bit_rate_bps.and_then(unsigned),
        language: row.language,
        title: row.title,
        disposition: row.disposition.into(),
    }
}

fn subtitle_track(row: SubtitleRow) -> SubtitleTrack {
    SubtitleTrack {
        index: unsigned(row.stream_index).unwrap_or(0),
        codec_label: labels::subtitle_codec(&row.codec),
        codec: row.codec,
        language: row.language,
        title: row.title,
        disposition: row.disposition.into(),
    }
}

/// The stored HDR format and its label. The column's CHECK allows only known
/// values; an unknown one is shown as stored.
fn hdr(stored: Option<&str>) -> (String, String) {
    let stored = stored.unwrap_or("sdr");
    let label = HdrFormat::from_stored(stored).map_or_else(|| stored.to_owned(), |f| f.to_string());

    (stored.to_owned(), label)
}

fn immersive(stored: Option<&str>) -> (Option<String>, Option<String>) {
    match stored {
        Some(stored) => {
            let label = ImmersiveAudio::from_stored(stored)
                .map_or_else(|| stored.to_owned(), |i| i.to_string());
            (Some(stored.to_owned()), Some(label))
        }
        None => (None, None),
    }
}

fn layout(stored: Option<&str>, channels: Option<u8>) -> (String, String) {
    let stored = stored.unwrap_or("unknown");
    let label = ChannelLayout::from_stored(stored, channels)
        .map_or_else(|| stored.to_owned(), |l| l.to_string());

    (stored.to_owned(), label)
}

/// A file name without its extension. A name that is all extension
/// (`.hidden`) is kept whole.
fn display_name(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

/// SQLite integers are signed; a negative one here would be a bug, and is
/// shown as unknown.
fn unsigned<T: TryFrom<i64>>(value: i64) -> Option<T> {
    T::try_from(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_display_name_drops_the_extension() {
        assert_eq!(display_name("Heat (1995).mkv"), "Heat (1995)");
        assert_eq!(display_name("The.Matrix.1999.mkv"), "The.Matrix.1999");
        assert_eq!(display_name("README"), "README");
        assert_eq!(display_name(".hidden"), ".hidden");
    }
}
