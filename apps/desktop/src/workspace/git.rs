mod file_details;
pub use file_details::GitFileDetails;

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
        let mut rank = 0;
        let mut label = None;
        for (path, state) in &self.paths {
            if *state == PathState::Ignored {
                continue;
            }
            if path != name && !path.starts_with(&format!("{name}/")) {
                continue;
            }
            let (next, text) = match state {
                PathState::Changed => (3, "changed"),
                PathState::Added => (2, "added"),
                PathState::Untracked => (1, "untracked"),
                PathState::Ignored => (0, ""),
            };
            if next > rank {
                rank = next;
                label = Some(text);
            }
        }
        label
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
    let Ok(top) = std::fs::canonicalize(top) else {
        return None;
    };
    let Ok(here) = std::fs::canonicalize(dir) else {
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
        std::os::unix::fs::symlink(&outside.0, dir.0.join("linked")).unwrap();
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
        std::os::unix::fs::symlink(outside.0.join("secret.md"), repo.0.join("link.md")).unwrap();
        std::os::unix::fs::symlink(&outside.0, repo.0.join("outside")).unwrap();
        let workspace = crate::workspace::Workspace::open(&repo.0).unwrap();
        let state = |name| serde_json::to_value(workspace.git_file_details(name).unwrap()).unwrap();
        let absent = |details: &serde_json::Value| {
            assert!(details["head"].is_null());
            assert!(details["saved_revision"].is_null());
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
}
