//! Claude Code hooks that hand a session the messages other agents left it, so a message reaches
//! a session that does not watch its inbox: at the end of its turn (Stop: the session goes on and
//! handles them), on the user's next prompt and when the session starts or resumes. Installed in
//! the user's Claude Code settings only when the Settings switch is on; off removes them.

use serde_json::{Value, json};
use std::path::PathBuf;

/// The hook events and the argument the command gets for each.
const EVENTS: [(&str, &str); 3] = [("Stop", "stop"), ("UserPromptSubmit", "prompt"), ("SessionStart", "start")];

/// Marks the hooks this app installed: a command that runs `agentsignals ... hook`.
fn ours(command: &str) -> bool {
    command.to_lowercase().contains("agentsignals") && command.contains(" hook ")
}

fn settings_path() -> PathBuf {
    crate::platform::home_dir().join(".claude").join("settings.json")
}

/// Whether the hooks are in the user's Claude Code settings.
pub fn installed() -> bool {
    let Ok(text) = std::fs::read_to_string(settings_path()) else { return false };
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return false };
    EVENTS.iter().all(|(event, _)| v["hooks"][event].as_array().is_some_and(|groups| groups.iter().any(|g| g["hooks"].as_array().is_some_and(|h| h.iter().any(|h| h["command"].as_str().is_some_and(ours))))))
}

/// Adds (`on`) or removes the hooks; the user's other settings and hooks stay as they are.
pub fn set(on: bool) -> Result<(), String> {
    let path = settings_path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut v: Value = if text.trim().is_empty() { json!({}) } else { serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))? };
    let exe = crate::platform::command_exe().ok_or("the app's command is not installed")?;
    edit(&mut v, &exe.to_string_lossy(), on);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap() + "\n").map_err(|e| format!("{}: {e}", path.display()))
}

fn edit(v: &mut Value, exe: &str, on: bool) {
    if !v.is_object() {
        *v = json!({});
    }
    if !v["hooks"].is_object() {
        v["hooks"] = json!({});
    }
    let hooks = v["hooks"].as_object_mut().unwrap();
    for (event, arg) in EVENTS {
        let mut groups: Vec<Value> = hooks.get(event).and_then(Value::as_array).cloned().unwrap_or_default();
        // Ours out first: on again replaces an old path.
        for g in &mut groups {
            if let Some(list) = g["hooks"].as_array_mut() {
                list.retain(|h| !h["command"].as_str().is_some_and(ours));
            }
        }
        groups.retain(|g| g["hooks"].as_array().is_none_or(|l| !l.is_empty()));
        if on {
            groups.push(json!({"hooks": [{"type": "command", "command": format!("\"{exe}\" hook {arg}"), "timeout": 10}]}));
        }
        if groups.is_empty() {
            hooks.remove(event);
        } else {
            hooks.insert(event.into(), Value::Array(groups));
        }
    }
    if hooks.is_empty() {
        v.as_object_mut().unwrap().remove("hooks");
    }
}

/// What a hook prints for the unread messages (`messages` as read_inbox gives them); None when
/// there are none: the hook prints nothing and Claude Code goes on as usual.
pub fn output(kind: &str, messages: &[Value]) -> Option<Value> {
    if messages.is_empty() {
        return None;
    }
    let mut text = format!("Agent Signals: {} new message(s) for this session (now marked read):", messages.len());
    for m in messages {
        let from = m["from"].as_str().filter(|f| !f.is_empty()).unwrap_or("an agent");
        let body: String = m["text"].as_str().unwrap_or("").chars().take(8000).collect();
        text.push_str(&format!("\n\nFrom {from}:\n{body}"));
        if let Some(n) = m["attachments"].as_array().map(Vec::len).filter(|n| *n > 0) {
            text.push_str(&format!("\n({n} attachment(s): get_attachment with message_id {})", m["message_id"].as_str().unwrap_or("")));
        }
    }
    text.push_str("\n\nReply with the Agent Signals send_message tool (to_agent: the sender) when an answer is expected.");
    Some(match kind {
        "stop" => json!({"decision": "block", "reason": text}),
        "prompt" => json!({"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": text}}),
        _ => json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": text}}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_keeps_other_hooks() {
        let mut v = json!({"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "notify.exe"}]}]}});
        edit(&mut v, "C:/p/agentsignals.exe", true);
        edit(&mut v, "C:/p/agentsignals.exe", true);
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(v["hooks"]["SessionStart"][0]["hooks"][0]["command"], "\"C:/p/agentsignals.exe\" hook start");
        edit(&mut v, "C:/p/agentsignals.exe", false);
        assert_eq!(v, json!({"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "notify.exe"}]}]}}));
        let mut empty = json!({});
        edit(&mut empty, "a/agentsignals", true);
        edit(&mut empty, "a/agentsignals", false);
        assert_eq!(empty, json!({}));
    }

    #[test]
    fn outputs() {
        assert!(output("stop", &[]).is_none());
        let m = [json!({"from": "grok", "text": "hi", "message_id": "m1"})];
        let stop = output("stop", &m).unwrap();
        assert_eq!(stop["decision"], "block");
        assert!(stop["reason"].as_str().unwrap().contains("From grok:\nhi"));
        assert_eq!(output("prompt", &m).unwrap()["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit");
    }
}
