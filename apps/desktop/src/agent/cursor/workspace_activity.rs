use super::{Event, STDOUT_LINE_LIMIT, io, mpsc};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

const TOOL_LINE_LIMIT: usize = 8 * STDOUT_LINE_LIMIT;

#[derive(Deserialize)]
struct Header<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
}

// Cursor's protobuf JSON represents each tool by its named field in
// tool_call. Keep only the operation and relative path for activity.
#[derive(Deserialize)]
struct Call {
    call_id: String,
    subtype: String,
    tool_call: Map<String, Value>,
}

pub(super) struct Activity {
    sender: Option<mpsc::Sender<Event>>,
    seen: BTreeSet<(String, bool)>,
}

impl Activity {
    pub(super) fn new(sender: Option<mpsc::Sender<Event>>) -> Self {
        Self {
            sender,
            seen: BTreeSet::new(),
        }
    }

    pub(super) fn line_limit(&self) -> usize {
        if self.sender.is_some() {
            TOOL_LINE_LIMIT
        } else {
            STDOUT_LINE_LIMIT
        }
    }

    pub(super) fn observe(&mut self, line: &str) -> io::Result<bool> {
        let Some(sender) = &self.sender else {
            return Ok(false);
        };
        let invalid = || io::Error::other("Cursor returned an invalid workspace tool event.");
        if !serde_json::from_str::<Header<'_>>(line).is_ok_and(|header| header.kind == "tool_call")
        {
            if line.len() > STDOUT_LINE_LIMIT {
                return Err(io::Error::other(
                    "Cursor returned a workspace response over 1 MiB.",
                ));
            }
            return Ok(false);
        }
        let call: Call = serde_json::from_str(line).map_err(|_| invalid())?;
        let completed = match call.subtype.as_str() {
            "started" => false,
            "completed" => true,
            _ => return Err(invalid()),
        };
        if call.call_id.is_empty() || call.call_id.len() > 256 {
            return Err(invalid());
        }
        // The protobuf JSON places call metadata alongside the tool oneof.
        // Exclude only the declared metadata so ambiguous operations still fail.
        let mut operations = call.tool_call.iter().filter(|(name, _)| {
            !matches!(
                name.as_str(),
                "hookAdditionalContexts" | "toolCallId" | "startedAtMs" | "completedAtMs"
            )
        });
        let (name, payload) = operations.next().ok_or_else(invalid)?;
        if operations.next().is_some() {
            return Err(invalid());
        }
        let (kind, details) = if name == "tool" {
            (
                payload["case"].as_str().ok_or_else(invalid)?,
                &payload["value"],
            )
        } else {
            (name.as_str(), payload)
        };
        let label = match kind {
            "readToolCall" => "Read",
            "grepToolCall" | "globToolCall" => "Search",
            "lsToolCall" => "Folder listing",
            "editToolCall" | "writeToolCall" | "applyPatchToolCall" => "Private file edit",
            "updateTodosToolCall" => "Plan",
            _ => {
                // Only report known categories. Tool names and arguments can
                // contain private data and the error is saved in chat history.
                let category = match kind {
                    "shellToolCall" | "writeShellStdinToolCall" => "a shell command",
                    "webSearchToolCall" | "webFetchToolCall" | "fetchToolCall" => "web access",
                    "mcpToolCall"
                    | "listMcpResourcesToolCall"
                    | "readMcpResourceToolCall"
                    | "getMcpToolsToolCall"
                    | "mcpAuthToolCall" => "an MCP tool",
                    "semSearchToolCall" => "semantic search",
                    "taskToolCall" => "a subagent",
                    "deleteToolCall" => "file deletion",
                    "askQuestionToolCall" => "an interactive question",
                    "switchModeToolCall" => "a mode switch",
                    _ => "an unrecognized tool",
                };
                return Err(io::Error::other(format!(
                    "Cursor requested {category} outside the native workspace file policy."
                )));
            }
        };
        if self.seen.len() < 4096 && self.seen.insert((call.call_id, completed)) {
            let path = details["args"]["path"]
                .as_str()
                .map(|path| {
                    let normalized = path.replace('\\', "/");
                    normalized
                        .rsplit_once("/workspace/")
                        .map(|(_, rest)| rest.to_owned())
                        .or_else(|| {
                            normalized
                                .find("root-")
                                .map(|index| normalized[index..].to_owned())
                        })
                        .unwrap_or(normalized)
                })
                .filter(|path| {
                    path.starts_with("root-")
                        && !path.chars().any(char::is_control)
                        && !path.split('/').any(|part| matches!(part, "." | ".."))
                })
                .map(|path| format!(" · {}", path.chars().take(120).collect::<String>()))
                .unwrap_or_default();
            let state = if completed { "finished" } else { "started" };
            let _ = sender.send(Event::Activity(format!(
                "Native workspace · {label} {state}{path}"
            )));
        }
        Ok(true)
    }
}

/// stream-json sends one completed text segment without a timestamp or a
/// model-call ID immediately before the final result. Earlier flushes have
/// one or both fields. The caller still requires a matching successful result.
pub(super) fn terminal_segment(line: &str) -> Option<String> {
    let frame: Value = serde_json::from_str(line).ok()?;
    if frame["type"] != "assistant"
        || frame.get("model_call_id").is_some()
        || frame.get("timestamp_ms").is_some()
        || frame["message"]["role"] != "assistant"
    {
        return None;
    }
    let parts = frame["message"]["content"].as_array()?;
    let [part] = parts.as_slice() else {
        return None;
    };
    (part["type"] == "text")
        .then(|| part["text"].as_str())
        .flatten()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn native_tools_emit_bounded_activity_without_treating_output_as_an_answer() {
        let (tx, rx) = mpsc::channel();
        let event = json!({
            "type":"tool_call","subtype":"completed","call_id":"read-1",
            "tool_call":{
                "readToolCall":{
                    "args":{"path":"/workspace/root-0/contract.md"},
                    "result":{"success":{"content":"x".repeat(STDOUT_LINE_LIMIT)}}
                },
                "hookAdditionalContexts":[],
                "toolCallId":"read-1",
                "startedAtMs":"1000",
                "completedAtMs":"2000"
            }
        });
        let result = json!({"type":"result","result":"final","is_error":false});
        let stream = format!("{event}\n{event}\n{result}\n");
        let out = super::super::read_stdout_with_activity(
            stream.as_bytes(),
            true,
            true,
            Some(tx),
            &Default::default(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(out.reply.result.as_deref(), Some("final"));
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::Activity(s) if s == "Native workspace · Read finished · root-0/contract.md"
        ));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn assistant_chunks_preview_only_summary_on_both_routes() {
        let frame = |text: &str| {
            json!({"type":"assistant", "message":{"role":"assistant",
            "content":[{"type":"text", "text":text}]}})
            .to_string()
        };
        let raw = r#"{"summary":"Hello world","replacement":"private"}"#;
        let stream = [
            frame(r#"{"summary":"Hel"#),
            frame(r#"lo world","replacement":"private"}"#),
            frame(raw),
            json!({"type":"result","result":raw}).to_string(),
        ]
        .join("\n");
        for native in [true, false] {
            let (tx, rx) = mpsc::channel();
            let out = super::super::read_stdout_with_activity(
                stream.as_bytes(),
                true,
                native,
                Some(tx),
                &Default::default(),
            )
            .unwrap();
            assert!(matches!(rx.try_recv(), Ok(Event::Preview(s)) if s == "Hel"));
            assert!(matches!(rx.try_recv(), Ok(Event::Preview(s)) if s == "lo world"));
            assert!(rx.try_recv().is_err());
            assert_eq!(out.reply.result.as_deref(), Some(raw));
        }
        let (tx, rx) = mpsc::channel();
        let stream = [frame(r#"{"summary":"ok abc"#), frame(r#"def"}"#)].join("\n");
        super::super::read_stdout_with_activity(
            stream.as_bytes(),
            true,
            false,
            Some(tx),
            &["token".into(), "abcdef".into()],
        )
        .unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::Preview(s)) if s == "ok "));
        assert!(rx.try_recv().is_err());
        let tool = json!({"type":"tool_call","subtype":"started"}).to_string();
        assert!(
            super::super::read_stdout_with_activity(
                tool.as_bytes(),
                true,
                false,
                Some(mpsc::channel().0),
                &Default::default()
            )
            .is_err()
        );
    }

    #[test]
    fn native_stream_refuses_ambiguous_and_disallowed_operations_with_metadata() {
        let (tx, _) = mpsc::channel();
        let mut activity = Activity::new(Some(tx));
        for (call, expected) in [
            (
                json!({"hookAdditionalContexts":[]}),
                "invalid workspace tool event",
            ),
            (
                json!({"hookAdditionalContexts":[],"readToolCall":{},"shellToolCall":{}}),
                "invalid workspace tool event",
            ),
            (
                json!({"tool":{"case":"readToolCall","value":{}},"shellToolCall":{}}),
                "invalid workspace tool event",
            ),
            (
                json!({"startedAtMs":"1000","shellToolCall":{}}),
                "outside the native workspace file policy",
            ),
        ] {
            let frame =
                json!({"type":"tool_call","subtype":"started","call_id":"1","tool_call":call});
            let error = activity.observe(&frame.to_string()).unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
        }
    }

    #[test]
    fn blocked_tool_errors_identify_categories_without_echoing_provider_data() {
        let (tx, _) = mpsc::channel();
        let mut activity = Activity::new(Some(tx));
        for (kind, category) in [
            ("shellToolCall", "a shell command"),
            ("semSearchToolCall", "semantic search"),
            ("webSearchToolCall", "web access"),
            ("mcpToolCall", "an MCP tool"),
            ("private-provider-name", "an unrecognized tool"),
        ] {
            let frame = json!({
                "type":"tool_call","subtype":"started","call_id":"private-id",
                "tool_call":{"tool":{"case":kind,"value":{"args":{"path":"private-path"}}}}
            });
            let error = activity
                .observe(&frame.to_string())
                .unwrap_err()
                .to_string();
            assert!(error.contains(category), "{error}");
            assert!(!error.contains("private"), "{error}");
        }
    }

    #[test]
    fn native_stream_refuses_shell_and_oversized_answers() {
        let (tx, _) = mpsc::channel();
        let mut activity = Activity::new(Some(tx));
        let shell = r#"{"type":"tool_call","subtype":"started","call_id":"1","tool_call":{"shellToolCall":{}}}"#;
        assert!(activity.observe(shell).is_err());
        let oversized = json!({"type":"result","result":"x".repeat(STDOUT_LINE_LIMIT)}).to_string();
        assert!(activity.observe(&oversized).is_err());
    }
}
