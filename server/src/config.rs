//! Runtime configuration, read once from `LUX_*` environment variables.
//!
//! Every value is validated up front. A typo in a container template should stop
//! the server at boot with a message naming the variable, not fall back to a
//! default nobody asked for.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use tracing_subscriber::EnvFilter;

/// Used when `LUX_LOG` is unset: our own crate at `info`, everything else quiet.
pub const DEFAULT_LOG_FILTER: &str = "warn,lux=info";

const DEFAULT_HOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const DEFAULT_PORT: u16 = 8040;
const DEFAULT_FFPROBE: &str = "ffprobe";
const DEFAULT_DATABASE: &str = "lux.db";

/// ffprobe reads a file's headers, which takes well under a second on a local
/// disk. The slack is for a NAS spinning a sleeping disk back up.
const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(60);

/// ffprobe reads only a file's headers, so a few at once keep a scan moving
/// without making a NAS's disks seek back and forth between files.
const DEFAULT_PROBE_CONCURRENCY: usize = 4;
const MAX_PROBE_CONCURRENCY: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// `LUX_HOST` and `LUX_PORT`. Containers need `LUX_HOST=0.0.0.0`.
    pub listen_addr: SocketAddr,
    /// `LUX_LOG`, in `tracing` filter syntax, e.g. `lux=debug,tower_http=debug`.
    pub log_filter: String,
    /// `LUX_DATABASE_PATH`: the SQLite database file, created if missing. Its
    /// directory also gets the `-wal` and `-shm` files SQLite keeps beside it.
    pub database_path: PathBuf,
    /// `LUX_FFPROBE_PATH`: the ffprobe binary, or a command name found on `PATH`.
    pub ffprobe_path: PathBuf,
    /// `LUX_PROBE_TIMEOUT_SECS`: how long one file's probe may take before it's
    /// stopped and recorded as failed.
    pub probe_timeout: Duration,
    /// `LUX_PROBE_CONCURRENCY`: how many files a scan probes at once.
    pub probe_concurrency: usize,
}

#[derive(Debug, thiserror::Error)]
#[error("{var}={value:?} is invalid: {reason}")]
pub struct ConfigError {
    var: &'static str,
    value: String,
    reason: String,
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        // Lossy rather than `env::var(..).ok()`: a value that isn't valid UTF-8
        // should fail validation with its variable named, not be silently
        // treated as unset.
        Self::from_lookup(|var| {
            std::env::var_os(var).map(|value| value.to_string_lossy().into_owned())
        })
    }

    /// Builds a config from any variable source, so tests don't touch the
    /// process environment. Empty values count as unset.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let vars = Vars(&lookup);

        let host = vars.parse("LUX_HOST", DEFAULT_HOST, |value| {
            value
                .parse()
                .map_err(|_| "expected an IP address, such as 127.0.0.1 or 0.0.0.0".into())
        })?;

        let port = vars.parse("LUX_PORT", DEFAULT_PORT, |value| {
            value
                .parse()
                .map_err(|_| "expected a port number between 0 and 65535".into())
        })?;

        let log_filter = vars.parse("LUX_LOG", DEFAULT_LOG_FILTER.to_owned(), |value| {
            EnvFilter::try_new(value)
                .map(|_| value.to_owned())
                .map_err(|error| error.to_string())
        })?;

        let database_path = vars.parse("LUX_DATABASE_PATH", DEFAULT_DATABASE.into(), |value| {
            Ok(PathBuf::from(value))
        })?;

        let ffprobe_path = vars.parse("LUX_FFPROBE_PATH", DEFAULT_FFPROBE.into(), |value| {
            Ok(PathBuf::from(value))
        })?;

        let probe_timeout =
            vars.parse("LUX_PROBE_TIMEOUT_SECS", DEFAULT_PROBE_TIMEOUT, |value| {
                value
                    .parse()
                    .ok()
                    .filter(|&secs| secs > 0)
                    .map(Duration::from_secs)
                    .ok_or_else(|| "expected a whole number of seconds, at least 1".into())
            })?;

        let probe_concurrency = vars.parse(
            "LUX_PROBE_CONCURRENCY",
            DEFAULT_PROBE_CONCURRENCY,
            |value| {
                value
                    .parse()
                    .ok()
                    .filter(|n| (1..=MAX_PROBE_CONCURRENCY).contains(n))
                    .ok_or_else(|| {
                        format!("expected a whole number from 1 to {MAX_PROBE_CONCURRENCY}")
                    })
            },
        )?;

        Ok(Self {
            listen_addr: SocketAddr::new(host, port),
            log_filter,
            database_path,
            ffprobe_path,
            probe_timeout,
            probe_concurrency,
        })
    }
}

/// Reads variables through a lookup function. Values are trimmed, and empty
/// ones count as unset.
struct Vars<'a, F>(&'a F);

impl<F: Fn(&str) -> Option<String>> Vars<'_, F> {
    fn parse<T>(
        &self,
        var: &'static str,
        default: T,
        parse: impl FnOnce(&str) -> Result<T, String>,
    ) -> Result<T, ConfigError> {
        let Some(value) = (self.0)(var)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
        else {
            return Ok(default);
        };

        parse(&value).map_err(|reason| ConfigError { var, value, reason })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn config_from(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();

        Config::from_lookup(|var| vars.get(var).cloned())
    }

    #[test]
    fn test_defaults_listen_on_localhost() {
        let config = config_from(&[]).unwrap();

        assert_eq!(config.listen_addr, "127.0.0.1:8040".parse().unwrap());
        assert_eq!(config.log_filter, DEFAULT_LOG_FILTER);
        assert_eq!(config.database_path, PathBuf::from("lux.db"));
        assert_eq!(config.ffprobe_path, PathBuf::from("ffprobe"));
        assert_eq!(config.probe_timeout, Duration::from_secs(60));
        assert_eq!(config.probe_concurrency, 4);
    }

    #[test]
    fn test_values_are_read_and_trimmed() {
        let config = config_from(&[
            ("LUX_HOST", "0.0.0.0"),
            ("LUX_PORT", " 9000 "),
            ("LUX_LOG", "lux=debug"),
            ("LUX_DATABASE_PATH", "/data/lux.db"),
            ("LUX_FFPROBE_PATH", "/usr/lib/jellyfin-ffmpeg/ffprobe"),
            ("LUX_PROBE_TIMEOUT_SECS", "120"),
            ("LUX_PROBE_CONCURRENCY", "2"),
        ])
        .unwrap();

        assert_eq!(config.listen_addr, "0.0.0.0:9000".parse().unwrap());
        assert_eq!(config.log_filter, "lux=debug");
        assert_eq!(config.database_path, PathBuf::from("/data/lux.db"));
        assert_eq!(
            config.ffprobe_path,
            PathBuf::from("/usr/lib/jellyfin-ffmpeg/ffprobe")
        );
        assert_eq!(config.probe_timeout, Duration::from_secs(120));
        assert_eq!(config.probe_concurrency, 2);
    }

    #[test]
    fn test_empty_values_fall_back_to_defaults() {
        let config = config_from(&[("LUX_HOST", ""), ("LUX_PORT", "  ")]).unwrap();

        assert_eq!(config.listen_addr, "127.0.0.1:8040".parse().unwrap());
    }

    /// A startup failure is read once, by someone staring at a container that
    /// won't come up, so the message has to name the variable and the fix.
    #[test]
    fn test_invalid_values_name_the_variable() {
        for (var, value, hint) in [
            ("LUX_HOST", "localhost", "IP address"),
            ("LUX_PORT", "80800", "port number"),
            ("LUX_PORT", "http", "port number"),
            ("LUX_LOG", "lux=loud", ""),
            ("LUX_PROBE_TIMEOUT_SECS", "0", "at least 1"),
            ("LUX_PROBE_TIMEOUT_SECS", "1m", "seconds"),
            ("LUX_PROBE_CONCURRENCY", "0", "from 1 to 32"),
            ("LUX_PROBE_CONCURRENCY", "64", "from 1 to 32"),
        ] {
            let message = config_from(&[(var, value)]).unwrap_err().to_string();

            assert!(message.starts_with(&format!("{var}=")), "{message}");
            assert!(message.contains(hint), "{message}");
        }
    }
}
