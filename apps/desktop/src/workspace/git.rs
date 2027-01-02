mod file_details;
mod local_commit;
pub use file_details::GitFileDetails;
pub use local_commit::{GitCommitOutcome, LocalCommit};

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    process::{Command, Stdio},
};

// Earlier states take priority when combining changes under a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PathState {
    Changed,
    Added,
    Untracked,
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitInfo {
    pub state: GitState,
    pub branch: Option<String>,
    paths: BTreeMap<String, PathState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitState {
    Unavailable,
    Plain,
    Repository,
}

impl GitInfo {
    fn plain_info() -> Self {
        Self {
            state: GitState::Plain,
            branch: None,
            paths: BTreeMap::new(),
        }
    }

    fn unavailable() -> Self {
        Self {
            state: GitState::Unavailable,
            branch: None,
            paths: BTreeMap::new(),
        }
    }

    pub fn describe(dir: &Path) -> Self {
        Self::describe_with(dir, "git")
    }

    pub fn plain() -> Self {
        Self::plain_info()
    }

    pub fn describe_with(dir: &Path, program: &str) -> Self {
        if fs_is_symlink(dir) {
            return Self::plain_info();
        }
        let output = match status_output(program, dir) {
            Ok(output) => output,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Self::unavailable(),
            Err(_) => return Self::plain(),
        };
        if !output.status.success() {
            return Self::plain_info();
        }
        let Some(prefix) = toplevel_contains(program, dir) else {
            return Self::plain_info();
        };
        let mut info = parse_status(&output.stdout);
        info.paths = info
            .paths
            .into_iter()
            .filter_map(|(path, state)| {
                strip_directory_prefix(&path, &prefix).map(|path| (path, state))
            })
            .collect();
        info
    }

    pub fn child_mark(&self, name: &str) -> Option<&'static str> {
        // The exact name and its descendants can have siblings sorted
        // between them (for example, notes, notes.md, notes/brief.md).
        let prefix = format!("{name}/");
        let descendants = self
            .paths
            .range(prefix.clone()..)
            .take_while(|(path, _)| path.starts_with(&prefix))
            .map(|(_, state)| state);
        match self.paths.get(name).into_iter().chain(descendants).min()? {
            PathState::Changed => Some("changed"),
            PathState::Added => Some("added"),
            PathState::Untracked => Some("untracked"),
            PathState::Ignored => None,
        }
    }

    pub fn hides(&self, name: &str) -> bool {
        self.paths.get(name) == Some(&PathState::Ignored)
    }
}

fn fs_is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

fn status_output(program: &str, dir: &Path) -> io::Result<std::process::Output> {
    let mut command = Command::new(program);
    command
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args([
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
        ])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let index = dir.join(".git/index");
    let scratch = std::env::temp_dir().join(format!(
        "offish-git-index-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|time| time.as_nanos())
            .unwrap_or(0)
    ));
    if index.is_file() {
        std::fs::copy(&index, &scratch)?;
        command.env("GIT_INDEX_FILE", &scratch);
    }
    let output = command.output();
    std::fs::remove_file(&scratch).ok();
    output
}

fn git(program: &str, dir: &Path, args: &[&str]) -> io::Result<std::process::Output> {
    Command::new(program)
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
}

fn toplevel_contains(program: &str, dir: &Path) -> Option<String> {
    let Ok(output) = git(program, dir, &["rev-parse", "--show-toplevel"]) else {
        return None;
    };
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let top = Path::new(text.trim());
    let Ok(top) = crate::platform::canonicalize(top) else {
        return None;
    };
    let Ok(here) = crate::platform::canonicalize(dir) else {
        return None;
    };
    let relative = here.strip_prefix(&top).ok()?;
    let mut prefix = String::new();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return None;
        };
        let name = name.to_str()?;
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(name);
    }
    Some(prefix)
}

fn strip_directory_prefix(path: &str, prefix: &str) -> Option<String> {
    if prefix.is_empty() {
        return Some(path.to_string());
    }
    let rest = path.strip_prefix(prefix)?.strip_prefix('/')?;
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

fn parse_status(bytes: &[u8]) -> GitInfo {
    let mut info = GitInfo {
        state: GitState::Repository,
        branch: None,
        paths: BTreeMap::new(),
    };
    let mut parts = bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty());
    while let Some(part) = parts.next() {
        let Ok(text) = std::str::from_utf8(part) else {
            continue;
        };
        if let Some(branch) = text.strip_prefix("# branch.head ") {
            info.branch = Some(branch.to_string());
        } else if let Some(path) = text.strip_prefix("? ") {
            info.paths.insert(trim_slash(path), PathState::Untracked);
        } else if let Some(path) = text.strip_prefix("! ") {
            info.paths.insert(trim_slash(path), PathState::Ignored);
        } else if text.starts_with("1 ") || text.starts_with("u ") {
            if let Some((mark, path)) = ordinary_record(text) {
                info.paths.insert(path, mark);
            }
        } else if text.starts_with("2 ") {
            let _original = parts.next();
            if let Some((mark, path)) = ordinary_record(text) {
                info.paths.insert(path, mark);
            }
        }
    }
    info
}

fn ordinary_record(text: &str) -> Option<(PathState, String)> {
    let kind = text.split(' ').next()?;
    let after_xy = if kind == "2" {
        7
    } else if kind == "u" {
        8
    } else {
        6
    };
    let mut fields = text.splitn(2 + after_xy + 1, ' ');
    let _kind = fields.next()?;
    let xy = fields.next()?;
    for _ in 0..after_xy {
        fields.next()?;
    }
    let path = trim_slash(fields.next()?);
    if path.is_empty() {
        return None;
    }
    Some((mark_xy(xy), path))
}

fn mark_xy(xy: &str) -> PathState {
    if xy.contains('A')
        && !xy
            .chars()
            .any(|char| matches!(char, 'M' | 'D' | 'T' | 'R' | 'C' | 'U'))
    {
        PathState::Added
    } else {
        PathState::Changed
    }
}

fn trim_slash(path: &str) -> String {
    path.trim_end_matches('/').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    struct Dir(std::path::PathBuf);
    impl Dir {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "offish-git-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    fn run(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Offish Test")
            .env("GIT_AUTHOR_EMAIL", "offish@example.com")
            .env("GIT_COMMITTER_NAME", "Offish Test")
            .env("GIT_COMMITTER_EMAIL", "offish@example.com")
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    }

    #[test]
    fn folder_marks_rank_only_exact_paths_and_their_descendants() {
        let mut info = GitInfo::plain();
        info.paths.insert("notes".into(), PathState::Untracked);
        info.paths.insert("notes.md".into(), PathState::Changed);
        info.paths.insert("notes2/other".into(), PathState::Changed);
        info.paths.insert("notes/tmp".into(), PathState::Ignored);
        assert_eq!(info.child_mark("note"), None);
        assert_eq!(info.child_mark("notes"), Some("untracked"));
        assert_eq!(info.child_mark("notes/tmp"), None);
        info.paths.insert("notes/brief.md".into(), PathState::Added);
        assert_eq!(info.child_mark("notes"), Some("added"));
        info.paths
            .insert("notes/old/sub.md".into(), PathState::Changed);
        assert_eq!(info.child_mark("notes"), Some("changed"));
        assert_eq!(info.child_mark("notes/old"), Some("changed"));
    }

    #[test]
    fn a_normal_folder_has_no_git_marks() {
        let dir = Dir::new();
        fs::write(dir.0.join("note.md"), "hello\n").unwrap();
        let info = GitInfo::describe(&dir.0);
        assert_eq!(info.state, GitState::Plain);
        assert_eq!(info.branch, None);
        assert_eq!(info.child_mark("note.md"), None);
    }

    #[test]
    fn status_reports_branch_changes_and_hides_ignored_paths() {
        let dir = Dir::new();
        run(&dir.0, &["init", "-q", "-b", "main"]);
        fs::write(dir.0.join(".gitignore"), "ignored.md\nsecret/\n").unwrap();
        fs::write(dir.0.join("ignored.md"), "hidden\n").unwrap();
        fs::create_dir(dir.0.join("secret")).unwrap();
        fs::write(dir.0.join("secret/a.md"), "hidden\n").unwrap();
        fs::write(dir.0.join("tracked.md"), "one\n").unwrap();
        run(&dir.0, &["add", "tracked.md"]);
        run(&dir.0, &["commit", "-q", "-m", "init"]);
        fs::write(dir.0.join("tracked.md"), "two\n").unwrap();
        fs::write(dir.0.join("added.md"), "new\n").unwrap();
        run(&dir.0, &["add", "added.md"]);
        fs::write(dir.0.join("loose.md"), "free\n").unwrap();
        fs::write(dir.0.join("brief ü.md"), "ü\n").unwrap();
        let index = fs::read(dir.0.join(".git/index")).unwrap();
        let info = GitInfo::describe(&dir.0);
        assert_eq!(fs::read(dir.0.join(".git/index")).unwrap(), index);
        assert_eq!(info.state, GitState::Repository);
        assert_eq!(info.branch.as_deref(), Some("main"));
        assert_eq!(info.child_mark("tracked.md"), Some("changed"));
        assert_eq!(info.child_mark("added.md"), Some("added"));
        assert_eq!(info.child_mark("loose.md"), Some("untracked"));
        assert_eq!(info.child_mark("brief ü.md"), Some("untracked"));
        assert!(info.hides("ignored.md"));
        assert!(info.hides("secret"));
        assert!(!info.hides("tracked.md"));
    }

    #[test]
    fn a_nested_repository_is_not_expanded_into_the_parent() {
        let dir = Dir::new();
        run(&dir.0, &["init", "-q", "-b", "main"]);
        let nested = dir.0.join("nested-repo");
        fs::create_dir(&nested).unwrap();
        run(&nested, &["init", "-q", "-b", "other"]);
        fs::write(nested.join("inside.md"), "inner\n").unwrap();
        let parent = GitInfo::describe(&dir.0);
        assert_eq!(parent.child_mark("nested-repo"), Some("untracked"));
        assert_eq!(parent.child_mark("inside.md"), None);
        let inner = GitInfo::describe(&nested);
        assert_eq!(inner.branch.as_deref(), Some("other"));
        assert_eq!(inner.child_mark("inside.md"), Some("untracked"));
    }

    #[test]
    fn a_subdirectory_keeps_marks_for_its_own_children() {
        let dir = Dir::new();
        run(&dir.0, &["init", "-q", "-b", "main"]);
        let parent = dir.0.join("nested");
        let deeper = parent.join("deeper");
        let sibling = parent.join("deeper-sibling");
        fs::create_dir_all(&deeper).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::write(deeper.join("changed.md"), "one\n").unwrap();
        fs::write(deeper.join("clean.md"), "clean\n").unwrap();
        fs::write(parent.join("outside.md"), "out\n").unwrap();
        run(
            &dir.0,
            &[
                "add",
                "nested/deeper/changed.md",
                "nested/deeper/clean.md",
                "nested/outside.md",
            ],
        );
        run(&dir.0, &["commit", "-q", "-m", "init"]);
        fs::write(deeper.join("changed.md"), "two\n").unwrap();
        fs::write(parent.join("outside.md"), "changed\n").unwrap();
        fs::write(deeper.join("added.md"), "new\n").unwrap();
        run(&dir.0, &["add", "nested/deeper/added.md"]);
        fs::write(deeper.join("loose.md"), "free\n").unwrap();
        fs::write(deeper.join("ignored.md"), "hidden\n").unwrap();
        fs::write(sibling.join("leak.md"), "leak\n").unwrap();
        fs::write(dir.0.join(".gitignore"), "nested/deeper/ignored.md\n").unwrap();

        let info = GitInfo::describe(&deeper);
        assert_eq!(info.state, GitState::Repository);
        assert_eq!(info.branch.as_deref(), Some("main"));
        assert_eq!(info.child_mark("changed.md"), Some("changed"));
        assert_eq!(info.child_mark("added.md"), Some("added"));
        assert_eq!(info.child_mark("loose.md"), Some("untracked"));
        assert_eq!(info.child_mark("clean.md"), None);
        assert_eq!(info.child_mark("ignored.md"), None);
        assert!(info.hides("ignored.md"));
        assert_eq!(info.child_mark("leak.md"), None);
        assert_eq!(info.child_mark("deeper-sibling"), None);
        assert_eq!(info.child_mark("outside.md"), None);

        let parent_info = GitInfo::describe(&parent);
        assert_eq!(parent_info.child_mark("deeper"), Some("changed"));
        assert_eq!(parent_info.child_mark("deeper-sibling"), Some("untracked"));
        assert_eq!(parent_info.child_mark("outside.md"), Some("changed"));
    }

    #[test]
    fn a_symlinked_directory_does_not_borrow_an_outside_repository() {
        let outside = Dir::new();
        run(&outside.0, &["init", "-q", "-b", "outside"]);
        fs::write(outside.0.join("secret.md"), "secret\n").unwrap();
        let dir = Dir::new();
        crate::platform::test_symlink(&outside.0, &dir.0.join("linked"));
        let info = GitInfo::describe(&dir.0.join("linked"));
        assert_eq!(info.state, GitState::Plain);
        assert_eq!(info.branch, None);
        assert_eq!(info.child_mark("secret.md"), None);
    }

    #[test]
    fn missing_git_is_explicit() {
        let dir = Dir::new();
        let info = GitInfo::describe_with(&dir.0, "offish-git-missing");
        assert_eq!(info.state, GitState::Unavailable);
        assert_eq!(info.branch, None);
    }

    #[test]
    fn git_file_details_preserves_the_index_and_uses_the_saved_literal_path() {
        let repo = Dir::new();
        run(&repo.0, &["init", "-q", "-b", "main"]);
        let nested = repo.0.join("notes");
        fs::create_dir(&nested).unwrap();
        let name = "[brief] ü.md";
        let file = nested.join(name);
        let path = format!("notes/{name}");
        fs::write(&file, "# At HEAD\n").unwrap();
        run(&repo.0, &["--literal-pathspecs", "add", "--", &path]);
        run(&repo.0, &["commit", "-qm", "First brief"]);
        fs::write(nested.join("b ü.md"), "unrelated\n").unwrap();
        run(&repo.0, &["add", "--", "notes/b ü.md"]);
        run(&repo.0, &["commit", "-qm", "Unrelated commit"]);
        let workspace = crate::workspace::Workspace::open(&nested).unwrap();
        let clean = serde_json::to_value(workspace.git_file_details(name).unwrap()).unwrap();
        let head =
            String::from_utf8(fs::read(repo.0.join(".git/refs/heads/main")).unwrap()).unwrap();
        let saved = workspace.read(name).unwrap();
        assert_eq!(clean["state"], "ready");
        assert_eq!(clean["diff"], "");
        assert_eq!(clean["head"].as_str(), Some(head.trim()));
        assert_eq!(clean["branch_ref"], "refs/heads/main");
        assert_eq!(
            clean["saved_revision"].as_str(),
            Some(saved.revision.as_str())
        );
        assert_eq!(clean["commits"].as_array().unwrap().len(), 1);
        assert_eq!(clean["commits"][0]["subject"], "First brief");
        assert_eq!(clean["commits"][0]["id"].as_str().unwrap().len(), 40);
        assert!(clean["commits"][0]["date"].as_str().unwrap().contains('T'));

        fs::write(&file, "# Only staged\n").unwrap();
        run(&repo.0, &["--literal-pathspecs", "add", "--", &path]);
        fs::write(&file, "# Saved <em>text</em>\n").unwrap();
        fs::write(
            repo.0.join(".gitattributes"),
            "*.md filter=sentinel diff=sentinel\n",
        )
        .unwrap();
        run(
            &repo.0,
            &[
                "config",
                "filter.sentinel.clean",
                "touch git-view-sentinel; cat",
            ],
        );
        run(
            &repo.0,
            &["config", "diff.sentinel.command", "touch git-view-sentinel"],
        );
        run(&repo.0, &["config", "log.follow", "true"]);
        let index = fs::read(repo.0.join(".git/index")).unwrap();
        let head_bytes = fs::read(repo.0.join(".git/refs/heads/main")).unwrap();
        let changed = serde_json::to_value(workspace.git_file_details(name).unwrap()).unwrap();
        let diff = changed["diff"].as_str().unwrap();
        assert!(diff.contains("-# At HEAD"));
        assert!(diff.contains("+# Saved <em>text</em>"));
        assert!(!diff.contains("Only staged"));
        let saved = workspace.read(name).unwrap();
        assert_eq!(changed["head"], clean["head"]);
        assert_ne!(changed["saved_revision"], clean["saved_revision"]);
        assert_eq!(
            changed["saved_revision"].as_str(),
            Some(saved.revision.as_str())
        );
        assert_eq!(changed["commits"], clean["commits"]);
        assert_eq!(fs::read(&file).unwrap(), b"# Saved <em>text</em>\n");
        assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
        assert_eq!(
            fs::read(repo.0.join(".git/refs/heads/main")).unwrap(),
            head_bytes
        );
        assert!(!repo.0.join("git-view-sentinel").exists());
        assert!(!nested.join("git-view-sentinel").exists());
        fs::write(repo.0.join("other.txt"), "other\n").unwrap();
        run(&repo.0, &["add", "--", "other.txt"]);
        run(
            &repo.0,
            &[
                "commit",
                "--only",
                "-qm",
                "Unrelated advance",
                "--",
                "other.txt",
            ],
        );
        let advanced = serde_json::to_value(workspace.git_file_details(name).unwrap()).unwrap();
        let advanced_head =
            String::from_utf8(fs::read(repo.0.join(".git/refs/heads/main")).unwrap()).unwrap();
        assert_eq!(advanced["head"].as_str(), Some(advanced_head.trim()));
        assert_ne!(advanced["head"], changed["head"]);
        assert_eq!(advanced["saved_revision"], changed["saved_revision"]);
        assert_eq!(advanced["diff"], changed["diff"]);
        assert_eq!(advanced["commits"], changed["commits"]);
    }

    #[test]
    fn git_file_details_reports_states_and_rejects_outside_paths() {
        let repo = Dir::new();
        let outside = Dir::new();
        let loose = repo.0.join("loose.md");
        fs::write(&loose, "# Saved\n").unwrap();
        fs::write(outside.0.join("secret.md"), "private\n").unwrap();
        crate::platform::test_symlink(&outside.0.join("secret.md"), &repo.0.join("link.md"));
        crate::platform::test_symlink(&outside.0, &repo.0.join("outside"));
        let workspace = crate::workspace::Workspace::open(&repo.0).unwrap();
        let state = |name| serde_json::to_value(workspace.git_file_details(name).unwrap()).unwrap();
        let absent = |details: &serde_json::Value| {
            assert!(details["head"].is_null());
            assert!(details["saved_revision"].is_null());
            assert!(details["branch_ref"].is_null());
        };
        let loose = state("loose.md");
        assert_eq!(loose["state"], "no_repository");
        absent(&loose);
        for path in [
            "link.md",
            "outside/secret.md",
            "../secret.md",
            ".git/config.md",
        ] {
            assert!(workspace.git_file_details(path).is_err(), "{path}");
        }
        run(&repo.0, &["init", "-q", "-b", "main"]);
        let loose = state("loose.md");
        assert_eq!(loose["state"], "no_head");
        absent(&loose);
        fs::write(repo.0.join("existing.md"), "old\n").unwrap();
        run(&repo.0, &["add", "--", "existing.md"]);
        run(&repo.0, &["commit", "-qm", "Existing file"]);
        let loose = state("loose.md");
        assert_eq!(loose["state"], "not_in_head");
        absent(&loose);
        fs::write(repo.0.join("existing.md"), [b'a', 0, b'b']).unwrap();
        let existing = state("existing.md");
        assert_eq!(existing["state"], "unsupported");
        absent(&existing);
        fs::write(repo.0.join("existing.md"), vec![b'a'; 1024 * 1024 + 1]).unwrap();
        assert_eq!(state("existing.md")["state"], "unsupported");
    }

    #[test]
    fn git_file_history_is_capped_and_uses_the_current_path() {
        let repo = Dir::new();
        run(&repo.0, &["init", "-q", "-b", "main"]);
        fs::write(repo.0.join("old.md"), "original\n").unwrap();
        run(&repo.0, &["add", "--", "old.md"]);
        run(&repo.0, &["commit", "-qm", "Old name"]);
        run(&repo.0, &["mv", "old.md", "new.md"]);
        run(&repo.0, &["commit", "-qm", "New path"]);
        run(&repo.0, &["config", "log.follow", "true"]);
        let workspace = crate::workspace::Workspace::open(&repo.0).unwrap();
        let query = || serde_json::to_value(workspace.git_file_details("new.md").unwrap()).unwrap();
        let before = query();
        let commits = before["commits"].as_array().unwrap();
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0]["subject"], "New path");
        for index in 0..11 {
            fs::write(repo.0.join("new.md"), format!("line {index}\n")).unwrap();
            run(&repo.0, &["commit", "-qam", &format!("Revision {index}")]);
        }
        let after = query();
        let commits = after["commits"].as_array().unwrap();
        assert_eq!(commits.len(), 10);
        assert_eq!(commits[0]["subject"], "Revision 10");
        assert_eq!(commits[9]["subject"], "Revision 1");
    }

    fn configure_identity(repo: &Path) {
        run(repo, &["config", "user.name", "Offish Test"]);
        run(repo, &["config", "user.email", "offish@example.com"]);
    }

    fn head_text(repo: &Path) -> String {
        fs::read_to_string(repo.join(".git/refs/heads/main"))
            .unwrap()
            .trim()
            .to_string()
    }

    fn git_bytes(repo: &Path, args: &[&str]) -> Vec<u8> {
        let output = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn prepared_commit_repo() -> (Dir, crate::workspace::Workspace) {
        let dir = Dir::new();
        run(&dir.0, &["init", "-q", "-b", "main"]);
        configure_identity(&dir.0);
        fs::write(dir.0.join("note.md"), "saved-at-head\n").unwrap();
        fs::write(dir.0.join("other.md"), "other-head\n").unwrap();
        run(&dir.0, &["add", "note.md", "other.md"]);
        run(&dir.0, &["commit", "-qm", "Initial note"]);
        let workspace = crate::workspace::Workspace::open(&dir.0).unwrap();
        (dir, workspace)
    }

    #[test]
    fn ready_preview_records_only_an_attached_branch_ref() {
        let (dir, workspace) = prepared_commit_repo();
        let ready = serde_json::to_value(workspace.git_file_details("note.md").unwrap()).unwrap();
        assert_eq!(ready["state"], "ready");
        assert_eq!(ready["branch_ref"], "refs/heads/main");
        assert_eq!(ready["head"].as_str(), Some(head_text(&dir.0).as_str()));
        run(&dir.0, &["checkout", "-q", "--detach"]);
        let detached =
            serde_json::to_value(workspace.git_file_details("note.md").unwrap()).unwrap();
        assert_eq!(detached["state"], "ready");
        assert!(detached["branch_ref"].is_null());
        assert_eq!(detached["head"].as_str(), Some(head_text(&dir.0).as_str()));
    }

    #[test]
    fn confirmed_commit_publishes_only_the_selected_saved_bytes() {
        let (dir, workspace) = prepared_commit_repo();
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        fs::write(dir.0.join("other.md"), "staged other\n").unwrap();
        run(&dir.0, &["add", "other.md"]);
        let head = head_text(&dir.0);
        let revision = workspace.read("note.md").unwrap().revision;
        let note = fs::read(dir.0.join("note.md")).unwrap();
        let other = fs::read(dir.0.join("other.md")).unwrap();
        let staged_other = git_bytes(&dir.0, &["rev-parse", ":other.md"]);
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        let LocalCommit::Committed { id, warning: None } = outcome else {
            panic!("expected a clean commit, got {outcome:?}");
        };
        assert_eq!(head_text(&dir.0), id);
        assert_eq!(
            String::from_utf8(git_bytes(
                &dir.0,
                &[
                    "diff-tree",
                    "--no-commit-id",
                    "--name-only",
                    "-r",
                    &head,
                    &id
                ],
            ))
            .unwrap(),
            "note.md\n"
        );
        assert_eq!(
            git_bytes(&dir.0, &["cat-file", "blob", &format!("{id}:note.md")]),
            note
        );
        assert_eq!(
            git_bytes(&dir.0, &["rev-parse", &format!("{id}:note.md")]),
            git_bytes(&dir.0, &["rev-parse", ":note.md"])
        );
        assert_eq!(git_bytes(&dir.0, &["rev-parse", ":other.md"]), staged_other);
        assert_eq!(
            git_bytes(&dir.0, &["cat-file", "blob", &format!("{id}:other.md")]),
            b"other-head\n"
        );
        assert_eq!(fs::read(dir.0.join("note.md")).unwrap(), note);
        assert_eq!(fs::read(dir.0.join("other.md")).unwrap(), other);
        assert_eq!(
            String::from_utf8(git_bytes(&dir.0, &["log", "-1", "--format=%s"])).unwrap(),
            "Record the reviewed note\n"
        );
    }

    #[test]
    fn confirmed_commit_rejects_stale_reviews_before_writing() {
        let (dir, workspace) = prepared_commit_repo();
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let head = head_text(&dir.0);
        let revision = workspace.read("note.md").unwrap().revision;
        let index = fs::read(dir.0.join(".git/index")).unwrap();

        fs::write(dir.0.join("note.md"), "changed again\n").unwrap();
        let stale = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &revision,
                "Update note\n",
                &[],
            )
            .unwrap();
        assert!(
            matches!(stale, LocalCommit::Rejected(message) if message.contains("saved file changed"))
        );
        assert_eq!(head_text(&dir.0), head);
        assert_eq!(fs::read(dir.0.join(".git/index")).unwrap(), index);
        let mut probe = Command::new("git")
            .arg("-C")
            .arg(&dir.0)
            .args(["hash-object", "--stdin"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(probe.stdin.as_mut().unwrap(), b"changed again\n").unwrap();
        drop(probe.stdin.take());
        let probe = probe.wait_with_output().unwrap();
        assert!(probe.status.success());
        let missing = Command::new("git")
            .arg("-C")
            .arg(&dir.0)
            .args([
                "cat-file",
                "-e",
                String::from_utf8(probe.stdout).unwrap().trim(),
            ])
            .status()
            .unwrap();
        assert!(!missing.success());

        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        fs::write(dir.0.join("aside.txt"), "aside\n").unwrap();
        run(&dir.0, &["add", "aside.txt"]);
        run(&dir.0, &["commit", "-qm", "Advance HEAD"]);
        let advanced_head = head_text(&dir.0);
        let advanced = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &workspace.read("note.md").unwrap().revision,
                "Update note\n",
                &[],
            )
            .unwrap();
        assert!(
            matches!(advanced, LocalCommit::Rejected(message) if message.contains("HEAD does not match"))
        );
        assert_eq!(head_text(&dir.0), advanced_head);

        run(&dir.0, &["branch", "side"]);
        let current = head_text(&dir.0);
        let switched = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/side",
                &current,
                &workspace.read("note.md").unwrap().revision,
                "Update note\n",
                &[],
            )
            .unwrap();
        assert!(
            matches!(switched, LocalCommit::Rejected(message) if message.contains("branch does not match"))
        );
        assert_eq!(
            String::from_utf8(git_bytes(&dir.0, &["symbolic-ref", "HEAD"]))
                .unwrap()
                .trim(),
            "refs/heads/main"
        );

        fs::write(dir.0.join("note.md"), "only staged\n").unwrap();
        run(&dir.0, &["add", "note.md"]);
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let index = fs::read(dir.0.join(".git/index")).unwrap();
        let staged = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head_text(&dir.0),
                &workspace.read("note.md").unwrap().revision,
                "Update note\n",
                &[],
            )
            .unwrap();
        assert!(matches!(staged, LocalCommit::Rejected(message) if message.contains("staged")));
        assert_eq!(fs::read(dir.0.join(".git/index")).unwrap(), index);
        assert_eq!(git_bytes(&dir.0, &["show", ":note.md"]), b"only staged\n");

        run(&dir.0, &["reset", "-q", "--", "note.md"]);
        let index = fs::read(dir.0.join(".git/index")).unwrap();
        fs::write(dir.0.join(".git/index.lock"), b"held\n").unwrap();
        let locked = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head_text(&dir.0),
                &workspace.read("note.md").unwrap().revision,
                "Update note\n",
                &[],
            )
            .unwrap();
        assert!(matches!(locked, LocalCommit::Rejected(message) if message.contains("locked")));
        assert_eq!(fs::read(dir.0.join(".git/index.lock")).unwrap(), b"held\n");
        assert_eq!(fs::read(dir.0.join(".git/index")).unwrap(), index);
    }

    #[test]
    fn confirmed_commit_rejects_a_clean_filter_before_writing() {
        let (dir, workspace) = prepared_commit_repo();
        fs::write(dir.0.join(".gitattributes"), "*.md filter=sentinel\n").unwrap();
        run(&dir.0, &["config", "filter.sentinel.clean", "cat"]);
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let head = head_text(&dir.0);
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &workspace.read("note.md").unwrap().revision,
                "Update note\n",
                &[],
            )
            .unwrap();
        assert!(
            matches!(outcome, LocalCommit::Rejected(message) if message.contains("transformation"))
        );
        assert_eq!(head_text(&dir.0), head);
    }

    #[test]
    fn confirmed_commit_keeps_a_stage_written_before_the_lock() {
        let (dir, workspace) = prepared_commit_repo();
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let staged = b"externally staged bytes\n";
        let blob = Command::new("git")
            .arg("-C")
            .arg(&dir.0)
            .args(["hash-object", "-w", "--stdin"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut blob = blob;
        std::io::Write::write_all(blob.stdin.as_mut().unwrap(), staged).unwrap();
        drop(blob.stdin.take());
        let blob = blob.wait_with_output().unwrap();
        assert!(blob.status.success());
        let oid = String::from_utf8(blob.stdout).unwrap();
        fs::write(
            dir.0.join(".git/offish-pre-lock-stage"),
            format!("100644,{},note.md\n", oid.trim()),
        )
        .unwrap();
        let head = head_text(&dir.0);
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(matches!(outcome, LocalCommit::Rejected(message) if message.contains("staged")));
        assert_eq!(head_text(&dir.0), head);
        assert_eq!(git_bytes(&dir.0, &["show", ":note.md"]), staged);
        assert_eq!(
            git_bytes(&dir.0, &["show", "HEAD:note.md"]),
            b"saved-at-head\n"
        );
        assert_eq!(
            fs::read(dir.0.join("note.md")).unwrap(),
            b"reviewed saved\n"
        );
    }

    #[test]
    fn confirmed_commit_rejects_a_split_index_before_writing() {
        let (dir, workspace) = prepared_commit_repo();
        run(&dir.0, &["update-index", "--split-index"]);
        assert!(dir.0.join(".git").read_dir().unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("sharedindex")
        }));
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let head = head_text(&dir.0);
        let index = fs::read(dir.0.join(".git/index")).unwrap();
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(matches!(outcome, LocalCommit::Rejected(message) if message.contains("index")));
        assert_eq!(head_text(&dir.0), head);
        assert_eq!(fs::read(dir.0.join(".git/index")).unwrap(), index);
    }

    #[test]
    fn confirmed_commit_does_not_run_fsmonitor_or_hooks() {
        let (dir, workspace) = prepared_commit_repo();
        let marker = dir.0.join("helper-ran");
        let helper = dir.0.join("fsmonitor");
        fs::write(
            &helper,
            format!("#!/bin/sh\ntouch {}\nprintf 'token\\0'\n", marker.display()),
        )
        .unwrap();
        crate::platform::test_executable(&helper);
        run(
            &dir.0,
            &["config", "core.fsmonitor", helper.to_str().unwrap()],
        );
        fs::create_dir_all(dir.0.join(".git/hooks")).unwrap();
        fs::write(
            dir.0.join(".git/hooks/reference-transaction"),
            format!("#!/bin/sh\ntouch {}\n", marker.display()),
        )
        .unwrap();
        crate::platform::test_executable(&dir.0.join(".git/hooks/reference-transaction"));
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head_text(&dir.0),
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(matches!(
            outcome,
            LocalCommit::Committed { warning: None, .. }
        ));
        assert!(!marker.exists());
    }

    #[test]
    fn confirmed_commit_rejects_ident_and_typed_autocrlf_without_running_them() {
        let (dir, workspace) = prepared_commit_repo();
        fs::write(dir.0.join(".gitattributes"), "*.md ident\n").unwrap();
        fs::write(dir.0.join("note.md"), "reviewed $Id$\n").unwrap();
        let head = head_text(&dir.0);
        let ident = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(
            matches!(ident, LocalCommit::Rejected(message) if message.contains("transformation"))
        );
        assert_eq!(head_text(&dir.0), head);

        fs::write(dir.0.join(".gitattributes"), "").unwrap();
        run(&dir.0, &["config", "core.autocrlf", "yes"]);
        fs::write(dir.0.join("note.md"), "reviewed\r\nsaved\n").unwrap();
        let converted = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(
            matches!(converted, LocalCommit::Rejected(message) if message.contains("transformation"))
        );
        assert_eq!(head_text(&dir.0), head);
    }

    fn shared_index_names(repo: &Path) -> Vec<String> {
        let mut names = fs::read_dir(repo.join(".git"))
            .unwrap()
            .filter_map(|entry| {
                let name = entry.unwrap().file_name().to_string_lossy().into_owned();
                name.starts_with("sharedindex").then_some(name)
            })
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    #[test]
    fn confirmed_commit_accepts_ordinary_v4_and_sha256_indexes() {
        let (dir, workspace) = prepared_commit_repo();
        run(&dir.0, &["update-index", "--index-version", "4"]);
        let version = u32::from_be_bytes(
            fs::read(dir.0.join(".git/index")).unwrap()[4..8]
                .try_into()
                .unwrap(),
        );
        assert_eq!(version, 4);
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head_text(&dir.0),
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(matches!(
            outcome,
            LocalCommit::Committed { warning: None, .. }
        ));
        assert_eq!(
            git_bytes(&dir.0, &["show", "HEAD:note.md"]),
            b"reviewed saved\n"
        );
        assert!(shared_index_names(&dir.0).is_empty());

        let sha = Dir::new();
        run(
            &sha.0,
            &["init", "-q", "--object-format=sha256", "-b", "main"],
        );
        configure_identity(&sha.0);
        fs::write(sha.0.join("note.md"), "saved-at-head\n").unwrap();
        run(&sha.0, &["add", "note.md"]);
        run(&sha.0, &["commit", "-qm", "Initial note"]);
        fs::write(sha.0.join("note.md"), "reviewed saved\n").unwrap();
        let workspace = crate::workspace::Workspace::open(&sha.0).unwrap();
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head_text(&sha.0),
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        let LocalCommit::Committed { id, warning: None } = outcome else {
            panic!("expected a sha256 commit, got {outcome:?}");
        };
        assert_eq!(id.len(), 64);
        assert_eq!(
            git_bytes(&sha.0, &["show", "HEAD:note.md"]),
            b"reviewed saved\n"
        );
        assert!(shared_index_names(&sha.0).is_empty());
    }

    #[test]
    fn confirmed_commit_rejects_configured_split_and_sparse_modes() {
        let (dir, workspace) = prepared_commit_repo();
        run(&dir.0, &["config", "core.splitIndex", "true"]);
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let head = head_text(&dir.0);
        let index = fs::read(dir.0.join(".git/index")).unwrap();
        let shared = shared_index_names(&dir.0);
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(matches!(outcome, LocalCommit::Rejected(message) if message.contains("index")));
        assert_eq!(head_text(&dir.0), head);
        assert_eq!(fs::read(dir.0.join(".git/index")).unwrap(), index);
        assert_eq!(shared_index_names(&dir.0), shared);
        assert!(!dir.0.join(".git/index.lock").exists());

        run(&dir.0, &["config", "--unset", "core.splitIndex"]);
        run(&dir.0, &["config", "core.sparseCheckout", "true"]);
        assert!(!dir.0.join(".git/info/sparse-checkout").exists());
        let index = fs::read(dir.0.join(".git/index")).unwrap();
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head_text(&dir.0),
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(matches!(outcome, LocalCommit::Rejected(message) if message.contains("index")));
        assert_eq!(fs::read(dir.0.join(".git/index")).unwrap(), index);
        assert!(shared_index_names(&dir.0).is_empty());
        assert!(!dir.0.join(".git/info/sparse-checkout").exists());
    }

    #[test]
    fn confirmed_commit_rejects_a_string_filter_named_false_without_running_it() {
        let (dir, workspace) = prepared_commit_repo();
        let marker = dir.0.join("filter-ran");
        fs::write(dir.0.join(".gitattributes"), "note.md filter=false\n").unwrap();
        run(
            &dir.0,
            &[
                "config",
                "filter.false.clean",
                &format!("touch {}; cat", marker.display()),
            ],
        );
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let head = head_text(&dir.0);
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(
            matches!(outcome, LocalCommit::Rejected(message) if message.contains("transformation"))
        );
        assert!(!marker.exists());
        assert_eq!(head_text(&dir.0), head);
    }

    #[test]
    fn confirmed_commit_accepts_an_empty_saved_markdown_file() {
        let (dir, workspace) = prepared_commit_repo();
        // Windows starts each Git process more slowly.
        let budget = if cfg!(windows) { "15000\n" } else { "1500\n" };
        fs::write(dir.0.join(".git/offish-deadline-ms"), budget).unwrap();
        fs::write(dir.0.join("note.md"), "").unwrap();
        let head = head_text(&dir.0);
        let revision = workspace.read("note.md").unwrap().revision;
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &revision,
                "Clear the note",
                &[],
            )
            .unwrap();
        let LocalCommit::Committed { id, warning: None } = outcome else {
            panic!("expected an empty-file commit, got {outcome:?}");
        };
        assert_eq!(head_text(&dir.0), id);
        assert!(git_bytes(&dir.0, &["cat-file", "blob", "HEAD:note.md"]).is_empty());
        assert_eq!(
            git_bytes(&dir.0, &["rev-parse", "HEAD:note.md"]),
            git_bytes(&dir.0, &["rev-parse", ":note.md"])
        );
        assert!(!dir.0.join(".git/index.lock").exists());
    }

    // The shim is a shell script that only Unix can execute directly.
    #[cfg(unix)]
    #[test]
    fn confirmed_commit_stops_a_retained_pipe_at_the_deadline() {
        let (dir, workspace) = prepared_commit_repo();
        let real = String::from_utf8(
            Command::new("sh")
                .args(["-c", "command -v git"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let real = real.trim();
        fs::write(
            dir.0.join(".git/offish-git-shim"),
            format!(
                "#!/bin/sh\ncase \" $* \" in\n  *hash-object*) sleep 5 &\nexit 0 ;;\nesac\nexec {real} \"$@\"\n"
            ),
        )
        .unwrap();
        crate::platform::test_executable(&dir.0.join(".git/offish-git-shim"));
        fs::write(dir.0.join(".git/offish-deadline-ms"), "400\n").unwrap();
        fs::write(dir.0.join("note.md"), "reviewed saved\n").unwrap();
        let head = head_text(&dir.0);
        let index = fs::read(dir.0.join(".git/index")).unwrap();
        let started = std::time::Instant::now();
        let outcome = workspace
            .commit_saved_file(
                "note.md",
                "refs/heads/main",
                &head,
                &workspace.read("note.md").unwrap().revision,
                "Record the reviewed note\n",
                &[],
            )
            .unwrap();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{outcome:?}"
        );
        assert!(
            matches!(outcome, LocalCommit::Rejected(ref message) if message.contains("timed out")),
            "{outcome:?}"
        );
        assert_eq!(head_text(&dir.0), head);
        assert_eq!(fs::read(dir.0.join(".git/index")).unwrap(), index);
        assert!(!dir.0.join(".git/index.lock").exists());
    }
}
