//! Process lifecycle: bind, serve, and shut down cleanly.

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::net::TcpListener;

use crate::config::Config;
use crate::db::{self, DbError};
use crate::probe::{Ffprobe, FfprobeUnavailable};
use crate::state::AppState;
use crate::timestamp::Timestamp;
use crate::{COMMIT, VERSION, audits, backup, http, scans};

/// How long a running job gets to stop and record how it ended.
/// `docker stop` waits ten seconds before SIGKILL, and the HTTP connections
/// need some of that too.
const JOB_STOP_GRACE: Duration = Duration::from_secs(5);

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

    #[error("could not mark interrupted jobs as failed: {0}")]
    Interrupted(#[source] sqlx::Error),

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
    // The address bound, which differs from the one asked for with port 0
    // (a free port, as the end-to-end tests ask for).
    let addr = listener.local_addr().map_err(|source| StartupError::Bind {
        addr: config.listen_addr,
        source,
    })?;

    // Jobs that were running when the process last stopped are over, and
    // aren't resumed: jobs only ever start because the user asked. After
    // binding, so a second copy started by mistake on the same port stops
    // before it can mark the first one's job failed.
    let now = Timestamp::now();
    let interrupted_scans = scans::mark_interrupted(&db, now)
        .await
        .map_err(StartupError::Interrupted)?;
    let interrupted_audit_runs = audits::mark_interrupted(&db, now)
        .await
        .map_err(StartupError::Interrupted)?;
    // Likewise copies of the database a stopped process was making.
    match backup::remove_leftovers(&db).await {
        Ok(0) => {}
        Ok(removed) => tracing::warn!(removed, "removed unfinished backups left by the last stop"),
        Err(error) => tracing::warn!(%error, "couldn't look for unfinished backups"),
    }
    if interrupted_scans + interrupted_audit_runs > 0 {
        tracing::warn!(
            scans = interrupted_scans,
            audit_runs = interrupted_audit_runs,
            "marked jobs interrupted by the last stop as failed"
        );
    }

    tracing::info!(
        version = VERSION,
        commit = COMMIT,
        "listening on http://{addr}"
    );

    let state = AppState::new(db.clone(), ffprobe, config.probe_concurrency);
    let jobs = state.jobs.clone();

    let stopping = jobs.clone();
    axum::serve(listener, http::router(state))
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            // At once, rather than once requests have drained: ffprobe
            // stops, and no new job starts.
            stopping.begin_shutdown();
        })
        .await
        .map_err(StartupError::Serve)?;

    // Waits for the running job to record how it ended.
    jobs.shutdown(JOB_STOP_GRACE).await;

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
