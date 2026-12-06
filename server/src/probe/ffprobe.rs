//! Running the `ffprobe` program.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use super::metadata::MediaMetadata;
use super::parse::parse;

/// Kept with a probe failure so the UI can say why. ffprobe's errors are a line
/// or two; anything longer is noise from a badly broken file.
const MAX_STDERR_BYTES: usize = 2048;

/// A report is a few kilobytes per stream. Past this, something other than a
/// media file's headers is being printed, and holding it all would cost the
/// NAS its memory.
const MAX_STDOUT_BYTES: usize = 16 * 1024 * 1024;

/// A working `ffprobe`, checked at startup.
#[derive(Debug, Clone)]
pub struct Ffprobe {
    program: PathBuf,
    timeout: Duration,
    version: String,
}

/// What one successful probe produced.
#[derive(Debug, Clone)]
pub struct ProbeOutput {
    pub metadata: MediaMetadata,
    /// ffprobe's report, verbatim, for the raw view and for re-parsing later.
    pub raw_json: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("could not run ffprobe: {0}")]
    Spawn(#[source] io::Error),

    #[error("ffprobe took longer than {}s and was stopped", .0.as_secs())]
    TimedOut(Duration),

    #[error("ffprobe wrote more than {} MiB and was stopped", .0 / (1024 * 1024))]
    OutputTooLarge(usize),

    #[error("ffprobe failed ({}): {stderr}", exit_code.map_or_else(|| "killed by a signal".into(), |code| format!("exit code {code}")))]
    Failed {
        exit_code: Option<i32>,
        stderr: String,
    },

    #[error("ffprobe's output isn't valid JSON: {0}")]
    InvalidOutput(#[source] serde_json::Error),
}

/// Why `ffprobe` can't be used. Startup stops on this.
#[derive(Debug, thiserror::Error)]
#[error(
    "could not run `{program} -version`: {reason}. Install ffmpeg, or set LUX_FFPROBE_PATH to the ffprobe binary"
)]
pub struct FfprobeUnavailable {
    program: String,
    reason: String,
}

impl Ffprobe {
    /// Runs `ffprobe -version` to make sure the program works, and remembers the
    /// version so every probe can be stamped with it.
    pub async fn detect(
        program: impl Into<PathBuf>,
        timeout: Duration,
    ) -> Result<Self, FfprobeUnavailable> {
        let program = program.into();
        let unavailable = |reason: String| FfprobeUnavailable {
            program: program.display().to_string(),
            reason,
        };

        let stdout = run(&program, ["-version"], timeout)
            .await
            .map_err(|error| match error {
                ProbeError::Spawn(error) => unavailable(error.to_string()),
                other => unavailable(other.to_string()),
            })?;

        let stdout = String::from_utf8_lossy(&stdout);
        let version = parse_version(&stdout)
            .ok_or_else(|| unavailable("it didn't report a version".into()))?;

        Ok(Self {
            program,
            timeout,
            version: version.to_owned(),
        })
    }

    /// A handle that skips the startup check, for tests that never probe.
    #[cfg(test)]
    pub(crate) fn unchecked(version: &str) -> Self {
        Self {
            program: PathBuf::from("ffprobe"),
            timeout: Duration::from_secs(1),
            version: version.to_owned(),
        }
    }

    /// e.g. `"9.0.2"`, or a distribution's `"6.1.1-3ubuntu5"`.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Probes one file. If the returned future is dropped (a cancelled scan),
    /// the ffprobe process is killed with it.
    pub async fn probe(&self, path: &Path) -> Result<ProbeOutput, ProbeError> {
        // `-v error`, not `quiet`: stdout stays pure JSON, and ffprobe can still
        // explain a failure on stderr.
        let args = [
            OsStr::new("-v"),
            OsStr::new("error"),
            OsStr::new("-hide_banner"),
            OsStr::new("-print_format"),
            OsStr::new("json"),
            OsStr::new("-show_format"),
            OsStr::new("-show_streams"),
            OsStr::new("-i"),
            path.as_os_str(),
        ];

        let stdout = run(&self.program, args, self.timeout).await?;
        let metadata = parse(&stdout).map_err(ProbeError::InvalidOutput)?;
        let raw_json = String::from_utf8(stdout).map_err(|error| {
            ProbeError::InvalidOutput(serde::de::Error::custom(error.utf8_error()))
        })?;

        Ok(ProbeOutput { metadata, raw_json })
    }
}

/// Held while starting ffprobe, so only one thread starts one at a time.
///
/// On macOS (not Linux) the standard library makes a child's pipes and marks
/// them close-on-exec in two steps. An ffprobe started by another thread
/// between the two inherits the pipes and holds them open, so the first
/// ffprobe's output doesn't end, and its probe doesn't finish, until the
/// second exits: a quick probe waits for a slow one, or times out.
static SPAWNING: Mutex<()> = Mutex::new(());

/// Runs ffprobe to completion and returns what it printed on stdout.
async fn run<I, S>(program: &Path, args: I, timeout: Duration) -> Result<Vec<u8>, ProbeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut child = {
        let _spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Dropping the child (timeout, oversized output, cancelled scan,
            // shutdown) kills ffprobe instead of leaving it running against the NAS.
            .kill_on_drop(true)
            .spawn()
            .map_err(ProbeError::Spawn)?
    };

    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(ProbeError::Spawn(io::Error::other(
            "ffprobe's output wasn't captured",
        )));
    };

    // Both pipes are drained while waiting, so a chatty ffprobe can't block on
    // a full pipe, and neither is held in memory past its limit.
    let finished = async {
        tokio::try_join!(
            read_at_most(stdout, MAX_STDOUT_BYTES),
            read_head(stderr, MAX_STDERR_BYTES),
            async { child.wait().await.map_err(ProbeError::Spawn) },
        )
    };

    let (stdout, stderr, status): (Vec<u8>, Vec<u8>, ExitStatus) =
        tokio::time::timeout(timeout, finished)
            .await
            .map_err(|_| ProbeError::TimedOut(timeout))??;

    if !status.success() {
        return Err(ProbeError::Failed {
            exit_code: status.code(),
            stderr: stderr_excerpt(&stderr),
        });
    }

    Ok(stdout)
}

/// All of `reader`, or [`ProbeError::OutputTooLarge`] once it passes `limit`.
async fn read_at_most(reader: impl AsyncRead + Unpin, limit: usize) -> Result<Vec<u8>, ProbeError> {
    let mut bytes = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(ProbeError::Spawn)?;

    if bytes.len() > limit {
        return Err(ProbeError::OutputTooLarge(limit));
    }

    Ok(bytes)
}

/// The first `limit` bytes of `reader` (plus one, so [`stderr_excerpt`] can
/// tell it was cut), reading and discarding the rest.
async fn read_head(
    mut reader: impl AsyncRead + Unpin,
    limit: usize,
) -> Result<Vec<u8>, ProbeError> {
    let mut head = Vec::new();
    (&mut reader)
        .take(limit as u64 + 1)
        .read_to_end(&mut head)
        .await
        .map_err(ProbeError::Spawn)?;

    tokio::io::copy(&mut reader, &mut tokio::io::sink())
        .await
        .map_err(ProbeError::Spawn)?;

    Ok(head)
}

fn stderr_excerpt(stderr: &[u8]) -> String {
    let stderr = String::from_utf8_lossy(stderr);
    let stderr = stderr.trim();

    if stderr.is_empty() {
        return "(no error output)".into();
    }

    if stderr.len() <= MAX_STDERR_BYTES {
        return stderr.to_owned();
    }

    let mut end = MAX_STDERR_BYTES;
    while !stderr.is_char_boundary(end) {
        end -= 1;
    }

    format!("{}…", &stderr[..end])
}

/// The version from the first line of `ffprobe -version`:
/// `ffprobe version 9.0.2 Copyright (c) 2007-2026 the FFmpeg developers`.
fn parse_version(stdout: &str) -> Option<&str> {
    let mut words = stdout.lines().next()?.split_whitespace();

    match (words.next(), words.next(), words.next()) {
        (Some("ffprobe"), Some("version"), Some(version)) => Some(version),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_version() {
        assert_eq!(
            parse_version(
                "ffprobe version 9.0.2 Copyright (c) 2007-2026 the FFmpeg developers\nbuilt with clang"
            ),
            Some("9.0.2")
        );
        assert_eq!(
            parse_version("ffprobe version 6.1.1-3ubuntu5 Copyright (c) 2007-2023"),
            Some("6.1.1-3ubuntu5")
        );
        assert_eq!(parse_version("ffmpeg version 9.0.2"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn test_stderr_excerpt() {
        assert_eq!(stderr_excerpt(b"  boom\n"), "boom");
        assert_eq!(stderr_excerpt(b"\n"), "(no error output)");

        let long = "é".repeat(MAX_STDERR_BYTES);
        let excerpt = stderr_excerpt(long.as_bytes());
        assert!(excerpt.len() <= MAX_STDERR_BYTES + '…'.len_utf8());
        assert!(excerpt.ends_with('…'));
    }

    #[test]
    fn test_failure_messages() {
        let failed = ProbeError::Failed {
            exit_code: Some(1),
            stderr: "No such file or directory".into(),
        };
        assert_eq!(
            failed.to_string(),
            "ffprobe failed (exit code 1): No such file or directory"
        );

        let killed = ProbeError::Failed {
            exit_code: None,
            stderr: "(no error output)".into(),
        };
        assert!(killed.to_string().contains("killed by a signal"));

        assert_eq!(
            ProbeError::TimedOut(Duration::from_secs(60)).to_string(),
            "ffprobe took longer than 60s and was stopped"
        );
    }
}
