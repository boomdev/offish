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
        if !toplevel_contains(program, dir) {
            return Self::plain_info();
        }
        parse_status(&output.stdout)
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

fn toplevel_contains(program: &str, dir: &Path) -> bool {
    let Ok(output) = git(program, dir, &["rev-parse", "--show-toplevel"]) else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let top = Path::new(text.trim());
    let Ok(top) = std::fs::canonicalize(top) else {
        return false;
    };
    let Ok(here) = std::fs::canonicalize(dir) else {
        return false;
    };
    here == top || here.starts_with(&top)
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
}
