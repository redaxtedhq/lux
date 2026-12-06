//! Scans end to end, through the API: libraries in temporary directories, a
//! temporary database, and a stand-in ffprobe that answers with a fixture
//! report. No real media is read. Audit runs share the scans' job slot, so
//! the tests of the two together are here too.
//!
//! The stand-in logs each path it's asked about, so tests can tell what was
//! probed. Files named `*broken*` fail to probe, and files named `*slow*`
//! hang (recording the process id) until they're killed.
#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use lux::db;
use lux::events::Event;
use lux::probe::Ffprobe;
use lux::scans::{LibraryScanStatus, ScanStatus};
use lux::state::AppState;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tempfile::TempDir;
use tower::ServiceExt;

const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

struct Harness {
    app: Router,
    state: AppState,
    dir: TempDir,
}

impl Harness {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("test setup");
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ffprobe/h264_aac_mp4.json");
        let log = dir.path().join("probed.log");
        let pids = dir.path().join("pids");
        let script = format!(
            r#"for path; do :; done
case "$1" in
  -version) echo 'ffprobe version 0.0-fake' ;;
  *)
    echo "$path" >> '{log}'
    case "$path" in
      *broken*) echo 'Invalid data found when processing input' >&2; exit 1 ;;
      *slow*) echo $$ >> '{pids}'; exec sleep 30 ;;
      *) cat '{fixture}' ;;
    esac ;;
esac"#,
            log = log.display(),
            pids = pids.display(),
            fixture = fixture.display(),
        );
        let ffprobe = Ffprobe::detect(fake_ffprobe(dir.path(), &script), PROBE_TIMEOUT)
            .await
            .expect("test setup");
        let db = db::open(&dir.path().join("lux.db"))
            .await
            .expect("test setup");
        let state = AppState::new(db, ffprobe, 2);

        Self {
            app: lux::http::router(state.clone()),
            state,
            dir,
        }
    }

    fn db(&self) -> &SqlitePool {
        &self.state.db
    }

    /// A path under the harness's directory.
    fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().expect("test setup")).expect("test setup");
        std::fs::write(path, contents).expect("test setup");
    }

    /// Paths probed so far, relative to the harness's directory, sorted;
    /// clears the log.
    fn probed(&self) -> Vec<String> {
        let log = self.path("probed.log");
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        std::fs::remove_file(&log).ok();

        let mut paths: Vec<String> = text
            .lines()
            .map(|line| {
                Path::new(line)
                    .strip_prefix(self.dir.path())
                    .expect("test setup")
                    .display()
                    .to_string()
            })
            .collect();
        paths.sort();
        paths
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self.app.clone().oneshot(request).await.expect("test setup");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("test setup")
            .to_bytes();

        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn get(&self, uri: &str) -> (StatusCode, Value) {
        self.send(Request::get(uri).body(Body::empty()).expect("test setup"))
            .await
    }

    async fn post(&self, uri: &str, body: Value) -> (StatusCode, Value) {
        self.send(json_request("POST", uri, &body)).await
    }

    /// Adds an enabled library at a directory under the harness's, and
    /// returns its id.
    async fn add_library(&self, name: &str, relative: &str) -> String {
        let path = self.path(relative);
        std::fs::create_dir_all(&path).expect("test setup");
        let (status, body) = self
            .post(
                "/api/libraries",
                json!({ "name": name, "path": path, "isEnabled": true }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");

        body["id"].as_str().expect("test setup").to_owned()
    }

    async fn library(&self, id: &str) -> Value {
        self.get(&format!("/api/libraries/{id}")).await.1
    }

    /// Starts a scan, which must be accepted, and returns its id.
    async fn start(&self, library_id: Option<&str>) -> String {
        let (status, body) = self
            .post("/api/scans", json!({ "libraryId": library_id }))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["status"], "running", "{body}");

        body["id"].as_str().expect("test setup").to_owned()
    }

    async fn wait_until_finished(&self, id: &str) -> Value {
        for _ in 0..500 {
            let (_, scan) = self.get(&format!("/api/scans/{id}")).await;
            if scan["status"] != "running" {
                return scan;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("scan {id} didn't finish");
    }

    async fn scan(&self, library_id: Option<&str>) -> Value {
        let id = self.start(library_id).await;
        self.wait_until_finished(&id).await
    }

    /// The process ids of the hanging probes, once `count` have started.
    async fn hanging_probes(&self, count: usize) -> Vec<String> {
        for _ in 0..500 {
            let pids: Vec<String> = std::fs::read_to_string(self.path("pids"))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect();
            if pids.len() >= count {
                return pids;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{count} probes didn't start");
    }

    async fn stored_paths(&self) -> Vec<String> {
        let paths: Vec<String> = sqlx::query_scalar("SELECT path FROM media_files ORDER BY path")
            .fetch_all(self.db())
            .await
            .expect("test setup");

        paths
            .into_iter()
            .map(|path| {
                Path::new(&path)
                    .strip_prefix(self.dir.path())
                    .expect("test setup")
                    .display()
                    .to_string()
            })
            .collect()
    }
}

fn json_request(method: &str, uri: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("test setup")
}

/// A stand-in `ffprobe`: a shell script with the given body. Written by a
/// child process, for the reason given in `tests/ffprobe.rs`.
fn fake_ffprobe(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("fake-ffprobe");

    let mut writer = Command::new("sh")
        .args(["-c", r#"cat > "$1""#, "sh"])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("test setup");
    writer
        .stdin
        .take()
        .expect("test setup")
        .write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
        .expect("test setup");
    assert!(writer.wait().expect("test setup").success());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("test setup");

    path
}

/// Waits for each process to be gone. `kill -0` through `sh`, as in
/// `tests/ffprobe.rs`.
async fn assert_all_killed(pids: &[String]) {
    for pid in pids {
        let mut alive = true;
        for _ in 0..250 {
            alive = Command::new("sh")
                .args(["-c", r#"kill -0 "$1""#, "sh", pid])
                .stderr(Stdio::null())
                .status()
                .expect("test setup")
                .success();
            if !alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!alive, "ffprobe (pid {pid}) is still running");
    }
}

fn files(scan: &Value, index: usize) -> Value {
    scan["libraries"][index]["files"].clone()
}

#[tokio::test]
async fn test_scans_probe_whats_new_or_changed_and_sweep_whats_gone() {
    let harness = Harness::new().await;
    let movies = harness.add_library("Movies", "movies").await;
    harness.write("movies/Alien (1979)/Alien.mkv", "a");
    harness.write("movies/Heat.mp4", "b");
    harness.write("movies/broken.mkv", "c");
    harness.write("movies/Alien (1979)/notes.txt", "");

    let first = harness.scan(None).await;

    assert_eq!(first["status"], "completed", "{first}");
    assert_eq!(first["libraries"][0]["status"], "completed", "{first}");
    assert_eq!(
        files(&first, 0),
        json!({ "found": 3, "unchanged": 0, "toProbe": 3, "probed": 2, "failed": 1, "removed": 0 })
    );
    assert_eq!(
        harness.probed(),
        [
            "movies/Alien (1979)/Alien.mkv",
            "movies/Heat.mp4",
            "movies/broken.mkv"
        ]
    );
    assert_eq!(
        harness.library(&movies).await["lastScannedAt"],
        first["libraries"][0]["finishedAt"]
    );

    // Nothing changed: only the file that failed is tried again.
    let second = harness.scan(None).await;

    assert_eq!(
        files(&second, 0),
        json!({ "found": 3, "unchanged": 2, "toProbe": 1, "probed": 0, "failed": 1, "removed": 0 })
    );
    assert_eq!(harness.probed(), ["movies/broken.mkv"]);

    // One file changes, one goes, one arrives.
    harness.write("movies/Heat.mp4", "bigger");
    std::fs::remove_file(harness.path("movies/Alien (1979)/Alien.mkv")).unwrap();
    harness.write("movies/Up.mkv", "d");

    let third = harness.scan(None).await;

    assert_eq!(
        files(&third, 0),
        json!({ "found": 3, "unchanged": 0, "toProbe": 3, "probed": 2, "failed": 1, "removed": 1 })
    );
    assert_eq!(
        harness.probed(),
        ["movies/Heat.mp4", "movies/Up.mkv", "movies/broken.mkv"]
    );
    assert_eq!(
        harness.stored_paths().await,
        ["movies/Heat.mp4", "movies/Up.mkv", "movies/broken.mkv"]
    );

    // A failed probe is stored with its reason.
    let error: Option<String> =
        sqlx::query_scalar("SELECT probe_error FROM media_files WHERE path LIKE '%broken.mkv'")
            .fetch_one(harness.db())
            .await
            .unwrap();
    assert!(
        error.as_deref().unwrap().contains("Invalid data"),
        "{error:?}"
    );
}

#[tokio::test]
async fn test_a_scan_of_one_library_touches_only_that_library() {
    let harness = Harness::new().await;
    let movies = harness.add_library("Movies", "movies").await;
    let tv = harness.add_library("TV", "tv").await;
    harness.write("movies/Heat.mkv", "a");
    harness.write("tv/Pilot.mkv", "b");
    let all = harness.scan(None).await;
    let names: Vec<&Value> = all["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|library| &library["libraryName"])
        .collect();
    assert_eq!(names, ["Movies", "TV"]);
    harness.probed();
    let tv_before = harness.library(&tv).await;

    // TV changes on disk, but only Movies is scanned.
    std::fs::remove_file(harness.path("tv/Pilot.mkv")).unwrap();
    harness.write("tv/Finale.mkv", "c");
    harness.write("movies/Up.mkv", "d");

    let scan = harness.scan(Some(&movies)).await;

    assert_eq!(scan["libraryId"], movies.as_str());
    assert_eq!(scan["libraries"].as_array().unwrap().len(), 1);
    assert_eq!(harness.probed(), ["movies/Up.mkv"]);
    assert_eq!(
        harness.stored_paths().await,
        ["movies/Heat.mkv", "movies/Up.mkv", "tv/Pilot.mkv"]
    );
    assert_eq!(harness.library(&tv).await, tv_before);
    assert_ne!(
        harness.library(&movies).await["lastScannedAt"],
        all["libraries"][0]["finishedAt"]
    );
}

/// An unmounted share is an empty directory. Its files stay, and the scan
/// says why.
#[tokio::test]
async fn test_an_empty_directory_keeps_the_files_stored_from_it() {
    let harness = Harness::new().await;
    let movies = harness.add_library("Movies", "movies").await;
    harness.write("movies/Heat.mkv", "a");
    let first = harness.scan(None).await;
    std::fs::remove_file(harness.path("movies/Heat.mkv")).unwrap();

    let second = harness.scan(None).await;

    assert_eq!(second["status"], "completed", "{second}");
    let library = &second["libraries"][0];
    assert_eq!(library["status"], "failed", "{library}");
    assert!(
        library["error"].as_str().unwrap().contains("mounted"),
        "{library}"
    );
    assert_eq!(harness.stored_paths().await, ["movies/Heat.mkv"]);
    assert_eq!(
        harness.library(&movies).await["lastScannedAt"],
        first["libraries"][0]["finishedAt"]
    );
}

#[tokio::test]
async fn test_a_missing_directory_fails_that_library_and_the_scan_goes_on() {
    let harness = Harness::new().await;
    harness.add_library("Anime", "anime").await;
    harness.add_library("Movies", "movies").await;
    harness.write("anime/Akira.mkv", "a");
    harness.write("movies/Heat.mkv", "b");
    harness.scan(None).await;
    std::fs::rename(harness.path("anime"), harness.path("unmounted")).unwrap();

    let scan = harness.scan(None).await;

    assert_eq!(scan["status"], "completed", "{scan}");
    assert_eq!(scan["libraries"][0]["status"], "failed");
    assert!(
        scan["libraries"][0]["error"]
            .as_str()
            .unwrap()
            .contains("doesn't exist"),
        "{scan}"
    );
    assert_eq!(scan["libraries"][1]["status"], "completed");
    assert_eq!(
        harness.stored_paths().await,
        ["anime/Akira.mkv", "movies/Heat.mkv"]
    );
}

#[tokio::test]
async fn test_one_scan_at_a_time_and_cancelling_stops_ffprobe() {
    let harness = Harness::new().await;
    let movies = harness.add_library("Movies", "movies").await;
    harness.add_library("TV", "tv").await;
    harness.write("movies/slow-1.mkv", "a");
    harness.write("movies/slow-2.mkv", "b");
    harness.write("movies/slow-3.mkv", "c");
    harness.write("tv/Pilot.mkv", "d");

    let id = harness.start(None).await;
    // Two at a time: the third waits.
    let pids = harness.hanging_probes(2).await;

    let (_, active) = harness.get("/api/scans/active").await;
    assert_eq!(active["id"], id.as_str());
    assert_eq!(active["libraries"][0]["status"], "running");
    assert_eq!(active["libraries"][0]["files"]["found"], 3);
    assert_eq!(active["libraries"][0]["files"]["toProbe"], 3);
    assert_eq!(active["libraries"][1]["status"], "pending");

    let (status, body) = harness
        .post("/api/scans", json!({ "libraryId": null }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "scan_running");

    // The library being scanned stays where it is.
    let uri = format!("/api/libraries/{movies}");
    let moved = json!({ "name": "Movies", "path": harness.path("films"), "isEnabled": false });
    let (status, body) = harness.send(json_request("PUT", &uri, &moved)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "library_scanning");
    let (status, body) = harness
        .send(Request::delete(&uri).body(Body::empty()).unwrap())
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "library_scanning");

    let (status, cancelling) = harness
        .post(&format!("/api/scans/{id}/cancel"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{cancelling}");
    assert!(
        cancelling["isCancelling"] == true || cancelling["status"] == "cancelled",
        "{cancelling}"
    );

    let scan = harness.wait_until_finished(&id).await;
    assert_eq!(scan["status"], "cancelled", "{scan}");
    assert_eq!(scan["isCancelling"], false);
    assert_eq!(scan["libraries"][0]["status"], "cancelled");
    assert_eq!(scan["libraries"][1]["status"], "cancelled");
    assert_eq!(scan["libraries"][1]["startedAt"], Value::Null);
    assert_all_killed(&pids).await;
    // Nothing was saved, nor swept, nor recorded as scanned.
    assert!(harness.stored_paths().await.is_empty());
    assert_eq!(harness.library(&movies).await["lastScannedAt"], Value::Null);
    let (_, active) = harness.get("/api/scans/active").await;
    assert_eq!(active, Value::Null);

    // The slot is free again.
    std::fs::remove_file(harness.path("movies/slow-1.mkv")).unwrap();
    std::fs::remove_file(harness.path("movies/slow-2.mkv")).unwrap();
    std::fs::remove_file(harness.path("movies/slow-3.mkv")).unwrap();
    let next = harness.scan(None).await;
    assert_eq!(next["status"], "completed", "{next}");
}

#[tokio::test]
async fn test_shutting_down_cancels_the_scan_and_stops_ffprobe() {
    let harness = Harness::new().await;
    let movies = harness.add_library("Movies", "movies").await;
    harness.write("movies/slow.mkv", "a");
    let id = harness.start(Some(&movies)).await;
    let pids = harness.hanging_probes(1).await;

    harness.state.jobs.shutdown(Duration::from_secs(5)).await;

    let (_, scan) = harness.get(&format!("/api/scans/{id}")).await;
    assert_eq!(scan["status"], "cancelled", "{scan}");
    assert_all_killed(&pids).await;
}

/// The bus carries a running scan's milestones, and its live state once a
/// second while someone listens, and nothing about it after its end.
#[tokio::test]
async fn test_a_scan_publishes_its_progress_and_then_its_end() {
    let harness = Harness::new().await;
    let library_id = harness.add_library("Movies", "movies").await;
    harness.write("movies/quick.mkv", "a");
    harness.write("movies/slow.mkv", "b");
    let mut events = harness.state.jobs.events().subscribe();

    let id = harness.start(Some(&library_id)).await;
    harness.hanging_probes(1).await;

    let mut seen = Vec::new();
    let progress = loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("an event within the interval")
            .expect("test setup");
        match event {
            Event::ScanProgress { scan } => {
                let files = &scan.libraries[0].files;
                if files.probed == 1 {
                    break scan;
                }
            }
            other => seen.push(other),
        }
    };
    assert_eq!(progress.id.to_string(), id);
    assert_eq!(progress.status, ScanStatus::Running);
    assert_eq!(progress.libraries[0].status, LibraryScanStatus::Running);
    assert_eq!(progress.libraries[0].files.found, 2);
    assert_eq!(progress.libraries[0].files.to_probe, Some(2));
    assert!(
        matches!(
            seen.as_slice(),
            [
                Event::ScanStarted { .. },
                Event::LibraryScanStarted { .. },
                ..
            ]
        ),
        "{seen:?}"
    );

    let (status, _) = harness
        .post(&format!("/api/scans/{id}/cancel"), json!(null))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    harness.wait_until_finished(&id).await;

    let mut ending = Vec::new();
    while let Ok(event) = events.try_recv() {
        ending.push(event);
    }
    let end = ending
        .iter()
        .position(|event| matches!(event, Event::ScanFinished { .. }))
        .unwrap_or_else(|| panic!("no end in {ending:?}"));
    assert!(
        matches!(
            ending[end],
            Event::ScanFinished {
                status: ScanStatus::Cancelled,
                ..
            }
        ),
        "{ending:?}"
    );
    assert!(
        ending[..end].iter().any(|event| matches!(
            event,
            Event::LibraryScanFinished {
                status: LibraryScanStatus::Cancelled,
                ..
            }
        )),
        "{ending:?}"
    );
    assert_eq!(ending.len(), end + 1, "{ending:?}");

    // A tick's worth later, still nothing.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(events.try_recv().is_err());

    std::fs::remove_file(harness.path("movies/slow.mkv")).expect("test setup");
}

#[tokio::test]
async fn test_scans_left_running_by_a_crash_are_failed_at_startup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lux.db");
    let db = db::open(&path).await.unwrap();
    sqlx::query(
        "INSERT INTO scans (id, library_id, status, started_at) \
         VALUES ('01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51', NULL, 'running', 1)",
    )
    .execute(&db)
    .await
    .unwrap();
    db.close().await;

    // What the server does at startup, before it accepts any request.
    let db = db::open(&path).await.unwrap();
    let marked = lux::scans::mark_interrupted(&db, lux::timestamp::Timestamp::now())
        .await
        .unwrap();

    assert_eq!(marked, 1);
    let status: String = sqlx::query_scalar("SELECT status FROM scans")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(status, "failed");
}

/// A start request dropped while it waits (its client gone) mustn't leave the
/// slot taken with nothing in it: the scan it asked for still runs, and then
/// the next one can start.
#[tokio::test]
async fn test_a_dropped_start_request_doesnt_wedge_the_slot() {
    let harness = Harness::new().await;
    let movies = harness.add_library("Movies", "movies").await;
    harness.write("movies/Heat.mkv", "a");

    let jobs = &harness.state.jobs;
    let target = lux::scans::Target::Library(movies.parse().unwrap());
    let dropped = tokio::time::timeout(Duration::ZERO, jobs.start_scan(target)).await;
    assert!(
        dropped.is_err(),
        "the request should have been dropped while waiting"
    );

    let mut started = false;
    for _ in 0..500 {
        let (status, _) = harness
            .post("/api/scans", json!({ "libraryId": movies }))
            .await;
        if status == StatusCode::ACCEPTED {
            started = true;
            break;
        }
        assert_eq!(status, StatusCode::CONFLICT);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(started, "the slot was never freed");
    // The dropped request's scan ran too.
    let scans: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM scans")
        .fetch_one(harness.db())
        .await
        .unwrap();
    assert_eq!(scans, 2);
}

#[tokio::test]
async fn test_no_scan_starts_once_shutdown_begins() {
    let harness = Harness::new().await;
    harness.add_library("Movies", "movies").await;

    harness.state.jobs.begin_shutdown();

    let (status, body) = harness
        .post("/api/scans", json!({ "libraryId": null }))
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["code"], "shutting_down");
}

#[tokio::test]
async fn test_no_job_starts_once_shutdown_begins() {
    let harness = Harness::new().await;

    harness.state.jobs.begin_shutdown();

    let (status, body) = harness.post("/api/audit-runs", Value::Null).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["code"], "shutting_down");
}

async fn run_audits(harness: &Harness) -> Value {
    let (status, run) = harness.post("/api/audit-runs", Value::Null).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{run}");
    let id = run["id"].as_str().expect("test setup").to_owned();

    for _ in 0..500 {
        let (_, run) = harness.get(&format!("/api/audit-runs/{id}")).await;
        if run["status"] != "running" {
            return run;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("audit run {id} didn't finish");
}

/// The fixture the stand-in answers with is 1080p at under 4 Mb/s.
#[tokio::test]
async fn test_audits_find_what_scans_saved_and_never_run_alongside_one() {
    let harness = Harness::new().await;
    let movies = harness.add_library("Movies", "movies").await;
    harness.write("movies/Heat (1995).mkv", "a");
    harness.scan(Some(&movies)).await;

    let run = run_audits(&harness).await;
    assert_eq!(run["status"], "completed", "{run}");

    let (_, overview) = harness.get("/api/audits").await;
    assert_eq!(overview["lastRun"], run);
    assert_eq!(overview["isOutdated"], false);
    let (_, findings) = harness.get("/api/audits/low-1080p-bitrate/findings").await;
    assert_eq!(findings["total"], 1, "{findings}");
    assert_eq!(findings["results"][0]["fileName"], "Heat (1995).mkv");
    assert_eq!(findings["results"][0]["libraryName"], "Movies");

    // While a scan runs, the audits wait.
    harness.write("movies/slow.mkv", "b");
    let scan = harness.start(Some(&movies)).await;
    harness.hanging_probes(1).await;
    let (status, body) = harness.post("/api/audit-runs", Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "scan_running");
    harness
        .post(&format!("/api/scans/{scan}/cancel"), Value::Null)
        .await;
    harness.wait_until_finished(&scan).await;

    // A scan that saves a file makes the findings out of date.
    std::fs::remove_file(harness.path("movies/slow.mkv")).expect("test setup");
    harness.write("movies/Ronin (1998).mkv", "c");
    harness.scan(Some(&movies)).await;
    let (_, overview) = harness.get("/api/audits").await;
    assert_eq!(overview["isOutdated"], true);

    // A scan that removes one takes its findings with it.
    std::fs::remove_file(harness.path("movies/Heat (1995).mkv")).expect("test setup");
    harness.scan(Some(&movies)).await;
    let (_, findings) = harness.get("/api/audits/low-1080p-bitrate/findings").await;
    assert_eq!(findings["total"], 0, "{findings}");
}

/// A run holds the slot from before it's recorded: here, recording it waits
/// on another connection's write.
#[tokio::test]
async fn test_no_scan_starts_while_the_audits_run() {
    let harness = Harness::new().await;
    harness.add_library("Movies", "movies").await;

    let mut blocker = harness.db().acquire().await.expect("test setup");
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *blocker)
        .await
        .expect("test setup");

    let app = harness.app.clone();
    let starting = tokio::spawn(async move {
        let request = json_request("POST", "/api/audit-runs", &Value::Null);
        app.oneshot(request).await.expect("test setup").status()
    });

    // The test's runtime has one thread: while this sleeps, the request runs
    // until it waits on the lock, having taken the slot.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (status, body) = harness
        .post("/api/scans", json!({ "libraryId": null }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "audit_running");

    sqlx::query("ROLLBACK")
        .execute(&mut *blocker)
        .await
        .expect("test setup");
    drop(blocker);
    assert_eq!(starting.await.expect("test setup"), StatusCode::ACCEPTED);

    for _ in 0..250 {
        let (_, active) = harness.get("/api/audit-runs/active").await;
        if active.is_null() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the audit run didn't finish");
}
