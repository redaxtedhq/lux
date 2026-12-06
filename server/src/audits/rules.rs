//! The audits: what each checks, and the query that finds the media files that
//! break it.
//!
//! Each query selects `media_file_id`, from the stream tables only. They
//! match on the values the parser derived (`format`, `immersive`,
//! `is_lossless`, `layout`, `hdr_format`), never on ffprobe's raw strings, so
//! a classification fixed in the parser fixes every audit that depends on it.
//!
//! Two notions recur:
//!
//! - A file's **main audio** is its audio tracks marked default, or its first
//!   audio track if none is: what a player picks when nobody chooses.
//! - A file's **main video** is its first video track. Cover art isn't video
//!   (the parser leaves it out).

use super::Severity;

/// One audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    /// Stable: it's in URLs and in the `audit_findings` table.
    pub slug: &'static str,
    pub name: &'static str,
    /// A sentence or two on what it finds, and why it matters.
    pub description: &'static str,
    pub severity: Severity,
    /// Inserts a finding for each file that breaks the rule, with the slug as
    /// its one parameter. See [`findings!`].
    pub(super) insert: &'static str,
}

/// The statement that records the findings of `select`, a query that selects
/// `media_file_id` for each file breaking the rule (a file may come up more
/// than once). Built at compile time, as sqlx wants static SQL.
macro_rules! findings {
    ($($select:expr),+ $(,)?) => {
        concat!(
            "INSERT INTO audit_findings (audit, media_file_id) SELECT DISTINCT ?, media_file_id FROM (",
            $($select,)+
            ")"
        )
    };
}

/// The audio tracks a player would pick on its own: see the module's docs.
/// The first track, when none is default, is one row, as with
/// [`main_video!`].
macro_rules! main_audio {
    () => {
        "(SELECT * FROM audio_streams AS s \
          WHERE s.is_default = 1 \
             OR (NOT EXISTS (SELECT 1 FROM audio_streams AS d \
                             WHERE d.media_file_id = s.media_file_id AND d.is_default = 1) \
                 AND s.id = (SELECT f.id FROM audio_streams AS f \
                             WHERE f.media_file_id = s.media_file_id \
                             ORDER BY f.stream_index, f.id LIMIT 1)))"
    };
}

/// The first video track of each file. One row, even if a broken file
/// repeats a stream index: rows are inserted in ffprobe's order, so the
/// lowest id breaks the tie.
macro_rules! main_video {
    () => {
        "(SELECT * FROM video_streams AS s \
          WHERE s.id = (SELECT f.id FROM video_streams AS f \
                        WHERE f.media_file_id = s.media_file_id \
                        ORDER BY f.stream_index, f.id LIMIT 1))"
    };
}

/// True when the file of main audio track `a` has an E-AC-3 track.
macro_rules! has_eac3 {
    () => {
        "EXISTS (SELECT 1 FROM audio_streams AS e \
                 WHERE e.media_file_id = a.media_file_id AND e.format = 'eac3')"
    };
}

/// In the order the API lists them: errors first, then warnings, then the
/// rest.
pub const RULES: [Rule; 11] = [
    Rule {
        slug: "audio-7-1-without-eac3",
        name: "Lossless 7.1 audio without an E-AC-3 fallback",
        description: "The main audio is lossless 7.1 (TrueHD, DTS-HD MA, FLAC, PCM and the like), \
                      and no E-AC-3 track of at least 768 kb/s stands in for it on devices that \
                      can't play it.",
        severity: Severity::Error,
        insert: findings!(
            "SELECT a.media_file_id FROM ",
            main_audio!(),
            // An E-AC-3 track whose rate is unknown isn't counted as fast
            // enough.
            " AS a \
             WHERE a.layout = 'surround_71' AND a.is_lossless = 1 \
               AND NOT EXISTS (SELECT 1 FROM audio_streams AS e \
                               WHERE e.media_file_id = a.media_file_id AND e.format = 'eac3' \
                                 AND e.bit_rate_bps >= 768000)"
        ),
    },
    Rule {
        slug: "dts-hd-ma-without-eac3",
        name: "DTS-HD MA without an E-AC-3 fallback",
        description: "The main audio is DTS-HD Master Audio, and there's no E-AC-3 track for \
                      devices that can't pass it through, such as Apple TV.",
        severity: Severity::Error,
        insert: findings!(
            "SELECT a.media_file_id FROM ",
            main_audio!(),
            " AS a WHERE a.format = 'dts_hd_ma' AND a.immersive IS NULL AND NOT ",
            has_eac3!()
        ),
    },
    Rule {
        slug: "dts-x-without-eac3",
        name: "DTS:X without an E-AC-3 fallback",
        description: "The main audio is DTS:X, and there's no E-AC-3 track for devices that \
                      can't pass it through, such as Apple TV.",
        severity: Severity::Error,
        insert: findings!(
            "SELECT a.media_file_id FROM ",
            main_audio!(),
            " AS a WHERE a.immersive = 'dts_x' AND NOT ",
            has_eac3!()
        ),
    },
    Rule {
        slug: "truehd-without-eac3",
        name: "TrueHD without an E-AC-3 fallback",
        description: "The main audio is Dolby TrueHD (with or without Atmos), and there's no \
                      E-AC-3 track for devices that can't pass it through, such as Apple TV.",
        severity: Severity::Error,
        insert: findings!(
            "SELECT a.media_file_id FROM ",
            main_audio!(),
            " AS a WHERE a.format = 'true_hd' AND NOT ",
            has_eac3!()
        ),
    },
    Rule {
        slug: "dv-profile-5",
        name: "Dolby Vision profile 5",
        description: "The main video is Dolby Vision profile 5, which has no HDR10 or SDR base \
                      layer: players without Dolby Vision show it in the wrong colors.",
        severity: Severity::Error,
        insert: findings!(
            "SELECT v.media_file_id FROM ",
            main_video!(),
            " AS v WHERE v.dolby_vision_profile = 5"
        ),
    },
    Rule {
        slug: "low-1080p-bitrate",
        name: "Low-bitrate 1080p video",
        description: "The main video is 1080p at 5 Mb/s or less, the mark of a heavily \
                      compressed encode. Video whose bitrate is unknown isn't counted.",
        severity: Severity::Error,
        insert: findings!(
            "SELECT v.media_file_id FROM ",
            main_video!(),
            " AS v WHERE v.width >= 1800 AND v.width < 3000 AND v.bit_rate_bps <= 5000000"
        ),
    },
    Rule {
        slug: "low-2160p-bitrate",
        name: "Low-bitrate 2160p video",
        description: "The main video is 2160p (4K) at 15 Mb/s or less, the mark of a heavily \
                      compressed encode. Video whose bitrate is unknown isn't counted.",
        severity: Severity::Error,
        insert: findings!(
            "SELECT v.media_file_id FROM ",
            main_video!(),
            " AS v WHERE v.width >= 3000 AND v.bit_rate_bps <= 15000000"
        ),
    },
    Rule {
        slug: "missing-audio-language",
        name: "Audio without a language",
        description: "An audio track has no language (or says “undetermined”), so players can't \
                      choose it by language.",
        severity: Severity::Warning,
        insert: findings!("SELECT media_file_id FROM audio_streams WHERE language IS NULL"),
    },
    Rule {
        slug: "missing-subtitle-language",
        name: "Subtitles without a language",
        description: "A subtitle track has no language (or says “undetermined”), so players \
                      can't choose it by language.",
        severity: Severity::Warning,
        insert: findings!("SELECT media_file_id FROM subtitle_streams WHERE language IS NULL"),
    },
    Rule {
        slug: "multiple-default-audio-streams",
        name: "More than one default audio track",
        description: "Several audio tracks are marked default, so which one plays depends on the \
                      player.",
        severity: Severity::Info,
        insert: findings!(
            "SELECT media_file_id FROM audio_streams WHERE is_default = 1 \
                GROUP BY media_file_id HAVING COUNT(*) > 1"
        ),
    },
    Rule {
        slug: "multiple-video-streams",
        name: "More than one video track",
        description: "The file has more than one video track. Cover art doesn't count.",
        severity: Severity::Info,
        insert: findings!(
            "SELECT media_file_id FROM video_streams \
                GROUP BY media_file_id HAVING COUNT(*) > 1"
        ),
    },
];

/// The audit with this slug.
pub fn find(slug: &str) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.slug == slug)
}
