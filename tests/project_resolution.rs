//! Which `x-yadgar-project` the built binary sends (ADR-1784 R5/R6), read off
//! the wire of a fake TLS gateway through `hook session-start`.

#![cfg(unix)]

mod common;

use common::*;

#[test]
fn a_repository_sends_its_origin_even_inside_a_mapped_folder() {
    let root = scratch("origin-beats-map");
    let config = root.join("config");
    let work = root.join("work");
    let repo = work.join("linux");
    repo_with_origin(&repo, "git@sentinel-forge:Torvalds/Linux.git");
    map(&config, &[(&work, "local/work")]);
    let served = gateway(&config, LISTED);

    let out = session_start(&config, &root, &repo);

    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let request = served.join().unwrap();
    assert_eq!(project_header(&request).as_deref(), Some("torvalds/linux"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_plain_folder_sends_the_longest_mapped_folder_that_contains_it() {
    let root = scratch("longest-map");
    let config = root.join("config");
    let work = root.join("aws-work");
    let sub = work.join("sub");
    std::fs::create_dir_all(&sub).unwrap();

    map(&config, &[(&work, "local/aws-work")]);
    let served = gateway(&config, LISTED);
    session_start(&config, &root, &sub);
    let request = served.join().unwrap();
    assert_eq!(project_header(&request).as_deref(), Some("local/aws-work"));

    map(&config, &[(&work, "local/aws-work"), (&sub, "local/sub")]);
    let served = gateway(&config, LISTED);
    session_start(&config, &root, &sub);
    let request = served.join().unwrap();
    assert_eq!(project_header(&request).as_deref(), Some("local/sub"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_repository_with_no_origin_inside_a_mapped_folder_sends_the_folder_name() {
    let root = scratch("no-origin");
    let config = root.join("config");
    let notes = root.join("notes");
    let repo = notes.join("drafts");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    map(&config, &[(&notes, "local/notes")]);
    let served = gateway(&config, LISTED);

    session_start(&config, &root, &repo);

    let request = served.join().unwrap();
    assert_eq!(project_header(&request).as_deref(), Some("local/notes"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_unreadable_project_id_file_sends_nothing_and_stderr_names_the_file() {
    // #1069 item 1. Bytes that are not UTF-8 rather than a mode: root reads a
    // mode-000 file. Logged in at port 1, so any call would print a notice.
    let root = scratch("unreadable-marker");
    let config = root.join("config");
    let repo = root.join("repo");
    repo_with_origin(&repo, "git@sentinel-forge:owner/repo.git");
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), [0xff, 0xfe, b'x']).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.json"),
        r#"{"gateway":"https://127.0.0.1:1/","token":"sentinel-token"}"#,
    )
    .unwrap();

    let out = session_start(&config, &root, &repo);

    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let file = repo.join(".yadgar").join("project-id");
    assert!(stderr.contains(&file.display().to_string()), "{stderr}");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_unmapped_plain_folder_gets_one_line_naming_project_create() {
    let root = scratch("unmapped-hint");
    let config = root.join("config");
    let folder = root.join("notes");
    std::fs::create_dir_all(&folder).unwrap();

    let out = session_start(&config, &root, &folder);

    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let value: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).expect("one object");
    let text = value["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(text.contains("`yaadgaar project create`"), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");
    std::fs::remove_dir_all(&root).ok();
}
