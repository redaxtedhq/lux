//! Process lifecycle: bind, serve, and shut down cleanly.

use std::future::{Future, IntoFuture};
use std::io;
use std::net::SocketAddr;
use std::pin::pin;
use std::time::Duration;

use axum::Router;
use tokio::net::TcpListener;
use tokio::time::Instant;

use crate::config::Config;
use crate::db::{self, DbError};
use crate::jobs::Jobs;
use crate::probe::{Ffprobe, FfprobeUnavailable};
use crate::state::AppState;
use crate::timestamp::Timestamp;
use crate::{COMMIT, VERSION, audits, backup, http, scans};

/// From the signal to stop, how long open requests and the running job get to
/// finish, together: the job is cancelled at once, and a request still open
/// at the end (a client that stopped sending its body, a backup still being
/// copied) is dropped. `docker stop` waits ten seconds before SIGKILL; the
/// rest covers closing the database and `main`'s wait for blocking work.
const STOP_DEADLINE: Duration = Duration::from_secs(7);

/// How long closing the database (checkpointing the WAL) may take. A close
/// cut short loses nothing: SQLite replays the WAL at the next start.
const DB_CLOSE_LIMIT: Duration = Duration::from_secs(1);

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

    serve_until(
        listener,
        http::router(state),
        &jobs,
        shutdown_signal(),
        STOP_DEADLINE,
    )
    .await
    .map_err(StartupError::Serve)?;

    // Checkpoints the WAL into the database file and runs `PRAGMA optimize`.
    // It waits for connections in use, which a dropped request may still hold.
    if tokio::time::timeout(DB_CLOSE_LIMIT, db.close())
        .await
        .is_err()
    {
        tracing::warn!("closing the database took too long; it'll be tidied at the next start");
    }
    tracing::info!("shutdown complete");

    Ok(())
}

/// Serves `app` until `stop` resolves, then stops the running job at once and
/// gives open requests and the job `grace`, from `stop`, to finish.
/// Requests still open then are dropped: the process is about to exit, and
/// `docker stop` doesn't wait.
async fn serve_until(
    listener: TcpListener,
    app: Router,
    jobs: &Jobs,
    stop: impl Future<Output = ()> + Send + 'static,
    grace: Duration,
) -> io::Result<()> {
    let (stopped_tx, stopped_rx) = tokio::sync::oneshot::channel();
    let stopping = jobs.clone();
    let serving = axum::serve(listener, app).with_graceful_shutdown(async move {
        stop.await;
        let _ = stopped_tx.send(Instant::now() + grace);
        // At once, rather than once requests have drained: ffprobe stops,
        // and no new job starts.
        stopping.begin_shutdown();
    });
    let mut serving = pin!(serving.into_future());

    let deadline = tokio::select! {
        // Only after `stop` (or on an error): requests have drained.
        result = &mut serving => {
            result?;
            None
        }
        Ok(deadline) = stopped_rx => Some(deadline),
    };
    let deadline = match deadline {
        Some(deadline) => {
            if tokio::time::timeout_at(deadline, &mut serving)
                .await
                .is_err()
            {
                tracing::warn!("requests still open at the deadline to stop were dropped");
            }
            deadline
        }
        None => Instant::now() + grace,
    };

    // Waits, until the deadline, for the running job to record how it ended.
    jobs.shutdown(deadline.saturating_duration_since(Instant::now()))
        .await;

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
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpStream;

    use super::*;

    /// A request that never finishes (here, a body that stops arriving) mustn't
    /// keep the server from stopping: `docker stop` would kill it.
    #[tokio::test]
    async fn test_stopping_drops_requests_still_open_at_the_deadline() {
        let state = AppState::for_tests().await;
        let jobs = state.jobs.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let deadline = Duration::from_millis(300);

        let server = tokio::spawn(async move {
            serve_until(
                listener,
                http::router(state),
                &jobs,
                async move {
                    let _ = stop_rx.await;
                },
                deadline,
            )
            .await
        });

        let mut stalled = TcpStream::connect(addr).await.unwrap();
        stalled
            .write_all(
                b"POST /api/libraries HTTP/1.1\r\nHost: localhost\r\n\
                  Content-Type: application/json\r\nContent-Length: 100\r\n\r\n{",
            )
            .await
            .unwrap();
        // Long enough for the server to be reading the body.
        tokio::time::sleep(Duration::from_millis(100)).await;

        let stopped_at = Instant::now();
        stop_tx.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .expect("the server should stop despite the open request")
            .unwrap()
            .unwrap();

        let took = stopped_at.elapsed();
        assert!(took >= deadline, "stopped before the deadline: {took:?}");
        assert!(
            took < deadline * 3,
            "stopped long after the deadline: {took:?}"
        );
        drop(stalled);
    }

    #[tokio::test]
    async fn test_stopping_without_open_requests_is_immediate() {
        let state = AppState::for_tests().await;
        let jobs = state.jobs.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();

        let stopped_at = Instant::now();
        serve_until(
            listener,
            http::router(state),
            &jobs,
            async {},
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        assert!(stopped_at.elapsed() < Duration::from_secs(1));
    }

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
