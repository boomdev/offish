use super::{Event, STDOUT_LINE_LIMIT, io, mpsc};
use serde::Deserialize;
use serde_json::Value;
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
    tool_call: Value,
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
        let (kind, details) = if let Some(kind) = call.tool_call["tool"]["case"].as_str() {
            (kind, &call.tool_call["tool"]["value"])
        } else {
            let object = call
                .tool_call
                .as_object()
                .filter(|fields| fields.len() == 1)
                .ok_or_else(invalid)?;
            let (kind, details) = object.iter().next().ok_or_else(invalid)?;
            (kind.as_str(), details)
        };
        let label = match kind {
            "readToolCall" => "Read",
            "grepToolCall" | "globToolCall" => "Search",
            "lsToolCall" => "Folder listing",
            "editToolCall" | "writeToolCall" | "applyPatchToolCall" => "Private file edit",
            "updateTodosToolCall" => "Plan",
            _ => {
                return Err(io::Error::other(
                    "Cursor requested a tool outside the native workspace file policy.",
                ));
            }
        };
        if self.seen.len() < 4096 && self.seen.insert((call.call_id, completed)) {
            let path = details["args"]["path"]
                .as_str()
                .map(|path| path.strip_prefix("/workspace/").unwrap_or(path))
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
            "tool_call":{"readToolCall":{
                "args":{"path":"/workspace/root-0/contract.md"},
                "result":{"content":"x".repeat(STDOUT_LINE_LIMIT)}
            }}
        });
        let result = json!({"type":"result","result":"final","is_error":false});
        let stream = format!("{event}\n{event}\n{result}\n");
        let out = super::super::read_stdout_with_activity(stream.as_bytes(), true, Some(tx))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(out.reply.result.as_deref(), Some("final"));
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::Activity(s) if s == "Native workspace · Read finished · root-0/contract.md"
        ));
        assert!(rx.try_recv().is_err());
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
