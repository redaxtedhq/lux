//! Runtime configuration, read once from `LUX_*` environment variables.
//!
//! Every value is validated up front. A typo in a container template should stop
//! the server at boot with a message naming the variable, not fall back to a
//! default nobody asked for.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use tracing_subscriber::EnvFilter;

/// Used when `LUX_LOG` is unset: our own crate at `info`, everything else quiet.
pub const DEFAULT_LOG_FILTER: &str = "warn,lux=info";

const DEFAULT_HOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const DEFAULT_PORT: u16 = 8040;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// `LUX_HOST` and `LUX_PORT`. Containers need `LUX_HOST=0.0.0.0`.
    pub listen_addr: SocketAddr,
    /// `LUX_LOG`, in `tracing` filter syntax, e.g. `lux=debug,tower_http=debug`.
    pub log_filter: String,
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
        Self::from_lookup(|var| std::env::var(var).ok())
    }

    /// Builds a config from any variable source, so tests don't touch the
    /// process environment. Empty values count as unset.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let read = |var: &'static str| {
            lookup(var)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .map(|value| (var, value))
        };

        let host = match read("LUX_HOST") {
            None => DEFAULT_HOST,
            Some((var, value)) => value.parse().map_err(|_| ConfigError {
                var,
                value,
                reason: "expected an IP address, such as 127.0.0.1 or 0.0.0.0".into(),
            })?,
        };

        let port = match read("LUX_PORT") {
            None => DEFAULT_PORT,
            Some((var, value)) => value.parse().map_err(|_| ConfigError {
                var,
                value,
                reason: "expected a port number between 0 and 65535".into(),
            })?,
        };

        let log_filter = match read("LUX_LOG") {
            None => DEFAULT_LOG_FILTER.to_owned(),
            Some((var, value)) => match EnvFilter::try_new(&value) {
                Ok(_) => value,
                Err(error) => {
                    return Err(ConfigError {
                        var,
                        value,
                        reason: error.to_string(),
                    });
                }
            },
        };

        Ok(Self {
            listen_addr: SocketAddr::new(host, port),
            log_filter,
        })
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
    }

    #[test]
    fn test_values_are_read_and_trimmed() {
        let config = config_from(&[
            ("LUX_HOST", "0.0.0.0"),
            ("LUX_PORT", " 9000 "),
            ("LUX_LOG", "lux=debug"),
        ])
        .unwrap();

        assert_eq!(config.listen_addr, "0.0.0.0:9000".parse().unwrap());
        assert_eq!(config.log_filter, "lux=debug");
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
        ] {
            let message = config_from(&[(var, value)]).unwrap_err().to_string();

            assert!(message.starts_with(&format!("{var}=")), "{message}");
            assert!(message.contains(hint), "{message}");
        }
    }
}
