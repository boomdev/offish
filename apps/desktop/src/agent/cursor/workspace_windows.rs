//! Native Cursor file tools in a fresh Windows AppContainer workspace.
use super::*;
use crate::agent::workspace::{CopyCleanup, Quote, Snapshot, Task};

pub(super) struct Launch {
    pub(super) prompt: String,
    pub(super) events: mpsc::Sender<Event>,
    pub(super) tree: PathBuf,
    pub(super) package: PathBuf,
    scope: crate::agent::workspace::Scope,
    pub(super) model: Option<String>,
    pub(super) mode: Mode,
}

impl Launch {
    pub(super) fn verify_scope(&self) -> io::Result<()> {
        self.scope.check()
    }
}

pub(super) fn start(
    store: &auth::AccountStore,
    context: ProviderContext<'_>,
    approval: Option<Approval>,
) -> Box<dyn Iterator<Item = Event> + Send> {
    let store = store.clone();
    let task = Task::new(&context);
    let research = context.research;
    let settings = context.settings.clone();
    let token_slot = Arc::new(std::sync::Mutex::new(String::new()));
    let token_check = token_slot.clone();
    crate::agent::workspace::spawn_native(
        research,
        "Cursor native workspace stopped.",
        move |grant, events, worker_stop| {
            let approved = approval
                .ok_or_else(|| io::Error::other("Review the Cursor account before sending."))?;
            let binary = binary()?;
            let package = distribution(&binary)?;
            grant.verify_runtime_location(&package)?;
            verify_version(&binary, worker_stop)?;
            let mut material = store.material()?;
            let model = model_argument(&settings)?;
            if let Some(model) = &model {
                let catalog = available_models(&store, &binary, &material, worker_stop)?;
                if !catalog.models.iter().any(|entry| &entry.model == model) {
                    return Err(io::Error::other(
                        "This model is unavailable. Refresh the Cursor model list.",
                    ));
                }
                material = store.material()?;
            }
            *token_slot.lock().map_err(|_| credential_error())? = material.token.clone();
            let deadline = Instant::now() + crate::agent::WORKSPACE_TIMEOUT;
            let _writer = acquire_writer(approved.place(), worker_stop, deadline)?;
            approved.require_same(Approval::fresh(
                approved.place().clone(),
                material.binding(),
            )?)?;
            let _ = events.send(Event::Activity(
                "Native workspace · Preparing saved files…".into(),
            ));
            let root = TemporaryHome(crate::agent::workspace::private_dir(
                "offish-windows-cursor",
            )?);
            let cleanup = CopyCleanup::start(&root.0)?;
            let home = root.0.join("profile");
            prepare_home(&home)?;
            let tree = root.0.join("view");
            prepare_permissions(&home, &tree, task.mode)?;
            let snapshot = Snapshot::open(grant, &tree, worker_stop, deadline)?;
            let question = task.prompt(grant, &snapshot.manifest)?;
            let _ = events.send(Event::Activity(format!(
                "Native workspace · {} saved files available",
                snapshot.manifest.files.len()
            )));
            let mode = task.mode;
            let launch = Run::Workspace(Launch {
                prompt: workspace_request::prompt(mode, &tree, &question),
                events: events.clone(),
                tree,
                package,
                scope: snapshot.scope.clone(),
                model,
                mode,
            });
            approved.require_same(Approval::fresh(approved.place().clone(), store.binding()?)?)?;
            let output = run(
                &binary,
                &home,
                &material,
                &launch,
                worker_stop,
                deadline,
                Some(approved.place()),
                None,
            )?;
            let Run::Workspace(launch) = launch else {
                unreachable!()
            };
            let answer = parse_result(output, &material.token)?;
            check(worker_stop, deadline)?;
            launch.verify_scope()?;
            if let Some(title) = answer.chat_title.filter(|title| {
                !title.contains(&material.token)
                    && (material.refresh.is_empty() || !title.contains(&material.refresh))
            }) {
                let _ = events.send(Event::Title(title));
            }
            if let Some(usage) = answer.usage {
                let _ = events.send(Event::Usage(usage));
            }
            check(worker_stop, deadline)?;
            Ok(crate::agent::workspace::NativeOutput {
                snapshot,
                answer: crate::agent::workspace::reply_text(
                    mode,
                    Some(answer.requires_edit),
                    answer.summary,
                ),
                quotes: answer.citations,
                mode,
                cleanup: Some(cleanup),
                hold: Some(Box::new(root)),
                deadline,
            })
        },
        move |result| {
            let token = token_check.lock().map_err(|_| credential_error())?;
            if result
                .changes
                .iter()
                .any(|(path, text)| path.contains(&*token) || text.contains(&*token))
            {
                return Err(credential_error());
            }
            Ok(())
        },
    )
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    #[serde(default, deserialize_with = "super::super::optional_title")]
    chat_title: Option<String>,
    summary: String,
    requires_edit: bool,
    citations: Vec<Quote>,
    #[serde(skip)]
    usage: Option<super::super::TokenUsage>,
}

fn parse_result(output: RunOutput, token: &str) -> io::Result<Answer> {
    let reply = output.stdout.reply;
    if reply.context_failure
        || (output.code != 0 && super::super::context_limit_diagnostic(&output.stderr))
    {
        return Err(super::super::context_limit_error("Cursor"));
    }
    if output.code != 0 {
        return Err(io::Error::other(failure_text(
            &output.stderr,
            token,
            "Cursor stopped before it answered.",
        )));
    }
    let invalid = || io::Error::other("Cursor did not return one valid workspace answer.");
    if reply.conflicting_results {
        return Err(invalid());
    }
    let text = reply.result.as_deref().ok_or_else(invalid)?;
    if text.contains(token) {
        return Err(credential_error());
    }
    let mut answer: Answer = serde_json::from_str(strip_fence(text))
        .or_else(|error| {
            let Some(segment) = reply
                .terminal_segment
                .as_deref()
                .filter(|s| text.ends_with(s))
            else {
                return Err(error);
            };
            serde_json::from_str(strip_fence(segment))
        })
        .map_err(|_| invalid())?;
    if answer.summary.trim().is_empty() {
        return Err(invalid());
    }
    answer.usage = reply.usage;
    Ok(answer)
}

fn credential_error() -> io::Error {
    io::Error::other("Cursor included an account credential. Offish discarded the result.")
}

fn prepare_permissions(home: &Path, tree: &Path, mode: Mode) -> io::Result<()> {
    let view = tree.display().to_string().replace('\\', "/");
    let mut deny = vec![
        "Shell(*)".to_owned(),
        "WebFetch(*)".to_owned(),
        "WebSearch(*)".to_owned(),
        "Mcp(*:*)".to_owned(),
    ];
    let mut allow = vec![format!("Read({view}/**)")];
    if mode == Mode::Edit {
        allow.push(format!("Write({view}/root-*/**)"));
    } else {
        deny.push("Write(*)".to_owned());
    }
    let config = json!({
        "approvalMode": "allowlist",
        "autoAcceptWebSearch": false,
        "permissions": {"allow":allow, "deny":deny},
    })
    .to_string();
    for file in ["cli.json", "cli-config.json"] {
        replace_private(&home.join(".cursor").join(file), config.as_bytes())?;
    }
    Ok(())
}

pub(super) fn distribution(binary: &Path) -> io::Result<PathBuf> {
    let binary = binary.canonicalize()?;
    if let Some(directory) = binary.parent()
        && directory.join("node.exe").is_file()
        && directory.join("index.js").is_file()
    {
        return directory.canonicalize();
    }
    if binary
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("cursor-agent.cmd"))
        && let Some(directory) = binary.parent()
        && let Some((node, _)) = windows::node_entry_paths(directory)
    {
        return node
            .parent()
            .ok_or_else(|| {
                io::Error::other(
                    "Cursor native workspace requires the installed Cursor CLI Node distribution.",
                )
            })?
            .canonicalize();
    }
    Err(io::Error::other(
        "Cursor native workspace requires the installed Cursor CLI Node distribution.",
    ))
}

pub(super) fn arguments(launch: &Launch) -> Vec<OsString> {
    workspace_request::arguments(&launch.tree, launch.mode, launch.model.as_deref())
}
