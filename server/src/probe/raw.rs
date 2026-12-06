//! ffprobe's JSON report, as close to the wire as possible.
//!
//! Every field is optional and numbers that ffprobe emits as JSON numbers are
//! read as `i64`, so an odd value from a strange muxer is dealt with in
//! [`super::parse`] rather than failing the whole file here. Nothing in this
//! module interprets anything.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Report {
    #[serde(default)]
    pub format: Format,
    #[serde(default)]
    pub streams: Vec<Stream>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Format {
    pub format_name: Option<String>,
    pub duration: Option<String>,
    pub size: Option<String>,
    pub bit_rate: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Stream {
    pub index: Option<i64>,
    pub codec_type: Option<String>,
    pub codec_name: Option<String>,
    pub profile: Option<String>,
    pub bit_rate: Option<String>,

    // Video
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub bits_per_raw_sample: Option<String>,
    pub pix_fmt: Option<String>,
    pub avg_frame_rate: Option<String>,
    pub color_primaries: Option<String>,
    pub color_space: Option<String>,
    pub color_transfer: Option<String>,
    pub side_data_list: Vec<SideData>,

    // Audio
    pub channels: Option<i64>,
    pub channel_layout: Option<String>,
    pub sample_rate: Option<String>,

    pub disposition: Disposition,
    pub tags: BTreeMap<String, String>,
}

/// Each flag is `0` or `1`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Disposition {
    pub default: i64,
    pub forced: i64,
    pub hearing_impaired: i64,
    pub visual_impaired: i64,
    pub captions: i64,
    pub dub: i64,
    pub original: i64,
    pub attached_pic: i64,
}

/// One entry of a stream's `side_data_list`. Only the Dolby Vision fields are
/// read; other kinds (mastering display, content light level, display matrix)
/// are ignored.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SideData {
    pub side_data_type: Option<String>,
    pub dv_profile: Option<i64>,
    pub dv_level: Option<i64>,
    pub dv_bl_signal_compatibility_id: Option<i64>,
    pub rpu_present_flag: Option<i64>,
    pub el_present_flag: Option<i64>,
    pub bl_present_flag: Option<i64>,
}
