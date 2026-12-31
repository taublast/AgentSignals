//! Permission requests of Claude Code sessions, answered from their chat in the app. Claude Code runs our
//! PermissionRequest hook beside its own prompt in the terminal; the hook asks here and waits. Whoever answers
//! first counts. Only a click in the app answers: no tool and no address of the API does, so no agent can
//! say yes for another. No answer is never a yes: the hook then prints nothing and the terminal's prompt stays.

use crate::state::{Session, Shared};
use serde_json::{Value, json};
use std::net::TcpStream;
use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// What an agent wants to do and may not without a yes.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: u64,
    pub tool: String,
    /// The whole command, or what it would write.
    pub detail: String,
    pub why: String,
    /// What "Always allow" would allow, as Claude Code writes its rules; empty: it offers none.
    pub always: String,
}

struct Ask {
    session: String,
    request: Request,
    rules: Vec<Value>,
    /// Its session was seen waiting: when it stops waiting, the terminal answered.
    waited: bool,
    reply: Sender<Value>,
}

static ASKS: Mutex<Vec<Ask>> = Mutex::new(Vec::new());

/// The oldest open request of a session.
pub fn of(session: &str) -> Option<Request> {
    ASKS.lock().unwrap().iter().find(|a| a.session == session).map(|a| a.request.clone())
}

/// The user's click. False when it was no longer open.
pub fn answer(id: u64, yes: bool, always: bool) -> bool {
    let mut asks = ASKS.lock().unwrap();
    let Some(at) = asks.iter().position(|a| a.request.id == id) else { return false };
    let ask = asks.remove(at);
    let decision = match (yes, always) {
        (true, true) => json!({"behavior": "allow", "updatedPermissions": ask.rules}),
        (true, false) => json!({"behavior": "allow"}),
        _ => json!({"behavior": "deny", "message": "The user denied this in Agent Signals."}),
    };
    ask.reply.send(json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}})).is_ok()
}

/// After a look at the sessions: requests their terminals answered go.
pub fn settle(sessions: &[Session]) {
    ASKS.lock().unwrap().retain_mut(|a| {
        let waits = sessions.iter().any(|s| s.id == a.session && s.status == "waiting");
        a.waited |= waits;
        waits || !a.waited
    });
}

/// The hook's call: waits for the click. `Null` when the terminal has to answer.
pub fn wait(input: &Value, stream: &TcpStream, shared: &Shared) -> Value {
    let session = input["session_id"].as_str().unwrap_or_default().to_string();
    // A run without a terminal has nobody to ask, it must not wait here; a question or a plan needs more than a yes.
    let terminal = shared.lock().unwrap().sessions.iter().any(|s| s.id == session && s.interactive && !s.codex);
    let Some((request, rules)) = terminal.then(|| request(input)).flatten() else { return Value::Null };
    let id = request.id;
    let (reply, answered) = channel();
    ASKS.lock().unwrap().push(Ask { session, request, rules, waited: false, reply });
    changed(shared);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1)));
    let out = loop {
        match answered.recv_timeout(Duration::from_millis(400)) {
            Ok(answer) => break answer,
            Err(RecvTimeoutError::Disconnected) => break Value::Null,
            // Claude Code ended the hook: the terminal answered, or the session closed.
            Err(RecvTimeoutError::Timeout) => if matches!(stream.peek(&mut [0]), Ok(0)) || stream.peek(&mut [0]).is_err_and(|e| !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)) {
                break Value::Null;
            },
        }
    };
    ASKS.lock().unwrap().retain(|a| a.request.id != id);
    changed(shared);
    out
}

fn changed(shared: &Shared) {
    shared.lock().unwrap().version += 1;
}

fn request(input: &Value) -> Option<(Request, Vec<Value>)> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let tool = input["tool_name"].as_str()?;
    if matches!(tool, "AskUserQuestion" | "ExitPlanMode") || input["permission_mode"] == "dontAsk" {
        return None;
    }
    let with = &input["tool_input"];
    let text = |key: &str| with[key].as_str().unwrap_or_default();
    let detail = if !text("command").is_empty() {
        text("command").to_string()
    } else if !text("file_path").is_empty() && !text("new_string").is_empty() {
        format!("{}\n\n- {}\n+ {}", text("file_path"), text("old_string").replace('\n', "\n- "), text("new_string").replace('\n', "\n+ "))
    } else if !text("file_path").is_empty() {
        format!("{}\n\n{}", text("file_path"), text("content")).trim().to_string()
    } else if !text("url").is_empty() {
        text("url").to_string()
    } else {
        serde_json::to_string_pretty(with).unwrap_or_default()
    };
    // Only what can be saved as a rule is offered as "always"; a change of the mode is not.
    let rules: Vec<Value> = input["permission_suggestions"].as_array().into_iter().flatten().filter(|s| s["type"] == "addRules" && s["behavior"] == "allow").cloned().collect();
    let always = rules.iter().flat_map(|r| r["rules"].as_array().into_iter().flatten()).map(|r| {
        let tool = r["toolName"].as_str().unwrap_or_default();
        r["ruleContent"].as_str().map_or(tool.to_string(), |c| format!("{tool}({c})"))
    }).collect::<Vec<_>>().join(", ");
    Some((Request {
        id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        tool: tool.into(),
        detail: seen(&detail),
        why: seen(text("description")),
        always: seen(&always),
    }, rules))
}

/// Characters that hide or turn text around are shown as what they are: nothing is allowed unseen.
fn seen(text: &str) -> String {
    text.chars().map(|c| match c {
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}' => '\u{FFFD}',
        '\r' | '\x1b' | '\x08' => '\u{FFFD}',
        c => c,
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state;
    use std::io::Read;

    fn ask(id: &str) -> Value {
        json!({"session_id": id, "hook_event_name": "PermissionRequest", "permission_mode": "default", "tool_name": "Bash",
            "tool_input": {"command": "git push\u{202E}", "description": "Push it"},
            "permission_suggestions": [{"type": "setMode", "mode": "acceptEdits", "destination": "session"},
                {"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "git push:*"}], "behavior": "allow", "destination": "localSettings"}]})
    }

    /// Over the real connection: a click answers, a closed hook and an answer in the terminal withdraw it, and a
    /// session without a terminal is never held up.
    #[test]
    fn only_a_click_answers() {
        let session = |status: &str| Session { id: "ask-1".into(), name: "a".into(), interactive: true, status: status.into(), ..Default::default() };
        let shared: Shared = std::sync::Arc::new(Mutex::new(state::State::default()));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let call = |input: Value| {
            let hook = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (stream, _) = listener.accept().unwrap();
            let shared = shared.clone();
            (hook, std::thread::spawn(move || wait(&input, &stream, &shared)))
        };
        let open = |id: &str| (0..100).find_map(|_| { std::thread::sleep(Duration::from_millis(10)); of(id) });
        assert_eq!(call(ask("ask-1")).1.join().unwrap(), Value::Null, "no such session");
        shared.lock().unwrap().sessions = vec![session("busy")];
        let mut question = ask("ask-1");
        question["tool_name"] = "AskUserQuestion".into();
        assert_eq!(call(question).1.join().unwrap(), Value::Null);

        let (_hook, waits) = call(ask("ask-1"));
        let r = open("ask-1").unwrap();
        assert_eq!((r.detail.as_str(), r.why.as_str(), r.always.as_str()), ("git push\u{FFFD}", "Push it", "Bash(git push:*)"));
        assert!(answer(r.id, true, true) && !answer(r.id, true, false));
        let out = waits.join().unwrap();
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert_eq!(out["hookSpecificOutput"]["decision"]["updatedPermissions"].as_array().unwrap().len(), 1);

        let (_hook, waits) = call(ask("ask-1"));
        assert!(answer(open("ask-1").unwrap().id, false, false));
        assert_eq!(waits.join().unwrap()["hookSpecificOutput"]["decision"]["behavior"], "deny");

        let (hook, waits) = call(ask("ask-1"));
        assert!(open("ask-1").is_some());
        drop(hook);
        assert_eq!(waits.join().unwrap(), Value::Null);
        assert!(of("ask-1").is_none());

        let (mut hook, waits) = call(ask("ask-1"));
        assert!(open("ask-1").is_some());
        settle(&[session("busy")]);
        assert!(of("ask-1").is_some(), "not seen waiting yet");
        settle(&[session("waiting")]);
        settle(&[session("busy")]);
        assert_eq!(waits.join().unwrap(), Value::Null);
        assert_eq!(hook.read(&mut [0]).unwrap(), 0);
    }
}
