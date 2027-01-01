//! `project create` against a real socket: what leaves on the wire, what is
//! written to the map, and what is printed. Every refusal is shown to send
//! nothing: [`Fixture::run`] points at port 1 unless a server is given, so a
//! request would fail as unreachable rather than as the refusal asserted.

use std::path::PathBuf;

use super::create::{Args, Plan, Prompt};
use super::*;

const TOKEN: &str = "sentinel-token";
const INSTANCE: &str = "sentinel-instance-id";

fn row(name: &str, kind: &str, status: &str, existed: bool) -> &'static str {
    let body = serde_json::json!({
        "id": "yadgar:project:0192-sentinel",
        "name": name,
        "kind": kind,
        "status": status,
        "existed": existed,
    });
    Box::leak(body.to_string().into_boxed_str())
}

/// A scripted terminal, or no terminal at all.
struct Scripted {
    terminal: bool,
    answers: Vec<&'static str>,
    asked: usize,
}

impl Scripted {
    fn none() -> Self {
        Self {
            terminal: false,
            answers: Vec::new(),
            asked: 0,
        }
    }

    fn answering(answers: Vec<&'static str>) -> Self {
        Self {
            terminal: true,
            answers,
            asked: 0,
        }
    }
}

impl Prompt for Scripted {
    fn is_terminal(&self) -> bool {
        self.terminal
    }

    fn ask(&mut self, _question: &str) -> Option<String> {
        self.asked += 1;
        (!self.answers.is_empty()).then(|| self.answers.remove(0).to_string())
    }
}

fn args() -> Args {
    Args {
        name: None,
        join: false,
        nested: false,
        display_name: None,
    }
}

/// A scratch root with a config dir and a home folder inside it.
pub(super) struct Fixture {
    pub root: PathBuf,
    pub config_dir: PathBuf,
}

impl Fixture {
    pub fn new(label: &str) -> Self {
        let root = crate::project::canonical(&crate::testserver::scratch_dir(label));
        let config_dir = root.join("config");
        Self { root, config_dir }
    }

    /// A folder under the root, created.
    pub fn folder(&self, rel: &str) -> PathBuf {
        let path = self.root.join(rel);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    pub fn conn(&self, addr: std::net::SocketAddr) -> Conn {
        let mut config = Config::new(&self.config_dir, format!("http://{addr}/"), TOKEN.into());
        config.set_instance(Some(INSTANCE.into()));
        Conn {
            client: reqwest::Client::new(),
            config,
        }
    }

    pub fn place(&self, cwd: &Path) -> Place {
        Place {
            cwd: cwd.to_path_buf(),
            home: Some(self.root.join("home")),
            temp: vec![PathBuf::from("/tmp")],
        }
    }

    pub fn map_text(&self) -> Option<String> {
        std::fs::read_to_string(self.config_dir.join(crate::project::map::FILE)).ok()
    }

    pub fn map_json(&self) -> serde_json::Value {
        serde_json::from_str(&self.map_text().expect("a map")).unwrap()
    }

    /// Map *folder* to *name*, as an earlier create would have.
    pub fn mapped(&self, folder: &Path, name: &str) {
        let folder = folder.display().to_string();
        crate::project::map::update(&self.config_dir, |f| {
            f.insert(folder, name.to_string());
        })
        .unwrap();
    }

    /// `create` in *cwd*: plan, then send to *addr*.
    async fn run(
        &self,
        cwd: &Path,
        args: &Args,
        prompt: &mut dyn Prompt,
        addr: Option<std::net::SocketAddr>,
    ) -> (Result<(), ProjectError>, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let addr = addr.unwrap_or_else(|| "127.0.0.1:1".parse().unwrap());
        let place = self.place(cwd);
        let result = match create::plan(args, &place, &self.config_dir, prompt, &mut err) {
            Ok(plan) => {
                create::send(
                    &self.conn(addr),
                    &plan,
                    &self.config_dir,
                    &mut out,
                    &mut err,
                )
                .await
            }
            Err(e) => Err(e),
        };
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
        (result, text(out), text(err))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

pub(super) fn body_of(request: &str) -> serde_json::Value {
    let (_, body) = request.split_once("\r\n\r\n").expect("a request body");
    serde_json::from_str(body).expect("a JSON body")
}

fn refused(result: Result<(), ProjectError>) -> String {
    let error = result.expect_err("a refusal");
    assert!(matches!(error, ProjectError::Refused(_)), "{error}");
    let message = error.to_string();
    assert!(message.contains("nothing was sent"), "{message}");
    message
}

#[tokio::test]
async fn a_plain_folder_posts_a_local_create_and_writes_a_version_2_map_line() {
    let f = Fixture::new("cli-create-folder");
    let notes = f.folder("notes");
    let (addr, served) =
        crate::testserver::answer_once("200 OK", row("local/notes", "local", "active", false))
            .await;

    let (result, out, err) = f
        .run(&notes, &args(), &mut Scripted::none(), Some(addr))
        .await;

    result.unwrap();
    let request = served.await.unwrap();
    assert!(request.starts_with("POST /project/create "), "{request}");
    assert_eq!(
        body_of(&request),
        serde_json::json!({"kind": "local", "name": "local/notes"})
    );
    let head = request.to_lowercase();
    assert!(!head.contains("x-yadgar-project"), "{request}");
    assert!(
        head.contains(&format!("authorization: bearer {TOKEN}")),
        "{request}"
    );
    assert!(
        head.contains(&format!("x-yadgar-instance: {INSTANCE}")),
        "{request}"
    );
    assert_eq!(
        f.map_json(),
        serde_json::json!({"version": 2, "folders": {notes.display().to_string(): "local/notes"}})
    );
    assert_eq!(out, "local/notes\n");
    assert!(err.contains("created"), "{err}");
}

#[tokio::test]
async fn a_display_name_is_sent_only_when_given() {
    let f = Fixture::new("cli-create-display");
    let notes = f.folder("notes");
    let (addr, served) =
        crate::testserver::answer_once("200 OK", row("local/notes", "local", "active", false))
            .await;
    let mut given = args();
    given.display_name = Some("My Notes".into());

    f.run(&notes, &given, &mut Scripted::none(), Some(addr))
        .await
        .0
        .unwrap();

    assert_eq!(
        body_of(&served.await.unwrap()),
        serde_json::json!({"kind": "local", "name": "local/notes", "display_name": "My Notes"})
    );
}

#[tokio::test]
async fn a_repository_posts_its_origin_as_a_private_create_and_writes_no_map_line() {
    let f = Fixture::new("cli-create-repo");
    let repo = f.root.join("linux");
    crate::project::tests::repo_with_origin(&repo, "git@sentinel-forge:Torvalds/Linux.git");
    let (addr, served) =
        crate::testserver::answer_once("200 OK", row("torvalds/linux", "private", "active", false))
            .await;

    let (result, out, _) = f
        .run(&repo, &args(), &mut Scripted::none(), Some(addr))
        .await;

    result.unwrap();
    assert_eq!(
        body_of(&served.await.unwrap()),
        serde_json::json!({"kind": "private", "name": "torvalds/linux"})
    );
    assert_eq!(out, "torvalds/linux\n");
    assert_eq!(f.map_text(), None);
}

#[tokio::test]
async fn a_repository_refuses_name_and_names_the_project_id_file() {
    let f = Fixture::new("cli-create-repo-name");
    let repo = f.root.join("repo");
    crate::project::tests::repo_with_origin(&repo, "git@sentinel-forge:o/r.git");
    let mut named = args();
    named.name = Some("x".into());

    let (result, out, _) = f.run(&repo, &named, &mut Scripted::none(), None).await;

    let message = refused(result);
    assert!(message.contains("`.yadgar/project-id`"), "{message}");
    assert!(message.contains("by hand"), "{message}");
    assert_eq!(out, "");
}

#[tokio::test]
async fn an_unreadable_project_id_file_is_refused_by_name() {
    let f = Fixture::new("cli-create-marker-unreadable");
    let repo = f.folder("repo");
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), [0xff, 0xfe]).unwrap();

    let message = refused(f.run(&repo, &args(), &mut Scripted::none(), None).await.0);
    // The platform's own separator: `.yadgar\project-id` on Windows.
    let file = Path::new(".yadgar").join("project-id");
    assert!(message.contains(&file.display().to_string()), "{message}");
}

#[tokio::test]
async fn an_illegal_folder_name_is_refused_with_a_legal_name_suggested() {
    let f = Fixture::new("cli-create-illegal");
    let folder = f.folder("My Notes");

    let message = refused(f.run(&folder, &args(), &mut Scripted::none(), None).await.0);

    assert!(message.contains("`--name my-notes`"), "{message}");
    assert_eq!(f.map_text(), None);
}

#[tokio::test]
async fn name_takes_a_segment_or_the_full_local_name() {
    let f = Fixture::new("cli-create-name");
    let folder = f.folder("My Notes");
    for given in ["my-notes", "local/my-notes"] {
        let (addr, served) = crate::testserver::answer_once(
            "200 OK",
            row("local/my-notes", "local", "active", false),
        )
        .await;
        let mut named = args();
        named.name = Some(given.into());
        f.run(&folder, &named, &mut Scripted::none(), Some(addr))
            .await
            .0
            .unwrap();
        assert_eq!(body_of(&served.await.unwrap())["name"], "local/my-notes");
    }
}

#[tokio::test]
async fn the_root_home_and_tmp_are_refused_before_any_call() {
    let f = Fixture::new("cli-create-guards");
    let home = f.folder("home");
    for cwd in [Path::new("/"), home.as_path(), Path::new("/tmp")] {
        let message = refused(f.run(cwd, &args(), &mut Scripted::none(), None).await.0);
        assert!(message.contains("folder of its own"), "{message}");
    }
    assert_eq!(f.map_text(), None);
}

/// #1483 N3 (a): the guards are unconditional. A `$HOME` that is a git work tree
/// with an origin, or that holds a marker, is refused before the repository
/// branch names a project; nothing is sent.
#[tokio::test]
async fn home_is_refused_even_when_it_is_a_repository_or_holds_a_marker() {
    let f = Fixture::new("cli-create-guards-home-repo");
    let home = f.root.join("home");
    crate::project::tests::repo_with_origin(&home, "git@sentinel-forge:Owner/Dotfiles.git");
    let message = refused(f.run(&home, &args(), &mut Scripted::none(), None).await.0);
    assert!(message.contains("your home directory"), "{message}");

    let marked = Fixture::new("cli-create-guards-home-marker");
    let home = marked.folder("home");
    std::fs::create_dir_all(home.join(".yadgar")).unwrap();
    std::fs::write(home.join(".yadgar/project-id"), "owner/repo\n").unwrap();
    let message = refused(
        marked
            .run(&home, &args(), &mut Scripted::none(), None)
            .await
            .0,
    );
    assert!(message.contains("your home directory"), "{message}");
    assert_eq!(f.map_text(), None);
    assert_eq!(marked.map_text(), None);
}

#[tokio::test]
async fn a_deleted_path_that_folds_to_the_root_or_home_is_still_refused() {
    // The lexical fallback is reached only for a path that does not exist, and
    // a `..` out of it names the root or `$HOME` exactly as before.
    let f = Fixture::new("cli-create-guards-dotdot");
    let home = f.folder("home");
    for cwd in [
        Path::new("/yadgar-no-such-dir/..").to_path_buf(),
        home.join("no-such-dir/.."),
    ] {
        let message = refused(f.run(&cwd, &args(), &mut Scripted::none(), None).await.0);
        assert!(message.contains("folder of its own"), "{message}");
    }
    assert_eq!(f.map_text(), None);
}

#[cfg(unix)]
#[tokio::test]
async fn a_dotdot_after_a_symlink_that_lands_on_home_is_refused() {
    // `home/link/..` where `link` points elsewhere is NOT home; the folder it
    // names is judged where the OS puts it, not where the text folds it.
    let f = Fixture::new("cli-create-guards-link");
    let home = f.folder("home");
    let target = f.folder("x/y");
    std::os::unix::fs::symlink(&target, home.join("link")).unwrap();
    let cwd = home.join("link/../gone");
    let (result, ..) = f.run(&cwd, &args(), &mut Scripted::none(), None).await;
    // Not refused as home: it is `x/gone`, so the plan proceeds (to a
    // connection failure here, since no gateway answers).
    assert!(
        !matches!(&result, Err(ProjectError::Refused(m)) if m.contains("home directory")),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_folder_inside_a_mapped_folder_is_refused_unless_nested() {
    let f = Fixture::new("cli-create-nested");
    let outer = f.folder("aws-work");
    let inner = f.folder("aws-work/sub");
    f.mapped(&outer, "local/aws-work");

    let message = refused(f.run(&inner, &args(), &mut Scripted::none(), None).await.0);
    assert!(message.contains("--nested"), "{message}");

    let (addr, served) =
        crate::testserver::answer_once("200 OK", row("local/sub", "local", "active", false)).await;
    let mut nested = args();
    nested.nested = true;
    f.run(&inner, &nested, &mut Scripted::none(), Some(addr))
        .await
        .0
        .unwrap();
    assert_eq!(body_of(&served.await.unwrap())["name"], "local/sub");
    assert_eq!(f.map_json()["folders"].as_object().unwrap().len(), 2);
}

/// `/home/u/old` maps `local/notes`; create runs in `/home/u/notes`.
fn clashing(label: &str) -> (Fixture, PathBuf, PathBuf) {
    let f = Fixture::new(label);
    let old = f.folder("old");
    let notes = f.folder("notes");
    f.mapped(&old, "local/notes");
    (f, old, notes)
}

/// Plan *folder* now, against the map as it is now.
fn planned(f: &Fixture, folder: &Path) -> Plan {
    create::plan(
        &args(),
        &f.place(folder),
        &f.config_dir,
        &mut Scripted::none(),
        &mut Vec::new(),
    )
    .expect("a plan")
}

async fn send_quietly(conn: &Conn, plan: &Plan, dir: &Path) -> Result<(), ProjectError> {
    create::send(conn, plan, dir, &mut Vec::new(), &mut Vec::new()).await
}

#[tokio::test]
async fn a_name_mapped_between_plan_and_send_is_refused_inside_the_map_lock() {
    // PX7 N5: `plan` reads the map outside the lock, so a stale plan must be
    // re-checked inside `map::update`.
    let f = Fixture::new("cli-create-stale-plan");
    let first = f.folder("a/notes");
    let second = f.folder("b/notes");
    let stale_first = planned(&f, &first);
    let stale_second = planned(&f, &second);
    let (addr, _served) = crate::testserver::answer_each(vec![
        ("200 OK", row("local/notes", "local", "active", false)),
        ("200 OK", row("local/notes", "local", "active", true)),
    ])
    .await;

    create::send(
        &f.conn(addr),
        &stale_first,
        &f.config_dir,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .await
    .unwrap();
    let result = create::send(
        &f.conn(addr),
        &stale_second,
        &f.config_dir,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .await;

    let message = result.expect_err("the second create loses").to_string();
    assert!(message.contains("--join"), "{message}");
    assert_eq!(
        f.map_json()["folders"],
        serde_json::json!({first.display().to_string(): "local/notes"})
    );
}

#[tokio::test]
async fn a_folder_mapped_inside_another_between_plan_and_send_is_refused_inside_the_map_lock() {
    // The nested check runs in `plan`, outside the lock, so a stale plan must
    // re-run it inside `map::update` (the N5 re-check covered the name only).
    let f = Fixture::new("cli-create-stale-nested");
    let outer = f.folder("a");
    let inner = f.folder("a/b");
    let stale_outer = planned(&f, &outer);
    let stale_inner = planned(&f, &inner);
    let (addr, _served) = crate::testserver::answer_each(vec![
        ("200 OK", row("local/a", "local", "active", false)),
        ("200 OK", row("local/b", "local", "active", false)),
    ])
    .await;

    send_quietly(&f.conn(addr), &stale_outer, &f.config_dir)
        .await
        .unwrap();
    let before = f.map_text();
    let result = send_quietly(&f.conn(addr), &stale_inner, &f.config_dir).await;

    let message = result.expect_err("the inner create loses").to_string();
    assert!(message.contains("--nested"), "{message}");
    assert_eq!(f.map_text(), before);
    assert_eq!(
        f.map_json()["folders"],
        serde_json::json!({outer.display().to_string(): "local/a"})
    );
}

#[tokio::test]
async fn a_stale_nested_plan_made_with_the_nested_flag_still_maps() {
    let f = Fixture::new("cli-create-stale-nested-ok");
    let outer = f.folder("a");
    let inner = f.folder("a/b");
    let mut nested = args();
    nested.nested = true;
    let plan = create::plan(
        &nested,
        &f.place(&inner),
        &f.config_dir,
        &mut Scripted::none(),
        &mut Vec::new(),
    )
    .unwrap();
    f.mapped(&outer, "local/a");
    let (addr, _served) =
        crate::testserver::answer_once("200 OK", row("local/b", "local", "active", false)).await;

    send_quietly(&f.conn(addr), &plan, &f.config_dir)
        .await
        .unwrap();

    assert_eq!(f.map_json()["folders"].as_object().unwrap().len(), 2);
}

#[tokio::test]
async fn two_concurrent_creates_of_one_name_map_it_once() {
    let f = Fixture::new("cli-create-concurrent");
    let first = f.folder("a/notes");
    let second = f.folder("b/notes");
    let plans = [planned(&f, &first), planned(&f, &second)];
    let (addr, _served) = crate::testserver::answer_each(vec![
        ("200 OK", row("local/notes", "local", "active", false)),
        ("200 OK", row("local/notes", "local", "active", true)),
    ])
    .await;
    let conn = f.conn(addr);
    let (a, b) = tokio::join!(
        send_quietly(&conn, &plans[0], &f.config_dir),
        send_quietly(&conn, &plans[1], &f.config_dir)
    );

    assert_eq!(
        [a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(),
        1,
        "exactly one create maps the name: {a:?} / {b:?}"
    );
    assert_eq!(f.map_json()["folders"].as_object().unwrap().len(), 1);
}

#[tokio::test]
async fn a_clash_without_a_terminal_prints_both_paths_and_the_advice_and_posts_nothing() {
    let (f, old, notes) = clashing("cli-create-clash-none");
    let before = f.map_text();

    let (result, out, err) = f.run(&notes, &args(), &mut Scripted::none(), None).await;

    let message = refused(result);
    assert!(
        message.contains("--join") && message.contains("--name"),
        "{message}"
    );
    assert!(err.contains(&old.display().to_string()), "{err}");
    assert!(err.contains(&notes.display().to_string()), "{err}");
    assert_eq!(out, "");
    assert_eq!(f.map_text(), before);
}

#[tokio::test]
async fn a_clash_on_a_terminal_answered_stop_posts_nothing() {
    let (f, _, notes) = clashing("cli-create-clash-stop");
    let mut prompt = Scripted::answering(vec!["stop"]);

    let message = refused(f.run(&notes, &args(), &mut prompt, None).await.0);

    assert_eq!(prompt.asked, 1);
    assert!(message.contains("stopped"), "{message}");
}

#[tokio::test]
async fn a_clash_on_a_terminal_answered_join_moves_the_name() {
    let (f, old, notes) = clashing("cli-create-clash-join");
    let (addr, _served) =
        crate::testserver::answer_once("200 OK", row("local/notes", "local", "active", true)).await;
    let mut prompt = Scripted::answering(vec!["join"]);

    f.run(&notes, &args(), &mut prompt, Some(addr))
        .await
        .0
        .unwrap();

    let folders = f.map_json()["folders"].clone();
    assert_eq!(folders[notes.display().to_string()], "local/notes");
    assert!(
        folders.get(old.display().to_string()).is_none(),
        "{folders}"
    );
}

#[tokio::test]
async fn a_clash_on_a_terminal_answered_with_a_name_creates_that_name() {
    let (f, old, notes) = clashing("cli-create-clash-name");
    let (addr, served) =
        crate::testserver::answer_once("200 OK", row("local/journal", "local", "active", false))
            .await;
    let mut prompt = Scripted::answering(vec!["journal"]);

    f.run(&notes, &args(), &mut prompt, Some(addr))
        .await
        .0
        .unwrap();

    assert_eq!(body_of(&served.await.unwrap())["name"], "local/journal");
    let folders = f.map_json()["folders"].clone();
    assert_eq!(folders[old.display().to_string()], "local/notes");
    assert_eq!(folders[notes.display().to_string()], "local/journal");
}

#[tokio::test]
async fn join_moves_the_name_here_and_removes_the_old_line() {
    let (f, old, notes) = clashing("cli-create-join");
    let (addr, _served) =
        crate::testserver::answer_once("200 OK", row("local/notes", "local", "active", true)).await;
    let mut join = args();
    join.join = true;

    let (result, _, err) = f
        .run(&notes, &join, &mut Scripted::none(), Some(addr))
        .await;

    result.unwrap();
    assert_eq!(
        f.map_json(),
        serde_json::json!({"version": 2, "folders": {notes.display().to_string(): "local/notes"}})
    );
    assert!(!err.contains(&old.display().to_string()), "{err}");
}

#[tokio::test]
async fn a_name_that_existed_and_is_mapped_nowhere_here_is_joined() {
    // Another machine created it: this one maps the folder and says joined.
    let f = Fixture::new("cli-create-joined");
    let notes = f.folder("notes");
    let (addr, _served) =
        crate::testserver::answer_once("200 OK", row("local/notes", "local", "active", true)).await;

    let (result, out, err) = f
        .run(&notes, &args(), &mut Scripted::none(), Some(addr))
        .await;

    result.unwrap();
    assert!(err.starts_with("joined: "), "{err}");
    assert_eq!(out, "local/notes\n");
    assert_eq!(
        f.map_json()["folders"][notes.display().to_string()],
        "local/notes"
    );
}

#[tokio::test]
async fn no_terminal_and_no_clash_creates_as_with_a_terminal() {
    let f = Fixture::new("cli-create-no-terminal");
    let notes = f.folder("notes");
    let (addr, _served) =
        crate::testserver::answer_once("200 OK", row("local/notes", "local", "active", false))
            .await;
    let mut prompt = Scripted::none();

    f.run(&notes, &args(), &mut prompt, Some(addr))
        .await
        .0
        .unwrap();
    assert_eq!(prompt.asked, 0);
}

#[tokio::test]
async fn an_archived_row_is_mapped_and_names_the_unarchive_command() {
    let f = Fixture::new("cli-create-archived");
    let notes = f.folder("notes");
    let (addr, _served) =
        crate::testserver::answer_once("200 OK", row("local/notes", "local", "archived", true))
            .await;

    let (result, _, err) = f
        .run(&notes, &args(), &mut Scripted::none(), Some(addr))
        .await;

    result.unwrap();
    assert!(
        err.contains("yaadgaar project unarchive local/notes"),
        "{err}"
    );
    assert_eq!(
        f.map_json()["folders"][notes.display().to_string()],
        "local/notes"
    );
}

#[tokio::test]
async fn a_refusal_is_printed_escaped_and_nothing_is_written() {
    let f = Fixture::new("cli-create-refused");
    let notes = f.folder("notes");
    let (addr, _served) = crate::testserver::answer_once(
        "400 Bad Request",
        r#"{"error":"PROJECT_INVALID: bad \u001b[31mname"}"#,
    )
    .await;

    let (result, out, _) = f
        .run(&notes, &args(), &mut Scripted::none(), Some(addr))
        .await;

    let message = result.expect_err("a refusal").to_string();
    assert!(
        message.contains("PROJECT_INVALID: bad \\u{1b}[31mname"),
        "{message}"
    );
    assert!(!message.contains('\u{1b}'), "{message:?}");
    assert_eq!(out, "");
    assert_eq!(f.map_text(), None);
}

#[tokio::test]
async fn an_answer_without_a_usable_name_is_refused_and_nothing_is_written() {
    for (label, body) in [
        (
            "cli-create-no-name",
            r#"{"id":"x","kind":"local","status":"active"}"#,
        ),
        (
            "cli-create-bad-name",
            r#"{"name":"local/x\u202e","kind":"local"}"#,
        ),
    ] {
        let f = Fixture::new(label);
        let notes = f.folder("notes");
        let (addr, _served) = crate::testserver::answer_once("200 OK", body).await;
        let message = f
            .run(&notes, &args(), &mut Scripted::none(), Some(addr))
            .await
            .0
            .expect_err(label)
            .to_string();
        assert!(message.contains("/project/create"), "{message}");
        assert_eq!(f.map_text(), None, "{label}");
    }
}

#[tokio::test]
async fn an_old_gateway_is_named_by_version() {
    let f = Fixture::new("cli-create-404");
    let notes = f.folder("notes");
    let (addr, _served) = crate::testserver::answer_once("404 Not Found", "").await;
    let message = f
        .run(&notes, &args(), &mut Scripted::none(), Some(addr))
        .await
        .0
        .expect_err("404")
        .to_string();
    assert!(message.contains("older than 0.17.0"), "{message}");
}

#[tokio::test]
async fn an_organisation_project_needs_no_create() {
    let f = Fixture::new("cli-create-org");
    let repo = f.root.join("docs");
    crate::project::tests::repo_with_origin(&repo, "git@sentinel-forge:yadgarhq/docs.git");
    let listing = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[],"structuredContent":{"projects":[{"name":"yadgarhq/docs","id":"x","status":"active","kind":"project","access":"readWrite"}]}}}"#;
    let (addr, served) = crate::testserver::answer_each(vec![
        (
            "400 Bad Request",
            r#"{"error":"PROJECT_NAMESPACE_RESERVED: \"yadgarhq\" is an organisation namespace"}"#,
        ),
        ("200 OK", listing),
    ])
    .await;

    let (result, out, err) = f
        .run(&repo, &args(), &mut Scripted::none(), Some(addr))
        .await;

    result.unwrap();
    assert!(err.contains("organisation project"), "{err}");
    assert_eq!(out, "yadgarhq/docs\n");
    let requests = served.await.unwrap();
    assert_eq!(body_of(&requests[1])["params"]["name"], "list_projects");
}

#[tokio::test]
async fn a_reserved_name_with_no_organisation_project_is_the_refusal() {
    let f = Fixture::new("cli-create-reserved");
    let repo = f.root.join("x");
    crate::project::tests::repo_with_origin(&repo, "git@sentinel-forge:yadgarhq/x.git");
    let listing =
        r#"{"jsonrpc":"2.0","id":1,"result":{"content":[],"structuredContent":{"projects":[]}}}"#;
    let (addr, _served) = crate::testserver::answer_each(vec![
        (
            "400 Bad Request",
            r#"{"error":"PROJECT_NAMESPACE_RESERVED: add it to the seeder.registry"}"#,
        ),
        ("200 OK", listing),
    ])
    .await;

    let message = f
        .run(&repo, &args(), &mut Scripted::none(), Some(addr))
        .await
        .0
        .expect_err("reserved")
        .to_string();
    assert!(message.contains("seeder.registry"), "{message}");
}

#[test]
fn a_plan_is_decided_without_the_gateway() {
    let f = Fixture::new("cli-plan");
    let notes = f.folder("notes");
    let plan = create::plan(
        &args(),
        &f.place(&notes),
        &f.config_dir,
        &mut Scripted::none(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(
        plan,
        Plan::Folder {
            path: notes.display().to_string(),
            name: "local/notes".into(),
            display_name: None,
            join: false,
            mapped_before: false,
            nested: false,
        }
    );
}

/// SECURITY (rule 3): a repository whose origin is refused is refused by
/// create, naming the origin and the reason. It never falls through to the
/// folder name, so a third-party checkout cannot join a local project.
#[tokio::test]
async fn a_repository_with_a_refused_origin_is_refused_and_posts_nothing() {
    for (label, remote) in [
        ("local", "git@sentinel-forge:local/notes.git"),
        ("slash", "git@sentinel-forge:/local/notes.git"),
        ("space", "git@sentinel-forge: local/notes.git"),
    ] {
        let f = Fixture::new(&format!("cli-create-origin-{label}"));
        let repo = f.root.join("notes");
        crate::project::tests::repo_with_origin(&repo, remote);

        let message = refused(f.run(&repo, &args(), &mut Scripted::none(), None).await.0);

        assert!(message.contains("origin"), "{message}");
        assert!(message.contains("notes"), "{message}");
        assert!(!message.contains("legal"), "{message}");
        assert_eq!(f.map_text(), None, "{label}");
    }
}

/// A `local/` marker inside a git work tree is ignored by create too: the
/// origin names the project.
#[tokio::test]
async fn create_ignores_a_local_marker_inside_a_git_work_tree() {
    let f = Fixture::new("cli-create-marker-in-repo");
    let repo = f.root.join("repo");
    crate::project::tests::repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), "local/notes\n").unwrap();
    let (addr, served) =
        crate::testserver::answer_once("200 OK", row("owner/repo", "private", "active", false))
            .await;

    f.run(&repo, &args(), &mut Scripted::none(), Some(addr))
        .await
        .0
        .unwrap();

    assert_eq!(
        body_of(&served.await.unwrap()),
        serde_json::json!({"kind": "private", "name": "owner/repo"})
    );
}

#[test]
fn only_a_project_id_file_can_name_a_local_repository_create() {
    let f = Fixture::new("cli-plan-marker-local");
    let repo = f.folder("repo");
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), "local/notes\n").unwrap();
    let plan = create::plan(
        &args(),
        &f.place(&repo),
        &f.config_dir,
        &mut Scripted::none(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(
        plan,
        Plan::Repo {
            name: "local/notes".into(),
            kind: create::Kind::Local,
            display_name: None,
        }
    );
}

/// Review fix 4: `kind` uses the same first-segment rule as resolution, so
/// `Local/Notes` in a hand-written marker is a local create.
#[test]
fn a_marker_kind_is_local_by_the_same_rule_as_resolution() {
    let f = Fixture::new("cli-plan-marker-kind");
    let folder = f.folder("notes");
    std::fs::create_dir_all(folder.join(".yadgar")).unwrap();
    std::fs::write(folder.join(".yadgar/project-id"), "Local/Notes\n").unwrap();
    let plan = create::plan(
        &args(),
        &f.place(&folder),
        &f.config_dir,
        &mut Scripted::none(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(
        plan,
        Plan::Repo {
            name: "Local/Notes".into(),
            kind: create::Kind::Local,
            display_name: None,
        }
    );
}
