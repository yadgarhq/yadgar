//! The project map: read, write, keep the rest, refuse what it cannot read.

use super::*;

fn scratch(label: &str) -> std::path::PathBuf {
    crate::testserver::scratch_dir(label)
}

#[test]
fn no_file_is_an_empty_map_and_no_entry() {
    let dir = scratch("map-none");
    assert!(load(&dir).unwrap().is_empty());
    assert_eq!(lookup(&dir, "owner/repo").unwrap(), None);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_empty_file_is_an_empty_map_as_jsonfile_treats_one() {
    let dir = scratch("map-empty");
    std::fs::write(dir.join(FILE), "  \n").unwrap();
    assert!(load(&dir).unwrap().is_empty());
    assert!(insert(&dir, "o/a", "local/u/o/a").unwrap());
    assert_eq!(lookup(&dir, "o/a").unwrap().as_deref(), Some("local/u/o/a"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_entry_is_created_then_updated_and_every_other_entry_is_kept() {
    let dir = scratch("map-write");
    assert!(insert(&dir, "o/a", "local/u/o/a").unwrap());
    assert!(insert(&dir, "o/b", "local/u/o/b").unwrap());
    assert!(insert(&dir, "o/a", "local/v/o/a").unwrap());

    assert_eq!(lookup(&dir, "o/a").unwrap().as_deref(), Some("local/v/o/a"));
    assert_eq!(lookup(&dir, "o/b").unwrap().as_deref(), Some("local/u/o/b"));
    let on_disk: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(FILE)).unwrap()).unwrap();
    assert_eq!(
        on_disk,
        serde_json::json!({"version": 1, "projects": {
            "o/a": "local/v/o/a", "o/b": "local/u/o/b"
        }})
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_same_mapping_twice_writes_nothing_the_second_time() {
    let dir = scratch("map-repeat");
    assert!(insert(&dir, "o/a", "local/u/o/a").unwrap());
    let before = std::fs::read(dir.join(FILE)).unwrap();
    assert!(!insert(&dir, "o/a", "local/u/o/a").unwrap());
    assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), before);
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn the_directory_is_owner_only_and_the_file_is_too() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("map-perms");
    let dir = root.join("yaadgaar");
    insert(&dir, "o/a", "local/u/o/a").unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join(FILE)), 0o600);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_malformed_file_is_refused_and_left_untouched() {
    for (label, body) in [
        ("map-bad-json", "{\"version\": 1, \"projects\": {,}}"),
        ("map-bad-version", "{\"version\": 2, \"projects\": {}}"),
        ("map-bad-shape", "{\"version\": 1, \"projects\": [\"o/a\"]}"),
    ] {
        let dir = scratch(label);
        std::fs::write(dir.join(FILE), body).unwrap();

        let read = lookup(&dir, "o/a").expect_err(label);
        assert!(read.contains(FILE) && read.contains("refusing"), "{read}");
        let write = insert(&dir, "o/a", "local/u/o/a").expect_err(label);
        assert!(write.contains("refusing"), "{write}");

        assert_eq!(std::fs::read_to_string(dir.join(FILE)).unwrap(), body);
        std::fs::remove_dir_all(&dir).ok();
    }
}
