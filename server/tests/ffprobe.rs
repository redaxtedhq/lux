//! Running the real ffprobe, and stand-ins for the ways it goes wrong.
//!
//! Needs `ffmpeg` and `ffprobe` on `PATH` (the dev shell has both). Media is
//! generated into a temporary directory; nothing outside it is read.
#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use lux::probe::{AudioFormat, Container, Ffprobe, ProbeError};

const TIMEOUT: Duration = Duration::from_secs(20);

async fn ffprobe() -> Ffprobe {
    Ffprobe::detect("ffprobe", TIMEOUT)
        .await
        .expect("ffprobe should be on PATH (run the tests inside the dev shell)")
}

/// A one-second MKV with tagged video and audio, made with encoders every
/// ffmpeg build has.
fn generate_mkv(dir: &Path) -> PathBuf {
    let path = dir.join("sample.mkv");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x240:rate=24",
        ])
        .args(["-f", "lavfi", "-i", "sine=duration=1:sample_rate=48000"])
        .args(["-c:v", "mpeg4", "-c:a", "ac3", "-ac", "2"])
        .args([
            "-metadata:s:a:0",
            "language=fre",
            "-metadata:s:a:0",
            "title=Main",
        ])
        .arg(&path)
        .status()
        .expect("ffmpeg should be on PATH (run the tests inside the dev shell)");
    assert!(status.success(), "ffmpeg failed to generate a sample");

    path
}

/// A stand-in `ffprobe`: a shell script with the given body.
///
/// A child process writes it, not this one. Tests run in parallel threads, and
/// one that spawns a process while this process has the script open for
/// writing hands that descriptor to its child until the child execs; running
/// the script in that window fails with "Text file busy" (ETXTBSY) on Linux.
fn fake_ffprobe(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("fake-ffprobe");

    let mut writer = Command::new("sh")
        .args(["-c", r#"cat > "$1""#, "sh"])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("start writing fake ffprobe");
    writer
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
        .expect("write fake ffprobe");
    assert!(
        writer
            .wait()
            .expect("finish writing fake ffprobe")
            .success()
    );

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("make fake ffprobe executable");

    path
}

#[tokio::test]
async fn test_detect_reports_the_version() {
    let ffprobe = ffprobe().await;

    assert!(
        ffprobe.version().starts_with(|c: char| c.is_ascii_digit()),
        "{}",
        ffprobe.version()
    );
}

#[tokio::test]
async fn test_detect_names_the_fix_when_ffprobe_is_missing() {
    let error = Ffprobe::detect("/nonexistent/ffprobe", TIMEOUT)
        .await
        .unwrap_err()
        .to_string();

    assert!(error.contains("/nonexistent/ffprobe"), "{error}");
    assert!(error.contains("LUX_FFPROBE_PATH"), "{error}");
}

#[tokio::test]
async fn test_detect_rejects_a_program_that_isnt_ffprobe() {
    let dir = tempfile::tempdir().unwrap();
    let impostor = fake_ffprobe(dir.path(), "echo 'something else entirely'");

    let error = Ffprobe::detect(impostor, TIMEOUT)
        .await
        .unwrap_err()
        .to_string();

    assert!(error.contains("didn't report a version"), "{error}");
}

#[tokio::test]
async fn test_probe_a_real_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = generate_mkv(dir.path());

    let output = ffprobe().await.probe(&path).await.unwrap();
    let metadata = output.metadata;

    assert_eq!(metadata.container, Container::Mkv);
    assert!(
        metadata
            .duration_ms
            .is_some_and(|ms| (900..=1100).contains(&ms)),
        "{:?}",
        metadata.duration_ms
    );

    let video = &metadata.video_streams[0];
    assert_eq!(
        (video.codec.as_str(), video.width, video.height),
        ("mpeg4", 320, 240)
    );

    let audio = &metadata.audio_streams[0];
    assert_eq!(audio.format, AudioFormat::Ac3);
    assert_eq!(audio.channels, Some(2));
    assert_eq!(audio.language.as_deref(), Some("fre"));
    assert_eq!(audio.title.as_deref(), Some("Main"));

    let raw: serde_json::Value = serde_json::from_str(&output.raw_json).unwrap();
    assert_eq!(raw["streams"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn test_the_raw_report_is_kept_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    // Odd spacing, key order and number spelling that re-serializing would lose.
    let report = r#"{ "streams" : [ ], "format":{"size":"10","duration":"1.50"} }"#;
    let program = fake_ffprobe(
        dir.path(),
        &format!(
            "case \"$1\" in -version) echo 'ffprobe version 0.0-fake' ;; *) printf '%s' '{report}' ;; esac"
        ),
    );

    let output = Ffprobe::detect(program, TIMEOUT)
        .await
        .unwrap()
        .probe(Path::new("movie.mkv"))
        .await
        .unwrap();

    assert_eq!(output.raw_json, report);
    assert_eq!(output.metadata.duration_ms, Some(1500));
}

#[tokio::test]
async fn test_runaway_output_is_stopped_not_buffered() {
    let dir = tempfile::tempdir().unwrap();
    // 32 MiB of stdout, twice the limit.
    let program = fake_ffprobe(
        dir.path(),
        "case \"$1\" in -version) echo 'ffprobe version 0.0-fake' ;; *) head -c 33554432 /dev/zero ;; esac",
    );

    let error = Ffprobe::detect(program, TIMEOUT)
        .await
        .unwrap()
        .probe(Path::new("movie.mkv"))
        .await
        .unwrap_err();

    assert!(
        matches!(error, ProbeError::OutputTooLarge(_)),
        "expected OutputTooLarge, got {error:?}"
    );
}

#[tokio::test]
async fn test_a_flood_of_warnings_is_drained_and_cut_short() {
    let dir = tempfile::tempdir().unwrap();
    // Far more stderr than a pipe buffers: ffprobe would block on it if it
    // weren't read while waiting. The report itself is fine.
    let program = fake_ffprobe(
        dir.path(),
        "case \"$1\" in -version) echo 'ffprobe version 0.0-fake' ;; \
         *) head -c 8388608 /dev/zero | tr '\\0' 'w' >&2; echo '{}' ;; esac",
    );
    let ffprobe = Ffprobe::detect(program, TIMEOUT).await.unwrap();

    assert!(ffprobe.probe(Path::new("movie.mkv")).await.is_ok());

    // And when it fails, only the start of all that is kept.
    let failing = fake_ffprobe(
        dir.path(),
        "case \"$1\" in -version) echo 'ffprobe version 0.0-fake' ;; \
         *) head -c 8388608 /dev/zero | tr '\\0' 'w' >&2; exit 1 ;; esac",
    );
    let error = Ffprobe::detect(failing, TIMEOUT)
        .await
        .unwrap()
        .probe(Path::new("movie.mkv"))
        .await
        .unwrap_err();

    let ProbeError::Failed { stderr, .. } = &error else {
        panic!("expected Failed, got {error:?}");
    };
    assert!(stderr.len() < 4096, "{} bytes kept", stderr.len());
    assert!(stderr.starts_with("www") && stderr.ends_with('…'));
}

#[tokio::test]
async fn test_a_missing_file_keeps_ffprobes_explanation() {
    let error = ffprobe()
        .await
        .probe(Path::new("/nonexistent/movie.mkv"))
        .await
        .unwrap_err();

    let ProbeError::Failed { exit_code, stderr } = &error else {
        panic!("expected Failed, got {error:?}");
    };
    assert_eq!(*exit_code, Some(1));
    assert!(stderr.contains("No such file or directory"), "{stderr}");
}

#[tokio::test]
async fn test_a_file_that_isnt_media_fails_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.mkv");
    std::fs::write(&path, "definitely not matroska").unwrap();

    let error = ffprobe().await.probe(&path).await.unwrap_err();

    assert!(
        matches!(&error, ProbeError::Failed { stderr, .. } if stderr.contains("Invalid data")),
        "{error:?}"
    );
}

#[tokio::test]
async fn test_a_hung_ffprobe_is_stopped_and_killed() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let version = "echo 'ffprobe version 0.0-fake'";
    let hang = format!(
        r#"case "$1" in -version) {version} ;; *) echo $$ > "{}"; exec sleep 30 ;; esac"#,
        pid_file.display()
    );
    let ffprobe = Ffprobe::detect(fake_ffprobe(dir.path(), &hang), Duration::from_millis(300))
        .await
        .unwrap();

    let started = Instant::now();
    let error = ffprobe.probe(Path::new("/any/file.mkv")).await.unwrap_err();

    assert!(matches!(error, ProbeError::TimedOut(_)), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(5));

    // `kill_on_drop` must actually have killed it, not left it running.
    // `kill -0` through `sh`: the builtin is always there, while a `kill`
    // binary isn't (slim CI images have none).
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    let mut still_running = true;
    for _ in 0..50 {
        let alive = Command::new("sh")
            .args(["-c", r#"kill -0 "$1""#, "sh", pid.trim()])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        if !alive {
            still_running = false;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !still_running,
        "fake ffprobe (pid {}) outlived its timeout",
        pid.trim()
    );
}

#[tokio::test]
async fn test_garbage_output_is_invalid_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let garbage = fake_ffprobe(
        dir.path(),
        r#"case "$1" in -version) echo 'ffprobe version 0.0-fake' ;; *) echo '{"streams": [' ;; esac"#,
    );
    let ffprobe = Ffprobe::detect(garbage, TIMEOUT).await.unwrap();

    let error = ffprobe.probe(Path::new("/any/file.mkv")).await.unwrap_err();

    assert!(matches!(error, ProbeError::InvalidOutput(_)), "{error:?}");
}

/// Probes started together finish on their own: quick ones finish while slow
/// ones started beside them are still running. (On macOS, a child spawned on
/// another thread could inherit a sibling's pipe and hold it open; see `run` in
/// `src/probe/ffprobe.rs`. The race is a matter of timing, so without the fix
/// this fails often, not always; with it, a failure is a hang, not slowness.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_quick_probe_isnt_held_up_by_a_slow_one() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ffprobe/h264_aac_mp4.json");
    // The slow ones wait for the gate, which opens once the quick ones are done.
    let gate = dir.path().join("gate");
    let script = format!(
        r#"for path; do :; done
case "$1" in
  -version) echo 'ffprobe version 0.0-fake' ;;
  *)
    case "$path" in *slow*) while [ ! -e '{gate}' ]; do sleep 0.02; done ;; esac
    cat '{fixture}' ;;
esac"#,
        gate = gate.display(),
        fixture = fixture.display(),
    );
    let ffprobe = Ffprobe::detect(fake_ffprobe(dir.path(), &script), TIMEOUT)
        .await
        .unwrap();

    let mut slow = tokio::task::JoinSet::new();
    let mut quick = tokio::task::JoinSet::new();
    for n in 0..256 {
        let ffprobe = ffprobe.clone();
        if n % 2 == 0 {
            slow.spawn(async move {
                ffprobe
                    .probe(Path::new(&format!("/media/slow-{n}.mkv")))
                    .await
            });
        } else {
            quick.spawn(async move {
                ffprobe
                    .probe(Path::new(&format!("/media/quick-{n}.mkv")))
                    .await
            });
        }
    }

    let quick_ones = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(joined) = quick.join_next().await {
            joined.unwrap().unwrap();
        }
    })
    .await;
    // Let the slow ones go either way, so a failure doesn't leave them waiting.
    std::fs::write(&gate, "").unwrap();
    while let Some(joined) = slow.join_next().await {
        joined.unwrap().unwrap();
    }

    assert!(
        quick_ones.is_ok(),
        "{} quick probes didn't finish while the slow ones ran",
        quick.len()
    );
}
