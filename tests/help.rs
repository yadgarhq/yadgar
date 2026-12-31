//! What `yaadgaar --help` and its subcommands tell a person (yaadgaar 700).
//!
//! Read off the built binary, because the defects were on the wire: `hook
//! --help` printed nothing and exited 0.

use std::process::Command;

fn help(args: &[&str]) -> (Option<i32>, String, String) {
    let home = std::env::temp_dir().join(format!("yaadgaar-help-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_yaadgaar"))
        .args(args)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn hook_help_prints_the_handlers_and_their_events() {
    for flag in ["--help", "-h"] {
        let (code, out, err) = help(&["hook", flag]);
        assert_eq!(code, Some(0), "{flag}: {err}");
        for needle in [
            "session-start",
            "task-update",
            "task-completed",
            "SessionStart",
            "PreToolUse",
            "TaskCompleted",
            "stdin",
        ] {
            assert!(out.contains(needle), "hook {flag} lacks {needle}: {out}");
        }
        assert!(
            !out.contains("MANAGED_HOOKS") && !out.contains("event-keyed"),
            "hook {flag} still explains the code, not the use: {out}"
        );
    }
}

#[test]
fn hook_is_marked_as_internal_in_the_top_level_help() {
    let (_, out, _) = help(&["--help"]);
    let line = out
        .lines()
        .find(|l| l.trim_start().starts_with("hook "))
        .unwrap_or_else(|| panic!("no hook line: {out}"));
    assert!(
        line.to_lowercase().contains("internal") && line.contains("Claude Code"),
        "{line}"
    );
}

#[test]
fn install_help_names_the_client_and_every_file_it_writes() {
    let (code, out, err) = help(&["install", "--help"]);
    assert_eq!(code, Some(0), "{err}");
    for needle in [
        "Claude Code",
        "~/.claude.json",
        "~/.claude/settings.json",
        "~/.claude/yadgar-rules.md",
        "~/.claude/CLAUDE.md",
    ] {
        assert!(out.contains(needle), "install help lacks {needle}: {out}");
    }
    assert!(!out.contains("used to say"), "stale changelog prose: {out}");
}

#[test]
fn the_top_level_help_gives_the_setup_order() {
    let (_, out, _) = help(&["--help"]);
    let setup = out
        .split_once("Setup")
        .unwrap_or_else(|| panic!("no setup order: {out}"))
        .1;
    let at = |needle: &str| {
        setup
            .find(needle)
            .unwrap_or_else(|| panic!("setup order lacks {needle}: {setup}"))
    };
    assert!(at("enrol") < at("install"), "{setup}");
    assert!(at("install") < at("verify"), "{setup}");
    assert!(at("verify") < at("whoami"), "{setup}");
    assert!(setup.contains("login"), "{setup}");
}
