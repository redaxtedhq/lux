//! `lux healthcheck`: asks a running server whether it's up, for the Docker
//! image's `HEALTHCHECK`.
//!
//! The image has no curl or wget, so the binary checks itself: one plain
//! HTTP/1.1 `GET /api/health` over a blocking socket, and a 200 is healthy.
//! It needs no runtime and no HTTP client, and it reads the same `LUX_HOST`
//! and `LUX_PORT` the server does, so it asks where the server listens.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// How long connecting, sending and reading may each take. Docker's own
/// timeout (in the Dockerfile) is the backstop.
pub const TIMEOUT: Duration = Duration::from_secs(3);

/// The status line is all that's read, and it's short.
const MAX_STATUS_LINE_BYTES: usize = 256;

#[derive(Debug, thiserror::Error)]
pub enum HealthcheckError {
    #[error("LUX_PORT is 0 (a free port, chosen at startup), so there's no known port to check")]
    NoPort,

    #[error("could not reach the server at {addr}: {source}")]
    Unreachable {
        addr: SocketAddr,
        #[source]
        source: io::Error,
    },

    #[error("the server at {addr} answered {status:?}, not 200")]
    Unhealthy { addr: SocketAddr, status: String },
}

/// Where to reach a server that listens on `listen_addr`. One listening on
/// every interface (`0.0.0.0` or `::`, as in a container) is asked on loopback.
pub fn target(listen_addr: SocketAddr) -> Result<SocketAddr, HealthcheckError> {
    if listen_addr.port() == 0 {
        return Err(HealthcheckError::NoPort);
    }

    let ip = match listen_addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };

    Ok(SocketAddr::new(ip, listen_addr.port()))
}

/// Asks the server at `addr` for `/api/health`. Healthy if it answers 200.
pub fn check(addr: SocketAddr, timeout: Duration) -> Result<(), HealthcheckError> {
    let unreachable = |source| HealthcheckError::Unreachable { addr, source };

    let mut stream = TcpStream::connect_timeout(&addr, timeout).map_err(unreachable)?;
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)))
        .map_err(unreachable)?;

    stream
        .write_all(b"GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .map_err(unreachable)?;

    let status_line = read_status_line(&mut stream).map_err(unreachable)?;
    // "HTTP/1.1 200 OK"
    if status_line.split_whitespace().nth(1) == Some("200") {
        Ok(())
    } else {
        Err(HealthcheckError::Unhealthy {
            addr,
            status: status_line,
        })
    }
}

/// Reads up to the end of the first line, or as much of it as fits.
fn read_status_line(stream: &mut impl Read) -> io::Result<String> {
    let mut line = Vec::new();
    let mut buffer = [0; 64];

    while line.len() < MAX_STATUS_LINE_BYTES && !line.contains(&b'\n') {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        line.extend_from_slice(&buffer[..read]);
    }

    if line.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the connection closed without an answer",
        ));
    }

    let end = line
        .iter()
        .position(|&byte| byte == b'\r' || byte == b'\n')
        .unwrap_or(line.len());
    Ok(String::from_utf8_lossy(&line[..end]).into_owned())
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    /// Answers one connection with `response`, and hands back the request it got.
    fn serve_once(response: &'static str) -> (SocketAddr, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                assert!(read > 0, "the request ended early");
                request.extend_from_slice(&buffer[..read]);
            }
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8(request).unwrap()
        });

        (addr, server)
    }

    #[test]
    fn test_target_asks_loopback_when_listening_everywhere() {
        let target = |addr: &str| target(addr.parse().unwrap()).unwrap().to_string();

        assert_eq!(target("0.0.0.0:8040"), "127.0.0.1:8040");
        assert_eq!(target("[::]:8040"), "[::1]:8040");
        assert_eq!(target("192.168.1.10:9000"), "192.168.1.10:9000");
        assert_eq!(target("127.0.0.1:8040"), "127.0.0.1:8040");
    }

    #[test]
    fn test_target_refuses_port_zero() {
        let error = target("0.0.0.0:0".parse().unwrap()).unwrap_err();

        assert!(matches!(error, HealthcheckError::NoPort));
        assert!(error.to_string().contains("LUX_PORT"), "{error}");
    }

    #[test]
    fn test_check_passes_on_200_from_health() {
        let (addr, server) = serve_once("HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");

        check(addr, TIMEOUT).unwrap();

        let request = server.join().unwrap();
        assert!(
            request.starts_with("GET /api/health HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request.contains("\r\nHost: localhost\r\n"), "{request}");
    }

    #[test]
    fn test_check_fails_on_another_status() {
        let (addr, server) =
            serve_once("HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n");

        let error = check(addr, TIMEOUT).unwrap_err();
        server.join().unwrap();

        assert!(
            matches!(&error, HealthcheckError::Unhealthy { status, .. } if status == "HTTP/1.1 503 Service Unavailable"),
            "{error}"
        );
    }

    #[test]
    fn test_check_fails_when_nothing_listens() {
        let addr = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        // The listener is dropped: nothing listens on the port now.

        let error = check(addr, TIMEOUT).unwrap_err();

        assert!(
            matches!(error, HealthcheckError::Unreachable { .. }),
            "{error}"
        );
    }

    #[test]
    fn test_check_gives_up_on_a_silent_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        // Connected (the backlog accepts it), but nothing ever answers.
        let error = check(addr, Duration::from_millis(200)).unwrap_err();
        drop(listener);

        assert!(
            matches!(error, HealthcheckError::Unreachable { .. }),
            "{error}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_check_passes_against_the_server() {
        let state = crate::state::AppState::for_tests().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, crate::http::router(state))
                .await
                .unwrap();
        });

        tokio::task::spawn_blocking(move || check(addr, TIMEOUT))
            .await
            .unwrap()
            .unwrap();
    }
}
