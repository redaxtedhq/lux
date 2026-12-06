//! `GET /api/events`: what happens in the background, as server-sent events.
//!
//! Each event's `data` is one JSON object with a `type`: the bus's events
//! (see [`crate::events::Event`]), or `{ "type": "resync" }` when this
//! listener fell behind and missed some. Events are hints: the web app fetches
//! the snapshots they point at, and fetches everything again after a resync or
//! a reconnect.
//!
//! A stream runs until the client goes away or the server begins to stop. It's
//! mounted outside the JSON endpoints' timeout.

use std::convert::Infallible;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::response::sse::{self, KeepAlive, Sse};
use axum::routing::get;
use futures_util::{Stream, StreamExt};
use serde::Serialize;
use tokio::sync::broadcast::error::RecvError;

use crate::events::Event;
use crate::state::AppState;

/// A comment line this often keeps proxies from closing a quiet stream.
const KEEP_ALIVE: Duration = Duration::from_secs(15);

pub fn routes() -> Router<AppState> {
    Router::new().route("/events", get(stream))
}

/// One message on the stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Message {
    Event(Event),
    /// Some events were missed: refetch everything.
    Resync(Resync),
}

/// `{ "type": "resync" }`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename = "resync")]
pub struct Resync {}

impl Message {
    /// The message as one server-sent event.
    fn to_sse(&self) -> sse::Event {
        sse::Event::default()
            .json_data(self)
            .unwrap_or_else(|error| {
                // Ids, statuses, numbers and strings always serialize.
                tracing::error!(%error, "couldn't serialize an event");
                sse::Event::default().data(r#"{"type":"resync"}"#)
            })
    }
}

/// `GET /api/events`
async fn stream(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<sse::Event, Infallible>>> {
    // Subscribed before the response starts, so nothing published after the
    // client sees it open is missed.
    let receiver = state.jobs.events().subscribe();

    let messages = futures_util::stream::unfold(receiver, |mut receiver| async move {
        let message = match receiver.recv().await {
            Ok(event) => Message::Event(event),
            Err(RecvError::Lagged(missed)) => {
                tracing::debug!(missed, "an event listener fell behind");
                Message::Resync(Resync {})
            }
            // The bus lives as long as the server.
            Err(RecvError::Closed) => return None,
        };

        Some((Ok(message.to_sse()), receiver))
    })
    .take_until(state.jobs.stopping());

    // A comment first, so the body starts at once: Firefox doesn't report a
    // stream open until some of it arrives, so its pages caught up (and its
    // end-to-end tests waited) until the first keep-alive.
    let opening = futures_util::stream::once(async { Ok(sse::Event::default().comment("open")) });

    Sse::new(opening.chain(messages)).keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::body::{Body, Bytes};
    use axum::http::{Request, StatusCode, header};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use crate::events::Event;
    use crate::http::router;
    use crate::ids::{AuditRunId, ScanId};
    use crate::scans::ScanStatus;
    use crate::state::AppState;

    async fn open(state: &AppState) -> Body {
        let response = router(state.clone())
            .oneshot(Request::get("/api/events").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );

        // The stream opens with a comment, so browsers see a body at once.
        let mut body = response.into_body();
        let opening = next(&mut body).await.expect("the stream is open");
        assert_eq!(std::str::from_utf8(&opening).unwrap(), ": open\n\n");

        body
    }

    /// The next chunk of the stream, or `None` once it has ended.
    async fn next(body: &mut Body) -> Option<Bytes> {
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame())
            .await
            .expect("the stream should send something")?
            .unwrap();

        Some(frame.into_data().unwrap())
    }

    async fn next_json(body: &mut Body) -> serde_json::Value {
        let chunk = next(body).await.expect("the stream is open");
        let text = std::str::from_utf8(&chunk).unwrap();
        let data = text
            .strip_prefix("data: ")
            .and_then(|rest| rest.strip_suffix("\n\n"))
            .unwrap_or_else(|| panic!("not one data line: {text:?}"));

        serde_json::from_str(data).unwrap()
    }

    #[tokio::test]
    async fn test_events_are_streamed_as_json() {
        let state = AppState::for_tests().await;
        let mut body = open(&state).await;
        let scan_id = ScanId::generate();
        let audit_run_id = AuditRunId::generate();

        state.jobs.events().publish(Event::ScanFinished {
            scan_id,
            status: ScanStatus::Cancelled,
        });
        state
            .jobs
            .events()
            .publish(Event::AuditRunStarted { audit_run_id });

        assert_eq!(
            next_json(&mut body).await,
            serde_json::json!({ "type": "scan_finished", "scanId": scan_id, "status": "cancelled" })
        );
        assert_eq!(
            next_json(&mut body).await,
            serde_json::json!({ "type": "audit_run_started", "auditRunId": audit_run_id })
        );
    }

    #[tokio::test]
    async fn test_a_listener_that_falls_behind_is_told_to_resync() {
        let state = AppState::for_tests().await;
        let mut body = open(&state).await;

        for _ in 0..1000 {
            state.jobs.events().publish(Event::AuditRunStarted {
                audit_run_id: AuditRunId::generate(),
            });
        }

        assert_eq!(
            next_json(&mut body).await,
            serde_json::json!({ "type": "resync" })
        );
        // Then it carries on with what's still on the bus.
        assert_eq!(next_json(&mut body).await["type"], "audit_run_started");
    }

    /// Otherwise the server would wait for every open stream before exiting.
    #[tokio::test]
    async fn test_streams_end_when_the_server_stops() {
        let state = AppState::for_tests().await;
        let mut body = open(&state).await;

        state.jobs.begin_shutdown();

        assert_eq!(next(&mut body).await, None);
    }

    #[tokio::test]
    async fn test_only_get_is_allowed() {
        let response = router(AppState::for_tests().await)
            .oneshot(Request::post("/api/events").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    }
}
