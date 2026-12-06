//! Process lifecycle: bind, serve, and shut down cleanly.

use std::io;
use std::net::SocketAddr;

use tokio::net::TcpListener;

use crate::config::Config;
use crate::db::{self, DbError};
use crate::probe::{Ffprobe, FfprobeUnavailable};
use crate::state::AppState;
use crate::{COMMIT, VERSION, http};

/// Why the server couldn't start or stopped unexpectedly. Each message says what
/// to do about it.
#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error(transparent)]
    Ffprobe(#[from] FfprobeUnavailable),

    #[error(transparent)]
    Database(#[from] DbError),

    #[error(
        "could not listen on {addr}: {source}. Is another process using the port? Set LUX_PORT to change it"
    )]
    Bind {
        addr: SocketAddr,
        #[source]
        source: io::Error,
    },

    #[error("server stopped unexpectedly: {0}")]
    Serve(#[source] io::Error),
}

/// Runs the server until it receives SIGINT or SIGTERM.
pub async fn run(config: Config) -> Result<(), StartupError> {
    let ffprobe = Ffprobe::detect(&config.ffprobe_path, config.probe_timeout).await?;
    tracing::info!(
        version = ffprobe.version(),
        path = %config.ffprobe_path.display(),
        "found ffprobe"
    );

    let db = db::open(&config.database_path).await?;
    tracing::info!(path = %config.database_path.display(), "opened the database");

    let listener = TcpListener::bind(config.listen_addr)
        .await
        .map_err(|source| StartupError::Bind {
            addr: config.listen_addr,
            source,
        })?;

    tracing::info!(
        version = VERSION,
        commit = COMMIT,
        "listening on http://{}",
        config.listen_addr
    );

    axum::serve(listener, http::router(AppState::new(db.clone(), ffprobe)))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(StartupError::Serve)?;

    // Checkpoints the WAL into the database file and runs `PRAGMA optimize`.
    db.close().await;
    tracing::info!("shutdown complete");

    Ok(())
}

/// Resolves when the process is asked to stop, so in-flight requests can finish.
/// `docker stop` sends SIGTERM and waits ten seconds before SIGKILL.
async fn shutdown_signal() {
    let interrupt = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "could not listen for SIGINT");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};

        match signal(SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "could not listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = interrupt => tracing::info!("interrupted, shutting down"),
        () = terminate => tracing::info!("terminated, shutting down"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bind_error_names_the_fix() {
        let message = StartupError::Bind {
            addr: "127.0.0.1:8040".parse().unwrap(),
            source: io::Error::from(io::ErrorKind::AddrInUse),
        }
        .to_string();

        assert!(message.contains("127.0.0.1:8040"), "{message}");
        assert!(message.contains("LUX_PORT"), "{message}");
    }
}
