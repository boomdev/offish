use super::super::{Workspace, descriptor, is_markdown, open, snapshot_file, stage_directory};
use crate::platform::OpenOptionsExt;
use serde::Serialize;
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};
#[cfg(unix)]
use std::{
    io::Read,
    os::{fd::AsRawFd, unix::process::CommandExt},
    process::Child,
};

const FILE_LIMIT: usize = 1024 * 1024;
const MESSAGE_LIMIT: usize = 64 * 1024;
const INDEX_LIMIT: usize = 32 * 1024 * 1024;
const COMMIT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq, Eq)]
pub enum LocalCommit {
    Rejected(String),
    Committed { id: String, warning: Option<String> },
    Uncertain(String),
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum GitCommitOutcome {
    Rejected { message: String },
    Committed { id: String, warning: Option<String> },
    Uncertain { message: String },
}

impl From<LocalCommit> for GitCommitOutcome {
    fn from(value: LocalCommit) -> Self {
        match value {
            LocalCommit::Rejected(message) => Self::Rejected { message },
            LocalCommit::Committed { id, warning } => Self::Committed { id, warning },
            LocalCommit::Uncertain(message) => Self::Uncertain { message },
        }
    }
}

enum Published {
    Yes,
    No,
    Unknown,
}

enum Flow {
    Return(LocalCommit),
    Timeout,
    Err(io::Error),
}

impl From<io::Error> for Flow {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => {
                Flow::Return(LocalCommit::Rejected("Git is unavailable.".into()))
            }
            io::ErrorKind::TimedOut => Flow::Timeout,
            _ => Flow::Err(error),
        }
    }
}

struct Ident {
    name: String,
    email: String,
    date: String,
}

struct Identity {
    author: Ident,
    committer: Ident,
}

struct IndexLock {
    path: PathBuf,
    file: Option<File>,
    installed: bool,
}

impl IndexLock {
    fn acquire(path: PathBuf) -> Result<Self, Flow> {
        if path.try_exists()? {
            return Err(Flow::Return(LocalCommit::Rejected(
                "Git index is locked.".into(),
            )));
        }
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&path)
        {
            Ok(file) => Ok(Self {
                path,
                file: Some(file),
                installed: false,
            }),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(Flow::Return(
                LocalCommit::Rejected("Git index is locked.".into()),
            )),
            Err(error) => Err(error.into()),
        }
    }

    fn write_index(&mut self, bytes: &[u8]) -> io::Result<()> {
        let file = self.file.as_mut().expect("index lock is open");
        file.write_all(bytes)?;
        file.sync_all()
    }

    fn install(mut self, index: &Path) -> io::Result<()> {
        self.file.take();
        fs::rename(&self.path, index)?;
        self.installed = true;
        Ok(())
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        self.file.take();
        if !self.installed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

struct GitOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdin_failed: bool,
}

impl Workspace {
    pub fn commit_saved_file(
        &self,
        path: &str,
        branch_ref: &str,
        expected_head: &str,
        expected_revision: &str,
        message: &str,
        excluded: &[PathBuf],
    ) -> io::Result<LocalCommit> {
        match commit(
            self,
            path,
            branch_ref,
            expected_head,
            expected_revision,
            message,
            excluded,
        ) {
            Ok(outcome) => Ok(outcome),
            Err(Flow::Return(outcome)) => Ok(outcome),
            Err(Flow::Timeout) => Ok(LocalCommit::Rejected(
                "Git timed out before the commit was published.".into(),
            )),
            Err(Flow::Err(error)) => Err(error),
        }
    }
}

fn commit(
    workspace: &Workspace,
    path: &str,
    branch_ref: &str,
    expected_head: &str,
    expected_revision: &str,
    message: &str,
    excluded: &[PathBuf],
) -> Result<LocalCommit, Flow> {
    if message.trim().is_empty() {
        return stop("The commit message is empty.");
    }
    if message.len() > MESSAGE_LIMIT || message.as_bytes().contains(&0) {
        return stop("The commit message is too long.");
    }
    if !valid_branch_ref(branch_ref) || object_text(expected_head).is_none() {
        return stop("The review no longer matches this repository.");
    }
    if !confined_markdown(path) {
        return stop("Choose a Markdown file inside the workspace.");
    }
    let (parent, name) = workspace.parent(path).map_err(Flow::from)?;
    let file_path = descriptor(&parent).join(&name);
    if is_excluded(&file_path, excluded)? {
        return stop("This path is reserved.");
    }
    let saved = saved_snapshot(&file_path)?;
    if saved.revision != expected_revision {
        return stop("The saved file changed.");
    }

    let deadline = Instant::now() + COMMIT_TIMEOUT;
    let scratch_parent = open(&crate::platform::canonicalize(&std::env::temp_dir())?, true)?;
    let scratch = stage_directory(&scratch_parent).map_err(Flow::from)?;
    let scratch_path = crate::platform::canonicalize(&scratch.0)?;
    let hooks = scratch_path.join("hooks");
    fs::create_dir(&hooks)?;
    let cwd = descriptor(&parent);
    let relative = repo_path(&cwd, name.as_os_str(), &hooks, deadline)?;
    let toplevel = git_line(
        &cwd,
        &["rev-parse", "--show-toplevel"],
        &hooks,
        deadline,
        true,
    )?;
    let toplevel = PathBuf::from(toplevel.trim());
    let git_dir = ordinary_repository(&toplevel, &hooks, deadline)?;
    #[cfg(test)]
    let deadline = test_deadline(&git_dir, deadline);
    let index_path = git_dir.join("index");
    require_regular_index(&index_path)?;
    if in_progress(&git_dir) {
        return stop("A merge, rebase, cherry-pick, or revert is in progress.");
    }
    let attached = symbolic_ref(&toplevel, &hooks, deadline, true)?;
    if attached != branch_ref {
        return stop("The branch does not match the review.");
    }
    let tip = git_line(
        &toplevel,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{branch_ref}^{{commit}}"),
        ],
        &hooks,
        deadline,
        true,
    )?;
    if tip.trim() != expected_head {
        return stop("HEAD does not match the review.");
    }
    let head_bytes = blob_bytes(&toplevel, expected_head, &relative, &hooks, deadline)?;
    if head_bytes == saved.bytes {
        return stop("The selected file has no saved change.");
    }
    if transforms(&toplevel, &relative, &saved.bytes, &hooks, deadline)? {
        return stop("This file uses a Git content transformation.");
    }
    let identity = identity(&toplevel, &hooks, deadline)?;
    if git_dir.join("index.lock").try_exists()? {
        return stop("Git index is locked.");
    }

    #[cfg(test)]
    stage_prepared_race(&git_dir);
    let lock = IndexLock::acquire(git_dir.join("index.lock"))?;
    let head_index = scratch_path.join("head-index");
    let live_index = scratch_path.join("live-index");
    fs::copy(&index_path, &live_index)?;
    if in_progress(&git_dir) {
        return stop("A merge, rebase, cherry-pick, or revert is in progress.");
    }
    let protected = fs::read(&live_index)?;
    ensure_ordinary_index(
        &toplevel,
        &live_index,
        &git_dir,
        &protected,
        &hooks,
        deadline,
    )?;
    let mode = tracked_entry(
        &toplevel,
        &relative,
        expected_head,
        &live_index,
        &hooks,
        deadline,
    )?;
    git_ok(
        &toplevel,
        &["read-tree", expected_head],
        None,
        Some(&head_index),
        None,
        &git_dir,
        &hooks,
        deadline,
        false,
    )?;
    let blob = hash_object(&toplevel, &saved.bytes, &git_dir, &hooks, deadline)?;
    let info = index_info(&mode, &blob, &relative);
    for index in [&head_index, &live_index] {
        git_ok(
            &toplevel,
            &["update-index", "-z", "--index-info"],
            Some(&info),
            Some(index),
            None,
            &git_dir,
            &hooks,
            deadline,
            false,
        )?;
    }
    let tree = git_line_indexed(
        &toplevel,
        &["write-tree"],
        None,
        &head_index,
        &git_dir,
        &hooks,
        deadline,
    )?;
    let tree = tree.trim();
    let commit_id = commit_tree(
        &toplevel,
        tree,
        expected_head,
        message,
        &identity,
        &git_dir,
        &hooks,
        deadline,
    )?;
    let commit_id = commit_id.trim().to_string();
    if object_text(&commit_id).is_none() {
        return stop("Git could not prepare the commit.");
    }
    let prepared = fs::read(&live_index)?;
    if prepared.len() > INDEX_LIMIT {
        return stop("The Git index is too large to update.");
    }
    let mut lock = lock;
    lock.write_index(&prepared)?;
    let saved_now = saved_snapshot(&file_path)?;
    if saved_now.revision != expected_revision {
        return stop("The saved file changed.");
    }
    let attached = symbolic_ref(&toplevel, &hooks, deadline, true)?;
    if attached != branch_ref {
        return stop("The branch does not match the review.");
    }
    let tip = git_line(
        &toplevel,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{branch_ref}^{{commit}}"),
        ],
        &hooks,
        deadline,
        true,
    )?;
    if tip.trim() != expected_head {
        return stop("The branch changed before the commit was published.");
    }

    let published = match git_raw(
        &toplevel,
        &[
            "update-ref",
            "--no-deref",
            branch_ref,
            &commit_id,
            expected_head,
        ],
        None,
        None,
        None,
        &git_dir,
        &hooks,
        deadline,
        false,
        false,
    ) {
        Ok(output) if output.status.success() => Published::Yes,
        Ok(_) => read_ref(&git_dir, branch_ref, &commit_id, expected_head),
        Err(Flow::Timeout) | Err(Flow::Err(_)) => {
            read_ref(&git_dir, branch_ref, &commit_id, expected_head)
        }
        Err(error) => return Err(error),
    };
    Ok(finish(published, &commit_id, lock, &index_path))
}

fn finish(published: Published, id: &str, lock: IndexLock, index: &Path) -> LocalCommit {
    match published {
        Published::Yes => {
            let installed = lock.install(index).is_ok();
            publication_result(Published::Yes, id, installed)
        }
        other => {
            drop(lock);
            publication_result(other, id, false)
        }
    }
}

fn publication_result(published: Published, id: &str, installed: bool) -> LocalCommit {
    match published {
        Published::No => {
            LocalCommit::Rejected("The branch changed before the commit was published.".into())
        }
        Published::Unknown => LocalCommit::Uncertain(
            "The commit may have been published. Check the branch before retrying.".into(),
        ),
        Published::Yes if installed => LocalCommit::Committed {
            id: id.to_owned(),
            warning: None,
        },
        Published::Yes => LocalCommit::Committed {
            id: id.to_owned(),
            warning: Some("The commit was published, but the index could not be installed.".into()),
        },
    }
}

fn read_ref(git_dir: &Path, branch_ref: &str, new_id: &str, old_id: &str) -> Published {
    match fs::read(git_dir.join(branch_ref)) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let text = text.trim();
            if text == new_id {
                Published::Yes
            } else if text == old_id {
                Published::No
            } else {
                Published::Unknown
            }
        }
        Err(_) => Published::Unknown,
    }
}

struct Snapshot {
    bytes: Vec<u8>,
    revision: String,
}

fn saved_snapshot(path: &Path) -> Result<Snapshot, Flow> {
    let file = match open(path, false) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return stop("Choose an ordinary Markdown file.");
        }
        Err(error) => return Err(error.into()),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > FILE_LIMIT as u64 {
        return stop("This file cannot be committed.");
    }
    let (metadata, bytes) = snapshot_file(&file)?;
    if bytes.len() > FILE_LIMIT || bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
        return stop("This file cannot be committed.");
    }
    let revision = crate::workspace::revision(&metadata, &bytes);
    Ok(Snapshot { bytes, revision })
}

fn repo_path(cwd: &Path, name: &OsStr, hooks: &Path, deadline: Instant) -> Result<String, Flow> {
    let prefix = git_line(cwd, &["rev-parse", "--show-prefix"], hooks, deadline, true)?;
    let mut relative = prefix.trim_end_matches(['\n', '\r']).as_bytes().to_vec();
    relative.extend_from_slice(name.as_encoded_bytes());
    let relative = String::from_utf8(relative).map_err(|_| {
        Flow::Return(LocalCommit::Rejected(
            "Choose a Markdown file inside the workspace.".into(),
        ))
    })?;
    if relative.is_empty() || relative.contains(['\n', '\0']) {
        return stop("Choose a Markdown file inside the workspace.");
    }
    Ok(relative)
}

fn symbolic_ref(
    cwd: &Path,
    hooks: &Path,
    deadline: Instant,
    discover: bool,
) -> Result<String, Flow> {
    match git_raw(
        cwd,
        &["symbolic-ref", "-q", "HEAD"],
        None,
        None,
        None,
        cwd,
        hooks,
        deadline,
        discover,
        false,
    )? {
        output if output.status.success() => {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        }
        _ => Ok(String::new()),
    }
}

fn ordinary_repository(toplevel: &Path, hooks: &Path, deadline: Instant) -> Result<PathBuf, Flow> {
    let inside = git_line(
        toplevel,
        &["rev-parse", "--is-inside-work-tree"],
        hooks,
        deadline,
        true,
    )?;
    if inside.trim() != "true" {
        return stop("This repository is not an ordinary attached worktree.");
    }
    let git_dir = git_line(
        toplevel,
        &["rev-parse", "--absolute-git-dir"],
        hooks,
        deadline,
        true,
    )?;
    let common = git_line(
        toplevel,
        &["rev-parse", "--git-common-dir"],
        hooks,
        deadline,
        true,
    )?;
    let git_dir = absolute_dir(toplevel, git_dir.trim())?;
    let common = absolute_dir(toplevel, common.trim())?;
    if git_dir != common {
        return stop("This repository is not an ordinary attached worktree.");
    }
    let dot_git = toplevel.join(".git");
    let metadata = fs::symlink_metadata(&dot_git)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return stop("This repository is not an ordinary attached worktree.");
    }
    Ok(git_dir)
}

fn absolute_dir(cwd: &Path, text: &str) -> Result<PathBuf, Flow> {
    let path = Path::new(text);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    crate::platform::canonicalize(&path).map_err(|_| {
        Flow::Return(LocalCommit::Rejected(
            "This repository is not an ordinary attached worktree.".into(),
        ))
    })
}

fn require_regular_index(index: &Path) -> Result<(), Flow> {
    let metadata = fs::symlink_metadata(index)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return stop("This repository is not an ordinary attached worktree.");
    }
    if metadata.len() > INDEX_LIMIT as u64 {
        return stop("The Git index is too large to update.");
    }
    Ok(())
}

fn in_progress(git_dir: &Path) -> bool {
    [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
    ]
    .into_iter()
    .any(|name| git_dir.join(name).exists())
        || ["rebase-merge", "rebase-apply", "sequencer"]
            .into_iter()
            .any(|name| git_dir.join(name).exists())
}

fn tracked_entry(
    toplevel: &Path,
    relative: &str,
    expected_head: &str,
    index: &Path,
    hooks: &Path,
    deadline: Instant,
) -> Result<String, Flow> {
    let listed = require_bytes(git_raw(
        toplevel,
        &["ls-files", "-z", "--stage", "--full-name", "--", relative],
        None,
        Some(index),
        None,
        toplevel,
        hooks,
        deadline,
        true,
        false,
    )?)?;
    let records = stage_records(&listed);
    if records.len() != 1 || records[0].2 != "0" || records[0].1 != relative {
        return stop("The selected file is not a tracked regular file.");
    }
    let (mode, _, _, id) = &records[0];
    if !matches!(mode.as_str(), "100644" | "100755") {
        return stop("The selected file is not a tracked regular file.");
    }
    let tree = git_bytes(
        toplevel,
        &[
            "ls-tree",
            "-z",
            "--full-tree",
            expected_head,
            "--",
            relative,
        ],
        None,
        None,
        hooks,
        deadline,
        true,
    )?;
    let Some((tree_mode, tree_id)) = tree_blob(&tree) else {
        return stop("The selected file is staged.");
    };
    if tree_mode != *mode || tree_id != *id {
        return stop("The selected file is staged.");
    }
    Ok(mode.clone())
}

fn stage_records(output: &[u8]) -> Vec<(String, String, String, String)> {
    output
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let record = std::str::from_utf8(record).ok()?;
            let (meta, path) = record.split_once('\t')?;
            let mut fields = meta.split(' ');
            let mode = fields.next()?;
            let id = fields.next()?;
            let stage = fields.next()?;
            if fields.next().is_some() || object_text(id).is_none() {
                return None;
            }
            Some((
                mode.to_string(),
                path.to_string(),
                stage.to_string(),
                id.to_string(),
            ))
        })
        .collect()
}

fn tree_blob(output: &[u8]) -> Option<(String, String)> {
    let record = output
        .split(|byte| *byte == 0)
        .find(|part| !part.is_empty())?;
    let record = std::str::from_utf8(record).ok()?;
    let (meta, _) = record.split_once('\t')?;
    let mut fields = meta.split(' ');
    let mode = fields.next()?;
    if fields.next()? != "blob" {
        return None;
    }
    let id = fields.next()?;
    object_text(id)?;
    Some((mode.to_string(), id.to_string()))
}

fn blob_bytes(
    toplevel: &Path,
    head: &str,
    relative: &str,
    hooks: &Path,
    deadline: Instant,
) -> Result<Vec<u8>, Flow> {
    let spec = format!("{head}:{relative}");
    let output = git_bytes(
        toplevel,
        &["cat-file", "blob", &spec],
        None,
        None,
        hooks,
        deadline,
        true,
    )?;
    if output.len() > FILE_LIMIT {
        return stop("This file cannot be committed.");
    }
    Ok(output)
}

fn transforms(
    toplevel: &Path,
    relative: &str,
    bytes: &[u8],
    hooks: &Path,
    deadline: Instant,
) -> Result<bool, Flow> {
    let output = git_bytes(
        toplevel,
        &[
            "check-attr",
            "-z",
            "filter",
            "working-tree-encoding",
            "text",
            "eol",
            "crlf",
            "ident",
            "--",
            relative,
        ],
        None,
        None,
        hooks,
        deadline,
        true,
    )?;
    let mut values = std::collections::BTreeMap::new();
    let mut parts = output
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty());
    while let (Some(_), Some(attr), Some(value)) = (parts.next(), parts.next(), parts.next()) {
        if let (Ok(attr), Ok(value)) = (std::str::from_utf8(attr), std::str::from_utf8(value)) {
            values.insert(attr.to_string(), value.to_string());
        }
    }
    let set = |name| {
        matches!(
            values.get(name).map(String::as_str),
            Some(value) if value != "unspecified" && value != "unset" && value != "false"
        )
    };
    if filter_is_active(
        toplevel,
        values.get("filter").map(String::as_str),
        hooks,
        deadline,
    )? || set("working-tree-encoding")
        || set("ident")
    {
        return Ok(true);
    }
    let autocrlf = match git_raw(
        toplevel,
        &["config", "--get", "core.autocrlf"],
        None,
        None,
        None,
        toplevel,
        hooks,
        deadline,
        true,
        false,
    ) {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
        Ok(_) => String::new(),
        Err(error) => return Err(error),
    };
    let converts_newlines =
        set("text") || set("eol") || set("crlf") || autocrlf_converts(&autocrlf)?;
    Ok(bytes.contains(&b'\r') && converts_newlines)
}

fn filter_is_active(
    toplevel: &Path,
    value: Option<&str>,
    hooks: &Path,
    deadline: Instant,
) -> Result<bool, Flow> {
    match value.unwrap_or("unspecified") {
        "unspecified" | "unset" => Ok(false),
        name @ ("true" | "false" | "set" | "yes" | "no" | "on" | "off") => {
            driver_configured(toplevel, name, hooks, deadline)
        }
        _ => Ok(true),
    }
}

fn driver_configured(
    toplevel: &Path,
    name: &str,
    hooks: &Path,
    deadline: Instant,
) -> Result<bool, Flow> {
    if name.is_empty()
        || !name
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || char == '-' || char == '_')
    {
        return Ok(true);
    }
    let key = format!("filter.{name}.clean");
    match git_raw(
        toplevel,
        &["config", "--get", &key],
        None,
        None,
        None,
        toplevel,
        hooks,
        deadline,
        true,
        true,
    )? {
        output if output.status.success() => Ok(!output.stdout.iter().all(u8::is_ascii_whitespace)),
        _ => Ok(false),
    }
}

fn autocrlf_converts(value: &str) -> Result<bool, Flow> {
    if value.is_empty() {
        return Ok(false);
    }
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" | "input" => Ok(true),
        "false" | "no" | "off" | "0" => Ok(false),
        _ => stop("This file uses a Git content transformation."),
    }
}

fn identity(toplevel: &Path, hooks: &Path, deadline: Instant) -> Result<Identity, Flow> {
    let author = git_line(
        toplevel,
        &["var", "GIT_AUTHOR_IDENT"],
        hooks,
        deadline,
        true,
    )
    .map_err(identity_error)?;
    let committer = git_line(
        toplevel,
        &["var", "GIT_COMMITTER_IDENT"],
        hooks,
        deadline,
        true,
    )
    .map_err(identity_error)?;
    match (parse_ident(&author), parse_ident(&committer)) {
        (Some(author), Some(committer)) => Ok(Identity { author, committer }),
        _ => stop("Git identity is not configured."),
    }
}

fn identity_error(error: Flow) -> Flow {
    match error {
        Flow::Return(LocalCommit::Rejected(message))
            if message == "Git is unavailable." || message.contains("timed out") =>
        {
            Flow::Return(LocalCommit::Rejected(message))
        }
        Flow::Return(_) => Flow::Return(LocalCommit::Rejected(
            "Git identity is not configured.".into(),
        )),
        other => other,
    }
}

fn hash_object(
    toplevel: &Path,
    bytes: &[u8],
    git_dir: &Path,
    hooks: &Path,
    deadline: Instant,
) -> Result<String, Flow> {
    let output = git_line_indexed(
        toplevel,
        &["hash-object", "-w", "--no-filters", "--stdin"],
        Some(bytes),
        Path::new(""),
        git_dir,
        hooks,
        deadline,
    )?;
    object_text(output.trim())
        .map(str::to_owned)
        .ok_or_else(|| {
            Flow::Return(LocalCommit::Rejected(
                "Git could not prepare the commit.".into(),
            ))
        })
}

fn commit_tree(
    toplevel: &Path,
    tree: &str,
    parent: &str,
    message: &str,
    identity: &Identity,
    git_dir: &Path,
    hooks: &Path,
    deadline: Instant,
) -> Result<String, Flow> {
    git_raw(
        toplevel,
        &["commit-tree", tree, "-p", parent, "--no-gpg-sign"],
        Some(message.as_bytes()),
        None,
        Some(identity),
        git_dir,
        hooks,
        deadline,
        false,
        false,
    )
    .and_then(require_stdout)
}

fn index_info(mode: &str, id: &str, path: &str) -> Vec<u8> {
    let mut line = Vec::new();
    line.extend_from_slice(mode.as_bytes());
    line.push(b' ');
    line.extend_from_slice(id.as_bytes());
    line.extend_from_slice(b" 0\t");
    line.extend_from_slice(path.as_bytes());
    line.push(0);
    line
}

fn git_line(
    cwd: &Path,
    args: &[&str],
    hooks: &Path,
    deadline: Instant,
    discover: bool,
) -> Result<String, Flow> {
    require_stdout(git_raw(
        cwd, args, None, None, None, cwd, hooks, deadline, discover, false,
    )?)
}

fn git_line_indexed(
    cwd: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
    index: &Path,
    git_dir: &Path,
    hooks: &Path,
    deadline: Instant,
) -> Result<String, Flow> {
    let index = if index.as_os_str().is_empty() {
        None
    } else {
        Some(index)
    };
    require_stdout(git_raw(
        cwd, args, stdin, index, None, git_dir, hooks, deadline, false, false,
    )?)
}

fn git_bytes(
    cwd: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
    index: Option<&Path>,
    hooks: &Path,
    deadline: Instant,
    discover: bool,
) -> Result<Vec<u8>, Flow> {
    require_bytes(git_raw(
        cwd, args, stdin, index, None, cwd, hooks, deadline, discover, false,
    )?)
}

fn git_ok(
    cwd: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
    index: Option<&Path>,
    identity: Option<&Identity>,
    git_dir: &Path,
    hooks: &Path,
    deadline: Instant,
    discover: bool,
) -> Result<(), Flow> {
    require_stdout(git_raw(
        cwd, args, stdin, index, identity, git_dir, hooks, deadline, discover, false,
    )?)?;
    Ok(())
}

fn require_stdout(output: GitOutput) -> Result<String, Flow> {
    Ok(String::from_utf8_lossy(&require_bytes(output)?).into_owned())
}

fn require_bytes(output: GitOutput) -> Result<Vec<u8>, Flow> {
    if output.stdin_failed {
        return stop("Git could not prepare the commit.");
    }
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        let message = if detail.is_empty() {
            "Git could not prepare the commit.".to_string()
        } else {
            format!("Git could not prepare the commit. {detail}")
        };
        stop(&message)
    }
}

fn git_raw(
    cwd: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
    index: Option<&Path>,
    identity: Option<&Identity>,
    git_dir: &Path,
    hooks: &Path,
    deadline: Instant,
    discover: bool,
    intact_index_config: bool,
) -> Result<GitOutput, Flow> {
    if Instant::now() >= deadline {
        return Err(Flow::Timeout);
    }
    let mut command = Command::new(git_program(cwd));
    command
        .current_dir(cwd)
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()),
        )
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "--no-optional-locks",
            "--literal-pathspecs",
            "--no-replace-objects",
            "-c",
        ])
        .arg(format!("core.hooksPath={}", hooks.display()))
        .args(["-c", "commit.gpgsign=false", "-c", "core.fsmonitor=false"]);
    if !intact_index_config {
        command.args([
            "-c",
            "core.splitIndex=false",
            "-c",
            "core.sparseCheckout=false",
            "-c",
            "index.sparse=false",
        ]);
    }
    #[cfg(unix)]
    unsafe {
        command.pre_exec(|| {
            if libc::setpgid(0, 0) == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
    }
    #[cfg(windows)]
    crate::platform::process::system_env(&mut command);
    if discover {
        if let Some(home) = std::env::var_os("HOME") {
            command.env("HOME", home);
        }
        if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
            command.env("XDG_CONFIG_HOME", config_home);
        }
        #[cfg(windows)]
        crate::platform::process::home_env(&mut command);
    } else {
        command
            .env("GIT_CONFIG_GLOBAL", NULL_DEVICE)
            .env("GIT_DIR", git_dir);
    }
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    if let Some(identity) = identity {
        command
            .env("GIT_AUTHOR_NAME", &identity.author.name)
            .env("GIT_AUTHOR_EMAIL", &identity.author.email)
            .env("GIT_AUTHOR_DATE", &identity.author.date)
            .env("GIT_COMMITTER_NAME", &identity.committer.name)
            .env("GIT_COMMITTER_EMAIL", &identity.committer.email)
            .env("GIT_COMMITTER_DATE", &identity.committer.date);
    }
    let stdin_bytes = stdin.filter(|bytes| !bytes.is_empty());
    command
        .args(args.iter().map(OsStr::new).map(OsString::from))
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    run_git(&mut command, stdin_bytes, deadline).map_err(Flow::from)
}

#[cfg(unix)]
const NULL_DEVICE: &str = "/dev/null";
#[cfg(windows)]
use crate::platform::process::NULL_DEVICE;

#[cfg(windows)]
fn run_git(
    command: &mut Command,
    stdin_bytes: Option<&[u8]>,
    deadline: Instant,
) -> io::Result<GitOutput> {
    use crate::platform::process;
    let (mut child, job) = process::spawn_in_job(command)?;
    let result = process::collect(&mut child, stdin_bytes, INDEX_LIMIT, 4096, deadline)
        .map(|collected| GitOutput {
            status: collected.status,
            stdout: collected.stdout,
            stderr: collected.stderr,
            stdin_failed: collected.stdin_failed,
        })
        .map_err(|error| match error.kind() {
            io::ErrorKind::TimedOut => io::Error::new(
                io::ErrorKind::TimedOut,
                "Git timed out before the commit was published.",
            ),
            io::ErrorKind::FileTooLarge => {
                io::Error::new(io::ErrorKind::FileTooLarge, "Git returned too much data.")
            }
            _ => error,
        });
    if result.is_err() {
        job.terminate();
        let _ = child.wait();
    }
    result
}

#[cfg(unix)]
fn run_git(
    command: &mut Command,
    stdin_bytes: Option<&[u8]>,
    deadline: Instant,
) -> io::Result<GitOutput> {
    let mut child = command.spawn()?;
    let mut stdin_pipe = child.stdin.take();
    let mut stdout_pipe = child.stdout.take().expect("piped Git stdout");
    let mut stderr_pipe = child.stderr.take().expect("piped Git stderr");
    set_nonblocking(stdin_pipe.as_ref().map(|pipe| pipe.as_raw_fd()));
    set_nonblocking(Some(stdout_pipe.as_raw_fd()));
    set_nonblocking(Some(stderr_pipe.as_raw_fd()));
    let mut stdin_offset = 0;
    let mut stdin_failed = false;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut stdout_open = true;
    let mut stderr_open = true;
    let result = (|| {
        while Instant::now() < deadline {
            if !stdout_open && !stderr_open && stdin_done(stdin_bytes, stdin_offset, stdin_failed) {
                if let Some(status) = child.try_wait()? {
                    return Ok(GitOutput {
                        status,
                        stdout,
                        stderr,
                        stdin_failed,
                    });
                }
            }
            let mut polls = [
                libc::pollfd {
                    fd: stdout_pipe.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: stderr_pipe.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: stdin_pipe
                        .as_ref()
                        .map(|pipe| pipe.as_raw_fd())
                        .unwrap_or(-1),
                    events: libc::POLLOUT,
                    revents: 0,
                },
            ];
            let waiting_stdin = stdin_bytes
                .as_ref()
                .is_some_and(|bytes| stdin_offset < bytes.len())
                && !stdin_failed
                && stdin_pipe.is_some();
            let count = if waiting_stdin { 3 } else { 2 };
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let wait = remaining.as_millis().min(20) as i32;
            let ready = unsafe { libc::poll(polls.as_mut_ptr(), count as libc::nfds_t, wait) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
                continue;
            }
            if polls[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
                let mut buffer = [0; 8192];
                match stdout_pipe.read(&mut buffer) {
                    Ok(0) => stdout_open = false,
                    Ok(size) => {
                        if stdout.len() + size > INDEX_LIMIT {
                            return Err(io::Error::new(
                                io::ErrorKind::FileTooLarge,
                                "Git returned too much data.",
                            ));
                        }
                        stdout.extend_from_slice(&buffer[..size]);
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error),
                }
            }
            if polls[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
                let mut buffer = [0; 1024];
                match stderr_pipe.read(&mut buffer) {
                    Ok(0) => stderr_open = false,
                    Ok(size) => {
                        if stderr.len() < 4096 {
                            let room = 4096 - stderr.len();
                            stderr.extend_from_slice(&buffer[..size.min(room)]);
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error),
                }
            }
            if waiting_stdin
                && polls[2].revents & (libc::POLLOUT | libc::POLLERR | libc::POLLHUP) != 0
            {
                let bytes = stdin_bytes.unwrap_or(&[]);
                let pipe = stdin_pipe.as_mut().unwrap();
                match pipe.write(&bytes[stdin_offset..]) {
                    Ok(0) => {
                        stdin_failed = true;
                        stdin_pipe = None;
                    }
                    Ok(size) => stdin_offset += size,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => {
                        stdin_failed = true;
                        stdin_pipe = None;
                    }
                }
                if stdin_offset >= bytes.len() {
                    stdin_pipe = None;
                }
            }
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Git timed out before the commit was published.",
        ))
    })();
    if result.is_err() {
        kill_group(&mut child);
        let _ = child.wait();
    }
    result
}

#[cfg(unix)]
fn stdin_done(stdin: Option<&[u8]>, offset: usize, failed: bool) -> bool {
    failed || stdin.is_none_or(|bytes| offset >= bytes.len())
}

#[cfg(unix)]
fn set_nonblocking(fd: Option<i32>) {
    let Some(fd) = fd else { return };
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags >= 0 {
        unsafe {
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
}

#[cfg(unix)]
fn kill_group(child: &mut Child) {
    let pid = child.id() as i32;
    if pid > 0 {
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

fn git_program(cwd: &Path) -> PathBuf {
    #[cfg(test)]
    {
        let shim = cwd.join(".git/offish-git-shim");
        if let Ok(shim) = crate::platform::canonicalize(&shim) {
            if shim.is_file() {
                return shim;
            }
        }
    }
    let _ = cwd;
    PathBuf::from("git")
}

#[cfg(test)]
fn test_deadline(git_dir: &Path, fallback: Instant) -> Instant {
    let Ok(text) = fs::read_to_string(git_dir.join("offish-deadline-ms")) else {
        return fallback;
    };
    text.trim()
        .parse::<u64>()
        .map(|millis| Instant::now() + Duration::from_millis(millis))
        .unwrap_or(fallback)
}

fn ensure_ordinary_index(
    toplevel: &Path,
    index: &Path,
    git_dir: &Path,
    bytes: &[u8],
    hooks: &Path,
    deadline: Instant,
) -> Result<(), Flow> {
    if bytes.len() > INDEX_LIMIT
        || parsed_split_or_sparse(bytes)
        || sparse_checkout(git_dir)
        || shared_index(toplevel, index, hooks, deadline)?
    {
        return stop("This Git index is not supported.");
    }
    for key in ["core.splitIndex", "core.sparseCheckout", "index.sparse"] {
        if config_is_true(toplevel, key, hooks, deadline)? {
            return stop("This Git index is not supported.");
        }
    }
    Ok(())
}

fn shared_index(
    toplevel: &Path,
    index: &Path,
    hooks: &Path,
    deadline: Instant,
) -> Result<bool, Flow> {
    let output = git_raw(
        toplevel,
        &["rev-parse", "--shared-index-path"],
        None,
        Some(index),
        None,
        toplevel,
        hooks,
        deadline,
        true,
        true,
    )?;
    if !output.status.success() && !output.stderr.iter().all(u8::is_ascii_whitespace) {
        return stop("This Git index is not supported.");
    }
    Ok(!String::from_utf8_lossy(&output.stdout).trim().is_empty())
}

fn config_is_true(
    toplevel: &Path,
    key: &str,
    hooks: &Path,
    deadline: Instant,
) -> Result<bool, Flow> {
    match git_raw(
        toplevel,
        &["config", "--type=bool", "--get", key],
        None,
        None,
        None,
        toplevel,
        hooks,
        deadline,
        true,
        true,
    )? {
        output if output.status.success() => match String::from_utf8_lossy(&output.stdout).trim() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => stop("This Git index is not supported."),
        },
        output if output.stderr.iter().all(u8::is_ascii_whitespace) => Ok(false),
        _ => stop("This Git index is not supported."),
    }
}

fn parsed_split_or_sparse(bytes: &[u8]) -> bool {
    matches!(
        index_extensions(bytes),
        Some(names) if names.iter().any(|name| name == b"link" || name == b"sdir")
    )
}

fn index_extensions(bytes: &[u8]) -> Option<Vec<[u8; 4]>> {
    if bytes.len() < 32 || &bytes[..4] != b"DIRC" {
        return None;
    }
    let version = u32::from_be_bytes(bytes[4..8].try_into().ok()?);
    if version != 2 && version != 3 {
        return None;
    }
    let count = u32::from_be_bytes(bytes[8..12].try_into().ok()?) as usize;
    let mut offset = 12;
    for _ in 0..count {
        offset = skip_index_entry(bytes, offset, version)?;
    }
    let end = bytes.len().checked_sub(20)?;
    let mut names = Vec::new();
    while offset + 8 <= end {
        let name = bytes[offset..offset + 4].try_into().ok()?;
        let size = u32::from_be_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        offset = offset.checked_add(8)?.checked_add(size)?;
        if offset > end {
            return None;
        }
        names.push(name);
    }
    (offset == end).then_some(names)
}

fn skip_index_entry(bytes: &[u8], offset: usize, version: u32) -> Option<usize> {
    let flags = u16::from_be_bytes(bytes.get(offset + 60..offset + 62)?.try_into().ok()?);
    let mut name_start = offset.checked_add(62)?;
    if version >= 3 && flags & 0x4000 != 0 {
        name_start = name_start.checked_add(2)?;
    }
    let mut name_len = (flags & 0x0fff) as usize;
    if name_len == 0x0fff {
        name_len = bytes[name_start..].iter().position(|byte| *byte == 0)?;
    }
    let unpadded = name_start
        .checked_add(name_len)?
        .checked_add(1)?
        .checked_sub(offset)?;
    let padded = unpadded.checked_add(7)? & !7;
    offset
        .checked_add(padded)
        .filter(|next| *next <= bytes.len())
}

fn sparse_checkout(git_dir: &Path) -> bool {
    git_dir.join("info/sparse-checkout").is_file()
}

#[cfg(test)]
fn stage_prepared_race(git_dir: &Path) {
    let marker = git_dir.join("offish-pre-lock-stage");
    let Ok(spec) = fs::read_to_string(&marker) else {
        return;
    };
    let _ = fs::remove_file(&marker);
    let Some(toplevel) = git_dir.parent() else {
        return;
    };
    let _ = Command::new("git")
        .current_dir(toplevel)
        .args(["update-index", "--cacheinfo", spec.trim()])
        .status();
}

fn stop<T>(message: &str) -> Result<T, Flow> {
    Err(Flow::Return(LocalCommit::Rejected(message.into())))
}

fn confined_markdown(path: &str) -> bool {
    let path = Path::new(path);
    is_markdown(path)
        && path.components().all(|part| {
            matches!(part, Component::Normal(name)
                if name != ".git" && !name.as_encoded_bytes().starts_with(b".offish-"))
        })
}

fn is_excluded(file: &Path, excluded: &[PathBuf]) -> Result<bool, Flow> {
    let file = crate::platform::canonicalize(file)?;
    Ok(excluded.iter().any(|item| {
        let item = crate::platform::canonicalize(item).unwrap_or_else(|_| item.clone());
        file == item || file.starts_with(&item)
    }))
}

fn valid_branch_ref(value: &str) -> bool {
    let Some(name) = value.strip_prefix("refs/heads/") else {
        return false;
    };
    !name.is_empty()
        && !name.ends_with('/')
        && !name.contains([' ', '\n', '\\', ':', '?', '[', '*', '~', '^'])
        && !name.contains("//")
        && !name.contains("@{")
        && name
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != ".." && !part.ends_with(".lock"))
}

fn object_text(value: &str) -> Option<&str> {
    if matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(value)
    } else {
        None
    }
}

fn parse_ident(raw: &str) -> Option<Ident> {
    let raw = raw.trim_end_matches(['\n', '\r']);
    let (name, rest) = raw.rsplit_once(" <")?;
    let (email, date) = rest.split_once("> ")?;
    if name.is_empty() || email.is_empty() || email.contains([' ', '<', '>']) || date.is_empty() {
        return None;
    }
    Some(Ident {
        name: name.to_owned(),
        email: email.to_owned(),
        date: date.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_distinguishes_success_warning_and_uncertainty() {
        let id = "abc123";
        assert_eq!(
            publication_result(Published::Yes, id, true),
            LocalCommit::Committed {
                id: id.into(),
                warning: None
            }
        );
        assert_eq!(
            publication_result(Published::Yes, id, false),
            LocalCommit::Committed {
                id: id.into(),
                warning: Some(
                    "The commit was published, but the index could not be installed.".into()
                ),
            }
        );
        assert_eq!(
            publication_result(Published::No, id, false),
            LocalCommit::Rejected("The branch changed before the commit was published.".into())
        );
        assert_eq!(
            publication_result(Published::Unknown, id, false),
            LocalCommit::Uncertain(
                "The commit may have been published. Check the branch before retrying.".into()
            )
        );
    }

    #[test]
    fn serialized_commit_outcomes_stay_distinct() {
        let value = |outcome| serde_json::to_value(GitCommitOutcome::from(outcome)).unwrap();
        let rejected = value(LocalCommit::Rejected("stale <review>".into()));
        assert_eq!(rejected["outcome"], "rejected");
        assert_eq!(rejected["message"], "stale <review>");
        let committed = value(LocalCommit::Committed {
            id: "abc".into(),
            warning: Some("index".into()),
        });
        assert_eq!(committed["outcome"], "committed");
        assert_eq!(committed["id"], "abc");
        assert_eq!(committed["warning"], "index");
        let uncertain = value(LocalCommit::Uncertain("check".into()));
        assert_eq!(uncertain["outcome"], "uncertain");
        assert_eq!(uncertain["message"], "check");
    }

    #[test]
    fn loose_ref_contents_classify_publication_after_update_ref_starts() {
        let root = std::env::temp_dir().join(format!(
            "offish-ref-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("refs/heads")).unwrap();
        let new_id = "a".repeat(40);
        let old_id = "b".repeat(40);
        fs::write(root.join("refs/heads/main"), format!("{new_id}\n")).unwrap();
        assert!(matches!(
            read_ref(&root, "refs/heads/main", &new_id, &old_id),
            Published::Yes
        ));
        fs::write(root.join("refs/heads/main"), format!("{old_id}\n")).unwrap();
        assert!(matches!(
            read_ref(&root, "refs/heads/main", &new_id, &old_id),
            Published::No
        ));
        fs::write(
            root.join("refs/heads/main"),
            format!("{}\n", "c".repeat(40)),
        )
        .unwrap();
        assert!(matches!(
            read_ref(&root, "refs/heads/main", &new_id, &old_id),
            Published::Unknown
        ));
        fs::remove_dir_all(root).ok();
    }
}
