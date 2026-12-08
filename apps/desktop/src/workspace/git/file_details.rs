use super::super::{
    Workspace, descriptor, invalid, is_markdown, open, snapshot_file, stage_directory,
};
use serde::Serialize;
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Component, Path},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};
#[cfg(unix)]
use std::{
    io::Read,
    os::{fd::AsRawFd, unix::ffi::OsStringExt},
    thread,
};

const FILE_LIMIT: usize = 1024 * 1024;
const PATCH_LIMIT: usize = 2 * FILE_LIMIT;
const HISTORY_LIMIT: usize = 64 * 1024;
const QUERY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Ready,
    NoRepository,
    GitUnavailable,
    NoHead,
    NotInHead,
    Unsupported,
}

#[derive(Debug, Serialize)]
pub struct GitFileDetails {
    state: State,
    diff: Option<String>,
    commits: Vec<Commit>,
    head: Option<String>,
    saved_revision: Option<String>,
    branch_ref: Option<String>,
}

#[derive(Debug, Serialize)]
struct Commit {
    id: String,
    date: String,
    subject: String,
}

impl GitFileDetails {
    fn unavailable(state: State) -> Self {
        Self {
            state,
            diff: None,
            commits: Vec::new(),
            head: None,
            saved_revision: None,
            branch_ref: None,
        }
    }
}

impl Workspace {
    pub fn git_file_details(&self, path: &str) -> io::Result<GitFileDetails> {
        if !is_markdown(Path::new(path))
            || !Path::new(path).components().all(|part| {
                matches!(part, Component::Normal(name) if name != ".git" && !name.as_encoded_bytes().starts_with(b".offish-"))
            })
        {
            return Err(invalid("Choose a Markdown file inside the workspace."));
        }
        let (parent, name) = self.parent(path)?;
        let file = open(&descriptor(&parent).join(&name), false)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(invalid("Choose an ordinary file."));
        }
        let (saved, saved_revision) = if metadata.len() <= FILE_LIMIT as u64 {
            let (saved_metadata, bytes) = snapshot_file(&file)?;
            if markdown_text(&bytes) {
                let saved_revision = crate::workspace::revision(&saved_metadata, &bytes);
                (Some(bytes), Some(saved_revision))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        details(
            &descriptor(&parent),
            name.as_os_str(),
            saved.as_deref(),
            saved_revision,
        )
    }
}

fn markdown_text(bytes: &[u8]) -> bool {
    bytes.len() <= FILE_LIMIT && !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok()
}

fn object_id(value: &[u8]) -> io::Result<&str> {
    if matches!(value.len(), 40 | 64) && value.iter().all(u8::is_ascii_hexdigit) {
        return std::str::from_utf8(value).map_err(io::Error::other);
    }
    Err(io::Error::other("Git returned an invalid object ID."))
}

fn details(
    dir: &Path,
    name: &OsStr,
    saved: Option<&[u8]>,
    saved_revision: Option<String>,
) -> io::Result<GitFileDetails> {
    let deadline = Instant::now() + QUERY_TIMEOUT;
    let prefix = match git(dir, ["rev-parse", "--show-prefix"], 64 * 1024, deadline) {
        Ok((status, output)) if status.success() => output,
        Ok(_) => return Ok(GitFileDetails::unavailable(State::NoRepository)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(GitFileDetails::unavailable(State::GitUnavailable));
        }
        Err(error) => return Err(error),
    };
    let (head, branch_ref) = match coherent_head(dir, deadline)? {
        HeadView::Missing => return Ok(GitFileDetails::unavailable(State::NoHead)),
        HeadView::Unstable => return Ok(GitFileDetails::unavailable(State::Unsupported)),
        HeadView::Captured { id, branch_ref } => (id, branch_ref),
    };
    #[cfg(unix)]
    let relative = {
        let mut relative = prefix.strip_suffix(b"\n").unwrap_or(&prefix).to_vec();
        relative.extend_from_slice(name.as_encoded_bytes());
        OsString::from_vec(relative)
    };
    #[cfg(windows)]
    let relative = {
        let prefix = prefix.strip_suffix(b"\n").unwrap_or(&prefix).to_vec();
        let mut relative = OsString::from(String::from_utf8(prefix).map_err(io::Error::other)?);
        relative.push(&name);
        relative
    };

    let (status, history) = git(
        dir,
        [
            OsStr::new("log"),
            OsStr::new("--max-count=10"),
            OsStr::new("--no-follow"),
            OsStr::new("--no-patch"),
            OsStr::new("--no-notes"),
            OsStr::new("--no-show-signature"),
            OsStr::new("--no-color"),
            OsStr::new("-z"),
            OsStr::new("--format=%H%x00%cI%x00%s"),
            OsStr::new(&head),
            OsStr::new("--"),
            name,
        ],
        HISTORY_LIMIT,
        deadline,
    )?;
    if !status.success() {
        return Err(io::Error::other(
            "Could not read Git history for this file.",
        ));
    }
    let history = history.strip_suffix(b"\0").unwrap_or(&history);
    let commits = if history.is_empty() {
        Vec::new()
    } else {
        let mut commits = Vec::new();
        let mut fields = history.split(|byte| *byte == 0);
        while let Some(id) = fields.next() {
            let date = fields.next().ok_or_else(invalid_history)?;
            let subject = fields.next().ok_or_else(invalid_history)?;
            commits.push(Commit {
                id: object_id(id)?.to_owned(),
                date: String::from_utf8_lossy(date).into_owned(),
                subject: String::from_utf8_lossy(subject).into_owned(),
            });
        }
        commits
    };
    let preview = |state, diff, head, saved_revision, branch_ref| GitFileDetails {
        state,
        diff,
        commits,
        head,
        saved_revision,
        branch_ref,
    };
    let (status, entry) = git(
        dir,
        [
            OsStr::new("ls-tree"),
            OsStr::new("-z"),
            OsStr::new("--full-tree"),
            OsStr::new(&head),
            OsStr::new("--"),
            relative.as_os_str(),
        ],
        HISTORY_LIMIT,
        deadline,
    )?;
    if !status.success() {
        return Err(io::Error::other("Could not find this path at HEAD."));
    }
    if entry.is_empty() {
        return Ok(preview(State::NotInHead, None, None, None, None));
    }
    let Some((mode, id)) = tree_blob(&entry) else {
        return Ok(preview(State::Unsupported, None, None, None, None));
    };
    let (Some(saved), true) = (saved, matches!(mode, b"100644" | b"100755")) else {
        return Ok(preview(State::Unsupported, None, None, None, None));
    };
    let id = object_id(id)?;
    let base = match git(dir, ["cat-file", "blob", id], FILE_LIMIT, deadline) {
        Ok((status, bytes)) if status.success() => bytes,
        Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
            return Ok(preview(State::Unsupported, None, None, None, None));
        }
        Ok(_) => return Err(io::Error::other("Could not read this file at HEAD.")),
        Err(error) => return Err(error),
    };
    if !markdown_text(&base) {
        return Ok(preview(State::Unsupported, None, None, None, None));
    }
    let patch = match saved_diff(&base, saved, deadline) {
        Ok(patch) => patch,
        Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
            return Ok(preview(State::Unsupported, None, None, None, None));
        }
        Err(error) => return Err(error),
    };
    Ok(preview(
        State::Ready,
        Some(patch),
        Some(head),
        saved_revision,
        branch_ref,
    ))
}

enum HeadView {
    Missing,
    Unstable,
    Captured {
        id: String,
        branch_ref: Option<String>,
    },
}

fn coherent_head(dir: &Path, deadline: Instant) -> io::Result<HeadView> {
    while Instant::now() < deadline {
        let branch = read_branch(dir, deadline)?;
        if branch.is_none() {
            let Some(id) = rev_commit(dir, "HEAD^{commit}", deadline)? else {
                return Ok(HeadView::Missing);
            };
            if read_branch(dir, deadline)?.is_none() {
                return Ok(HeadView::Captured {
                    id,
                    branch_ref: None,
                });
            }
            continue;
        }
        let branch = branch.unwrap_or_default();
        let Some(id) = rev_commit(dir, &format!("{branch}^{{commit}}"), deadline)? else {
            if read_branch(dir, deadline)?.as_deref() == Some(branch.as_str())
                && rev_commit(dir, "HEAD^{commit}", deadline)?.is_none()
            {
                return Ok(HeadView::Missing);
            }
            continue;
        };
        if sample_holds(
            Some(branch.as_str()),
            &id,
            read_branch(dir, deadline)?,
            rev_commit(dir, "HEAD^{commit}", deadline)?,
        ) {
            return Ok(HeadView::Captured {
                id,
                branch_ref: Some(branch),
            });
        }
    }
    Ok(HeadView::Unstable)
}

fn sample_holds(
    branch: Option<&str>,
    tip: &str,
    branch_again: Option<String>,
    head: Option<String>,
) -> bool {
    branch_again.as_deref() == branch && head.as_deref() == Some(tip)
}

fn read_branch(dir: &Path, deadline: Instant) -> io::Result<Option<String>> {
    match git(dir, ["symbolic-ref", "-q", "HEAD"], 4096, deadline)? {
        (status, output) if status.success() => Ok(branch_ref_name(&output)),
        _ => Ok(None),
    }
}

fn rev_commit(dir: &Path, spec: &str, deadline: Instant) -> io::Result<Option<String>> {
    match git(
        dir,
        ["rev-parse", "--verify", "--quiet", spec],
        256,
        deadline,
    )? {
        (status, output) if status.success() => {
            Ok(Some(object_id(output.trim_ascii_end())?.to_owned()))
        }
        _ => Ok(None),
    }
}

fn branch_ref_name(output: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(output)
        .ok()?
        .trim_end_matches(['\n', '\r']);
    let name = text.strip_prefix("refs/heads/")?;
    if name.is_empty()
        || name.ends_with('/')
        || name.contains([' ', '\n', '\\'])
        || name.contains("//")
        || name.contains("@{")
        || name
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == ".." || part.ends_with(".lock"))
    {
        return None;
    }
    Some(text.to_string())
}

fn invalid_history() -> io::Error {
    io::Error::other("Git returned an invalid history entry.")
}

fn tree_blob(entry: &[u8]) -> Option<(&[u8], &[u8])> {
    let metadata = entry.split(|byte| *byte == b'\t').next()?;
    let mut fields = metadata.split(|byte| *byte == b' ');
    let mode = fields.next()?;
    if fields.next()? != b"blob" {
        return None;
    }
    Some((mode, fields.next()?))
}

fn saved_diff(base: &[u8], saved: &[u8], deadline: Instant) -> io::Result<String> {
    if base == saved {
        return Ok(String::new());
    }
    // Compare our captured bytes outside the worktree. Git's worktree diff
    // can run configured clean filters even without a diff driver.
    let parent = open(&crate::platform::canonicalize(&std::env::temp_dir())?, true)?;
    let scratch = stage_directory(&parent)?;
    fs::write(scratch.0.join("HEAD"), base)?;
    fs::write(scratch.0.join("Saved"), saved)?;
    let (status, output) = git(
        &scratch.0,
        [
            "--git-dir=./no-repository",
            "diff",
            "--no-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-prefix",
            "--text",
            "--",
            "HEAD",
            "Saved",
        ],
        PATCH_LIMIT,
        deadline,
    )?;
    if !matches!(status.code(), Some(0 | 1)) {
        return Err(io::Error::other(
            "Could not compare the saved file with HEAD.",
        ));
    }
    String::from_utf8(output).map_err(io::Error::other)
}

fn git(
    cwd: &Path,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    limit: usize,
    deadline: Instant,
) -> io::Result<(ExitStatus, Vec<u8>)> {
    if Instant::now() >= deadline {
        return Err(timeout());
    }
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .args([
            "--no-optional-locks",
            "--literal-pathspecs",
            "--no-replace-objects",
        ])
        .args(args)
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()),
        )
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", NULL_DEVICE)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    run(&mut command, limit, deadline)
}

#[cfg(windows)]
fn run(
    command: &mut Command,
    limit: usize,
    deadline: Instant,
) -> io::Result<(ExitStatus, Vec<u8>)> {
    use crate::platform::process;
    process::system_env(command);
    let (mut child, job) = process::spawn_in_job(command)?;
    let result = process::collect(&mut child, None, limit, 0, deadline)
        .map(|collected| (collected.status, collected.stdout))
        .map_err(|error| match error.kind() {
            io::ErrorKind::TimedOut => timeout(),
            io::ErrorKind::FileTooLarge => io::Error::new(
                io::ErrorKind::FileTooLarge,
                "Git returned too much data for this view.",
            ),
            _ => error,
        });
    if result.is_err() {
        job.terminate();
        let _ = child.wait();
    }
    result
}

#[cfg(unix)]
fn run(
    command: &mut Command,
    limit: usize,
    deadline: Instant,
) -> io::Result<(ExitStatus, Vec<u8>)> {
    let mut child = command.spawn()?;
    let result = (|| {
        let mut stream = child.stdout.take().expect("piped Git stdout");
        let mut poll = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let mut buffer = [0; 8192];
        let mut output = Vec::new();
        while Instant::now() < deadline {
            let ready = unsafe { libc::poll(&mut poll, 1, 20) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            } else if ready > 0 {
                let size = stream.read(&mut buffer)?;
                if size == 0 {
                    while Instant::now() < deadline {
                        if let Some(status) = child.try_wait()? {
                            return Ok((status, output));
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    break;
                }
                if output.len() + size > limit {
                    return Err(io::Error::new(
                        io::ErrorKind::FileTooLarge,
                        "Git returned too much data for this view.",
                    ));
                }
                output.extend_from_slice(&buffer[..size]);
            }
        }
        Err(timeout())
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(unix)]
const NULL_DEVICE: &str = "/dev/null";
#[cfg(windows)]
use crate::platform::process::NULL_DEVICE;

fn timeout() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "Git file details timed out. Try refreshing.",
    )
}

#[cfg(test)]
mod tests {
    use super::sample_holds;

    #[test]
    fn a_preview_sample_must_name_the_same_branch_and_commit() {
        assert!(sample_holds(
            Some("refs/heads/main"),
            "abc",
            Some("refs/heads/main".into()),
            Some("abc".into())
        ));
        assert!(sample_holds(None, "abc", None, Some("abc".into())));
        assert!(!sample_holds(
            Some("refs/heads/main"),
            "abc",
            Some("refs/heads/other".into()),
            Some("abc".into())
        ));
        assert!(!sample_holds(
            Some("refs/heads/main"),
            "abc",
            Some("refs/heads/main".into()),
            Some("def".into())
        ));
    }
}
