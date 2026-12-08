//! Converter jobs on Windows: one AppContainer per import, one limited job
//! object per tool run, and bounded results read from the container folder.
//!
//! The AppContainer has no network capability and cannot read the user's
//! profile. It reads its private input copy and the tool folders, which are
//! either readable by all application packages or granted to the Offish
//! converter tools capability.

use super::{
    CONVERSION_BUDGET, DIAGNOSTIC_LIMIT, ImportControl, RESULT_ENTRIES, RESULT_LIMIT, RESULT_TMPFS,
    SCRATCH_BYTES, invalid, normalize_result_path, timed_out,
};
use crate::platform::windows::{
    Sid,
    process::PolledReader,
    sandbox::{self, Container, Launch, Limits, Stream, TOOLS_CAPABILITY},
};
use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MEMORY_LIMIT: usize = 512 * 1024 * 1024;
const PROCESS_LIMIT: u32 = 64;
const POLL: Duration = Duration::from_millis(20);
const SIZE_CHECK: Duration = Duration::from_millis(100);

/// Find a converter program on `PATH` or in its usual install folders.
pub(crate) fn find_tool(name: &str) -> Option<PathBuf> {
    let file = format!("{name}.exe");
    let mut folders: Vec<PathBuf> = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect())
        .unwrap_or_default();
    let local = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let programs = env::var_os("ProgramFiles").map(PathBuf::from);
    match name {
        "pandoc" => {
            folders.extend(local.iter().map(|base| base.join("Pandoc")));
            folders.extend(programs.iter().map(|base| base.join("Pandoc")));
        }
        "tesseract" => {
            folders.extend(programs.iter().map(|base| base.join("Tesseract-OCR")));
            folders.extend(
                local
                    .iter()
                    .map(|base| base.join(r"Programs\Tesseract-OCR")),
            );
        }
        _ => {}
    }
    folders.into_iter().find_map(|folder| {
        let candidate = folder.join(&file);
        fs::metadata(&candidate)
            .ok()
            .filter(|metadata| metadata.is_file())
            .and_then(|_| crate::platform::canonicalize(&candidate).ok())
    })
}

/// The folder a tool loads its libraries and data from. Package layouts keep
/// programs in `bin` next to `share` and `etc`.
fn tool_root(program: &Path) -> &Path {
    let folder = program.parent().unwrap_or(program);
    if folder
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("bin"))
    {
        folder.parent().unwrap_or(folder)
    } else {
        folder
    }
}

/// Let converter containers read and execute a tool folder. Folders that all
/// application packages can read, like Program Files, are left unchanged.
fn grant_tool(program: &Path, capability: &Sid) -> io::Result<()> {
    let root = tool_root(program);
    if sandbox::readable_by_packages(root, capability)? {
        return Ok(());
    }
    sandbox::grant(root, capability, sandbox::READ_EXECUTE)
}

pub(crate) struct Output {
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// One import's container with its input copy, result and scratch folders.
pub(crate) struct Job<'a> {
    label: &'static str,
    control: &'a ImportControl,
    container: Container,
    home: PathBuf,
    pub input: PathBuf,
    pub output: PathBuf,
    pub scratch: PathBuf,
    deadline: Instant,
    captured: usize,
    storage_limit: u64,
}

impl<'a> Job<'a> {
    pub fn start(
        label: &'static str,
        input_name: &str,
        bytes: &[u8],
        control: &'a ImportControl,
    ) -> io::Result<Self> {
        Self::start_within(label, input_name, bytes, control, CONVERSION_BUDGET)
    }

    pub fn start_within(
        label: &'static str,
        input_name: &str,
        bytes: &[u8],
        control: &'a ImportControl,
        budget: Duration,
    ) -> io::Result<Self> {
        control.check()?;
        let failed = |error: io::Error| {
            io::Error::new(
                error.kind(),
                format!("{label} could not prepare its isolated converter: {error}"),
            )
        };
        let container = Container::create("convert").map_err(failed)?;
        let root = container.folder().to_path_buf();
        let job = Self {
            label,
            control,
            home: root.join("home"),
            input: root.join("input").join(input_name),
            output: root.join("output"),
            scratch: root.join("scratch"),
            container,
            deadline: Instant::now() + budget,
            captured: 0,
            storage_limit: bytes.len() as u64 + RESULT_TMPFS + SCRATCH_BYTES,
        };
        for folder in [&job.home, &job.output, &job.scratch] {
            fs::create_dir(folder).map_err(failed)?;
        }
        let input = job.input.parent().expect("input folder");
        fs::create_dir(input).map_err(failed)?;
        fs::write(&job.input, bytes).map_err(failed)?;
        sandbox::set_access(
            input,
            &[sandbox::allow(job.container.sid(), "FR", true).map_err(failed)?],
            true,
        )
        .map_err(failed)?;
        Ok(job)
    }

    fn root(&self) -> &Path {
        self.container.folder()
    }

    /// Run one tool to completion inside the container.
    pub fn run(
        &mut self,
        program: &Path,
        args: &[&OsStr],
        directory: Option<&Path>,
    ) -> io::Result<Output> {
        self.control.check()?;
        let capability = sandbox::capability(TOOLS_CAPABILITY)?;
        grant_tool(program, capability)?;
        let folder = program.parent().unwrap_or(program).as_os_str().to_owned();
        let mut path = folder;
        path.push(";");
        path.push(crate::platform::windows::secret::system_directory());
        let mut environment: Vec<(OsString, OsString)> = Vec::new();
        for name in ["SystemRoot", "SystemDrive", "windir"] {
            if let Some(value) = env::var_os(name) {
                environment.push((name.into(), value));
            }
        }
        for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
            environment.push((name.into(), self.home.clone().into()));
        }
        environment.push(("TEMP".into(), self.scratch.clone().into()));
        environment.push(("TMP".into(), self.scratch.clone().into()));
        environment.push(("PATH".into(), path));
        environment.push(("LANG".into(), "C.UTF-8".into()));
        environment.push(("LC_ALL".into(), "C.UTF-8".into()));
        let arguments: Vec<OsString> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let processors = std::thread::available_parallelism().map_or(1, |count| count.get());
        let mut child = sandbox::spawn(
            &self.container,
            &Launch {
                program,
                args: &arguments,
                env: &environment,
                directory: directory.unwrap_or(&self.output),
                capabilities: &[capability],
                stdin: Stream::Null,
                stdout: Stream::Piped,
                stderr: Stream::Piped,
                limits: Limits {
                    memory: Some(MEMORY_LIMIT),
                    processes: Some(PROCESS_LIMIT),
                    cpu_rate: Some((10_000 / processors as u32).max(1)),
                },
            },
        )
        .map_err(|error| {
            io::Error::other(format!(
                "{} could not start the isolated converter: {error}",
                self.label
            ))
        })?;
        let mut stdout = Some(PolledReader::new(
            child.stdout.take().expect("piped stdout"),
        ));
        let mut stderr = Some(PolledReader::new(
            child.stderr.take().expect("piped stderr"),
        ));
        let mut output = Output {
            success: false,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        let mut checked = Instant::now();
        loop {
            self.control.check()?;
            if Instant::now() >= self.deadline {
                return Err(timed_out(self.label));
            }
            let room = RESULT_LIMIT.saturating_sub(self.captured);
            let mut progressed = drain(&mut stdout, &mut output.stdout, room, "result")?;
            progressed |= drain(
                &mut stderr,
                &mut output.stderr,
                DIAGNOSTIC_LIMIT,
                "diagnostic",
            )?;
            if checked.elapsed() >= SIZE_CHECK {
                checked = Instant::now();
                if tree_size(self.root())? > self.storage_limit {
                    return Err(invalid(
                        "The converter exceeded its result limit. Nothing was published.",
                    ));
                }
            }
            if stdout.is_none()
                && stderr.is_none()
                && let Some(code) = child.try_wait()?
            {
                output.success = code == 0;
                self.captured += output.stdout.len();
                return Ok(output);
            }
            if !progressed {
                std::thread::sleep(POLL);
            }
        }
    }

    /// The files the tools wrote to the output folder, with `/` separators.
    pub fn results(&self) -> io::Result<BTreeMap<String, Vec<u8>>> {
        let mut files = BTreeMap::new();
        let mut total = self.captured;
        collect(&self.output, &self.output, &mut files, &mut total)?;
        Ok(files)
    }
}

/// Read what is available, failing once a stream exceeds its limit.
fn drain(
    pipe: &mut Option<PolledReader>,
    buffer: &mut Vec<u8>,
    limit: usize,
    stream: &str,
) -> io::Result<bool> {
    let Some(reader) = pipe else {
        return Ok(false);
    };
    let mut chunk = [0; 32 * 1024];
    match reader.read(&mut chunk) {
        Ok(0) => {
            *pipe = None;
            Ok(true)
        }
        Ok(count) if count > limit.saturating_sub(buffer.len()) => Err(invalid(&format!(
            "The converter exceeded its {stream} limit. Nothing was published."
        ))),
        Ok(count) => {
            buffer.extend_from_slice(&chunk[..count]);
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(false),
        Err(error) => Err(error),
    }
}

fn tree_size(path: &Path) -> io::Result<u64> {
    let mut total = 0;
    let Ok(entries) = fs::read_dir(path) else {
        return Ok(0);
    };
    for entry in entries {
        let entry = entry?;
        let metadata = entry.metadata()?;
        total += if metadata.is_dir() {
            tree_size(&entry.path())?
        } else {
            metadata.len()
        };
    }
    Ok(total)
}

fn collect(
    root: &Path,
    folder: &Path,
    files: &mut BTreeMap<String, Vec<u8>>,
    total: &mut usize,
) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let status = crate::platform::lstat_path(&path)?;
        if status.is_dir() {
            collect(root, &path, files, total)?;
            continue;
        }
        if !status.is_file()
            || status.attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
        {
            return Err(invalid(
                "The converter returned a link or special file. Nothing was published.",
            ));
        }
        let relative = path
            .strip_prefix(root)
            .map_err(|_| invalid("The converter returned an unsafe path."))?;
        let text = relative
            .to_str()
            .ok_or_else(|| invalid("The converter returned a path that is not UTF-8."))?
            .replace('\\', "/");
        let relative = normalize_result_path(Path::new(&text))?;
        let mut body = Vec::new();
        fs::File::open(&path)?
            .take((RESULT_LIMIT + 1) as u64)
            .read_to_end(&mut body)?;
        *total = total.saturating_add(body.len());
        if files.len() + 1 > RESULT_ENTRIES || *total > RESULT_LIMIT {
            return Err(invalid(
                "The converter exceeded the result entry or size limit. Nothing was published.",
            ));
        }
        files.insert(relative, body);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd() -> PathBuf {
        crate::platform::windows::secret::system_directory().join("cmd.exe")
    }

    fn args(list: &[&'static str]) -> Vec<&'static OsStr> {
        list.iter().map(|arg| OsStr::new(*arg)).collect()
    }

    #[test]
    fn steps_collect_results_and_cannot_read_the_profile() {
        let control = ImportControl::new();
        let mut job = Job::start("Test import", "source.txt", b"source", &control).unwrap();
        let wrote = job
            .run(
                &cmd(),
                &args(&["/d", "/c", "echo converted>note.txt"]),
                None,
            )
            .unwrap();
        assert!(wrote.success, "{}", String::from_utf8_lossy(&wrote.stderr));
        let input = job.input.parent().unwrap().to_path_buf();
        let read = job
            .run(
                &cmd(),
                &args(&["/d", "/c", "type", "source.txt"]),
                Some(&input),
            )
            .unwrap();
        assert!(read.success);
        assert_eq!(read.stdout, b"source");
        let changed = job
            .run(
                &cmd(),
                &args(&["/d", "/c", "echo changed>source.txt"]),
                Some(&input),
            )
            .unwrap();
        assert!(!changed.success, "the input copy must stay read-only");
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let profile = job
            .run(
                &cmd(),
                &[
                    OsStr::new("/d"),
                    OsStr::new("/c"),
                    OsStr::new("type"),
                    manifest.as_os_str(),
                ],
                None,
            )
            .unwrap();
        assert!(!profile.success, "the converter read the user's files");
        let results = job.results().unwrap();
        assert_eq!(results.keys().collect::<Vec<_>>(), ["note.txt"]);
        assert_eq!(results["note.txt"], b"converted\r\n");
    }

    #[test]
    fn oversized_diagnostics_fail_the_step() {
        let control = ImportControl::new();
        let bytes = vec![b'x'; DIAGNOSTIC_LIMIT + 1024];
        let mut job = Job::start("Test import", "source.txt", &bytes, &control).unwrap();
        let input = job.input.parent().unwrap().to_path_buf();
        let error = job
            .run(
                &cmd(),
                &args(&["/d", "/c", "type", "source.txt", "1>&2"]),
                Some(&input),
            )
            .err()
            .expect("oversized diagnostics must fail");
        assert!(error.to_string().contains("diagnostic limit"), "{error}");
    }

    #[test]
    fn steps_stop_on_timeout_and_cancellation() {
        let busy = args(&["/d", "/c", "for /l %i in () do @rem"]);
        let control = ImportControl::new();
        let mut job = Job::start_within(
            "Test import",
            "source.txt",
            b"",
            &control,
            Duration::from_secs(1),
        )
        .unwrap();
        let started = Instant::now();
        let error = job
            .run(&cmd(), &busy, None)
            .err()
            .expect("a loop must time out");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        assert!(started.elapsed() < Duration::from_secs(10));
        drop(job);

        let control = ImportControl::new();
        let cancel = control.clone();
        let mut job = Job::start("Test import", "source.txt", b"", &control).unwrap();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            cancel.cancel()
        });
        let started = Instant::now();
        let error = job
            .run(&cmd(), &busy, None)
            .err()
            .expect("a loop must be cancelled");
        canceller.join().unwrap().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{error}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
