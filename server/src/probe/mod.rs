//! What `ffprobe` tells us about a media file.
//!
//! - [`Ffprobe`] runs the program: checked at startup, with a timeout, and
//!   killed if the caller gives up on it.
//! - [`parse`] turns its JSON report into [`MediaMetadata`]: typed, normalized,
//!   and tolerant of the many ways muxers leave things out.

mod ffprobe;
mod metadata;
mod parse;
mod raw;

pub use ffprobe::{Ffprobe, FfprobeUnavailable, ProbeError, ProbeOutput};
pub use metadata::{
    AudioFormat, AudioStream, ChannelLayout, Container, Disposition, DolbyVision, HdrFormat,
    ImmersiveAudio, MediaMetadata, SubtitleStream, VideoStream,
};
pub use parse::parse;

/// Version of the rules in [`parse`]. Bump it whenever a change would alter
/// stored values: files probed under older rules are probed again on their
/// next scan.
pub const PARSER_VERSION: u32 = 1;

/// A real ffprobe report from `tests/fixtures/ffprobe`, parsed, as a probe
/// would return it.
#[cfg(test)]
pub(crate) fn fixture(name: &str) -> ProbeOutput {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ffprobe")
        .join(format!("{name}.json"));
    let raw_json = std::fs::read_to_string(&path).expect("the fixture exists");

    ProbeOutput {
        metadata: parse(raw_json.as_bytes()).expect("the fixture parses"),
        raw_json,
    }
}
