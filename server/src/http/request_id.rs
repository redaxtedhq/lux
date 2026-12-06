//! Request ids: one per request, echoed in `x-request-id` and attached to every
//! log line the request produces.

use std::hash::{BuildHasher, RandomState};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::Request;
use axum::http::HeaderValue;
use tower_http::request_id::{MakeRequestId, RequestId};

/// Drops any `x-request-id` the client sent, so the one we generate wins.
///
/// Ids are written into log lines, and nothing legitimately sends one: the web
/// app is served by this process and doesn't need to correlate with anything.
pub async fn discard_incoming(mut request: Request) -> Request {
    request.headers_mut().remove("x-request-id");

    request
}

/// Short ids like `3f9a01c2-1b`: unique within a run and distinct across
/// restarts.
///
/// Not UUIDs. These are read by a person in a Docker log pane and pasted into
/// bug reports, and global uniqueness buys nothing for one process on a home
/// network.
#[derive(Clone, Copy, Default)]
pub struct ShortId;

impl MakeRequestId for ShortId {
    fn make_request_id<B>(&mut self, _request: &axum::http::Request<B>) -> Option<RequestId> {
        HeaderValue::from_str(&next_id()).ok().map(RequestId::new)
    }
}

fn next_id() -> String {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    static NONCE: OnceLock<u32> = OnceLock::new();

    // `RandomState` is seeded by the OS, which gives a per-process value without
    // pulling in a random number generator. Truncating to 32 bits is the point.
    #[allow(clippy::cast_possible_truncation)]
    let nonce = *NONCE.get_or_init(|| RandomState::new().hash_one("lux") as u32);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);

    format!("{nonce:08x}-{sequence:x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ids_are_unique_and_short() {
        let first = next_id();
        let second = next_id();

        assert_ne!(first, second);
        assert!(first.len() <= 20, "{first}");
    }
}
