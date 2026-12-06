//! The rules that turn an ffprobe report into [`MediaMetadata`].
//!
//! ffprobe writes almost every number as a string, says "unknown" by leaving a
//! key out, writing `"N/A"`, or writing `0`, and varies by muxer in where it
//! puts things. Each rule below absorbs one of those quirks. Changing a rule
//! changes stored values, so bump [`super::PARSER_VERSION`] when you do.

use std::str::FromStr;

use super::metadata::{
    AudioFormat, AudioStream, Container, Disposition, DolbyVision, ImmersiveAudio, MediaMetadata,
    SubtitleStream, VideoStream, contains_ignore_ascii_case,
};
use super::raw;

/// Parses ffprobe's JSON (`-print_format json -show_format -show_streams`).
///
/// Fails only when the input doesn't have the shape of an ffprobe report:
/// malformed JSON, or a field of the wrong JSON type. Missing, empty, `"N/A"`
/// and out-of-range values become `None`, and streams we don't model (data,
/// attachments) are skipped.
pub fn parse(json: &[u8]) -> Result<MediaMetadata, serde_json::Error> {
    let report: raw::Report = serde_json::from_slice(json)?;

    Ok(metadata(report))
}

fn metadata(report: raw::Report) -> MediaMetadata {
    let mut metadata = MediaMetadata {
        container: container(report.format.format_name.as_deref()),
        duration_ms: duration_ms(report.format.duration.as_deref()),
        bit_rate_bps: number(report.format.bit_rate.as_deref()).filter(|&bps| bps > 0),
        size_bytes: number(report.format.size.as_deref()),
        video_streams: Vec::new(),
        audio_streams: Vec::new(),
        subtitle_streams: Vec::new(),
    };

    for stream in report.streams {
        match stream.codec_type.as_deref() {
            // Cover art shows up as a one-frame video stream. It isn't video.
            Some("video") if stream.disposition.attached_pic == 0 => {
                metadata.video_streams.push(video(stream));
            }
            Some("audio") => metadata.audio_streams.push(audio(stream)),
            Some("subtitle") => metadata.subtitle_streams.push(subtitle(stream)),
            _ => {}
        }
    }

    metadata
}

fn video(stream: raw::Stream) -> VideoStream {
    VideoStream {
        index: index(&stream),
        bit_rate_bps: bit_rate(&stream),
        bit_depth: number(stream.bits_per_raw_sample.as_deref())
            .filter(|&bits| bits > 0)
            .or_else(|| bit_depth_from_pixel_format(stream.pix_fmt.as_deref()?)),
        frame_rate: frame_rate(stream.avg_frame_rate.as_deref()),
        width: clamp(stream.width).unwrap_or(0),
        height: clamp(stream.height).unwrap_or(0),
        dolby_vision: stream.side_data_list.iter().find_map(dolby_vision),
        language: language(&stream),
        title: title(&stream),
        disposition: disposition(&stream.disposition),
        codec: codec(stream.codec_name),
        profile: text(stream.profile),
        pixel_format: text(stream.pix_fmt),
        color_primaries: text(stream.color_primaries),
        color_space: text(stream.color_space),
        color_transfer: text(stream.color_transfer),
    }
}

fn audio(stream: raw::Stream) -> AudioStream {
    let codec = codec(stream.codec_name.clone());
    let profile = text(stream.profile.clone());

    AudioStream {
        index: index(&stream),
        format: audio_format(&codec, profile.as_deref()),
        immersive: immersive_audio(&codec, profile.as_deref()),
        channels: clamp(stream.channels),
        sample_rate_hz: number(stream.sample_rate.as_deref()),
        bit_rate_bps: bit_rate(&stream),
        language: language(&stream),
        title: title(&stream),
        disposition: disposition(&stream.disposition),
        channel_layout: text(stream.channel_layout),
        codec,
        profile,
    }
}

fn subtitle(stream: raw::Stream) -> SubtitleStream {
    SubtitleStream {
        index: index(&stream),
        language: language(&stream),
        title: title(&stream),
        disposition: disposition(&stream.disposition),
        codec: codec(stream.codec_name),
    }
}

// ── Values ──────────────────────────────────────────────────────────────────

/// A trimmed string, or `None` for empty and `"N/A"`.
fn text(value: Option<String>) -> Option<String> {
    let value = value?;
    let trimmed = value.trim();

    (!trimmed.is_empty() && trimmed != "N/A").then(|| trimmed.to_owned())
}

/// A number ffprobe wrote as a string. Anything that doesn't parse is unknown.
fn number<T: FromStr>(value: Option<&str>) -> Option<T> {
    value?.trim().parse().ok()
}

/// A JSON number that should fit in a smaller type. Out of range is unknown.
fn clamp<T: TryFrom<i64>>(value: Option<i64>) -> Option<T> {
    value.and_then(|value| T::try_from(value).ok())
}

fn codec(name: Option<String>) -> String {
    text(name).map_or_else(|| "unknown".into(), |name| name.to_ascii_lowercase())
}

fn index(stream: &raw::Stream) -> u32 {
    clamp(stream.index).unwrap_or(0)
}

fn disposition(flags: &raw::Disposition) -> Disposition {
    let set = |flag: i64| flag != 0;

    Disposition {
        default: set(flags.default),
        forced: set(flags.forced),
        hearing_impaired: set(flags.hearing_impaired),
        visual_impaired: set(flags.visual_impaired),
        captions: set(flags.captions),
        dub: set(flags.dub),
        original: set(flags.original),
    }
}

fn tag<'a>(stream: &'a raw::Stream, name: &str) -> Option<&'a str> {
    stream
        .tags
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn title(stream: &raw::Stream) -> Option<String> {
    text(tag(stream, "title").map(Into::into))
}

/// Lowercased. `und` ("undetermined") is what muxers write when nobody set a
/// language, so it counts as no language at all.
fn language(stream: &raw::Stream) -> Option<String> {
    text(tag(stream, "language").map(Into::into))
        .map(|language| language.to_ascii_lowercase())
        .filter(|language| language != "und")
}

/// The stream's own bit rate, else the `BPS` statistics tag mkvmerge writes
/// (sometimes as `BPS-eng`). Zero means "not measured", so it falls through to
/// the next candidate like a missing value does.
fn bit_rate(stream: &raw::Stream) -> Option<u64> {
    let measured = |value: &str| number(Some(value)).filter(|&bps: &u64| bps > 0);

    let tagged = || {
        let plain = stream.tags.get("BPS").into_iter();
        let suffixed = stream
            .tags
            .iter()
            .filter(|(key, _)| key.starts_with("BPS-"))
            .map(|(_, value)| value);

        plain.chain(suffixed).find_map(|value| measured(value))
    };

    stream
        .bit_rate
        .as_deref()
        .and_then(measured)
        .or_else(tagged)
}

/// ffprobe gives the demuxer's alias list, not the file's container:
/// `"matroska,webm"` for MKV and `"mov,mp4,m4a,3gp,3g2,mj2"` for anything
/// ISO-BMFF.
fn container(format_name: Option<&str>) -> Container {
    let names: Vec<&str> = format_name
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();

    if names.contains(&"matroska") {
        Container::Mkv
    } else if names.contains(&"mp4") || names.contains(&"mov") {
        Container::Mp4
    } else {
        Container::Other(
            names
                .first()
                .map_or("unknown", |name| name)
                .to_ascii_lowercase(),
        )
    }
}

fn duration_ms(seconds: Option<&str>) -> Option<u64> {
    let seconds: f64 = number(seconds)?;
    let ms = (seconds * 1000.0).round();

    // `as` saturates, so anything a u64 can't hold has to be turned away
    // first. 2^64 itself is the first value past the end.
    #[allow(clippy::cast_precision_loss)]
    let in_range = ms.is_finite() && ms >= 0.0 && ms < u64::MAX as f64;

    // Whole, non-negative and in range, so nothing is lost.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    in_range.then_some(ms as u64)
}

/// `"24000/1001"`, `"25/1"` or `"23.976"`. `"0/0"` means unknown.
fn frame_rate(value: Option<&str>) -> Option<f64> {
    let value = value?.trim();

    let rate = match value.split_once('/') {
        Some((numerator, denominator)) => {
            let numerator: f64 = numerator.parse().ok()?;
            let denominator: f64 = denominator.parse().ok()?;
            (denominator != 0.0).then(|| numerator / denominator)?
        }
        None => value.parse().ok()?,
    };

    (rate.is_finite() && rate > 0.0).then_some(rate)
}

/// HEVC streams often leave `bits_per_raw_sample` out, but the pixel format
/// says it: `yuv420p10le` is 10-bit, plain `yuv420p` is 8-bit.
fn bit_depth_from_pixel_format(pixel_format: &str) -> Option<u8> {
    let pixel_format = pixel_format.to_ascii_lowercase();

    for (marker, depth) in [
        ("p16", 16),
        ("p14", 14),
        ("p12", 12),
        ("p10", 10),
        ("p9", 9),
    ] {
        if pixel_format.contains(marker) {
            return Some(depth);
        }
    }

    let eight_bit = [
        "yuv420p", "yuvj420p", "yuv422p", "yuvj422p", "yuv444p", "yuvj444p", "nv12",
    ];
    eight_bit.contains(&pixel_format.as_str()).then_some(8)
}

fn dolby_vision(side_data: &raw::SideData) -> Option<DolbyVision> {
    if side_data.side_data_type.as_deref() != Some("DOVI configuration record") {
        return None;
    }

    let flag = |value: Option<i64>| value.map(|value| value != 0);

    Some(DolbyVision {
        profile: clamp(side_data.dv_profile)?,
        level: clamp(side_data.dv_level)?,
        compatibility_id: clamp(side_data.dv_bl_signal_compatibility_id),
        has_rpu: flag(side_data.rpu_present_flag),
        has_enhancement_layer: flag(side_data.el_present_flag),
        has_base_layer: flag(side_data.bl_present_flag),
    })
}

fn audio_format(codec: &str, profile: Option<&str>) -> AudioFormat {
    let profile_has = |needle: &str| profile.is_some_and(|p| contains_ignore_ascii_case(p, needle));

    match codec {
        "aac" => AudioFormat::Aac,
        "ac3" => AudioFormat::Ac3,
        "eac3" => AudioFormat::Eac3,
        "truehd" => AudioFormat::TrueHd,
        // DTS:X rides on DTS-HD MA ("DTS-HD MA + DTS:X"), so the tier is read
        // separately from the immersive extension.
        "dts" if profile_has("dts-hd ma") => AudioFormat::DtsHdMa,
        "dts" if profile_has("dts-hd hra") => AudioFormat::DtsHdHra,
        "dts" => AudioFormat::Dts,
        "flac" => AudioFormat::Flac,
        // ffmpeg never says plain "pcm": it's pcm_s16le, pcm_bluray, ... A-law
        // and mu-law are lossy telephone codecs, not PCM in the sense we mean.
        pcm if pcm.starts_with("pcm_") && !matches!(pcm, "pcm_alaw" | "pcm_mulaw" | "pcm_vidc") => {
            AudioFormat::Pcm
        }
        other => AudioFormat::Other(other.to_owned()),
    }
}

/// Atmos is advertised in the profile of Dolby codecs only, DTS:X in DTS's.
/// Some files (older ffprobe, some muxers) don't advertise either, and then we
/// can't know.
fn immersive_audio(codec: &str, profile: Option<&str>) -> Option<ImmersiveAudio> {
    let profile = profile?;

    match codec {
        "eac3" | "truehd" if contains_ignore_ascii_case(profile, "atmos") => {
            Some(ImmersiveAudio::DolbyAtmos)
        }
        "dts"
            if contains_ignore_ascii_case(profile, "dts:x")
                || contains_ignore_ascii_case(profile, "dts-x") =>
        {
            Some(ImmersiveAudio::DtsX)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse_json(value: serde_json::Value) -> MediaMetadata {
        parse(value.to_string().as_bytes()).expect("valid JSON should parse")
    }

    fn stream(value: serde_json::Value) -> raw::Stream {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn test_only_reports_of_the_wrong_shape_fail() {
        assert!(parse(b"not json").is_err());

        // ffprobe never writes these, so they aren't worth tolerating.
        assert!(parse(br#"{"streams": [{"channels": "two"}]}"#).is_err());
        assert!(parse(br#"{"streams": [{"channels": 9223372036854775808}]}"#).is_err());

        let empty = parse_json(json!({}));
        assert_eq!(empty.container, Container::Other("unknown".into()));
        assert!(empty.video_streams.is_empty());
    }

    #[test]
    fn test_format_unknowns_become_none() {
        let metadata = parse_json(json!({
            "format": { "bit_rate": "N/A", "duration": "N/A", "size": "N/A", "format_name": "" }
        }));

        assert_eq!(metadata.bit_rate_bps, None);
        assert_eq!(metadata.duration_ms, None);
        assert_eq!(metadata.size_bytes, None);
    }

    #[test]
    fn test_sizes_beyond_32_bits_survive() {
        let metadata = parse_json(json!({ "format": { "size": "37536900051" } }));

        assert_eq!(metadata.size_bytes, Some(37_536_900_051));
    }

    #[test]
    fn test_duration_is_rounded_to_milliseconds() {
        assert_eq!(duration_ms(Some("5527.583000")), Some(5_527_583));
        assert_eq!(duration_ms(Some("5.7585499")), Some(5_759));
        assert_eq!(duration_ms(Some("-1")), None);
        assert_eq!(duration_ms(Some("nan")), None);
        assert_eq!(duration_ms(Some("0")), Some(0));
        // Past what a u64 of milliseconds holds: unknown, not u64::MAX.
        assert_eq!(duration_ms(Some("18446744073709552")), None);
        assert_eq!(duration_ms(Some("1e308")), None);
    }

    #[test]
    fn test_container() {
        assert_eq!(container(Some("matroska,webm")), Container::Mkv);
        assert_eq!(container(Some("mov,mp4,m4a,3gp,3g2,mj2")), Container::Mp4);
        assert_eq!(container(Some(" avi ")), Container::Other("avi".into()));
        assert_eq!(container(Some(",,")), Container::Other("unknown".into()));
        assert_eq!(container(None), Container::Other("unknown".into()));
    }

    #[test]
    fn test_streams_we_dont_model_are_skipped() {
        let metadata = parse_json(json!({
            "streams": [
                { "index": 0, "codec_type": "video", "codec_name": "h264" },
                { "index": 1, "codec_type": "audio", "codec_name": "aac" },
                { "index": 2, "codec_type": "attachment", "codec_name": "ttf" },
                { "index": 3, "codec_type": "data" },
                { "index": 4 },
            ]
        }));

        assert_eq!(metadata.video_streams.len(), 1);
        assert_eq!(metadata.audio_streams.len(), 1);
        assert!(metadata.subtitle_streams.is_empty());
    }

    #[test]
    fn test_cover_art_is_not_a_video_stream() {
        let metadata = parse_json(json!({
            "streams": [
                { "index": 0, "codec_type": "video", "codec_name": "hevc" },
                { "index": 3, "codec_type": "video", "codec_name": "mjpeg",
                  "disposition": { "attached_pic": 1 } },
            ]
        }));

        assert_eq!(metadata.video_streams.len(), 1);
        assert_eq!(metadata.video_streams[0].codec, "hevc");
    }

    #[test]
    fn test_odd_numbers_dont_fail_the_file() {
        let metadata = parse_json(json!({
            "streams": [
                { "index": -1, "codec_type": "audio", "codec_name": "aac", "channels": 300 },
                { "index": 1, "codec_type": "video", "codec_name": "h264", "width": -5 },
            ]
        }));

        assert_eq!(metadata.audio_streams[0].index, 0);
        assert_eq!(metadata.audio_streams[0].channels, None);
        assert_eq!(metadata.video_streams[0].width, 0);
    }

    #[test]
    fn test_text_fields_are_trimmed_and_blank_is_none() {
        assert_eq!(text(Some("  Main 10 ".into())).as_deref(), Some("Main 10"));
        assert_eq!(text(Some("".into())), None);
        assert_eq!(text(Some("   ".into())), None);
        assert_eq!(text(Some("N/A".into())), None);
        assert_eq!(text(None), None);
    }

    #[test]
    fn test_language_is_normalized() {
        let language_of = |value: &str| language(&stream(json!({ "tags": { "language": value } })));

        assert_eq!(language_of(" ENG ").as_deref(), Some("eng"));
        assert_eq!(language_of("und"), None);
        assert_eq!(language_of("N/A"), None);
        assert_eq!(language_of(""), None);
        assert_eq!(language(&stream(json!({}))), None);
    }

    #[test]
    fn test_tag_names_are_case_insensitive() {
        let tagged = stream(json!({ "tags": { "TITLE": "Commentary", "LANGUAGE": "fre" } }));

        assert_eq!(title(&tagged).as_deref(), Some("Commentary"));
        assert_eq!(language(&tagged).as_deref(), Some("fre"));
    }

    #[test]
    fn test_bit_rate_falls_back_to_bps_tags() {
        let bit_rate_of = |value: serde_json::Value| bit_rate(&stream(value));

        assert_eq!(bit_rate_of(json!({ "bit_rate": "640000" })), Some(640_000));
        assert_eq!(
            bit_rate_of(json!({ "tags": { "BPS": "5273959" } })),
            Some(5_273_959)
        );
        assert_eq!(
            bit_rate_of(json!({ "tags": { "BPS-eng": "17061762" } })),
            Some(17_061_762)
        );
        assert_eq!(
            bit_rate_of(json!({ "bit_rate": "N/A", "tags": { "BPS": "2048000" } })),
            Some(2_048_000)
        );
        assert_eq!(
            bit_rate_of(json!({ "bit_rate": "500000", "tags": { "BPS": "999999" } })),
            Some(500_000)
        );
        // Zero is "not measured", not a real rate.
        assert_eq!(bit_rate_of(json!({ "tags": { "BPS": "0" } })), None);
        assert_eq!(bit_rate_of(json!({ "bit_rate": "0" })), None);
        assert_eq!(bit_rate_of(json!({})), None);
        // An unmeasured value doesn't hide a measured one behind it.
        assert_eq!(
            bit_rate_of(json!({ "bit_rate": "0", "tags": { "BPS": "2048000" } })),
            Some(2_048_000)
        );
        assert_eq!(
            bit_rate_of(json!({ "tags": { "BPS": "0", "BPS-eng": "17061762" } })),
            Some(17_061_762)
        );
        assert_eq!(
            bit_rate_of(json!({ "tags": { "BPS": "N/A", "BPS-eng": "17061762" } })),
            Some(17_061_762)
        );
    }

    #[test]
    fn test_frame_rate() {
        assert_eq!(frame_rate(Some("25/1")), Some(25.0));
        assert_eq!(frame_rate(Some("24000/1001")), Some(24_000.0 / 1001.0));
        assert_eq!(frame_rate(Some("23.976")), Some(23.976));
        assert_eq!(frame_rate(Some("0/0")), None);
        assert_eq!(frame_rate(Some("N/A")), None);
        assert_eq!(frame_rate(None), None);
    }

    #[test]
    fn test_bit_depth_falls_back_to_the_pixel_format() {
        let depth_of = |value: serde_json::Value| video(stream(value)).bit_depth;

        assert_eq!(depth_of(json!({ "bits_per_raw_sample": "8" })), Some(8));
        assert_eq!(depth_of(json!({ "pix_fmt": "yuv420p10le" })), Some(10));
        assert_eq!(depth_of(json!({ "pix_fmt": "yuv420p12le" })), Some(12));
        assert_eq!(depth_of(json!({ "pix_fmt": "yuv420p" })), Some(8));
        assert_eq!(depth_of(json!({ "pix_fmt": "rgb24" })), None);
        assert_eq!(
            depth_of(json!({ "bits_per_raw_sample": "0", "pix_fmt": "yuv420p10le" })),
            Some(10)
        );
        assert_eq!(depth_of(json!({ "bits_per_raw_sample": "0" })), None);
        assert_eq!(depth_of(json!({})), None);
    }

    #[test]
    fn test_dolby_vision() {
        let record = |value: serde_json::Value| {
            video(stream(json!({ "side_data_list": [value] }))).dolby_vision
        };

        assert_eq!(
            record(json!({
                "side_data_type": "DOVI configuration record",
                "dv_profile": 8, "dv_level": 6, "dv_bl_signal_compatibility_id": 1,
                "rpu_present_flag": 1, "el_present_flag": 0, "bl_present_flag": 1,
            })),
            Some(DolbyVision {
                profile: 8,
                level: 6,
                compatibility_id: Some(1),
                has_rpu: Some(true),
                has_enhancement_layer: Some(false),
                has_base_layer: Some(true),
            })
        );

        // Profile and level define the variant; without them there's nothing to say.
        assert_eq!(
            record(json!({ "side_data_type": "DOVI configuration record", "dv_level": 6 })),
            None
        );
        assert_eq!(
            record(json!({ "side_data_type": "Mastering display metadata" })),
            None
        );
    }

    #[test]
    fn test_audio_format_dts_tiers() {
        for (profile, format) in [
            (None, AudioFormat::Dts),
            (Some("DTS"), AudioFormat::Dts),
            (Some("DTS-ES"), AudioFormat::Dts),
            (Some("DTS Express"), AudioFormat::Dts),
            (Some("DTS-HD HRA"), AudioFormat::DtsHdHra),
            (Some("DTS-HD MA"), AudioFormat::DtsHdMa),
            (Some("DTS-HD MA + DTS:X"), AudioFormat::DtsHdMa),
            (Some("DTS-HD MA + DTS:X IMAX"), AudioFormat::DtsHdMa),
        ] {
            assert_eq!(audio_format("dts", profile), format, "{profile:?}");
        }
    }

    #[test]
    fn test_audio_format_other_codecs() {
        for (codec, format) in [
            ("aac", AudioFormat::Aac),
            ("ac3", AudioFormat::Ac3),
            ("eac3", AudioFormat::Eac3),
            ("truehd", AudioFormat::TrueHd),
            ("flac", AudioFormat::Flac),
            ("pcm_s24le", AudioFormat::Pcm),
            ("pcm_bluray", AudioFormat::Pcm),
            ("pcm_alaw", AudioFormat::Other("pcm_alaw".into())),
            ("opus", AudioFormat::Other("opus".into())),
        ] {
            assert_eq!(audio_format(codec, None), format, "{codec}");
        }
    }

    #[test]
    fn test_immersive_audio() {
        for (codec, profile, expected) in [
            (
                "eac3",
                Some("Dolby Digital Plus + Dolby Atmos"),
                Some(ImmersiveAudio::DolbyAtmos),
            ),
            (
                "truehd",
                Some("Dolby TrueHD + Dolby Atmos"),
                Some(ImmersiveAudio::DolbyAtmos),
            ),
            ("eac3", Some("Dolby Digital Plus"), None),
            ("truehd", None, None),
            ("dts", Some("DTS-HD MA + DTS:X"), Some(ImmersiveAudio::DtsX)),
            ("dts", Some("dts-hd ma + dts-x"), Some(ImmersiveAudio::DtsX)),
            ("dts", Some("DTS-HD MA"), None),
            // DTS never advertises itself as Atmos.
            ("dts", Some("DTS-HD MA + Dolby Atmos"), None),
        ] {
            assert_eq!(
                immersive_audio(codec, profile),
                expected,
                "{codec} {profile:?}"
            );
        }
    }

    #[test]
    fn test_codec_names_are_lowercased() {
        let metadata = parse_json(json!({
            "streams": [{ "index": 1, "codec_type": "audio", "codec_name": "EAC3",
                          "profile": "Dolby Digital Plus + Dolby Atmos" }]
        }));

        let audio = &metadata.audio_streams[0];
        assert_eq!(audio.codec, "eac3");
        assert_eq!(audio.format, AudioFormat::Eac3);
        assert_eq!(audio.immersive, Some(ImmersiveAudio::DolbyAtmos));
    }

    #[test]
    fn test_disposition_flags() {
        let flags = disposition(&raw::Disposition {
            default: 1,
            forced: 1,
            hearing_impaired: 1,
            captions: 0,
            ..Default::default()
        });

        assert!(flags.default && flags.forced && flags.hearing_impaired);
        assert!(!flags.captions && !flags.dub);
    }
}
