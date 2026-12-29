//! Tests of the download without the internet: a fake [`Fetch`] and fake free space for
//! [`download`], a server of the test's own on `127.0.0.1` for [`HttpFetch`].

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::fake::{Answer, FakeFetch, FreeSpace, model_of, pattern};
use super::*;

const SIZE: usize = 3 * 1024 * 1024 + 123;

struct Run {
    result: Result<PathBuf, DownloadError>,
    events: Vec<DownloadEvent>,
}

fn run(model: &CatalogModel, dir: &Path, env: &DownloadEnv) -> Run {
    let never = AtomicBool::new(false);
    let mut events = Vec::new();
    let result = download(model, dir, env, &never, &mut |e| events.push(e));
    Run { result, events }
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    // The lock files stay for good (see `lock_path`); the tests look at the rest.
    names.retain(|n| !n.ends_with(".lock"));
    names.sort();
    names
}

fn setup(name: &str) -> (tempfile::TempDir, PathBuf, Vec<u8>, &'static CatalogModel) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("models");
    let bytes = pattern(SIZE);
    let model = model_of(name, &bytes);
    (tmp, dir, bytes, model)
}

fn part_of(model: &CatalogModel, dir: &Path) -> PathBuf {
    part_path(dir, &model.files[0])
}

// ---- installed ---------------------------------------------------------------------------

#[test]
fn installed_tells_missing_partial_present_and_unverified_apart() {
    let (_tmp, dir, bytes, model) = setup("a.gguf");
    assert_eq!(installed(model, &dir), Installed::Missing);
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(part_of(model, &dir), &bytes[..1000]).expect("part");
    assert_eq!(installed(model, &dir), Installed::Partial { bytes: 1000 });
    std::fs::write(dir.join("a.gguf"), &bytes[..10]).expect("short");
    assert_eq!(
        installed(model, &dir),
        Installed::Unverified(dir.join("a.gguf"))
    );
    std::fs::write(dir.join("a.gguf"), &bytes).expect("whole");
    assert_eq!(
        installed(model, &dir),
        Installed::Present(dir.join("a.gguf"))
    );
}

// ---- download ----------------------------------------------------------------------------

#[test]
fn a_first_download_puts_the_checked_file_in_place() {
    let (_tmp, dir, bytes, model) = setup("first.gguf");
    let fetch = FakeFetch::new(bytes.clone());
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    let path = got.result.expect("downloaded");
    assert_eq!(path, dir.join("first.gguf"));
    assert_eq!(std::fs::read(&path).expect("read"), bytes);
    assert_eq!(files_in(&dir), ["first.gguf"], "no .part is left");
    assert_eq!(fetch.requests(), [(model.files[0].url.to_string(), 0)]);
    let total = SIZE as u64;
    assert_eq!(got.events.first(), Some(&DownloadEvent::Checking));
    assert_eq!(got.events[1], DownloadEvent::Started { total, from: 0 });
    assert!(
        got.events
            .contains(&DownloadEvent::Progress { done: total, total })
    );
    let n = got.events.len();
    assert_eq!(got.events[n - 2], DownloadEvent::Verifying);
    assert_eq!(got.events[n - 1], DownloadEvent::Done(path));
    assert_eq!(
        installed(model, &dir),
        Installed::Present(dir.join("first.gguf"))
    );
}

#[test]
fn a_partial_download_continues_with_a_range_206() {
    let (_tmp, dir, bytes, model) = setup("resume.gguf");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(part_of(model, &dir), &bytes[..1_000_000]).expect("part");
    let fetch = FakeFetch::new(bytes.clone());
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    got.result.expect("downloaded");
    assert_eq!(fetch.requests()[0].1, 1_000_000);
    assert_eq!(
        got.events[1],
        DownloadEvent::Started {
            total: SIZE as u64,
            from: 1_000_000
        }
    );
    assert_eq!(std::fs::read(dir.join("resume.gguf")).expect("read"), bytes);
}

#[test]
fn a_server_that_ignores_the_range_starts_the_file_over() {
    let (_tmp, dir, bytes, model) = setup("over.gguf");
    std::fs::create_dir_all(&dir).expect("mkdir");
    // Not even a beginning of the file: appending to it would fail the check.
    std::fs::write(part_of(model, &dir), vec![0xAA; 5000]).expect("part");
    let fetch = FakeFetch::new(bytes.clone());
    fetch.set(|s| s.answers.push_back(Answer::IgnoreRange));
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    got.result.expect("downloaded");
    assert_eq!(fetch.requests()[0].1, 5000, "it asked for the rest");
    assert_eq!(
        got.events[1],
        DownloadEvent::Started {
            total: SIZE as u64,
            from: 0
        }
    );
    assert_eq!(std::fs::read(dir.join("over.gguf")).expect("read"), bytes);
}

#[test]
fn range_not_satisfiable_goes_to_the_check() {
    let (_tmp, dir, bytes, model) = setup("416.gguf");
    std::fs::create_dir_all(&dir).expect("mkdir");
    // A part shorter than the file that the server will not continue: checked, wrong, removed.
    std::fs::write(part_of(model, &dir), &bytes[..2000]).expect("part");
    let fetch = FakeFetch::new(bytes.clone());
    fetch.set(|s| s.answers.push_back(Answer::RangeNotSatisfiable));
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    assert_eq!(
        got.result,
        Err(DownloadError::WrongSize {
            expected: SIZE as u64,
            got: 2000
        })
    );
    assert!(got.events.contains(&DownloadEvent::Verifying));
    assert!(files_in(&dir).is_empty(), "{:?}", files_in(&dir));
}

#[test]
fn a_complete_part_is_checked_without_a_request() {
    // What an interrupted run of the old install-model.ps1 can leave: the whole file as .part.
    let (_tmp, dir, bytes, model) = setup("whole.gguf");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(part_of(model, &dir), &bytes).expect("part");
    let fetch = FakeFetch::new(bytes.clone());
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    got.result.expect("installed");
    assert!(fetch.requests().is_empty());
    assert_eq!(files_in(&dir), ["whole.gguf"]);
}

#[test]
fn a_cancel_keeps_the_part_and_the_next_download_continues_it() {
    let (_tmp, dir, bytes, model) = setup("cancel.gguf");
    let fetch = FakeFetch::new(bytes.clone());
    fetch.set(|s| {
        s.hold = true;
        s.hold_after = 1_500_000;
    });
    let cancel = Arc::new(AtomicBool::new(false));
    let thread = {
        let (dir, env, cancel) = (
            dir.clone(),
            fetch.env(FreeSpace::Plenty),
            Arc::clone(&cancel),
        );
        std::thread::spawn(move || download(model, &dir, &env, &cancel, &mut |_| {}))
    };
    fetch.wait("the first bytes", |s| s.served >= 1_500_000);
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    fetch.set(|s| s.hold = false);
    let result = thread.join().expect("thread");
    assert_eq!(result, Err(DownloadError::Cancelled));
    assert!(DownloadError::Cancelled.resumable());
    let part = part_of(model, &dir);
    let kept = std::fs::metadata(&part).expect("the part stays").len();
    assert!(kept >= 1_500_000 && kept < SIZE as u64, "{kept}");
    assert!(!dir.join("cancel.gguf").exists());
    assert_eq!(installed(model, &dir), Installed::Partial { bytes: kept });

    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    got.result.expect("downloaded");
    assert_eq!(fetch.requests()[1].1, kept);
    assert_eq!(std::fs::read(dir.join("cancel.gguf")).expect("read"), bytes);
}

#[test]
fn a_broken_connection_keeps_the_part() {
    let (_tmp, dir, bytes, model) = setup("broken.gguf");
    let fetch = FakeFetch::new(bytes.clone());
    fetch.set(|s| s.break_after = Some(700_000));
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    let err = got.result.expect_err("broken");
    assert!(matches!(err, DownloadError::Network(_)), "{err:?}");
    assert!(err.resumable());
    assert_eq!(
        std::fs::metadata(part_of(model, &dir)).expect("part").len(),
        700_000
    );
    fetch.set(|s| s.break_after = None);
    run(model, &dir, &fetch.env(FreeSpace::Plenty))
        .result
        .expect("resumed");
    assert_eq!(std::fs::read(dir.join("broken.gguf")).expect("read"), bytes);
}

#[test]
fn a_body_that_ends_early_keeps_the_part() {
    let (_tmp, dir, bytes, model) = setup("short.gguf");
    let fetch = FakeFetch::new(bytes[..SIZE - 100].to_vec());
    let err = run(model, &dir, &fetch.env(FreeSpace::Plenty))
        .result
        .expect_err("short");
    assert!(matches!(err, DownloadError::Network(_)), "{err:?}");
    assert_eq!(
        std::fs::metadata(part_of(model, &dir)).expect("part").len(),
        SIZE as u64 - 100
    );
}

#[test]
fn a_file_longer_than_the_list_says_is_wrong_and_removed() {
    let (_tmp, dir, bytes, model) = setup("long.gguf");
    let mut longer = bytes.clone();
    longer.extend_from_slice(&[1; 10]);
    let fetch = FakeFetch::new(longer);
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    match got.result {
        Err(DownloadError::WrongSize { expected, got }) => {
            assert_eq!(expected, SIZE as u64);
            assert!(got > expected);
        }
        other => panic!("{other:?}"),
    }
    assert!(files_in(&dir).is_empty(), "{:?}", files_in(&dir));
}

#[test]
fn a_file_with_another_hash_is_removed() {
    let (_tmp, dir, bytes, model) = setup("hash.gguf");
    let mut other = bytes.clone();
    other[SIZE / 2] ^= 0xFF;
    let fetch = FakeFetch::new(other);
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    assert_eq!(got.result, Err(DownloadError::WrongHash));
    assert!(!DownloadError::WrongHash.resumable());
    assert!(got.events.contains(&DownloadEvent::Verifying));
    assert!(files_in(&dir).is_empty(), "{:?}", files_in(&dir));
}

#[test]
fn a_model_already_there_is_not_downloaded_again() {
    let (_tmp, dir, bytes, model) = setup("there.gguf");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("there.gguf"), &bytes).expect("write");
    let fetch = FakeFetch::new(bytes);
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    assert_eq!(
        got.result,
        Err(DownloadError::AlreadyInstalled(dir.join("there.gguf")))
    );
    assert!(fetch.requests().is_empty());
}

#[test]
fn another_file_of_the_name_is_left_alone() {
    let (_tmp, dir, bytes, model) = setup("mine.gguf");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("mine.gguf"), b"the user's own model").expect("write");
    let fetch = FakeFetch::new(bytes);
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    assert_eq!(
        got.result,
        Err(DownloadError::Unverified(dir.join("mine.gguf")))
    );
    assert!(fetch.requests().is_empty());
    assert_eq!(
        std::fs::read(dir.join("mine.gguf")).expect("read"),
        b"the user's own model"
    );
}

#[test]
fn too_little_space_is_told_before_any_request() {
    let (_tmp, dir, bytes, model) = setup("space.gguf");
    let fetch = FakeFetch::new(bytes.clone());
    let got = run(model, &dir, &fetch.env(FreeSpace::None));
    assert_eq!(
        got.result,
        Err(DownloadError::NoSpace {
            need: SIZE as u64 + SPACE_MARGIN,
            free: 0
        })
    );
    assert!(fetch.requests().is_empty());
    // A part already there counts.
    std::fs::write(part_of(model, &dir), &bytes[..1000]).expect("part");
    let got = run(model, &dir, &fetch.env(FreeSpace::None));
    assert_eq!(
        got.result,
        Err(DownloadError::NoSpace {
            need: SIZE as u64 - 1000 + SPACE_MARGIN,
            free: 0
        })
    );
    // Free space that cannot be read does not stop it.
    run(model, &dir, &fetch.env(FreeSpace::Unknown))
        .result
        .expect("downloaded");
}

#[test]
fn an_error_status_and_no_connection_are_reported() {
    let (_tmp, dir, bytes, model) = setup("status.gguf");
    let fetch = FakeFetch::new(bytes);
    fetch.set(|s| {
        s.answers.push_back(Answer::Status(404));
        s.answers.push_back(Answer::Unreachable);
    });
    let env = fetch.env(FreeSpace::Plenty);
    assert_eq!(run(model, &dir, &env).result, Err(DownloadError::Http(404)));
    let err = run(model, &dir, &env).result.expect_err("unreachable");
    assert!(matches!(err, DownloadError::Network(_)), "{err:?}");
    assert!(!dir.join("status.gguf").exists());
}

#[test]
fn progress_never_goes_down_and_comes_at_most_every_percent_or_interval() {
    let (_tmp, dir, bytes, model) = setup("progress.gguf");
    let fetch = FakeFetch::new(bytes);
    // Many small reads: one event per read would be more than 800.
    fetch.set(|s| s.piece = 4096);
    let started = Instant::now();
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    let elapsed = started.elapsed();
    got.result.expect("downloaded");
    let done: Vec<u64> = got
        .events
        .iter()
        .filter_map(|e| match e {
            DownloadEvent::Progress { done, .. } => Some(*done),
            _ => None,
        })
        .collect();
    assert!(done.windows(2).all(|w| w[0] < w[1]), "{done:?}");
    assert_eq!(done.last(), Some(&(SIZE as u64)));
    let by_time = (elapsed.as_millis() / PROGRESS_INTERVAL.as_millis()) as usize + 1;
    assert!(done.len() <= 101 + by_time, "{} events", done.len());
}

#[test]
fn a_job_runs_on_its_thread_and_reports_the_end() {
    let (_tmp, dir, bytes, model) = setup("job.gguf");
    let fetch = FakeFetch::new(bytes.clone());
    let calls = Arc::new(Mutex::new(0u32));
    let counted = Arc::clone(&calls);
    let job = DownloadJob::start(
        model,
        dir.clone(),
        fetch.env(FreeSpace::Plenty),
        Arc::new(move || *counted.lock().expect("lock") += 1),
    );
    let snap = wait_job(&job);
    assert_eq!(snap.state, DownloadState::Done(dir.join("job.gguf")));
    assert_eq!(snap.done, SIZE as u64);
    assert!((snap.fraction() - 1.0).abs() < f32::EPSILON);
    assert!(*calls.lock().expect("lock") >= 1);

    // Cancelled while it receives.
    std::fs::remove_file(dir.join("job.gguf")).expect("remove");
    fetch.set(|s| {
        s.hold = true;
        s.hold_after = s.served + 1_000_000;
    });
    let job = DownloadJob::start(
        model,
        dir.clone(),
        fetch.env(FreeSpace::Plenty),
        Arc::new(|| {}),
    );
    let target = fetch.get(|s| s.hold_after);
    fetch.wait("the first bytes", |s| s.served >= target);
    job.cancel();
    fetch.set(|s| s.hold = false);
    let snap = wait_job(&job);
    assert_eq!(snap.state, DownloadState::Failed(DownloadError::Cancelled));
    assert!(part_of(model, &dir).exists());
}

fn wait_job(job: &DownloadJob) -> DownloadSnapshot {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let snap = job.snapshot();
        if snap.finished() {
            return snap;
        }
        assert!(Instant::now() < deadline, "the job did not end: {snap:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

// ---- HttpFetch against a server of the test's own ----------------------------------------

/// A tiny HTTP/1.1 server on `127.0.0.1:0`. `/file` honours `Range`, `/ignore` does not,
/// `/gone` answers 416 to a range, `/moved` redirects to `/file`. It records each request's
/// path and `Range` header.
/// The path and the `Range` header of each request a [`TestServer`] got.
type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

struct TestServer {
    base: String,
    seen: Seen,
}

impl TestServer {
    fn start(bytes: Vec<u8>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("addr"));
        let seen: Seen = Arc::default();
        let record = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let (bytes, record) = (bytes.clone(), Arc::clone(&record));
                std::thread::spawn(move || serve(stream, &bytes, &record));
            }
        });
        TestServer { base, seen }
    }

    fn seen(&self) -> Vec<(String, Option<String>)> {
        self.seen.lock().expect("lock").clone()
    }
}

fn serve(stream: TcpStream, bytes: &[u8], seen: &Mutex<Vec<(String, Option<String>)>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
    let mut range = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("range")
        {
            range = Some(value.trim().to_string());
        }
    }
    seen.lock()
        .expect("lock")
        .push((path.clone(), range.clone()));
    let from: Option<usize> = range
        .as_deref()
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.strip_suffix('-'))
        .and_then(|n| n.parse().ok());
    let mut out = stream;
    let (status, extra, body): (&str, String, &[u8]) = match (path.as_str(), from) {
        ("/moved", _) => ("302 Found", "Location: /file\r\n".into(), b""),
        ("/file", Some(f)) if f < bytes.len() => (
            "206 Partial Content",
            format!(
                "Content-Range: bytes {f}-{}/{}\r\n",
                bytes.len() - 1,
                bytes.len()
            ),
            &bytes[f..],
        ),
        ("/file", Some(_)) | ("/gone", Some(_)) => {
            ("416 Range Not Satisfiable", String::new(), b"")
        }
        // Always from the start, whatever was asked.
        ("/shifted", _) => (
            "206 Partial Content",
            format!(
                "Content-Range: bytes 0-{}/{}\r\n",
                bytes.len() - 1,
                bytes.len()
            ),
            bytes,
        ),
        ("/short", _) => ("200 OK", String::new(), &bytes[..bytes.len() - 1]),
        ("/file" | "/ignore" | "/gone" | "/unsized", _) => ("200 OK", String::new(), bytes),
        _ => ("404 Not Found", String::new(), b""),
    };
    // `/unsized` ends with the connection, without a length.
    let length = if path == "/unsized" {
        String::new()
    } else {
        format!("Content-Length: {}\r\n", body.len())
    };
    let head = format!("HTTP/1.1 {status}\r\n{length}Connection: close\r\n{extra}\r\n");
    let _ = out.write_all(head.as_bytes());
    let _ = out.write_all(body);
    let _ = out.flush();
}

fn read_all(mut response: FetchResponse) -> (u16, Option<u64>, Vec<u8>) {
    let mut body = Vec::new();
    response.body.read_to_end(&mut body).expect("body");
    (response.status, response.length, body)
}

#[test]
fn http_fetch_asks_for_a_range_and_reads_206_200_and_416() {
    let bytes = pattern(100_000);
    let server = TestServer::start(bytes.clone());
    let fetch = HttpFetch::local();

    let (status, length, body) =
        read_all(fetch.get(&format!("{}/file", server.base), 0).expect("get"));
    assert_eq!((status, length), (200, Some(100_000)));
    assert_eq!(body, bytes);

    let (status, length, body) = read_all(
        fetch
            .get(&format!("{}/file", server.base), 40_000)
            .expect("get"),
    );
    assert_eq!((status, length), (206, Some(60_000)));
    assert_eq!(body, &bytes[40_000..]);

    let (status, _, body) = read_all(
        fetch
            .get(&format!("{}/ignore", server.base), 40_000)
            .expect("get"),
    );
    assert_eq!(status, 200);
    assert_eq!(body, bytes);

    let (status, _, _) = read_all(
        fetch
            .get(&format!("{}/gone", server.base), 100_000)
            .expect("get"),
    );
    assert_eq!(status, 416);

    let (status, _, _) = read_all(
        fetch
            .get(&format!("{}/nothing", server.base), 0)
            .expect("get"),
    );
    assert_eq!(status, 404);

    assert_eq!(
        server.seen(),
        [
            ("/file".to_string(), None),
            ("/file".to_string(), Some("bytes=40000-".to_string())),
            ("/ignore".to_string(), Some("bytes=40000-".to_string())),
            ("/gone".to_string(), Some("bytes=100000-".to_string())),
            ("/nothing".to_string(), None),
        ]
    );
}

#[test]
fn http_fetch_follows_a_redirect_with_the_range() {
    let bytes = pattern(50_000);
    let server = TestServer::start(bytes.clone());
    let (status, _, body) = read_all(
        HttpFetch::local()
            .get(&format!("{}/moved", server.base), 10_000)
            .expect("get"),
    );
    assert_eq!(status, 206);
    assert_eq!(body, &bytes[10_000..]);
    assert_eq!(
        server.seen(),
        [
            ("/moved".to_string(), Some("bytes=10000-".to_string())),
            ("/file".to_string(), Some("bytes=10000-".to_string())),
        ]
    );
}

#[test]
fn http_fetch_refuses_plain_http_and_reports_no_server() {
    // The real fetch goes over HTTPS only: a plain address is refused before it is sent.
    let bytes = pattern(10);
    let server = TestServer::start(bytes);
    let err = HttpFetch::new()
        .get(&format!("{}/file", server.base), 0)
        .expect_err("http refused");
    assert!(matches!(err, DownloadError::Network(_)), "{err:?}");
    assert!(server.seen().is_empty());
    // Nobody listens on a port that was just freed.
    let port = TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port();
    let err = HttpFetch::local()
        .get(&format!("http://127.0.0.1:{port}/file"), 0)
        .expect_err("no server");
    assert!(matches!(err, DownloadError::Network(_)), "{err:?}");
}

#[test]
fn a_download_through_http_fetch_resumes_and_installs() {
    // The whole path with the real HTTP code: a part, a range request, the check, the rename.
    let bytes = pattern(SIZE);
    let server = TestServer::start(bytes.clone());
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("models");
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let template = model_of("http.gguf", &bytes);
    let files: &'static [ModelFile] = Box::leak(
        vec![ModelFile {
            url: leak(format!("{}/moved", server.base)),
            ..template.files[0]
        }]
        .into_boxed_slice(),
    );
    let model = CatalogModel { files, ..*template };
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(part_path(&dir, &files[0]), &bytes[..123_456]).expect("part");
    let env = DownloadEnv {
        fetch: Arc::new(HttpFetch::local()),
        free_space: |_| Ok(1 << 40),
    };
    run(&model, &dir, &env).result.expect("downloaded");
    assert_eq!(std::fs::read(dir.join("http.gguf")).expect("read"), bytes);
    assert_eq!(
        server.seen()[1],
        ("/file".to_string(), Some("bytes=123456-".to_string()))
    );
}

#[test]
fn content_range_is_read_as_start_and_total() {
    use super::http::parse_content_range;
    assert_eq!(
        parse_content_range("bytes 100-199/1000"),
        Some((100, Some(1000)))
    );
    assert_eq!(parse_content_range("bytes 0-0/*"), Some((0, None)));
    assert_eq!(parse_content_range(" bytes  7-9/10 "), Some((7, Some(10))));
    for bad in [
        "bytes */1000",
        "items 0-1/2",
        "bytes 9-1/10",
        "bytes x-1/2",
        "bytes 0-1",
        "",
    ] {
        assert_eq!(parse_content_range(bad), None, "{bad}");
    }
}

/// A part of the first 1000 bytes, then one answer of `fetch` to the range request: refused,
/// with the part as it was.
fn refused_resume(answer: Answer, want: DownloadError) {
    let (_tmp, dir, bytes, model) = setup("resume-refused.gguf");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(part_of(model, &dir), &bytes[..1000]).expect("part");
    let fetch = FakeFetch::new(bytes.clone());
    fetch.set(|s| s.answers.push_back(answer.clone()));
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    assert_eq!(got.result, Err(want), "{answer:?}");
    assert_eq!(
        std::fs::read(part_of(model, &dir)).expect("part"),
        &bytes[..1000],
        "{answer:?}"
    );
    assert!(!dir.join("resume-refused.gguf").exists());
}

#[test]
fn a_206_must_continue_the_part_of_the_same_file() {
    // Another start.
    refused_resume(
        Answer::Partial {
            start: 0,
            total: Some(SIZE as u64),
        },
        DownloadError::BadResume(206),
    );
    // Another file.
    refused_resume(
        Answer::Partial {
            start: 1000,
            total: Some(SIZE as u64 + 1),
        },
        DownloadError::BadResume(206),
    );
    // An unknown total is fine.
    let (_tmp, dir, bytes, model) = setup("star.gguf");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(part_of(model, &dir), &bytes[..1000]).expect("part");
    let fetch = FakeFetch::new(bytes.clone());
    fetch.set(|s| {
        s.answers.push_back(Answer::Partial {
            start: 1000,
            total: None,
        })
    });
    run(model, &dir, &fetch.env(FreeSpace::Plenty))
        .result
        .expect("downloaded");
    assert_eq!(std::fs::read(dir.join("star.gguf")).expect("read"), bytes);
}

#[test]
fn a_200_to_a_range_request_must_be_the_whole_file_of_the_list() {
    refused_resume(
        Answer::Whole {
            length: Some(SIZE as u64 - 1),
        },
        DownloadError::BadResume(200),
    );
    refused_resume(
        Answer::Whole { length: None },
        DownloadError::BadResume(200),
    );
}

#[test]
fn http_fetch_answers_that_do_not_continue_the_part_are_refused() {
    let bytes = pattern(SIZE);
    let server = TestServer::start(bytes.clone());
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let template = model_of("loop.gguf", &bytes);
    let answer = |path: &str| {
        HttpFetch::local()
            .get(&format!("{}{path}", server.base), 5000)
            .expect("get")
    };
    assert_eq!(answer("/file").range, Some((5000, Some(SIZE as u64))));
    assert_eq!(answer("/shifted").range, Some((0, Some(SIZE as u64))));
    let no_length = answer("/unsized");
    assert_eq!(
        (no_length.status, no_length.length, no_length.range),
        (200, None, None)
    );
    for path in ["/shifted", "/short", "/unsized"] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("models");
        let files: &'static [ModelFile] = Box::leak(
            vec![ModelFile {
                url: leak(format!("{}{path}", server.base)),
                ..template.files[0]
            }]
            .into_boxed_slice(),
        );
        let model = CatalogModel { files, ..*template };
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(part_path(&dir, &files[0]), &bytes[..5000]).expect("part");
        let env = DownloadEnv {
            fetch: Arc::new(HttpFetch::local()),
            free_space: |_| Ok(1 << 40),
        };
        let err = run(&model, &dir, &env).result.expect_err(path);
        assert!(
            matches!(err, DownloadError::BadResume(_)),
            "{path}: {err:?}"
        );
        assert_eq!(
            std::fs::read(part_path(&dir, &files[0])).expect("part"),
            &bytes[..5000],
            "{path}"
        );
    }
}

// ---- the lock ----------------------------------------------------------------------------

#[test]
fn two_handles_of_one_process_exclude_each_other() {
    // flock locks an open file description, LockFileEx a handle: either way a second open of
    // the lock file in the same process must see the first one's lock.
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join(".m.gguf.lock");
    let open = || {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .expect("open")
    };
    let (a, b) = (open(), open());
    a.try_lock().expect("first lock");
    assert!(matches!(
        b.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(a);
    b.try_lock().expect("free again");
}

#[test]
fn a_download_that_finds_the_lock_taken_touches_nothing() {
    let (_tmp, dir, bytes, model) = setup("busy.gguf");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(part_of(model, &dir), &bytes[..1000]).expect("part");
    let other = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path(&dir, &model.files[0]))
        .expect("open");
    other.try_lock().expect("lock");
    let fetch = FakeFetch::new(bytes.clone());
    let got = run(model, &dir, &fetch.env(FreeSpace::Plenty));
    assert_eq!(got.result, Err(DownloadError::Busy));
    assert!(fetch.requests().is_empty());
    assert_eq!(
        std::fs::read(part_of(model, &dir)).expect("part"),
        &bytes[..1000]
    );
    drop(other);
    run(model, &dir, &fetch.env(FreeSpace::Plenty))
        .result
        .expect("downloaded");
    // The lock file stays, and is not a model.
    assert!(lock_path(&dir, &model.files[0]).exists());
    assert_eq!(
        installed(model, &dir),
        Installed::Present(dir.join("busy.gguf"))
    );
}

#[test]
fn a_second_job_while_one_runs_is_busy() {
    let (_tmp, dir, bytes, model) = setup("twice.gguf");
    let fetch = FakeFetch::new(bytes.clone());
    fetch.set(|s| {
        s.hold = true;
        s.hold_after = 500_000;
    });
    let first = DownloadJob::start(
        model,
        dir.clone(),
        fetch.env(FreeSpace::Plenty),
        Arc::new(|| {}),
    );
    fetch.wait("the first bytes", |s| s.served >= 500_000);
    let second = DownloadJob::start(
        model,
        dir.clone(),
        fetch.env(FreeSpace::Plenty),
        Arc::new(|| {}),
    );
    assert_eq!(
        wait_job(&second).state,
        DownloadState::Failed(DownloadError::Busy)
    );
    fetch.set(|s| s.hold = false);
    assert_eq!(
        wait_job(&first).state,
        DownloadState::Done(dir.join("twice.gguf"))
    );
    assert_eq!(std::fs::read(dir.join("twice.gguf")).expect("read"), bytes);
    assert_eq!(fetch.requests().len(), 1);
}
