//! What the web app shows for stored values: "HEVC", "1080p", "PGS". The
//! labels for the derived audio and HDR values are those types' `Display`.

use std::fmt;

use serde::Serialize;

/// A video's resolution class, from its width: a film cropped to 1920×800 is
/// still 1080p.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum Resolution {
    #[serde(rename = "2160p")]
    Uhd,
    #[serde(rename = "1080p")]
    FullHd,
    #[serde(rename = "720p")]
    Hd,
    #[serde(rename = "sd")]
    Sd,
}

impl Resolution {
    pub fn of(width: u32) -> Self {
        match width {
            3000.. => Self::Uhd,
            1800.. => Self::FullHd,
            1200.. => Self::Hd,
            _ => Self::Sd,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Uhd => "2160p",
            Self::FullHd => "1080p",
            Self::Hd => "720p",
            Self::Sd => "sd",
        }
    }
}

impl fmt::Display for Resolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Sd => "SD",
            other => other.as_str(),
        })
    }
}

/// ffprobe's codec name for a video track, as people write it.
pub fn video_codec(codec: &str) -> String {
    let known = match codec {
        "hevc" => "HEVC",
        "h264" => "H.264",
        "av1" => "AV1",
        "vp9" => "VP9",
        "vp8" => "VP8",
        "mpeg2video" => "MPEG-2",
        "mpeg4" => "MPEG-4",
        "vc1" => "VC-1",
        other => return other.to_ascii_uppercase(),
    };

    known.to_owned()
}

/// ffprobe's codec name for a subtitle track, as people write it.
pub fn subtitle_codec(codec: &str) -> String {
    let known = match codec {
        "subrip" => "SRT",
        "ass" => "ASS",
        "ssa" => "SSA",
        "hdmv_pgs_subtitle" => "PGS",
        "dvd_subtitle" => "VobSub",
        "dvb_subtitle" => "DVB",
        "mov_text" => "MP4 text",
        "webvtt" => "WebVTT",
        other => return other.to_ascii_uppercase(),
    };

    known.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolution_goes_by_width() {
        assert_eq!(Resolution::of(3840), Resolution::Uhd);
        assert_eq!(Resolution::of(3000), Resolution::Uhd);
        assert_eq!(Resolution::of(1920), Resolution::FullHd);
        assert_eq!(Resolution::of(1280), Resolution::Hd);
        assert_eq!(Resolution::of(720), Resolution::Sd);
        assert_eq!(Resolution::Sd.to_string(), "SD");
        assert_eq!(Resolution::Uhd.to_string(), "2160p");
        assert_eq!(serde_json::to_value(Resolution::Sd).unwrap(), "sd");
    }

    #[test]
    fn test_codec_labels() {
        assert_eq!(video_codec("hevc"), "HEVC");
        assert_eq!(video_codec("h264"), "H.264");
        assert_eq!(video_codec("prores"), "PRORES");
        assert_eq!(subtitle_codec("hdmv_pgs_subtitle"), "PGS");
        assert_eq!(subtitle_codec("eia_608"), "EIA_608");
    }
}
