use std::process::ExitCode;
use std::time::Duration;

use lux::config::{self, Config};
use lux::{healthcheck, server, telemetry};

/// How long the runtime waits, once the server has stopped, for blocking work
/// still running. A walk stuck listing a directory on a dead share can't be
/// interrupted, and mustn't keep the process alive.
const BLOCKING_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

const USAGE: &str = "\
usage: lux               run the server (configured with LUX_* environment variables)
       lux healthcheck   exit 0 if the server answers on LUX_HOST and LUX_PORT, 1 if not";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, _) => run_server(),
        (Some(command), None) if command == "healthcheck" => run_healthcheck(),
        (Some(command), None) if command == "--help" || command == "-h" => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn run_server() -> ExitCode {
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

/// The Docker image's `HEALTHCHECK`. Docker keeps what it prints, so the
/// outcome is one line either way.
fn run_healthcheck() -> ExitCode {
    let result = Config::from_env()
        .map_err(|error| error.to_string())
        .and_then(|config| {
            let addr = healthcheck::target(config.listen_addr).map_err(|e| e.to_string())?;
            healthcheck::check(addr, healthcheck::TIMEOUT).map_err(|e| e.to_string())?;
            Ok(addr)
        });

    match result {
        Ok(addr) => {
            println!("healthy: http://{addr}/api/health answered 200");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("unhealthy: {error}");
            ExitCode::FAILURE
        }
    }
}
