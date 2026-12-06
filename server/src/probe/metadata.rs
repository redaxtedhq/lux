//! What we keep from an ffprobe report: typed, normalized, and free of
//! ffprobe's quirks.
//!
//! Raw strings (`codec`, `profile`, `channel_layout`, ...) are kept next to the
//! values derived from them, so a rule that turns out wrong can be fixed and
//! re-derived without probing every file again.

use std::fmt;

use serde::{Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetadata {
    pub container: Container,
    pub duration_ms: Option<u64>,
    /// Overall bit rate, in bits per second.
    pub bit_rate_bps: Option<u64>,
    /// Size as ffprobe saw it. The filesystem's answer is authoritative; this is
    /// informational.
    pub size_bytes: Option<u64>,
    /// Real video only: cover art and other attached pictures are left out.
    pub video_streams: Vec<VideoStream>,
    pub audio_streams: Vec<AudioStream>,
    pub subtitle_streams: Vec<SubtitleStream>,
}

/// Serialized as a plain string: `"mkv"`, `"mp4"`, or the demuxer's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Container {
    Mkv,
    Mp4,
    /// The demuxer's name, e.g. `"avi"` for a misnamed file.
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoStream {
    /// Position among all of the file's streams, as ffprobe numbers them.
    pub index: u32,
    pub codec: String,
    pub profile: Option<String>,
    pub width: u32,
    pub height: u32,
    pub bit_depth: Option<u8>,
    pub frame_rate: Option<f64>,
    pub bit_rate_bps: Option<u64>,
    pub pixel_format: Option<String>,
    pub color_primaries: Option<String>,
    pub color_space: Option<String>,
    pub color_transfer: Option<String>,
    pub dolby_vision: Option<DolbyVision>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub disposition: Disposition,
}

/// A Dolby Vision configuration record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DolbyVision {
    /// 5 (no fallback), 7 (Blu-ray, with an enhancement layer), 8 (HDR10, HLG
    /// or SDR fallback), ...
    pub profile: u8,
    pub level: u8,
    /// What a non-Dolby-Vision player sees: 1 = HDR10, 2 = SDR, 4 = HLG,
    /// 0 = nothing usable (profile 5).
    pub compatibility_id: Option<u8>,
    pub has_rpu: Option<bool>,
    pub has_enhancement_layer: Option<bool>,
    pub has_base_layer: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrFormat {
    DolbyVision,
    Hdr10,
    Hlg,
    Sdr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStream {
    pub index: u32,
    /// ffprobe's `codec_name`, e.g. `"eac3"`, `"pcm_s24le"`.
    pub codec: String,
    /// ffprobe's `profile`, e.g. `"DTS-HD MA + DTS:X"`.
    pub profile: Option<String>,
    pub format: AudioFormat,
    pub immersive: Option<ImmersiveAudio>,
    pub channels: Option<u8>,
    /// ffprobe's layout name, e.g. `"5.1(side)"`. See [`AudioStream::layout`].
    pub channel_layout: Option<String>,
    pub sample_rate_hz: Option<u32>,
    pub bit_rate_bps: Option<u64>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub disposition: Disposition,
}

/// The audio codec, at the granularity that matters for a library: which
/// Dolby or DTS tier, and lossless or not.
///
/// Serialized as a plain string: a variant's snake_case name (`"dts_hd_ma"`),
/// or ffprobe's codec name for [`AudioFormat::Other`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioFormat {
    Aac,
    Ac3,
    Eac3,
    TrueHd,
    Dts,
    DtsHdHra,
    DtsHdMa,
    Flac,
    Pcm,
    /// Anything else, by ffprobe's codec name (`"opus"`, `"mp3"`, `"alac"`, ...).
    Other(String),
}

/// Object-based audio carried on top of a regular track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImmersiveAudio {
    DolbyAtmos,
    DtsX,
}

/// A speaker layout, derived from ffprobe's layout name or channel count.
/// Serialized by [`ChannelLayout::as_str`], so a [`ChannelLayout::Channels`]
/// needs its count sent alongside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelLayout {
    Mono,
    Stereo,
    Surround30,
    Surround51,
    Surround71,
    Surround91,
    /// A count without a layout we recognize, or with one that isn't any of
    /// the above (`"hexagonal"` has six channels but isn't 5.1).
    Channels(u8),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleStream {
    pub index: u32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub disposition: Disposition,
}

/// Flags the muxer set on a stream. All default to `false`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Disposition {
    pub default: bool,
    pub forced: bool,
    pub hearing_impaired: bool,
    pub visual_impaired: bool,
    pub captions: bool,
    pub dub: bool,
    pub original: bool,
}

impl VideoStream {
    /// Dolby Vision wins; otherwise the transfer function decides. HDR10+ looks
    /// like HDR10 here: its dynamic metadata lives in frames, not stream headers.
    pub fn hdr_format(&self) -> HdrFormat {
        if self.dolby_vision.is_some() {
            return HdrFormat::DolbyVision;
        }

        match self.color_transfer.as_deref() {
            Some("smpte2084") => HdrFormat::Hdr10,
            Some("arib-std-b67") => HdrFormat::Hlg,
            _ => HdrFormat::Sdr,
        }
    }
}

impl AudioStream {
    pub fn is_lossless(&self) -> bool {
        self.format.is_lossless()
    }

    /// Prefers ffprobe's layout name over the bare channel count. Height
    /// channels collapse onto their bed (`"7.1.4"` is 7.1).
    pub fn layout(&self) -> ChannelLayout {
        const NAMED: [(&str, ChannelLayout); 6] = [
            ("mono", ChannelLayout::Mono),
            ("stereo", ChannelLayout::Stereo),
            ("3.0", ChannelLayout::Surround30),
            ("5.1", ChannelLayout::Surround51),
            ("7.1", ChannelLayout::Surround71),
            ("9.1", ChannelLayout::Surround91),
        ];

        // ffprobe's "6 channels" names a count, not a layout.
        let name = self
            .channel_layout
            .as_deref()
            .filter(|layout| !layout.ends_with(" channels"));

        let named = name.and_then(|name| {
            NAMED
                .iter()
                .find(|(known, _)| contains_ignore_ascii_case(name, known))
                .map(|(_, layout)| *layout)
        });

        if let Some(layout) = named {
            return layout;
        }

        // Six channels are 5.1 only if nothing says otherwise: a named
        // "hexagonal" or "6.0" is six channels without an LFE.
        let unnamed = name.is_none();
        match self.channels {
            Some(1) => ChannelLayout::Mono,
            Some(2) => ChannelLayout::Stereo,
            Some(6) if unnamed => ChannelLayout::Surround51,
            Some(8) if unnamed => ChannelLayout::Surround71,
            Some(count) => ChannelLayout::Channels(count),
            None => ChannelLayout::Unknown,
        }
    }
}

impl AudioFormat {
    /// Lossless codecs ffmpeg knows, beyond the ones with their own variant.
    /// WavPack isn't one: it has lossy and hybrid modes that ffprobe doesn't
    /// tell apart.
    const OTHER_LOSSLESS: [&str; 6] = ["alac", "ape", "mlp", "shorten", "tak", "tta"];

    pub fn is_lossless(&self) -> bool {
        match self {
            Self::TrueHd | Self::DtsHdMa | Self::Flac | Self::Pcm => true,
            Self::Aac | Self::Ac3 | Self::Eac3 | Self::Dts | Self::DtsHdHra => false,
            Self::Other(codec) => Self::OTHER_LOSSLESS.contains(&codec.as_str()),
        }
    }
}

impl Container {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Mkv => "mkv",
            Self::Mp4 => "mp4",
            Self::Other(name) => name,
        }
    }
}

impl AudioFormat {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Aac => "aac",
            Self::Ac3 => "ac3",
            Self::Eac3 => "eac3",
            Self::TrueHd => "true_hd",
            Self::Dts => "dts",
            Self::DtsHdHra => "dts_hd_hra",
            Self::DtsHdMa => "dts_hd_ma",
            Self::Flac => "flac",
            Self::Pcm => "pcm",
            Self::Other(codec) => codec,
        }
    }
}

impl HdrFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DolbyVision => "dolby_vision",
            Self::Hdr10 => "hdr10",
            Self::Hlg => "hlg",
            Self::Sdr => "sdr",
        }
    }
}

impl ImmersiveAudio {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DolbyAtmos => "dolby_atmos",
            Self::DtsX => "dts_x",
        }
    }
}

impl ChannelLayout {
    /// `"other"` for [`ChannelLayout::Channels`]: the count is stored on its
    /// own.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mono => "mono",
            Self::Stereo => "stereo",
            Self::Surround30 => "surround_30",
            Self::Surround51 => "surround_51",
            Self::Surround71 => "surround_71",
            Self::Surround91 => "surround_91",
            Self::Channels(_) => "other",
            Self::Unknown => "unknown",
        }
    }
}

/// Reading back what `as_str` stored.
impl Container {
    pub fn from_stored(text: &str) -> Self {
        match text {
            "mkv" => Self::Mkv,
            "mp4" => Self::Mp4,
            name => Self::Other(name.to_owned()),
        }
    }
}

impl AudioFormat {
    pub fn from_stored(text: &str) -> Self {
        match text {
            "aac" => Self::Aac,
            "ac3" => Self::Ac3,
            "eac3" => Self::Eac3,
            "true_hd" => Self::TrueHd,
            "dts" => Self::Dts,
            "dts_hd_hra" => Self::DtsHdHra,
            "dts_hd_ma" => Self::DtsHdMa,
            "flac" => Self::Flac,
            "pcm" => Self::Pcm,
            codec => Self::Other(codec.to_owned()),
        }
    }
}

impl HdrFormat {
    pub const ALL: [Self; 4] = [Self::DolbyVision, Self::Hdr10, Self::Hlg, Self::Sdr];

    pub fn from_stored(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|format| format.as_str() == text)
    }
}

impl ImmersiveAudio {
    pub fn from_stored(text: &str) -> Option<Self> {
        [Self::DolbyAtmos, Self::DtsX]
            .into_iter()
            .find(|immersive| immersive.as_str() == text)
    }
}

impl ChannelLayout {
    /// `channels` is the count stored beside an `"other"` layout.
    pub fn from_stored(text: &str, channels: Option<u8>) -> Option<Self> {
        Some(match text {
            "mono" => Self::Mono,
            "stereo" => Self::Stereo,
            "surround_30" => Self::Surround30,
            "surround_51" => Self::Surround51,
            "surround_71" => Self::Surround71,
            "surround_91" => Self::Surround91,
            "other" => channels.map_or(Self::Unknown, Self::Channels),
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }
}

/// Enums go on the wire (and into the database) as their `as_str`, so there's
/// one spelling of each value.
macro_rules! serialize_as_str {
    ($($name:ty),*) => {$(
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }
    )*};
}

serialize_as_str!(
    Container,
    AudioFormat,
    HdrFormat,
    ImmersiveAudio,
    ChannelLayout
);

impl fmt::Display for Container {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mkv => f.write_str("MKV"),
            Self::Mp4 => f.write_str("MP4"),
            Self::Other(name) => f.write_str(&name.to_ascii_uppercase()),
        }
    }
}

impl fmt::Display for HdrFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DolbyVision => "Dolby Vision",
            Self::Hdr10 => "HDR10",
            Self::Hlg => "HLG",
            Self::Sdr => "SDR",
        })
    }
}

impl fmt::Display for AudioFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Aac => f.write_str("AAC"),
            Self::Ac3 => f.write_str("AC-3"),
            Self::Eac3 => f.write_str("E-AC-3"),
            Self::TrueHd => f.write_str("TrueHD"),
            Self::Dts => f.write_str("DTS"),
            Self::DtsHdHra => f.write_str("DTS-HD HRA"),
            Self::DtsHdMa => f.write_str("DTS-HD MA"),
            Self::Flac => f.write_str("FLAC"),
            Self::Pcm => f.write_str("PCM"),
            Self::Other(codec) => f.write_str(&codec.to_ascii_uppercase()),
        }
    }
}

impl fmt::Display for ImmersiveAudio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DolbyAtmos => "Dolby Atmos",
            Self::DtsX => "DTS:X",
        })
    }
}

impl fmt::Display for ChannelLayout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mono => f.write_str("Mono"),
            Self::Stereo => f.write_str("Stereo"),
            Self::Surround30 => f.write_str("3.0"),
            Self::Surround51 => f.write_str("5.1"),
            Self::Surround71 => f.write_str("7.1"),
            Self::Surround91 => f.write_str("9.1"),
            Self::Channels(count) => write!(f, "{count} channels"),
            Self::Unknown => f.write_str("Unknown"),
        }
    }
}

/// Case-insensitive `contains` for an ASCII needle, without allocating.
pub(super) fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    needle.is_empty()
        || haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(channel_layout: Option<&str>, channels: Option<u8>) -> AudioStream {
        AudioStream {
            index: 1,
            codec: "ac3".into(),
            profile: None,
            format: AudioFormat::Ac3,
            immersive: None,
            channels,
            channel_layout: channel_layout.map(Into::into),
            sample_rate_hz: None,
            bit_rate_bps: None,
            language: None,
            title: None,
            disposition: Disposition::default(),
        }
    }

    fn video(color_transfer: Option<&str>, dolby_vision: Option<DolbyVision>) -> VideoStream {
        VideoStream {
            index: 0,
            codec: "hevc".into(),
            profile: None,
            width: 3840,
            height: 2160,
            bit_depth: Some(10),
            frame_rate: None,
            bit_rate_bps: None,
            pixel_format: None,
            color_primaries: Some("bt2020".into()),
            color_space: None,
            color_transfer: color_transfer.map(Into::into),
            dolby_vision,
            language: None,
            title: None,
            disposition: Disposition::default(),
        }
    }

    #[test]
    fn test_layout_prefers_the_name_over_the_count() {
        for (name, count, expected) in [
            (Some("5.1(side)"), Some(6), ChannelLayout::Surround51),
            (Some("7.1(wide)"), Some(8), ChannelLayout::Surround71),
            (Some("Stereo"), Some(6), ChannelLayout::Stereo),
            (Some("7.1.4"), Some(12), ChannelLayout::Surround71),
            (Some("downmix"), Some(2), ChannelLayout::Stereo),
            (Some("quad"), Some(4), ChannelLayout::Channels(4)),
            (Some("hexagonal"), Some(6), ChannelLayout::Channels(6)),
            (Some("6.0"), Some(6), ChannelLayout::Channels(6)),
            (Some("octagonal"), Some(8), ChannelLayout::Channels(8)),
            (Some("6 channels"), Some(6), ChannelLayout::Surround51),
            (Some("8 channels"), Some(8), ChannelLayout::Surround71),
            (None, Some(8), ChannelLayout::Surround71),
            (None, Some(1), ChannelLayout::Mono),
            (None, None, ChannelLayout::Unknown),
            (Some("hexadecagonal"), None, ChannelLayout::Unknown),
        ] {
            assert_eq!(audio(name, count).layout(), expected, "{name:?} {count:?}");
        }
    }

    #[test]
    fn test_hdr_format() {
        let dv = DolbyVision {
            profile: 8,
            level: 6,
            compatibility_id: Some(1),
            has_rpu: Some(true),
            has_enhancement_layer: Some(false),
            has_base_layer: Some(true),
        };

        assert_eq!(
            video(Some("smpte2084"), Some(dv)).hdr_format(),
            HdrFormat::DolbyVision
        );
        assert_eq!(
            video(Some("smpte2084"), None).hdr_format(),
            HdrFormat::Hdr10
        );
        assert_eq!(
            video(Some("arib-std-b67"), None).hdr_format(),
            HdrFormat::Hlg
        );
        assert_eq!(video(Some("bt709"), None).hdr_format(), HdrFormat::Sdr);
        assert_eq!(video(None, None).hdr_format(), HdrFormat::Sdr);
    }

    #[test]
    fn test_lossless_formats() {
        for format in [
            AudioFormat::TrueHd,
            AudioFormat::DtsHdMa,
            AudioFormat::Flac,
            AudioFormat::Pcm,
            AudioFormat::Other("mlp".into()),
            AudioFormat::Other("alac".into()),
        ] {
            assert!(format.is_lossless(), "{format:?}");
        }

        for format in [
            AudioFormat::Aac,
            AudioFormat::Ac3,
            AudioFormat::Eac3,
            AudioFormat::Dts,
            AudioFormat::DtsHdHra,
            AudioFormat::Other("opus".into()),
            AudioFormat::Other("wavpack".into()),
        ] {
            assert!(!format.is_lossless(), "{format:?}");
        }
    }

    /// Enum values on the wire are plain strings, including the open-ended
    /// `Other` variants.
    #[test]
    fn test_classifications_serialize_as_strings() {
        use serde_json::{json, to_value};

        assert_eq!(to_value(Container::Mkv).unwrap(), json!("mkv"));
        assert_eq!(
            to_value(Container::Other("avi".into())).unwrap(),
            json!("avi")
        );
        assert_eq!(to_value(AudioFormat::DtsHdMa).unwrap(), json!("dts_hd_ma"));
        assert_eq!(to_value(AudioFormat::TrueHd).unwrap(), json!("true_hd"));
        assert_eq!(
            to_value(AudioFormat::Other("opus".into())).unwrap(),
            json!("opus")
        );
    }

    #[test]
    fn test_stored_values_read_back() {
        let formats = [
            AudioFormat::Aac,
            AudioFormat::Ac3,
            AudioFormat::Eac3,
            AudioFormat::TrueHd,
            AudioFormat::Dts,
            AudioFormat::DtsHdHra,
            AudioFormat::DtsHdMa,
            AudioFormat::Flac,
            AudioFormat::Pcm,
            AudioFormat::Other("opus".into()),
        ];
        for format in formats {
            assert_eq!(AudioFormat::from_stored(format.as_str()), format);
        }
        for container in [
            Container::Mkv,
            Container::Mp4,
            Container::Other("avi".into()),
        ] {
            assert_eq!(Container::from_stored(container.as_str()), container);
        }
        for format in HdrFormat::ALL {
            assert_eq!(HdrFormat::from_stored(format.as_str()), Some(format));
        }
        for immersive in [ImmersiveAudio::DolbyAtmos, ImmersiveAudio::DtsX] {
            assert_eq!(
                ImmersiveAudio::from_stored(immersive.as_str()),
                Some(immersive)
            );
        }
        let layouts = [
            ChannelLayout::Mono,
            ChannelLayout::Stereo,
            ChannelLayout::Surround30,
            ChannelLayout::Surround51,
            ChannelLayout::Surround71,
            ChannelLayout::Surround91,
            ChannelLayout::Channels(6),
            ChannelLayout::Unknown,
        ];
        for layout in layouts {
            assert_eq!(
                ChannelLayout::from_stored(layout.as_str(), Some(6)),
                Some(layout)
            );
        }
        assert_eq!(
            ChannelLayout::from_stored("other", None),
            Some(ChannelLayout::Unknown)
        );
        assert_eq!(HdrFormat::from_stored("hdr10+"), None);
    }
}
