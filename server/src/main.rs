use std::process::ExitCode;

use lux::config::{self, Config};
use lux::{server, telemetry};

#[tokio::main]
async fn main() -> ExitCode {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            telemetry::init(config::DEFAULT_LOG_FILTER);
            tracing::error!(%error, "invalid configuration");

            return ExitCode::FAILURE;
        }
    };

    telemetry::init(&config.log_filter);

    match server::run(config).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // A server that refuses to boot, with a reason, is far easier to fix
            // than one that boots and then fails every request.
            tracing::error!(%error, "server failed to start");

            ExitCode::FAILURE
        }
    }
}
