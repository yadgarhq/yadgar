//! Scripted answers, and the requests that arrived — for tests that need a
//! socket.
//!
//! Deliberately not a web framework and deliberately not shared state: each call
//! binds its own ephemeral port and serves its own script, so no test can ever
//! observe another test's traffic. The script's requests are served one
//! connection at a time, in the order they arrive. After the script, the server
//! keeps its port until the test's runtime is dropped: it answers `read_blocks`
//! and closes any other connection unanswered (or holds it, for
//! [`answer_each_then_hold`]).
//!
//! It exists for the properties that live in the request itself. A credential
//! attached inside a request builder and a status code checked on the way back
//! are both invisible to a pure function, which is why deleting either survived
//! a full suite.
//!
//! **A `read_blocks` CALL IS ANSWERED APART** (block B7). `session-start` reads
//! the blocks CONCURRENTLY with the task listing, so a hook test sends two
//! requests that race for the one scripted answer. Every server here answers a
//! `read_blocks` call with an empty set ([`NO_BLOCKS`]), which renders no
//! section, OUTSIDE the script: before, during or after it, a block read never
//! spends a scripted answer and is never in the requests returned. A test of the block read
//! itself uses [`answer_by_tool`].

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::task::JoinHandle;

/// Bind an ephemeral port and answer the first request that is not a
/// `read_blocks` call with *status* and *body*.
///
/// Returns the address to point a client at, and a handle yielding THE WHOLE
/// REQUEST as it arrived on the wire — head, blank line, and the body when the
/// request declared a `Content-Length`.
///
/// **THE BODY IS READ TOO, and it was not always.** A credential in a header is
/// visible in the head alone; an enrolment secret is a field in a JSON body, and
/// a test that stopped at the blank line could not tell a client sending the
/// `secret` field from one sending the whole base64 blob — which the contract
/// says are different requests, one of which the gateway refuses.
pub async fn answer_once(
    status: &'static str,
    body: &'static str,
) -> (SocketAddr, JoinHandle<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let addr = listener.local_addr().expect("the bound address");

    let served = tokio::spawn(async move {
        let request = serve_one(&listener, status, body).await;
        tokio::spawn(after_script(listener, false));
        request
    });
    (addr, served)
}

/// [`answer_once`] for a conversation: answer each request that is not a
/// `read_blocks` call with the next of *answers*, in the order the connections
/// arrive, and yield those requests as they arrived. Each response says
/// `Connection: close`, so the client opens a new connection per request and,
/// for one client sending one request at a time, the order is the order sent.
pub async fn answer_each(
    answers: Vec<(&'static str, &'static str)>,
) -> (SocketAddr, JoinHandle<Vec<String>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let addr = listener.local_addr().expect("the bound address");
    let served = tokio::spawn(async move {
        let mut requests = Vec::new();
        for (status, body) in answers {
            requests.push(serve_one(&listener, status, body).await);
        }
        tokio::spawn(after_script(listener, false));
        requests
    });
    (addr, served)
}

/// [`answer_each`], then hold every later connection that is not a
/// `read_blocks` call open and never answer it: a gateway that stalls after
/// the first requests. Block reads are still answered. The server runs until
/// the runtime is dropped.
pub async fn answer_each_then_hold(answers: Vec<(&'static str, &'static str)>) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let addr = listener.local_addr().expect("the bound address");
    tokio::spawn(async move {
        for (status, body) in answers {
            serve_one(&listener, status, body).await;
        }
        after_script(listener, true).await;
    });
    addr
}

/// The empty `read_blocks` answer every scripted server gives.
pub const NO_BLOCKS: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"{}"}],"structuredContent":{"blocks":[],"ambiguous":[]}}}"#;

/// One route of [`answer_by_tool`]: the tool name, then the status, the body
/// and how long to wait before answering.
pub type Route = (&'static str, &'static str, &'static str, Duration);

/// Answer every `tools/call` by its tool name, CONCURRENTLY: each connection
/// is served by a task of its own, so two requests delayed 7 s each are both
/// answered about 7 s after they arrive, not 14 s. A tool with no route gets
/// a 500. Serves until the runtime is dropped.
pub async fn answer_by_tool(routes: Vec<Route>) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let addr = listener.local_addr().expect("the bound address");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let routes = routes.clone();
            tokio::spawn(async move {
                let request = read_request(&mut socket).await;
                let tool = tool_of(&request);
                let (status, body, delay) = routes
                    .iter()
                    .find(|r| Some(r.0) == tool.as_deref())
                    .map_or(("500 Internal Server Error", "{}", Duration::ZERO), |r| {
                        (r.1, r.2, r.3)
                    });
                tokio::time::sleep(delay).await;
                respond(&mut socket, status, body).await;
            });
        }
    });
    addr
}

/// After the scripted answers: answer each `read_blocks` call with
/// [`NO_BLOCKS`]; close any other connection at once (as a stopped server
/// would refuse it), or, when *hold*, keep it open and never answer.
async fn after_script(listener: tokio::net::TcpListener, hold: bool) {
    let mut held = Vec::new();
    while let Ok((mut socket, _)) = listener.accept().await {
        let request = read_request(&mut socket).await;
        if is_block_read(&request) {
            respond(&mut socket, "200 OK", NO_BLOCKS).await;
        } else if hold {
            held.push(socket);
        }
    }
}

/// The `params.name` of a `tools/call` request, when it has one.
fn tool_of(request: &str) -> Option<String> {
    let (_, body) = request.split_once("\r\n\r\n")?;
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    value
        .pointer("/params/name")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

fn is_block_read(request: &str) -> bool {
    tool_of(request).as_deref() == Some("read_blocks")
}

/// Accept connections on *listener* until one is not a `read_blocks` call;
/// answer the block reads with [`NO_BLOCKS`], and that one with *status* and
/// *body*. The request returned is that one, as it arrived.
async fn serve_one(
    listener: &tokio::net::TcpListener,
    status: &'static str,
    body: &'static str,
) -> String {
    loop {
        let (mut socket, _) = listener.accept().await.expect("one connection");
        let request = read_request(&mut socket).await;
        if is_block_read(&request) {
            respond(&mut socket, "200 OK", NO_BLOCKS).await;
            continue;
        }
        respond(&mut socket, status, body).await;
        return request;
    }
}

/// Read the whole request off *socket*: head, blank line, declared body.
async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
    // READ UNTIL THE HEAD IS COMPLETE, not once. A single `read` returns
    // whatever one TCP segment happened to carry, so a test asserting on a
    // header would pass or fail on packet boundaries.
    let mut head = String::new();
    let mut buf = [0u8; 1024];
    while !head.contains("\r\n\r\n") {
        match socket.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => head.push_str(&String::from_utf8_lossy(&buf[..n])),
        }
    }

    // KEEP READING UNTIL THE DECLARED BODY HAS ARRIVED. reqwest sends the
    // head and the body in separate writes, so a reader that stopped at the
    // blank line would see an empty body on every run and a test asserting
    // on a field would pass for a client that sent nothing at all.
    //
    // MEASURED FROM THE BLANK LINE, not from what has arrived: the head loop
    // above stops on the first read that COMPLETES the head, and that read
    // may already carry part of the body. Counting from `head.len()` would
    // then wait for bytes nobody is going to send, and the test would hang
    // rather than fail.
    let wanted = head
        .find("\r\n\r\n")
        .zip(content_length(&head))
        .map(|(blank, len)| blank + 4 + len);
    while wanted.is_some_and(|w| head.len() < w) {
        match socket.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => head.push_str(&String::from_utf8_lossy(&buf[..n])),
        }
    }

    head
}

/// Answer on *socket* with *status* and *body*, and say `Connection: close`.
async fn respond(socket: &mut tokio::net::TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len(),
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.flush().await;
}

/// The declared body length, or `None` when the request declared none.
fn content_length(head: &str) -> Option<usize> {
    head.lines()
        .take_while(|l| !l.is_empty())
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| value.trim())
        })
        .and_then(|v| v.parse().ok())
}

/// A directory no test shares with another, and none shares with a real install.
///
/// A COUNTER, NOT THE CLOCK (ledger 1195). Every test in one binary shares the
/// pid, and two threads reading the same nanosecond got the same path:
/// `create_dir_all` succeeded for both, and the two tests silently shared one
/// directory. The pid keeps parallel test binaries apart and the counter keeps
/// this binary's calls apart, so within one pid namespace no two live calls
/// can get the same path. A leftover from an earlier process that had the same
/// pid is removed first; `create_dir` then makes the leaf. Across pid
/// namespaces sharing one temp directory (containers), a collision would
/// delete or share a directory silently, not panic.
pub fn scratch_dir(label: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("yadgar-{label}-{}-{n}", std::process::id()));
    // A leftover from an earlier run with the same pid is not a collision
    // between two live tests, so it is cleared rather than refused.
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir(&path).expect("a scratch directory nobody else holds");
    path
}

#[test]
fn scratch_dirs_never_repeat_under_one_label_across_threads() {
    let dirs: Vec<std::path::PathBuf> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..8)
            .map(|_| s.spawn(|| (0..100).map(|_| scratch_dir("same")).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    let unique: std::collections::HashSet<_> = dirs.iter().collect();
    assert_eq!(unique.len(), dirs.len());
    for dir in &dirs {
        let _ = std::fs::remove_dir(dir);
    }
}

/// The `eol` attribute git applies to *path* (relative to the repository) on
/// checkout: `lf`, or `unspecified` when nothing pins it.
pub fn checkout_eol(path: &str) -> String {
    let out = std::process::Command::new("git")
        .args(["check-attr", "eol", "--", path])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("git runs");
    assert!(out.status.success(), "{out:?}");
    let line = String::from_utf8(out.stdout).unwrap();
    line.trim_end().rsplit(": ").next().unwrap().to_string()
}
