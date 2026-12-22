//! The project map, version 2: folders to names, a version 1 file read once
//! and dropped, every write under the lock and re-read inside it.

use super::*;

fn scratch(label: &str) -> std::path::PathBuf {
    crate::testserver::scratch_dir(label)
}

fn on_disk(dir: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join(FILE)).unwrap()).unwrap()
}

/// Map *path* to *name*, the way `project create` does.
fn put(dir: &Path, path: &str, name: &str) -> bool {
    let ((), changed) = update(dir, |folders| {
        folders.insert(path.to_string(), name.to_string());
    })
    .unwrap();
    changed
}

fn map_of(lines: &[(&str, &str)]) -> Map {
    Map {
        folders: lines
            .iter()
            .map(|(p, n)| (p.to_string(), n.to_string()))
            .collect(),
        dropped: Vec::new(),
    }
}

#[test]
fn no_file_is_an_empty_map() {
    let dir = scratch("map-none");
    let map = load(&dir).unwrap();
    assert!(map.folders.is_empty() && map.dropped.is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_empty_file_is_an_empty_map_as_jsonfile_treats_one() {
    let dir = scratch("map-empty");
    std::fs::write(dir.join(FILE), "  \n").unwrap();
    assert!(load(&dir).unwrap().folders.is_empty());
    assert!(put(&dir, "/u/notes", "local/notes"));
    assert_eq!(
        on_disk(&dir),
        serde_json::json!({"version": 2, "folders": {"/u/notes": "local/notes"}})
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_line_is_added_then_replaced_and_every_other_line_is_kept() {
    let dir = scratch("map-write");
    assert!(put(&dir, "/u/a", "local/a"));
    assert!(put(&dir, "/u/b", "local/b"));
    assert!(put(&dir, "/u/a", "local/z"));
    assert_eq!(
        on_disk(&dir),
        serde_json::json!({"version": 2, "folders": {"/u/a": "local/z", "/u/b": "local/b"}})
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_same_line_twice_writes_nothing_the_second_time() {
    let dir = scratch("map-repeat");
    assert!(put(&dir, "/u/a", "local/a"));
    let before = std::fs::read(dir.join(FILE)).unwrap();
    assert!(!put(&dir, "/u/a", "local/a"));
    assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), before);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_version_1_file_is_read_once_its_repo_entries_dropped_and_rewritten_as_version_2() {
    let dir = scratch("map-v1");
    std::fs::write(
        dir.join(FILE),
        r#"{"version": 1, "projects": {"o/a": "local/u1/o/a", "o/b": "local/u1/o/b"}}"#,
    )
    .unwrap();

    let map = load(&dir).unwrap();
    assert!(map.folders.is_empty(), "a version 1 entry is never used");
    assert_eq!(
        map.dropped,
        vec![
            ("o/a".to_string(), "local/u1/o/a".to_string()),
            ("o/b".to_string(), "local/u1/o/b".to_string()),
        ]
    );
    let notice = dropped_notice(&map);
    assert!(
        notice.contains("`o/a`") && notice.contains("`local/u1/o/a`"),
        "{notice}"
    );
    assert!(
        notice.contains("`o/b`") && notice.contains("`local/u1/o/b`"),
        "{notice}"
    );

    // THE NEXT WRITE leaves version 2 and no `projects`, even when the change
    // itself is empty.
    let ((), changed) = update(&dir, |_| ()).unwrap();
    assert!(changed);
    assert_eq!(
        on_disk(&dir),
        serde_json::json!({"version": 2, "folders": {}})
    );
    assert!(load(&dir).unwrap().dropped.is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_longest_mapped_folder_that_contains_the_directory_wins() {
    let sub = Path::new("/home/u/aws-work/sub");
    let map = map_of(&[("/home/u/aws-work", "local/aws-work")]);
    assert_eq!(
        longest(&map, sub),
        Some(("/home/u/aws-work", "local/aws-work"))
    );

    let map = map_of(&[
        ("/home/u/aws-work", "local/aws-work"),
        ("/home/u/aws-work/sub", "local/sub"),
    ]);
    assert_eq!(
        longest(&map, sub),
        Some(("/home/u/aws-work/sub", "local/sub"))
    );
    assert_eq!(
        longest(&map, Path::new("/home/u/aws-work/other")),
        Some(("/home/u/aws-work", "local/aws-work"))
    );
}

#[test]
fn a_folder_matches_by_whole_components_never_by_a_string_prefix() {
    let map = map_of(&[("/home/u/aws-work", "local/aws-work")]);
    assert_eq!(longest(&map, Path::new("/home/u/aws-work2")), None);
    assert_eq!(longest(&map, Path::new("/home/u")), None);
}

#[cfg(unix)]
#[test]
fn the_directory_is_owner_only_and_the_files_are_too() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("map-perms");
    let dir = root.join("yaadgaar");
    put(&dir, "/u/a", "local/a");
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join(FILE)), 0o600);
    assert_eq!(mode(&dir.join(LOCK)), 0o600);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_malformed_file_is_refused_and_left_untouched() {
    for (label, body) in [
        ("map-bad-json", "{\"version\": 2, \"folders\": {,}}"),
        ("map-bad-version", "{\"version\": 3, \"folders\": {}}"),
        ("map-bad-shape", "{\"version\": 2, \"folders\": [\"/u/a\"]}"),
        (
            "map-bad-field",
            "{\"version\": 2, \"folders\": {}, \"extra\": 1}",
        ),
    ] {
        let dir = scratch(label);
        std::fs::write(dir.join(FILE), body).unwrap();

        let read = load(&dir).map(|_| ()).expect_err(label);
        assert!(read.contains(FILE) && read.contains("refusing"), "{read}");
        let write = update(&dir, |_| ()).map(|_| ()).expect_err(label);
        assert!(write.contains("refusing"), "{write}");

        assert_eq!(std::fs::read_to_string(dir.join(FILE)).unwrap(), body);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// #1069 item 2: a write waits for the lock, and re-reads inside it, so a
/// line written meanwhile by another `project create` is kept.
#[test]
fn a_write_waits_for_the_lock_and_keeps_a_line_written_while_it_waited() {
    let dir = scratch("map-lock");
    put(&dir, "/u/first", "local/first");

    let held = lock(&dir).unwrap();
    let writer = {
        let dir = dir.clone();
        std::thread::spawn(move || put(&dir, "/u/second", "local/second"))
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !std::fs::read_to_string(dir.join(FILE))
            .unwrap()
            .contains("/u/second"),
        "the write did not wait for the lock"
    );
    // Written while the other one waits, as a concurrent create would.
    let mut folders = load(&dir).unwrap().folders;
    folders.insert("/u/third".to_string(), "local/third".to_string());
    write(&dir, &folders).unwrap();
    drop(held);

    assert!(writer.join().unwrap());
    let folders = load(&dir).unwrap().folders;
    assert_eq!(
        folders.keys().map(String::as_str).collect::<Vec<_>>(),
        ["/u/first", "/u/second", "/u/third"]
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn concurrent_writers_in_different_folders_all_land() {
    let dir = scratch("map-race");
    let writers: Vec<_> = (0..8)
        .map(|n| {
            let dir = dir.clone();
            std::thread::spawn(move || put(&dir, &format!("/u/f{n}"), &format!("local/f{n}")))
        })
        .collect();
    for w in writers {
        assert!(w.join().unwrap());
    }
    assert_eq!(load(&dir).unwrap().folders.len(), 8);
    std::fs::remove_dir_all(&dir).ok();
}
