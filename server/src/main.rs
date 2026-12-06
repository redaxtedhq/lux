use std::process::ExitCode;
use std::time::Duration;

use lux::config::{self, Config};
use lux::{server, telemetry};

/// How long the runtime waits, once the server has stopped, for blocking work
/// still running. A walk stuck listing a directory on a dead share can't be
/// interrupted, and mustn't keep the process alive.
const BLOCKING_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("could not start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };

    let code = runtime.block_on(serve());
    runtime.shutdown_timeout(BLOCKING_SHUTDOWN_TIMEOUT);

    code
}

async fn serve() -> ExitCode {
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
