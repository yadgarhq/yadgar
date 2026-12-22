//! Shared by the `project_*` binary tests: a scratch root, a git fixture, the
//! built binary run with a scratch config, and a one-shot TLS gateway.
//!
//! This is a binary-only package with no library target, so these tests can
//! reach the client only as a process. `require_https` has no exemption for a
//! test double, so the fake gateway speaks real TLS, with a CA minted per run
//! and handed to the client in `config.json` (`tests/cli.rs` does the same for
//! `login`).

#![allow(dead_code)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// A fresh scratch directory, canonical.
pub fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("yaadgaar-project-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// Run git in *dir* with no global or system config.
pub fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// A repository at *dir* whose origin is *remote*. The host is a sentinel no
/// machine's `insteadOf` rewrites.
pub fn repo_with_origin(dir: &Path, remote: &str) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    git(dir, &["remote", "add", "origin", remote]);
}

/// Write a version 2 map into *config* with *lines*.
pub fn map(config: &Path, lines: &[(&Path, &str)]) {
    let folders: serde_json::Map<String, serde_json::Value> = lines
        .iter()
        .map(|(p, n)| (p.display().to_string(), serde_json::json!(n)))
        .collect();
    std::fs::create_dir_all(config).unwrap();
    std::fs::write(
        config.join("project-map.json"),
        serde_json::json!({"version": 2, "folders": folders}).to_string(),
    )
    .unwrap();
}

/// Run the built binary in *cwd* with *args*, the config in *config* and
/// `HOME` at *home*, feeding *stdin*.
pub fn run(config: &Path, home: &Path, cwd: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yaadgaar"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("YAADGAAR_CONFIG_DIR", config)
        .env("YAADGAAR_STATE_DIR", home.join("state"))
        .env_remove("XDG_STATE_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

/// `hook session-start` with *cwd* as the payload's directory.
pub fn session_start(config: &Path, home: &Path, cwd: &Path) -> Output {
    let payload = serde_json::json!({"hook_event_name": "SessionStart", "cwd": cwd}).to_string();
    run(config, home, cwd, &["hook", "session-start"], &payload)
}

/// A one-shot TLS gateway answering *body*, and a `config.json` in *config*
/// that points at it and trusts its CA. The handle yields the request.
pub fn gateway(config: &Path, body: &'static str) -> std::thread::JoinHandle<String> {
    let (ca_pem, leaf, key) = ca_and_leaf();
    let (port, served) = serve_one_tls(leaf, key, body);
    std::fs::create_dir_all(config).unwrap();
    let saved = serde_json::json!({
        "gateway": format!("https://127.0.0.1:{port}/"),
        "token": "sentinel-token",
        "ca_pem": ca_pem,
    });
    std::fs::write(config.join("config.json"), saved.to_string()).unwrap();
    served
}

fn ca_and_leaf() -> (
    String,
    rustls::pki_types::CertificateDer<'static>,
    rustls::pki_types::PrivateKeyDer<'static>,
) {
    let mut ca_params =
        rcgen::CertificateParams::new(Vec::<String>::new()).expect("empty SAN list");
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca_key = rcgen::KeyPair::generate().expect("a CA key pair");
    let ca_cert = ca_params.self_signed(&ca_key).expect("a self-signed CA");
    let issuer = rcgen::Issuer::from_params(&ca_params, &ca_key);
    let leaf_key = rcgen::KeyPair::generate().expect("a leaf key pair");
    let leaf = rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()])
        .expect("one SAN")
        .signed_by(&leaf_key, &issuer)
        .expect("a leaf signed by the CA");
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
        leaf_key.serialize_der(),
    ));
    (ca_cert.pem(), leaf.der().clone(), key)
}

fn serve_one_tls(
    leaf: rustls::pki_types::CertificateDer<'static>,
    key: rustls::pki_types::PrivateKeyDer<'static>,
    body: &'static str,
) -> (u16, std::thread::JoinHandle<String>) {
    use std::io::Read as _;
    let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("TLS versions")
        .with_no_client_auth()
        .with_single_cert(vec![leaf], key)
        .expect("the leaf and its key match");
    let server = std::sync::Arc::new(server);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let port = listener.local_addr().unwrap().port();
    let served = std::thread::spawn(move || {
        let (sock, _) = listener.accept().expect("one connection");
        let conn = rustls::ServerConnection::new(server).expect("a TLS connection");
        let mut tls = rustls::StreamOwned::new(conn, sock);
        let mut head = String::new();
        let mut buf = [0u8; 4096];
        while !head.contains("\r\n\r\n") {
            match tls.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => head.push_str(&String::from_utf8_lossy(&buf[..n])),
            }
        }
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len(),
        );
        let _ = tls.write_all(response.as_bytes());
        let _ = tls.flush();
        head
    });
    (port, served)
}

/// An empty task listing, as `find_tasks` answers it.
pub const LISTED: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[],"structuredContent":{"tasks":[],"next_page_token":""}}}"#;

/// The `x-yadgar-project` value in a request head, if any.
pub fn project_header(request: &str) -> Option<String> {
    request.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("x-yadgar-project")
            .then(|| value.trim().to_string())
    })
}
