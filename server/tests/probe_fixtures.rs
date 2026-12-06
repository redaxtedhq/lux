//! Parsing real ffprobe reports (captured with ffprobe 8.1.1 from real files).
//!
//! The snapshots pin the full parsed output of each fixture. The tests below
//! them spell out the facts the audits depend on, so a snapshot change that
//! breaks one fails loudly instead of being accepted along with the rest.

use std::path::Path;

use lux::probe::{
    AudioFormat, ChannelLayout, Container, DolbyVision, HdrFormat, ImmersiveAudio, MediaMetadata,
    parse,
};

const FIXTURES: [&str; 10] = [
    "h264_aac_mp4",
    "h264_ac3_5_1_eng",
    "h264_ac3_5_1_kor",
    "h264_dtshdma_7_1_eng",
    "h264_eac3_2_0_eng",
    "h264_eac3_5_1_eng",
    "h265_dv_hdr10_dtshdma_5_1_kor",
    "h265_dv_hdr10_eac3_5_1_kor",
    "h265_dv_hdr10_eac3_7_1_eng",
    "h265_dv_hdr10_plus_truehd_7_1_eng",
];

fn fixture(name: &str) -> MediaMetadata {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ffprobe")
        .join(format!("{name}.json"));
    let json = std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));

    parse(&json).unwrap_or_else(|error| panic!("{name} should parse: {error}"))
}

#[test]
fn test_every_fixture_matches_its_snapshot() {
    for name in FIXTURES {
        insta::assert_json_snapshot!(name, fixture(name));
    }
}

#[test]
fn test_mp4_with_undetermined_language() {
    let file = fixture("h264_aac_mp4");

    assert_eq!(file.container, Container::Mp4);
    assert_eq!(file.duration_ms, Some(5_759));

    let video = &file.video_streams[0];
    assert_eq!(
        (video.width, video.height, video.bit_depth),
        (1920, 1080, Some(8))
    );
    assert_eq!(video.frame_rate, Some(30.0));
    // Tagged `und`: nobody set a language.
    assert_eq!(video.language, None);

    let audio = &file.audio_streams[0];
    assert_eq!(audio.format, AudioFormat::Aac);
    assert_eq!(audio.layout(), ChannelLayout::Stereo);
    assert_eq!(audio.language.as_deref(), Some("eng"));
}

#[test]
fn test_files_larger_than_4_gib_keep_their_size() {
    assert_eq!(
        fixture("h264_eac3_5_1_eng").size_bytes,
        Some(37_536_900_051)
    );
}

#[test]
fn test_mkv_bit_rates_come_from_bps_tags() {
    let file = fixture("h264_ac3_5_1_kor");

    assert_eq!(file.container, Container::Mkv);
    assert_eq!(file.video_streams[0].bit_rate_bps, Some(17_061_762));
}

#[test]
fn test_dts_hd_ma_with_eac3_fallback() {
    let file = fixture("h264_dtshdma_7_1_eng");
    let [main, fallback] = &file.audio_streams[..] else {
        panic!("expected two audio streams");
    };

    assert_eq!(main.format, AudioFormat::DtsHdMa);
    assert_eq!(main.immersive, None);
    assert!(main.is_lossless());
    assert_eq!(main.channels, Some(8));
    assert_eq!(main.layout(), ChannelLayout::Surround71);
    assert_eq!(main.bit_rate_bps, Some(5_273_959));
    assert!(main.disposition.default);

    assert_eq!(fallback.format, AudioFormat::Eac3);
    assert_eq!(fallback.bit_rate_bps, Some(1_536_000));
    assert!(!fallback.is_lossless());
}

#[test]
fn test_dolby_vision_profile_8() {
    let file = fixture("h265_dv_hdr10_dtshdma_5_1_kor");
    let video = &file.video_streams[0];

    assert_eq!(video.codec, "hevc");
    assert_eq!((video.width, video.height), (3840, 1604));
    // ffprobe leaves out bits_per_raw_sample; the pixel format says 10-bit.
    assert_eq!(video.bit_depth, Some(10));
    assert_eq!(video.hdr_format(), HdrFormat::DolbyVision);
    assert_eq!(
        video.dolby_vision,
        Some(DolbyVision {
            profile: 8,
            level: 6,
            compatibility_id: Some(1),
            has_rpu: Some(true),
            has_enhancement_layer: Some(false),
            has_base_layer: Some(true),
        })
    );
}

#[test]
fn test_blank_titles_are_none() {
    let file = fixture("h265_dv_hdr10_eac3_5_1_kor");

    assert_eq!(file.video_streams[0].title, None);
    assert_eq!(file.audio_streams[0].title, None);
    assert_eq!(
        file.subtitle_streams[1].title.as_deref(),
        Some("English (UTF)")
    );
}

#[test]
fn test_truehd_atmos_and_eac3_atmos() {
    let file = fixture("h265_dv_hdr10_plus_truehd_7_1_eng");
    let [truehd, eac3] = &file.audio_streams[..] else {
        panic!("expected two audio streams");
    };

    assert_eq!(truehd.format, AudioFormat::TrueHd);
    assert_eq!(truehd.layout(), ChannelLayout::Surround71);
    // This ffprobe didn't put Atmos in the TrueHD profile (only the title,
    // which anyone can write, says so), so we can't claim it.
    assert_eq!(truehd.immersive, None);

    assert_eq!(eac3.format, AudioFormat::Eac3);
    assert_eq!(eac3.immersive, Some(ImmersiveAudio::DolbyAtmos));
    assert!(!eac3.disposition.default);

    assert_eq!(file.subtitle_streams.len(), 38);
    let forced = &file.subtitle_streams[1];
    assert!(forced.disposition.forced);
    // Subtitles carry no bit rate, so `BPS: 0` is simply ignored.
    assert_eq!(forced.title.as_deref(), Some("Forced"));
}

#[test]
fn test_hdr10_dolby_vision_with_eac3_7_1() {
    let file = fixture("h265_dv_hdr10_eac3_7_1_eng");

    assert_eq!(file.video_streams[0].hdr_format(), HdrFormat::DolbyVision);
    let audio = &file.audio_streams[0];
    assert_eq!(audio.format, AudioFormat::Eac3);
    assert_eq!(audio.layout(), ChannelLayout::Surround71);
    assert!(file.subtitle_streams[2].disposition.hearing_impaired);
}
