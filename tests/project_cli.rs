//! `yaadgaar project create` refusals, from the built binary: each happens
//! before any request, so none needs a login and none writes the map.

#![cfg(unix)]

mod common;

use common::*;

fn refused(out: &std::process::Output) -> String {
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(stderr.contains("nothing was sent"), "{stderr}");
    stderr
}

#[test]
fn an_illegal_folder_name_is_refused_with_a_suggested_name() {
    let root = scratch("cli-illegal");
    let config = root.join("config");
    let folder = root.join("My Notes");
    std::fs::create_dir_all(&folder).unwrap();

    let out = run(&config, &root, &folder, &["project", "create"], "");

    assert!(refused(&out).contains("--name my-notes"));
    assert!(!config.join("project-map.json").exists());
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn name_in_a_repository_is_refused_and_names_the_project_id_file() {
    let root = scratch("cli-repo-name");
    let config = root.join("config");
    let repo = root.join("repo");
    repo_with_origin(&repo, "git@sentinel-forge:o/r.git");

    let out = run(
        &config,
        &root,
        &repo,
        &["project", "create", "--name", "x"],
        "",
    );

    assert!(refused(&out).contains("`.yadgar/project-id`"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn the_home_folder_is_refused() {
    let root = scratch("cli-home");
    let config = root.join("config");

    let out = run(&config, &root, &root, &["project", "create"], "");

    assert!(refused(&out).contains("home directory"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_clash_with_no_terminal_prints_both_paths_and_exits_non_zero() {
    let root = scratch("cli-clash");
    let config = root.join("config");
    let old = root.join("old");
    let notes = root.join("notes");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&notes).unwrap();
    map(&config, &[(&old, "local/notes")]);

    let out = run(&config, &root, &notes, &["project", "create"], "");

    let stderr = refused(&out);
    assert!(stderr.contains(&old.display().to_string()), "{stderr}");
    assert!(stderr.contains(&notes.display().to_string()), "{stderr}");
    assert!(
        stderr.contains("--join") && stderr.contains("--name"),
        "{stderr}"
    );
    std::fs::remove_dir_all(&root).ok();
}
