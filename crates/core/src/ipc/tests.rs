use super::*;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

const WAIT: Duration = Duration::from_secs(5);

/// A fresh endpoint for one test: a socket file in `dir` (Linux), a pipe name of its own
/// (Windows, where pipes live in their own namespace).
fn endpoint(dir: &Path, name: &str) -> PathBuf {
    #[cfg(unix)]
    {
        dir.join(name)
    }
    #[cfg(windows)]
    {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let _ = dir;
        PathBuf::from(format!(
            r"\\.\pipe\refdesk-test-{}-{}-{name}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ))
    }
}

/// A connection of our own to `socket`, with the tests' timeout.
fn connect(socket: &Path) -> IpcStream {
    let stream = platform::ipc_connect(socket, WAIT)
        .expect("connect")
        .expect("someone listens");
    stream.set_timeout(WAIT).expect("timeout");
    stream
}

fn open(path: &str, page: Option<u32>) -> IpcRequest {
    IpcRequest::Open {
        targets: vec![OpenTarget {
            path: PathBuf::from(path),
            page,
        }],
        find: None,
    }
}

/// A listener whose requests arrive on the returned channel.
fn collecting(socket: &Path) -> (IpcListener, Receiver<IpcRequest>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let listener = listen(socket, move |req| {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(req);
        }
    })
    .expect("listen");
    (listener, rx)
}

/// Writes raw bytes to the socket and returns the answer line.
fn raw_exchange(socket: &Path, bytes: &[u8]) -> String {
    let stream = connect(socket);
    (&stream).write_all(bytes).expect("write");
    let mut answer = String::new();
    BufReader::new(&stream)
        .read_line(&mut answer)
        .expect("read");
    answer
}

#[test]
fn a_request_round_trips_and_is_acknowledged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, rx) = collecting(&socket);

    let request = open("/docs/a.pdf", Some(4));
    assert!(send(&socket, &request).expect("send"));
    assert_eq!(rx.recv_timeout(WAIT).expect("received"), request);

    let diff = IpcRequest::Diff {
        left: PathBuf::from("/docs/old.pdf"),
        right: PathBuf::from("/docs/new.pdf"),
    };
    assert!(send(&socket, &diff).expect("send"));
    assert_eq!(rx.recv_timeout(WAIT).expect("received"), diff);
}

#[test]
fn the_install_model_request_round_trips() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, rx) = collecting(&socket);
    assert!(send(&socket, &IpcRequest::InstallModel).expect("send"));
    assert_eq!(
        rx.recv_timeout(WAIT).expect("received"),
        IpcRequest::InstallModel
    );
    assert_eq!(
        serde_json::to_string(&IpcRequest::InstallModel).expect("encode"),
        r#"{"type":"install_model"}"#
    );
    assert_eq!(
        IpcRequest::InstallModel.with_absolute_paths(Path::new("/x")),
        IpcRequest::InstallModel
    );
}

/// What an instance from before a request type does with it (an older refdesk receiving
/// `install_model`): it answers an error and handles nothing, so the sender starts itself.
#[test]
fn a_request_type_the_listener_does_not_know_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, rx) = collecting(&socket);
    let answer = raw_exchange(&socket, b"{\"type\":\"from_the_future\"}\n");
    assert!(answer.starts_with("error: unknown variant"), "{answer}");
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn an_empty_open_request_round_trips() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, rx) = collecting(&socket);
    let request = IpcRequest::Open {
        targets: vec![],
        find: None,
    };
    assert!(send(&socket, &request).expect("send"));
    assert_eq!(rx.recv_timeout(WAIT).expect("received"), request);
}

#[test]
fn the_wire_format_is_one_json_line() {
    let json = serde_json::to_string(&open("/a.pdf", Some(1))).expect("encode");
    assert!(!json.contains('\n'));
    let back: IpcRequest = serde_json::from_str(&json).expect("decode");
    assert_eq!(back, open("/a.pdf", Some(1)));
}

#[test]
fn send_without_a_listener_is_false() {
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = endpoint(dir.path(), "none.sock");
    assert!(!send(&missing, &open("/a.pdf", None)).expect("send"));
}

#[cfg(unix)]
#[test]
fn send_to_a_stale_socket_file_is_false() {
    use std::os::unix::net::UnixListener;
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "stale.sock");
    drop(UnixListener::bind(&socket).expect("bind"));
    assert!(socket.exists(), "std leaves the file behind");
    assert!(!send(&socket, &open("/a.pdf", None)).expect("send"));
}

#[cfg(unix)]
#[test]
fn listen_replaces_a_stale_socket_file() {
    use std::os::unix::net::UnixListener;
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "stale.sock");
    drop(UnixListener::bind(&socket).expect("bind"));

    let (_listener, rx) = collecting(&socket);
    assert!(send(&socket, &open("/a.pdf", None)).expect("send"));
    assert!(rx.recv_timeout(WAIT).is_ok());
}

#[cfg(unix)]
#[test]
fn listen_creates_the_missing_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "deeper/still/r.sock");
    let (_listener, _rx) = collecting(&socket);
    assert!(socket.exists());
}

#[test]
fn a_second_listen_fails_while_the_first_is_alive() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, rx) = collecting(&socket);

    let err = listen(&socket, |_| {})
        .err()
        .expect("second listen must fail");
    assert_eq!(err.kind(), io::ErrorKind::AddrInUse);

    // The first instance still works, and the failed attempt left no trace in its input.
    assert!(send(&socket, &open("/a.pdf", None)).expect("send"));
    assert_eq!(
        rx.recv_timeout(WAIT).expect("received"),
        open("/a.pdf", None)
    );
    assert!(rx.try_recv().is_err());
}

#[cfg(unix)]
#[test]
fn listen_refuses_to_replace_a_regular_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("precious");
    std::fs::write(&path, b"data").expect("write");
    let err = listen(&path, |_| {}).err().expect("must fail");
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&path).expect("read"), b"data");
}

#[cfg(unix)]
#[test]
fn the_socket_file_is_private_to_the_owner() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, _rx) = collecting(&socket);
    let mode = std::fs::metadata(&socket)
        .expect("metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_bad_line_gets_an_error_and_later_requests_still_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, rx) = collecting(&socket);

    let answer = raw_exchange(&socket, b"this is not json\n");
    assert!(answer.starts_with("error: "), "{answer:?}");
    let answer = raw_exchange(&socket, b"{\"type\":\"unknown\"}\n");
    assert!(answer.starts_with("error: "), "{answer:?}");
    let answer = raw_exchange(&socket, b"\n");
    assert!(answer.starts_with("error: "), "{answer:?}");
    // A request that ends without its newline is not taken either. (Only a socket can
    // close its writing half and still read the answer.)
    #[cfg(unix)]
    {
        use std::os::unix::net::UnixStream;
        let stream = UnixStream::connect(&socket).expect("connect");
        stream.set_read_timeout(Some(WAIT)).expect("timeout");
        (&stream)
            .write_all(b"{\"type\":\"open\",\"targets\":[]}")
            .expect("write");
        stream
            .shutdown(std::net::Shutdown::Write)
            .expect("shutdown");
        let mut answer = String::new();
        BufReader::new(&stream)
            .read_line(&mut answer)
            .expect("read");
        assert!(answer.starts_with("error: "), "{answer:?}");
    }
    assert!(rx.try_recv().is_err(), "no bad request reached the handler");

    assert!(send(&socket, &open("/a.pdf", None)).expect("send"));
    assert_eq!(
        rx.recv_timeout(WAIT).expect("received"),
        open("/a.pdf", None)
    );
}

#[test]
fn a_too_long_line_is_rejected_and_the_listener_survives() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, rx) = collecting(&socket);

    let stream = connect(&socket);
    let junk = vec![b'x'; MAX_REQUEST_BYTES as usize + 10];
    // The server stops reading at the limit and may close early, so a write error is fine.
    let _ = (&stream).write_all(&junk);
    let mut answer = String::new();
    let _ = BufReader::new(&stream).read_line(&mut answer);
    assert!(
        answer.is_empty() || answer.starts_with("error: "),
        "{answer:?}"
    );

    assert!(send(&socket, &open("/a.pdf", None)).expect("send"));
    assert_eq!(
        rx.recv_timeout(WAIT).expect("received"),
        open("/a.pdf", None)
    );
}

#[test]
fn a_silent_connection_is_dropped_after_the_timeout_and_the_listener_recovers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, rx) = collecting(&socket);

    // Connects and says nothing. The single listener thread waits for it for one timeout
    // (a sender that arrives meanwhile may give up with `Ok(false)`), then moves on.
    let silent = connect(&socket);
    std::thread::sleep(IO_TIMEOUT + Duration::from_millis(500));
    assert!(send(&socket, &open("/a.pdf", None)).expect("send"));
    assert_eq!(
        rx.recv_timeout(WAIT).expect("received"),
        open("/a.pdf", None)
    );
    drop(silent);
}

#[test]
fn send_to_a_server_that_never_answers_gives_up_with_false() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "mute.sock");
    // Bound but never accepting: the system completes the connection, nobody answers.
    let _mute = IpcServer::bind(&socket).expect("bind");

    let started = Instant::now();
    assert!(!send(&socket, &open("/a.pdf", None)).expect("send"));
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(800), "{took:?}");
    assert!(took < Duration::from_secs(4), "{took:?}");
}

#[test]
fn send_treats_a_foreign_answer_as_not_received() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "odd.sock");
    let server = IpcServer::bind(&socket).expect("bind");
    let thread = std::thread::spawn(move || {
        if let Ok(stream) = server.accept() {
            let mut line = String::new();
            let _ = BufReader::new(&stream).read_line(&mut line);
            let _ = (&stream).write_all(b"error: go away\n");
        }
    });
    assert!(!send(&socket, &open("/a.pdf", None)).expect("send"));
    thread.join().expect("server thread");
}

#[test]
fn dropping_the_listener_removes_the_socket_and_ends_the_thread() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    // The thread owns a clone of `witness`; once it ends the clone is gone.
    let witness = Arc::new(());
    let held = Arc::clone(&witness);
    let listener = listen(&socket, move |_| {
        let _ = &held;
    })
    .expect("listen");
    #[cfg(unix)]
    assert!(socket.exists());
    assert_eq!(Arc::strong_count(&witness), 2);

    drop(listener);
    #[cfg(unix)]
    assert!(!socket.exists());
    assert_eq!(Arc::strong_count(&witness), 1, "the thread is gone");
    assert!(!send(&socket, &open("/a.pdf", None)).expect("send"));

    // The path is free again.
    let (_again, _rx) = collecting(&socket);
}

#[test]
fn requests_arrive_in_the_order_they_were_sent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let (_listener, rx) = collecting(&socket);

    for i in 0..50u32 {
        assert!(send(&socket, &open("/a.pdf", Some(i))).expect("send"));
    }
    for i in 0..50u32 {
        assert_eq!(
            rx.recv_timeout(WAIT).expect("received"),
            open("/a.pdf", Some(i))
        );
    }
}

#[test]
fn a_panicking_handler_does_not_kill_the_listener() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = endpoint(dir.path(), "r.sock");
    let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counter = Arc::clone(&calls);
    let _listener = listen(&socket, move |_| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("first request fails");
        }
    })
    .expect("listen");

    // The first request is answered with an error, the second one works.
    assert!(!send(&socket, &open("/a.pdf", None)).expect("send"));
    assert!(send(&socket, &open("/b.pdf", None)).expect("send"));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn relative_paths_become_absolute_under_the_base() {
    let base = Path::new("/work/dir");
    let request = IpcRequest::Open {
        targets: vec![
            OpenTarget {
                path: PathBuf::from("a.pdf"),
                page: None,
            },
            OpenTarget {
                path: PathBuf::from("sub/../b.pdf"),
                page: Some(2),
            },
        ],
        find: None,
    }
    .with_absolute_paths(base);
    assert_eq!(
        request,
        IpcRequest::Open {
            targets: vec![
                OpenTarget {
                    path: PathBuf::from("/work/dir/a.pdf"),
                    page: None
                },
                OpenTarget {
                    path: PathBuf::from("/work/dir/sub/../b.pdf"),
                    page: Some(2)
                },
            ],
            find: None,
        }
    );
}

#[test]
fn absolute_paths_are_left_alone() {
    let base = Path::new("/work/dir");
    assert_eq!(
        absolute_path(Path::new("/elsewhere/a.pdf"), base),
        PathBuf::from("/elsewhere/a.pdf")
    );
    let diff = IpcRequest::Diff {
        left: PathBuf::from("/x/old.pdf"),
        right: PathBuf::from("new.pdf"),
    }
    .with_absolute_paths(base);
    assert_eq!(
        diff,
        IpcRequest::Diff {
            left: PathBuf::from("/x/old.pdf"),
            right: PathBuf::from("/work/dir/new.pdf"),
        }
    );
}

#[test]
fn a_page_fragment_survives_making_the_path_absolute() {
    let target = OpenTarget::parse("manual.pdf#page=12");
    let request = IpcRequest::Open {
        targets: vec![target],
        find: Some("needle".to_owned()),
    }
    .with_absolute_paths(Path::new("/work"));
    assert_eq!(
        request,
        IpcRequest::Open {
            targets: vec![OpenTarget {
                path: PathBuf::from("/work/manual.pdf"),
                page: Some(11)
            }],
            find: Some("needle".to_owned()),
        }
    );
}

#[test]
fn a_find_text_travels_with_an_open_request_and_is_left_out_when_absent() {
    let request = IpcRequest::Open {
        targets: vec![OpenTarget {
            path: PathBuf::from("/a.pdf"),
            page: None,
        }],
        find: Some("hello world".to_owned()),
    };
    let json = serde_json::to_string(&request).expect("encode");
    assert!(json.contains("\"find\":\"hello world\""), "{json}");
    let back: IpcRequest = serde_json::from_str(&json).expect("decode");
    assert_eq!(back, request);
    // Without a text the field is not written at all.
    let json = serde_json::to_string(&open("/a.pdf", None)).expect("encode");
    assert!(!json.contains("find"), "{json}");
}

#[test]
fn an_open_request_of_the_old_format_without_find_is_read() {
    let old = r#"{"type":"open","targets":[{"path":"/a.pdf","page":3}]}"#;
    let request: IpcRequest = serde_json::from_str(old).expect("decode");
    assert_eq!(request, open("/a.pdf", Some(3)));
}

#[test]
fn parse_plain_path() {
    let t = OpenTarget::parse("docs/a.pdf");
    assert_eq!(t.path, PathBuf::from("docs/a.pdf"));
    assert_eq!(t.page, None);
}

#[test]
fn parse_page_fragment_is_one_based_in_and_zero_based_out() {
    let t = OpenTarget::parse("a.pdf#page=12");
    assert_eq!(t.path, PathBuf::from("a.pdf"));
    assert_eq!(t.page, Some(11));
    assert_eq!(OpenTarget::parse("a.pdf#page=1").page, Some(0));
}

#[test]
fn parse_invalid_page_values_open_the_file_at_the_start() {
    for arg in [
        "a.pdf#page=abc",
        "a.pdf#page=",
        "a.pdf#page=0",
        "a.pdf#page=-3",
        "a.pdf#page=99999999999999",
    ] {
        let t = OpenTarget::parse(arg);
        assert_eq!(t.path, PathBuf::from("a.pdf"), "{arg}");
        assert_eq!(t.page, None, "{arg}");
    }
}

#[test]
fn parse_keeps_a_hash_inside_the_file_name() {
    let t = OpenTarget::parse("C#notes.pdf");
    assert_eq!(t.path, PathBuf::from("C#notes.pdf"));
    assert_eq!(t.page, None);

    let t = OpenTarget::parse("C#notes.pdf#page=7");
    assert_eq!(t.path, PathBuf::from("C#notes.pdf"));
    assert_eq!(t.page, Some(6));

    // Not the exact marker: part of the name.
    let t = OpenTarget::parse("a.pdf#pages=7");
    assert_eq!(t.path, PathBuf::from("a.pdf#pages=7"));
    assert_eq!(t.page, None);

    // No file name before the marker: take the whole argument as the path.
    let t = OpenTarget::parse("#page=7");
    assert_eq!(t.path, PathBuf::from("#page=7"));
    assert_eq!(t.page, None);
}
