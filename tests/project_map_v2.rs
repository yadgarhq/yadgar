//! The project map's version 2 file, read and written by the built binary.

#![cfg(unix)]

mod common;

use common::*;

#[test]
fn a_version_1_map_prints_both_dropped_entries_and_the_next_write_is_version_2() {
    let root = scratch("map-v1");
    let config = root.join("config");
    let notes = root.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("project-map.json"),
        r#"{"version":1,"projects":{"o/a":"local/u/o/a","o/b":"local/u/o/b"}}"#,
    )
    .unwrap();

    // A version 1 file has no folder lines, so `forget .` fails, and the
    // upgrade is still written.
    let out = run(&config, &root, &notes, &["project", "forget", "."], "");
    assert_ne!(out.status.code(), Some(0), "{out:?}");

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("`o/a` -> `local/u/o/a`"), "{stderr}");
    assert!(stderr.contains("`o/b` -> `local/u/o/b`"), "{stderr}");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(config.join("project-map.json")).unwrap())
            .unwrap();
    assert_eq!(written["version"], 2);
    assert!(written.get("projects").is_none(), "{written}");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn forget_removes_only_that_line_and_needs_no_login() {
    let root = scratch("map-forget");
    let config = root.join("config");
    let notes = root.join("notes");
    let other = root.join("other");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    map(&config, &[(&notes, "local/notes"), (&other, "local/other")]);

    let out = run(
        &config,
        &root,
        &root,
        &["project", "forget", notes.to_str().unwrap()],
        "",
    );

    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(config.join("project-map.json")).unwrap())
            .unwrap();
    assert_eq!(
        written,
        serde_json::json!({"version": 2, "folders": {other.display().to_string(): "local/other"}})
    );
    std::fs::remove_dir_all(&root).ok();
}
