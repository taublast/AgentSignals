//! What agents can see and exchange, independent of how they reach it: the session list (live
//! and closed), each session's conversation, search, and the mailbox agents leave messages in.
//! The MCP server (`mcp.rs`) speaks it today; any other transport (a remote relay, a web app)
//! calls the same functions and gets the same JSON.

use crate::state::Shared;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A conversation read in one call: at most this many messages.
pub const MAX_LIMIT: usize = 200;
/// Largest attachment accepted or returned inline (bytes before base64).
pub const MAX_ATTACHMENT: usize = 8 << 20;
/// How much of a transcript's end is read for its newest messages, at most.
const TAIL_BYTES: u64 = 16 << 20;

/// Why a call failed: a code clients can branch on and a sentence for people.
#[derive(Debug)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
}

pub(crate) fn err(code: &'static str, message: impl Into<String>) -> Error {
    Error { code, message: message.into() }
}

pub type Result<T> = std::result::Result<T, Error>;

/// One session as agents see it.
#[derive(Clone, Debug, Serialize)]
pub struct SessionInfo {
    /// Stable id: Claude Code's session id or Codex's thread id.
    pub session_id: String,
    pub name: String,
    /// `claude` or `codex`.
    pub agent: &'static str,
    /// `busy`, `idle`, `waiting`, `question` or `closed`.
    pub status: String,
    /// What a waiting session waits for, or the question it asked.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub waiting_for: String,
    pub cwd: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Epoch ms the status started (closed: when it closed, 0 when unknown).
    pub since_ms: u64,
    /// Where it runs: `terminal`, `codex-app`, `vscode`, `background` (a job without a window) or `closed`.
    pub place: &'static str,
    /// Its process, while it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// Its Remote Control session (claude.ai/code), when Remote Control is on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub remote: String,
    /// The file its conversation is kept in on this computer.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transcript: String,
    /// Messages other agents left for it that it has not read.
    pub unread: usize,
    /// Background tasks it still runs (shells, monitors, agents): an idle session with some is
    /// still working on them. Claude Code only.
    pub background_tasks: usize,
    /// Its agent is connected to Agent Signals (an `agentsignals mcp` bridge it started runs).
    pub connected: bool,
}

#[derive(Default)]
struct Bridge {
    parents: Vec<u32>,
    // Codex shares an app-server between threads. Associate only threads that actually called.
    threads: std::collections::HashSet<String>,
}

/// Bridges (`agentsignals mcp`, `watch-inbox`) that called, with the processes above them.
static BRIDGES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, Bridge>>> = std::sync::LazyLock::new(Default::default);

/// A bridge called: remember which processes started it (its agent's), once.
pub fn bridge_seen(pid: u32) {
    if BRIDGES.lock().unwrap().contains_key(&pid) {
        return;
    }
    let mut chain = Vec::new();
    let mut p = pid;
    while chain.len() < 12 {
        match crate::platform::parent_pid(p) {
            Some(up) if !chain.contains(&up) => {
                chain.push(up);
                p = up;
            }
            _ => break,
        }
    }
    BRIDGES.lock().unwrap().entry(pid).or_default().parents = chain;
}

/// Advisory connection status only. Caller metadata never authorizes a mailbox operation.
pub fn bridge_thread(pid: u32, id: &str) {
    if id.len() == 36 && let Some(bridge) = BRIDGES.lock().unwrap().get_mut(&pid) {
        bridge.threads.insert(id.to_owned());
    }
}

fn connected_sessions() -> Bridge {
    // Bridges started before this app (it restarted) are found once by looking for them.
    static FOUND: std::sync::Once = std::sync::Once::new();
    FOUND.call_once(|| crate::platform::other_copies().into_iter().for_each(bridge_seen));
    let mut bridges = BRIDGES.lock().unwrap();
    bridges.retain(|pid, _| crate::platform::pid_alive(*pid));
    Bridge {
        parents: bridges.values().flat_map(|b| b.parents.iter().copied()).collect(),
        threads: bridges.values().flat_map(|b| b.threads.iter().cloned()).collect(),
    }
}

/// Every session: the live ones in the order the window shows them, then the closed ones the app
/// remembers.
pub fn sessions(shared: &Shared) -> Vec<SessionInfo> {
    let connected = connected_sessions();
    let st = shared.lock().unwrap();
    let mut list: Vec<SessionInfo> = st
        .sessions
        .iter()
        .map(|s| SessionInfo {
            session_id: s.transcript_id().to_string(),
            name: s.name.clone(),
            agent: if s.codex { "codex" } else { "claude" },
            status: s.status.clone(),
            waiting_for: s.waiting_for.clone(),
            cwd: s.cwd.clone(),
            title: s.title.clone(),
            note: st.note(&s.name).to_string(),
            since_ms: s.since_ms,
            place: if s.vscode {
                "vscode"
            } else if s.claude_app {
                "claude-app"
            } else if s.desktop() {
                "codex-app"
            } else if s.background {
                "background"
            } else {
                "terminal"
            },
            connected: if s.codex { connected.threads.contains(&s.id) } else { connected.parents.contains(&s.pid) },
            background_tasks: st.tasks.get(s.transcript_id()).copied().unwrap_or(0),
            pid: Some(s.pid),
            remote: s.remote.clone(),
            transcript: String::new(),
            unread: 0,
        })
        .collect();
    for saved in st.reopen.iter().chain(&st.inactive) {
        if list.iter().any(|s| s.session_id == saved.id) {
            continue;
        }
        let name = if saved.name.is_empty() { saved.label.clone() } else { saved.name.clone() };
        list.push(SessionInfo {
            connected: false,
            background_tasks: 0,
            session_id: saved.id.clone(),
            note: st.note(&name).to_string(),
            name,
            agent: if saved.codex { "codex" } else { "claude" },
            status: "closed".into(),
            waiting_for: String::new(),
            cwd: saved.cwd.clone(),
            title: String::new(),
            since_ms: saved.closed_at,
            place: "closed",
            pid: None,
            remote: String::new(),
            transcript: String::new(),
            unread: 0,
        });
    }
    drop(st);
    for s in &mut list {
        s.transcript = transcript_of(s).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        s.unread = mailbox::unread(&s.session_id);
    }
    list
}

/// One session by id (or by name when no id matches and the name is unique).
pub fn session(shared: &Shared, id: &str) -> Result<SessionInfo> {
    let all = sessions(shared);
    if let Some(s) = all.iter().find(|s| s.session_id == id) {
        return Ok(s.clone());
    }
    let named: Vec<&SessionInfo> = all.iter().filter(|s| s.name.eq_ignore_ascii_case(id)).collect();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(err("unknown_session", format!("no session {id}; list_sessions gives the ids"))),
        _ => Err(err(
            "ambiguous_session",
            format!("{} sessions are named {id}; use one of these session_ids: {}", named.len(), named.iter().map(|s| format!("{} ({}, {})", s.session_id, s.status, s.cwd)).collect::<Vec<_>>().join("; ")),
        )),
    }
}

fn transcript_of(s: &SessionInfo) -> Option<PathBuf> {
    if s.agent == "codex" { crate::codex::rollout(&s.session_id) } else { crate::restore::transcript(&s.session_id) }
}

/// One message of a conversation.
#[derive(Clone, Debug, Serialize)]
pub struct Message {
    /// Its place in the transcript (a byte offset): pass it as `since` to read what came after.
    pub id: u64,
    /// `user` or `assistant`.
    pub role: &'static str,
    pub at_ms: u64,
    pub text: String,
    /// A step the agent narrated while working, not the reply that ended its turn (Codex only).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub commentary: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Image {
    pub mime: String,
    /// Base64, as the transcript keeps it.
    pub data: String,
}

/// A page of a conversation.
#[derive(Debug, Serialize)]
pub struct Page {
    pub messages: Vec<Message>,
    /// Pass as `since` to get only what is new.
    pub next_cursor: u64,
}

/// The conversation's messages after `since` (oldest first), or its newest `limit` without it.
pub fn messages(shared: &Shared, id: &str, since: Option<u64>, limit: usize, images: bool) -> Result<Page> {
    let s = session(shared, id)?;
    let path = transcript_of(&s).ok_or_else(|| err("no_transcript", format!("no conversation file found for {}", s.name)))?;
    read_page(&path, s.agent == "codex", since, limit.clamp(1, MAX_LIMIT), images)
}

fn read_page(path: &std::path::Path, codex: bool, since: Option<u64>, limit: usize, images: bool) -> Result<Page> {
    let mut file = std::fs::File::open(path).map_err(|e| err("io", e.to_string()))?;
    let len = file.metadata().map_err(|e| err("io", e.to_string()))?.len();
    // From the cursor on, or the end of the file for the newest messages.
    let start = match since {
        Some(c) => c.min(len),
        None => len.saturating_sub(TAIL_BYTES),
    };
    file.seek(SeekFrom::Start(start)).map_err(|e| err("io", e.to_string()))?;
    let mut reader = BufReader::new(file);
    let mut offset = start;
    // A read that starts mid-file skips its first, partial line.
    if since.is_none() && start > 0 {
        let mut skip = Vec::new();
        offset += reader.read_until(b'\n', &mut skip).unwrap_or(0) as u64;
    }
    let mut list = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader.read_until(b'\n', &mut line).map_err(|e| err("io", e.to_string()))?;
        // A line still being written ends the page: it is read next time.
        if n == 0 || line.last() != Some(&b'\n') {
            break;
        }
        let at = offset;
        offset += n as u64;
        let text = String::from_utf8_lossy(&line);
        let parsed = if codex { codex_message(&text) } else { claude_message(&text, images) };
        if let Some(mut m) = parsed {
            m.id = at;
            list.push(m);
            if since.is_some() && list.len() >= limit {
                break;
            }
        }
    }
    if since.is_none() && list.len() > limit {
        list.drain(..list.len() - limit);
    }
    Ok(Page { messages: list, next_cursor: offset })
}

/// A Claude Code transcript line as a message: a prompt the user typed or text Claude wrote.
fn claude_message(line: &str, images: bool) -> Option<Message> {
    let user = line.contains(r#""type":"user""#);
    if !user && !line.contains(r#""type":"assistant""#) {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    if flag("isSidechain") || flag("isMeta") || flag("isCompactSummary") {
        return None;
    }
    let content = v.get("message")?.get("content")?;
    let mut text = String::new();
    let mut pics = Vec::new();
    match content {
        Value::String(s) => text.push_str(s),
        Value::Array(parts) => {
            for p in parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(p.get("text").and_then(Value::as_str).unwrap_or(""));
                    }
                    Some("image") if images => {
                        let src = p.get("source")?;
                        if let (Some(mime), Some(data)) = (src.get("media_type").and_then(Value::as_str), src.get("data").and_then(Value::as_str)) {
                            pics.push(Image { mime: mime.into(), data: data.into() });
                        }
                    }
                    // Tool calls and their results are the agent's work, not the conversation.
                    _ => {}
                }
            }
        }
        _ => return None,
    }
    let text = text.trim().to_string();
    // Slash commands, their output and messages relayed from other sessions start with a tag.
    if (text.is_empty() && pics.is_empty()) || (user && text.starts_with('<')) {
        return None;
    }
    Some(Message { id: 0, role: if user { "user" } else { "assistant" }, at_ms: at_ms(&v), text, commentary: false, images: pics })
}

/// A Codex rollout line as a message: a completed user or agent message item.
fn codex_message(line: &str) -> Option<Message> {
    if !line.contains(r#""item_completed""#) || !(line.contains(r#""type":"UserMessage""#) || line.contains(r#""type":"AgentMessage""#)) {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    let item = v.get("payload")?.get("item")?;
    let user = item.get("type")?.as_str()? == "UserMessage";
    let text: Vec<&str> = item.get("content")?.as_array()?.iter().filter_map(|c| c.get("text").and_then(Value::as_str)).collect();
    let text = text.join("\n").trim().to_string();
    if text.is_empty() {
        return None;
    }
    let commentary = item.get("phase").and_then(Value::as_str) == Some("commentary");
    Some(Message { id: 0, role: if user { "user" } else { "assistant" }, at_ms: at_ms(&v), text, commentary, images: Vec::new() })
}

fn at_ms(v: &Value) -> u64 {
    v.get("timestamp").and_then(Value::as_str).and_then(crate::answers::epoch_ms).unwrap_or(0)
}

/// One search hit.
#[derive(Debug, Serialize)]
pub struct Hit {
    pub session_id: String,
    pub name: String,
    pub message: Message,
}

/// Messages containing `query` (any case), newest sessions first; one session when `id` is given.
/// Reads whole transcripts, so it is for when an agent asks, never on a timer.
pub fn search(shared: &Shared, query: &str, id: Option<&str>, limit: usize) -> Result<Vec<Hit>> {
    let query = query.to_lowercase();
    if query.trim().is_empty() {
        return Err(err("bad_request", "query is empty"));
    }
    let targets = match id {
        Some(id) => vec![session(shared, id)?],
        None => sessions(shared),
    };
    let limit = limit.clamp(1, MAX_LIMIT);
    let mut hits = Vec::new();
    for s in targets {
        let Some(path) = transcript_of(&s) else { continue };
        let Ok(file) = std::fs::File::open(&path) else { continue };
        let mut offset = 0u64;
        let mut found = Vec::new();
        for line in BufReader::new(file).split(b'\n').map_while(|l| l.ok()) {
            let at = offset;
            offset += line.len() as u64 + 1;
            let text = String::from_utf8_lossy(&line);
            // Cheap test first: most lines never mention it.
            if !text.to_lowercase().contains(&query) {
                continue;
            }
            let m = if s.agent == "codex" { codex_message(&text) } else { claude_message(&text, false) };
            if let Some(mut m) = m.filter(|m| m.text.to_lowercase().contains(&query)) {
                m.id = at;
                found.push(m);
            }
        }
        // Newest first within a session.
        for m in found.into_iter().rev() {
            hits.push(Hit { session_id: s.session_id.clone(), name: s.name.clone(), message: m });
            if hits.len() >= limit {
                return Ok(hits);
            }
        }
    }
    Ok(hits)
}

/// Waits until the session writes a reply after `after` (a cursor), or its status changes to one
/// that needs the user or ends its turn, or `timeout` passes.
pub fn wait_for_reply(shared: &Shared, id: &str, after: Option<u64>, timeout: Duration) -> Result<Value> {
    let s = session(shared, id)?;
    let path = transcript_of(&s).ok_or_else(|| err("no_transcript", format!("no conversation file found for {}", s.name)))?;
    let codex = s.agent == "codex";
    let after = match after {
        Some(a) => a,
        None => std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
    };
    let start_status = s.status.clone();
    let end = Instant::now() + timeout;
    loop {
        let page = read_page(&path, codex, Some(after), MAX_LIMIT, false)?;
        let replies: Vec<Message> = page.messages.into_iter().filter(|m| m.role == "assistant" && !m.commentary).collect();
        let now = session(shared, id)?;
        let turn_over = now.status != start_status && matches!(now.status.as_str(), "idle" | "waiting" | "question" | "closed");
        if !replies.is_empty() && (turn_over || now.status != "busy") {
            return Ok(json!({"reason": "reply", "status": now.status, "messages": replies, "next_cursor": page.next_cursor}));
        }
        if turn_over {
            return Ok(json!({"reason": "status", "status": now.status, "waiting_for": now.waiting_for, "messages": replies, "next_cursor": page.next_cursor}));
        }
        if Instant::now() >= end {
            return Ok(json!({"reason": "timeout", "status": now.status, "messages": replies, "next_cursor": page.next_cursor}));
        }
        // ponytail: half-second re-read of the transcript's new bytes while a client waits; a file watch if many clients wait at once.
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// A message an agent sends.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Outgoing {
    /// A session, or empty when `to_agent` names an outside agent.
    #[serde(default)]
    pub session_id: String,
    /// An agent that is not a session here (Grok, a bot): its mailbox is read with
    /// `read_inbox` and the same name.
    #[serde(default)]
    pub to_agent: String,
    pub text: String,
    /// Who sends it: a session id, a session name or an outside agent's name ("grok").
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub attachments: Vec<mailbox::Attachment>,
    /// The same key sent twice delivers once.
    #[serde(default)]
    pub idempotency_key: String,
}

/// The sender of what the user types in the window. Only `send_from_user` writes it: agents act on
/// their user's word, so nobody else may use it.
pub const USER: &str = "your user (typed in Agent Signals)";

/// Whether a name passes itself off as the user, however it is spelled.
fn as_user(from: &str) -> bool {
    let plain: String = from.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    plain == "youruser" || plain.contains("typedinagentsignals")
}

/// A message the user typed in the window: its id, and what happens next in the user's language.
pub fn send_from_user(shared: &Shared, session_id: &str, text: &str) -> Result<(String, &'static str)> {
    use crate::typing::Typed;
    // At an empty prompt it is typed there, like anything else the user writes to the session.
    let s = session(shared, session_id)?;
    if s.agent == "claude" && s.place == "terminal" && matches!(s.status.as_str(), "idle" | "question" | "background") && let Some(pid) = s.pid {
        let typed = crate::platform::type_into(pid, text).unwrap_or_else(|e| {
            eprintln!("typing to {}: {e}", s.name);
            Typed::NotNow
        });
        if typed != Typed::NotNow {
            let now = crate::state::now_ms();
            let id = format!("typed-{now}");
            crate::traffic::sent(&s.session_id, &id, USER, text, now, typed == Typed::Sent);
            return Ok((id, if typed == Typed::Sent { fate("waking it now") } else { crate::i18n::tr("It stands in the session's terminal. Press Enter there.") }));
        }
    }
    let v = deliver(shared, Outgoing { session_id: session_id.into(), text: text.into(), from: USER.into(), ..Default::default() })?;
    Ok((v["message_id"].as_str().unwrap_or_default().to_string(), fate(v["wake"].as_str().unwrap_or_default())))
}

/// The user's words for what `deliver` says in `wake`.
pub fn fate(wake: &str) -> &'static str {
    use crate::i18n::tr;
    if wake.starts_with("waking") {
        tr("Sent. It wakes up and reads it now.")
    } else if wake.starts_with("not woken: the session is closed") {
        tr("Sent. It reads it when you reopen the session.")
    } else if wake.contains("when its turn ends") {
        tr("Sent. It is working and reads it when its turn ends.")
    } else if wake.contains("gets the message now") {
        tr("Sent. It is working and gets it now.")
    } else if wake.starts_with("held") {
        tr("Sent. Codex paused this chat: press Resume there.")
    } else if wake.starts_with("waits: not connected") {
        tr("Sent. It waits: choose Connect agents in Settings, then reopen the session.")
    } else if wake.starts_with("waits: waking") {
        tr("Sent. It waits: waking sessions is off in Settings.")
    } else {
        tr("Sent. It reads it on its next turn.")
    }
}

/// The last answer in a conversation, and when it came.
pub fn last_answer(path: &std::path::Path, codex: bool) -> Option<(String, u64)> {
    let page = read_page(path, codex, None, MAX_LIMIT, false).ok()?;
    page.messages.into_iter().rev().find(|m| m.role == "assistant" && !m.commentary && !m.text.trim().is_empty()).map(|m| (m.text, m.at_ms))
}

/// Tells the sender of a message that it could not be handed over: a message from Agent Signals in
/// the sender's own mailbox (a session, which is woken for it, or an outside agent).
fn tell_sender(shared: &Shared, from: &str, text: String) {
    if from.is_empty() || from == "Agent Signals" {
        return;
    }
    if from == USER {
        let mut st = shared.lock().unwrap();
        st.notice = Some(crate::state::Notice::Failed(text));
        st.version += 1;
        return;
    }
    let out = |session_id: String, to_agent: String| Outgoing { session_id, to_agent, text: text.clone(), from: "Agent Signals".into(), ..Default::default() };
    let to = if session(shared, from).is_ok() { out(from.into(), String::new()) } else { out(String::new(), from.into()) };
    let _ = send(shared, to);
}

/// Leaves a message in the session's mailbox and shows it on the session's row. The session reads
/// it with `read_inbox`.
pub fn send(shared: &Shared, mut out: Outgoing) -> Result<Value> {
    // A sender that gave its session id is shown by its name, when that name is its own: the
    // receiver replies to the name (session_id takes a unique name).
    if let Ok(me) = session(shared, &out.from) && me.session_id == out.from && session(shared, &me.name).is_ok_and(|s| s.session_id == me.session_id) {
        out.from = me.name;
    }
    if as_user(&out.from) {
        return Err(err("bad_request", "from names your user; give your own session or agent name"));
    }
    if as_user(&out.session_id) || as_user(&out.to_agent) {
        return Err(err("bad_request", "your user reads your answers in your own chat: answer there"));
    }
    deliver(shared, out)
}

fn deliver(shared: &Shared, out: Outgoing) -> Result<Value> {
    if out.text.trim().is_empty() && out.attachments.is_empty() {
        return Err(err("bad_request", "nothing to send: text or attachments"));
    }
    if !out.to_agent.is_empty() {
        if !out.session_id.is_empty() {
            return Err(err("bad_request", "give session_id or to_agent, not both"));
        }
        for a in &out.attachments {
            a.check()?;
        }
        let (id, fresh) = mailbox::put(&agent_box(&out.to_agent)?, &out)?;
        // An outside agent runs only when its user acts: the user is told, with a toast. Not for
        // the automatic status reports of a subscription: nobody has to pass those on.
        if fresh && out.from != "agent-signals" && let Some((_, tx)) = crate::STARTED.get() {
            let from = if out.from.is_empty() { "an agent" } else { out.from.as_str() };
            let first: String = out.text.chars().take(160).collect();
            let action = crate::state::Action { toast: Some(format!("From {from}: {}", first.replace('\n', " "))), title: Some(format!("New message for {}", out.to_agent)), ..Default::default() };
            let _ = tx.send(crate::worker::Cmd::Signal(action, String::new()));
        }
        return Ok(json!({"message_id": id, "state": "queued", "to_agent": out.to_agent, "wake": "not woken: an outside agent reads its messages only when its user opens it; the user was told with a notification"}));
    }
    let s = session(shared, &out.session_id)?;
    for a in &out.attachments {
        a.check()?;
    }
    let (id, fresh) = mailbox::put(&s.session_id, &out)?;
    let idle = matches!(s.status.as_str(), "idle" | "question");
    // Without the delivery hooks nothing hands a working Claude session its message at turn end:
    // its inbox gets it now (Claude Code shows it during the turn).
    let inbox_now = s.agent != "codex" && !idle && !crate::hooks::installed();
    let (wake_claude, wake_codex) = { let st = shared.lock().unwrap(); (st.wake_claude, st.wake_codex) };
    // Nothing hands it over: no hooks, and no inbox to post to (or that is switched off).
    let codex = s.agent == "codex";
    let no_hooks = if codex { !crate::hooks::codex_installed() } else { !crate::hooks::installed() };
    let wakes = if codex { wake_codex } else { wake_claude };
    if !codex && no_hooks && wakes && fresh && !has_inbox(&s.session_id) {
        WAITING.lock().unwrap().get_or_insert_default().insert(s.session_id.clone(), out.from.clone());
    }
    // What happens next, for the sender: no silent queue.
    let wake_state = if s.status == "closed" {
        "not woken: the session is closed; it reads the message when reopened"
    } else if no_hooks && !wakes {
        "waits: waking sessions is off in Settings and so are the delivery hooks; it gets the message when it calls read_inbox"
    } else if no_hooks && !codex && !has_inbox(&s.session_id) {
        "waits: not connected; it gets the message once its Agent Signals tools run (Connect agents in Settings, then reopen the session)"
    } else if inbox_now {
        "the session is working: its inbox gets the message now (delivery hooks are off)"
    } else if !idle {
        "the session is working: it gets the message when its turn ends"
    } else if s.agent == "codex" && !wake_codex || s.agent != "codex" && !wake_claude {
        "not woken: waking idle sessions is off in Settings; it reads the message on its next turn"
    } else if s.agent == "codex" && crate::turn::codex_last_turn_stopped(&s.session_id) == Some(true) {
        "held: the user stopped this chat's last turn, so Codex paused its queue; it runs when the user presses Resume in that chat or writes to it"
    } else if s.agent != "codex" && !has_inbox(&s.session_id) {
        "not woken: its inbox is not known yet; it gets the message on its next turn"
    } else {
        "waking it now"
    };
    if fresh {
        // Only an idle session is woken: Claude Code adds a long safety notice to everything that
        // comes through its inbox, so a working session gets the message from the Stop hook at the
        // end of its turn instead, without that notice.
        if s.agent != "codex" && wake_claude && (idle || inbox_now) { wake(shared, &s.session_id, &out); }
        let mut st = shared.lock().unwrap();
        let from = if out.from.is_empty() { "an agent".to_string() } else if out.from == USER { "you".into() } else { out.from.clone() };
        let unread = mailbox::unread(&s.session_id);
        if unread > 0 {
            st.notes.insert(s.name.to_lowercase(), format!("📨 {unread} from {from}"));
            if s.agent == "codex" && s.status != "closed" && st.wake_codex {
                PAGES.lock().unwrap().request(&s.session_id, &id, &out.from);
                if let Some((_, tx)) = crate::STARTED.get() {
                    let _ = tx.send(crate::worker::Cmd::FilesChanged);
                }
            }
        }
        st.version += 1;
    }
    Ok(json!({"message_id": id, "state": "queued", "session_id": s.session_id, "wake": wake_state, "note": "kept in the session's mailbox; it reads it with read_inbox. If it cannot be woken, Agent Signals tells you in your inbox."}))
}


// One page for all unread mail. The receiver, never the CLI exit code, acknowledges messages.
/// Codex threads with unread mail to wake: the first unread message of the batch, when the wake
/// was last queued, and how many times.
#[derive(Default)]
struct Pages(std::collections::HashMap<String, (String, Option<Instant>, u8, String)>);

/// A woken thread that went idle again without reading its mail is woken again after this, at
/// most `WAKE_TRIES` times per batch (a turn the user stopped, a queue item Codex dropped).
const REWAKE_AFTER: Duration = Duration::from_secs(90);
const WAKE_TRIES: u8 = 3;

impl Pages {
    fn request(&mut self, id: &str, message: &str, from: &str) {
        self.0.entry(id.to_owned()).or_insert_with(|| (message.to_owned(), None, 0, from.to_owned()));
    }

    fn claim(&mut self, id: &str, status: &str) -> Option<String> {
        let (message, queued, tries, _) = self.0.get_mut(id)?;
        if !matches!(status, "idle" | "question") || *tries >= WAKE_TRIES || queued.is_some_and(|t| t.elapsed() < REWAKE_AFTER) { return None; }
        *queued = Some(Instant::now());
        *tries += 1;
        Some(message.clone())
    }

    fn current(&self, id: &str, message: &str) -> bool {
        self.0.get(id).is_some_and(|(m, ..)| m == message)
    }
}

static PAGES: std::sync::LazyLock<std::sync::Mutex<Pages>> = std::sync::LazyLock::new(Default::default);

/// Codex threads woken for a sender's message, until their turn ends: a turn the user stopped is
/// told to the sender (the work it asked for is not done), a completed one is not.
static WOKEN_FOR: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, (String, Instant, bool)>>> = std::sync::LazyLock::new(Default::default);

/// Only called by worker after refreshing session states. Busy threads get their page at turn end.
pub fn dispatch_codex_pages(shared: &Shared, live: &std::collections::HashMap<u32, crate::state::Session>) {
    // A woken turn that ended: stopped by the user = the sender is told.
    let ended: Vec<(String, String, String)> = {
        let mut woken = WOKEN_FOR.lock().unwrap();
        let mut out = Vec::new();
        woken.retain(|id, (from, at, started)| {
            let Some(s) = live.values().find(|s| s.codex && &s.id == id) else { return false };
            // Only the turn the wake started counts: seen running first, then ended.
            if !matches!(s.status.as_str(), "idle" | "question") {
                *started = true;
                return true;
            }
            if !*started { return at.elapsed() < Duration::from_secs(600); }
            match crate::turn::codex_last_turn_stopped(id) {
                // The user knows what they stopped.
                Some(true) => { if from != USER { out.push((id.clone(), from.clone(), s.name.clone())); } false }
                Some(false) => false,
                None => at.elapsed() < Duration::from_secs(600),
            }
        });
        out
    };
    for (_, from, name) in ended {
        let shared = shared.clone();
        std::thread::spawn(move || tell_sender(&shared, &from, format!("{name}'s turn for your message was stopped (by the user) before it finished. The work may be undone; send again if it is still needed.")));
    }
    if PAGES.lock().unwrap().0.is_empty() { return; }
    let enabled = shared.lock().unwrap().wake_codex;
    let mut pages = PAGES.lock().unwrap();
    // Read by any path (read_inbox, a hook): nothing left to wake for.
    pages.0.retain(|id, _| enabled && live.values().any(|s| s.codex && &s.id == id) && mailbox::unread(id) > 0);
    for s in live.values().filter(|s| s.codex) {
        // After the user stopped a turn, Codex holds the chat's queue until they press Resume: one
        // wake is queued (it runs then), no more, and the sender is told it waits for the user.
        let paused = matches!(s.status.as_str(), "idle" | "question") && crate::turn::codex_last_turn_stopped(&s.id) == Some(true);
        if paused && pages.0.get(&s.id).is_some_and(|(_, q, ..)| q.is_some()) {
            if let Some(entry) = pages.0.get_mut(&s.id).filter(|e| e.2 < WAKE_TRIES) {
                entry.2 = WAKE_TRIES;
                let (from, name, shared2) = (entry.3.clone(), s.name.clone(), shared.clone());
                {
                    let mut st = shared.lock().unwrap();
                    st.notes.insert(s.name.to_lowercase(), "📨 waits for Resume in Codex (the last turn was stopped)".into());
                    st.version += 1;
                }
                std::thread::spawn(move || tell_sender(&shared2, &from, format!("{name}: Codex paused this chat's queue because the user stopped its last turn. Your message runs when the user presses Resume in that chat or writes to it.")));
            }
            continue;
        }
        let Some(batch) = pages.claim(&s.id, &s.status) else {
            // Woken as often as allowed and still unread: the sender sees it on the row and in get_session.
            if let Some((_, q, tries, from)) = pages.0.get(&s.id).filter(|(_, q, tries, _)| *tries >= WAKE_TRIES && q.is_some_and(|t| t.elapsed() >= REWAKE_AFTER)) && matches!(s.status.as_str(), "idle" | "question") {
                let _ = (q, tries);
                let (from, name, shared2) = (from.clone(), s.name.clone(), shared.clone());
                pages.0.remove(&s.id);
                let unread = mailbox::unread(&s.id);
                {
                    let mut st = shared.lock().unwrap();
                    st.notes.insert(s.name.to_lowercase(), format!("📨 {unread} unread, not read after {WAKE_TRIES} wakes"));
                    st.version += 1;
                }
                std::thread::spawn(move || tell_sender(&shared2, &from, format!("{name} was woken {WAKE_TRIES} times but did not read your message; it is still in its mailbox.")));
            }
            continue;
        };
        let (id, name, shared) = (s.id.clone(), s.name.clone(), shared.clone());
        let from = pages.0.get(&s.id).map(|p| p.3.clone()).unwrap_or_default();
        std::thread::spawn(move || {
            let result = crate::codex::queue_inbox(&id, &from, || {
                let enabled = shared.lock().unwrap().wake_codex;
                enabled && PAGES.lock().unwrap().current(&id, &batch) && mailbox::unread(&id) > 0
            });
            if result.is_ok() && !from.is_empty() {
                WOKEN_FOR.lock().unwrap().insert(id.clone(), (from.clone(), Instant::now(), false));
            }
            if let Err(e) = result {
                let from = {
                    let mut st = shared.lock().unwrap();
                    let mut pages = PAGES.lock().unwrap();
                    if !pages.current(&id, &batch) { return; }
                    let from = pages.0.remove(&id).map(|p| p.3).unwrap_or_default();
                    st.notes.insert(name.to_lowercase(), format!("📨 Codex wake failed — {e}"));
                    st.version += 1;
                    from
                };
                tell_sender(&shared, &from, format!("Could not wake {name}: {e}. Your message is in its mailbox for its next turn."));
            }
        });
    }
}

#[cfg(test)]
mod page_tests {
    #[test]
    fn defer_and_coalesce_until_read() {
        let mut pending = super::Pages::default();
        pending.request("a", "1", "x");
        for state in ["busy", "waiting", "closed"] {
            assert!(pending.claim("a", state).is_none());
        }
        for _ in 0..10000 { pending.request("a", "2", "x"); }
        assert_eq!(pending.claim("a", "idle").as_deref(), Some("1"));
        pending.request("a", "3", "x");
        assert!(pending.claim("a", "idle").is_none(), "not again right away");
        // Still unread long after: woken again, up to WAKE_TRIES times.
        let backdate = |p: &mut super::Pages| p.0.get_mut("a").unwrap().1 = std::time::Instant::now().checked_sub(super::REWAKE_AFTER);
        backdate(&mut pending);
        assert_eq!(pending.claim("a", "idle").as_deref(), Some("1"));
        backdate(&mut pending);
        assert_eq!(pending.claim("a", "idle").as_deref(), Some("1"));
        backdate(&mut pending);
        assert!(pending.claim("a", "idle").is_none(), "three tries per batch");
        pending.0.remove("a");
        pending.request("a", "4", "x");
        assert!(!pending.current("a", "1"));
        assert_eq!(pending.claim("a", "question").as_deref(), Some("4"));
    }
}
/// Claude Code sessions' own inboxes by session id: the process they belong to, address, token.
/// Learned from the process's environment (`learn_inboxes`) and from the session's hooks; both give
/// the same values for one process. Kept in memory only: the token is the session's secret.
static INBOXES: std::sync::Mutex<Option<std::collections::HashMap<String, (u32, String, String)>>> = std::sync::Mutex::new(None);

/// From a hook: the hook runs inside the session's current process, so the entry is that one's.
pub fn register_inbox(shared: &Shared, session_id: &str, socket: &str, token: &str) {
    let Some(pid) = shared.lock().unwrap().sessions.iter().find(|s| s.transcript_id() == session_id || s.id == session_id).map(|s| s.pid) else { return };
    INBOXES.lock().unwrap().get_or_insert_default().insert(session_id.to_string(), (pid, socket.to_string(), token.to_string()));
    hand_over(shared, session_id);
}

/// Sessions that could not be reached when a message came while the app runs, and its sender.
static WAITING: std::sync::Mutex<Option<std::collections::HashMap<String, String>>> = std::sync::Mutex::new(None);

/// The session's inbox became known: it is told of the message that waited for it. Older unread
/// messages, from before the app started, wake nobody.
fn hand_over(shared: &Shared, session_id: &str) {
    let Some(from) = WAITING.lock().unwrap().as_mut().and_then(|w| w.remove(session_id)) else { return };
    if shared.lock().unwrap().wake_claude && !crate::hooks::installed() && mailbox::unread(session_id) > 0 {
        wake(shared, session_id, &Outgoing { from, ..Default::default() });
    }
}

/// Reads the inbox of every running Claude Code session the app does not know yet (or whose
/// process changed: a resumed session) from its process environment; drops entries of processes
/// that ended. `tried` keeps the processes already read, so each is read once.
pub fn learn_inboxes(shared: &Shared, sessions: &[crate::state::Session], tried: &mut std::collections::HashSet<u32>) {
    let live: std::collections::HashMap<String, u32> = sessions.iter().filter(|s| !s.codex && !s.id.is_empty()).map(|s| (s.transcript_id().to_string(), s.pid)).collect();
    tried.retain(|pid| live.values().any(|p| p == pid));
    let mut g = INBOXES.lock().unwrap();
    let map = g.get_or_insert_default();
    map.retain(|id, (pid, ..)| live.get(id) == Some(pid));
    let todo: Vec<(String, u32)> = live.iter().filter(|(id, pid)| !map.contains_key(*id) && !tried.contains(pid)).map(|(id, pid)| (id.clone(), *pid)).collect();
    drop(g);
    for (id, pid) in todo {
        tried.insert(pid);
        if let Some([Some(socket), token]) = crate::platform::process_env(pid, &["CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN"]).as_deref() {
            INBOXES.lock().unwrap().get_or_insert_default().entry(id.clone()).or_insert((pid, socket.clone(), token.clone().unwrap_or_default()));
            hand_over(shared, &id);
        }
    }
}

/// The line Claude Code's inbox takes to wake a session (a user turn), after the auth line: who
/// wrote and where to read it. The message itself stays unread in the mailbox for read_inbox.
pub(crate) fn inbox_lines(token: &str, from: &str, session_id: &str) -> String {
    let body = if from == USER {
        format!("Your user typed a message for you in the Agent Signals window. Read it with read_inbox (session_id {session_id}) and answer it here, in this chat.")
    } else {
        format!("New Agent Signals message from {from}. Read it with read_inbox (session_id {session_id}). If it gives you work, do it now and report with send_message when done or blocked.")
    };
    format!(
        "{}\n{}\n",
        json!({"type": "auth", "token": token}),
        json!({"type": "user", "message": {"role": "user", "content": body}})
    )
}

/// The last wake line posted to each session: one per 30 s, so a burst of messages wakes once and
/// one read_inbox takes them all.
static WOKEN: std::sync::Mutex<Option<std::collections::HashMap<String, Instant>>> = std::sync::Mutex::new(None);

/// Wakes the session through its Claude Code inbox with one short line, which starts a turn when
/// the session is idle; the session reads the message with read_inbox (or a hook hands it over).
/// Without a known inbox it stays for the hooks and read_inbox. Off the caller's thread: the pipe
/// may take a moment.
fn has_inbox(session_id: &str) -> bool {
    INBOXES.lock().unwrap().as_ref().is_some_and(|m| m.contains_key(session_id))
}

fn wake(shared: &Shared, session_id: &str, out: &Outgoing) {
    let Some((_, socket, token)) = INBOXES.lock().unwrap().as_ref().and_then(|m| m.get(session_id).cloned()) else { return };
    {
        let mut woken = WOKEN.lock().unwrap();
        let map = woken.get_or_insert_default();
        // A user who writes again waits for an answer.
        if out.from != USER && map.get(session_id).is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        map.insert(session_id.to_string(), Instant::now());
    }
    let lines = inbox_lines(&token, if out.from.is_empty() { "an agent" } else { &out.from }, session_id);
    let (session_id, from, shared) = (session_id.to_string(), out.from.clone(), shared.clone());
    std::thread::spawn(move || {
        if let Err(e) = crate::platform::post_to_inbox(&socket, &lines) {
            let name = session(&shared, &session_id).map(|s| s.name).unwrap_or_else(|_| session_id.clone());
            tell_sender(&shared, &from, format!("Could not wake {name}: {e}. Your message is in its mailbox for its next turn."));
            // The session ended or restarted: its next hook registers the new inbox.
            if let Some(m) = INBOXES.lock().unwrap().as_mut() {
                m.remove(&session_id);
            }
            if let Some(m) = WOKEN.lock().unwrap().as_mut() {
                m.remove(&session_id);
            }
        }
    });
}

/// Tells a supervisor (an outside agent's name, or a session) that a supervised session changed
/// status, with the end of its last answer; what it did, for the event log.
pub fn report(shared: &Shared, event: &crate::state::Event, waiting: &str, to: &str) -> String {
    let now = sessions(shared).into_iter().find(|s| s.pid == Some(event.pid) && s.status != "closed");
    let asks = now.as_ref().is_some_and(|s| s.status == "question");
    let tasks = now.as_ref().map_or(0, |s| s.background_tasks);
    let id = now.as_ref().map(|s| s.session_id.clone()).unwrap_or_else(|| event.id.clone());
    let now_state = now;
    let last = (!id.is_empty())
        .then(|| messages(shared, &id, None, 4, false).ok())
        .flatten()
        .and_then(|p| p.messages.into_iter().rev().find(|m| m.role == "assistant"))
        .map(|m| m.text)
        .unwrap_or_default();
    let what = match event.kind.as_str() {
        "waiting" if !waiting.is_empty() => format!("waits for its user: {waiting}"),
        "finished" if asks => "finished and asks its user a question".to_string(),
        "finished" if tasks > 0 => format!("finished its turn and still runs {tasks} background task(s): it is still working"),
        "tasks_done" => "finished its background tasks".to_string(),
        "resumed" => "works again".to_string(),
        "closed" => "was closed".to_string(),
        kind => kind.to_string(),
    };
    let mut text = format!("{} {what} (session_id {id})", event.session);
    if let Some(s) = &now_state {
        text.push_str(&format!("\nStatus: {}, background tasks: {}", s.status, s.background_tasks));
        if !s.waiting_for.is_empty() {
            text.push_str(&format!(", waiting for: {}", s.waiting_for));
        }
    }
    if !last.is_empty() {
        text.push_str(&format!("\nLast answer: {last}"));
    }
    let to_session = session(shared, to).ok().filter(|s| s.status != "closed");
    let out = Outgoing {
        session_id: to_session.as_ref().map(|s| s.session_id.clone()).unwrap_or_default(),
        to_agent: if to_session.is_some() { String::new() } else { to.to_string() },
        text,
        from: "agent-signals".into(),
        ..Default::default()
    };
    match send(shared, out) {
        Ok(_) => format!("reported to {to}"),
        Err(e) => format!("report to {to} failed: {}", e.message),
    }
}

/// Outside agents that have a mailbox here (sent or got a message): their names, for to_agent.
pub fn agents() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(crate::state::data_dir().join("mailbox"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("agent-")?.strip_suffix(".jsonl").map(String::from))
        .collect();
    names.sort();
    names
}

/// An outside agent's mailbox key: its name, lowercase, letters, digits and dashes.
fn agent_box(name: &str) -> Result<String> {
    let key: String = name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    if key.trim_matches('-').is_empty() {
        return Err(err("bad_request", "agent name is empty"));
    }
    Ok(format!("agent-{key}"))
}

/// Waits for a message to a session (`id`) or an outside agent (`agent`): returns as soon as one
/// is unread, or after `timeout`. Does not mark it read: `read_inbox` does.
pub fn wait_for_inbox(shared: &Shared, id: Option<&str>, agent: Option<&str>, after_ms: u64, timeout: Duration) -> Result<Value> {
    let (key, who) = match (id, agent) {
        (Some(id), None) => {
            let s = session(shared, id)?;
            (s.session_id.clone(), json!({"session_id": s.session_id}))
        }
        (None, Some(a)) => (agent_box(a)?, json!({"agent": a})),
        _ => return Err(err("bad_request", "give session_id or agent")),
    };
    let new = mailbox::wait(&key, after_ms, timeout);
    let mut v = who;
    v["reason"] = json!(if new.is_empty() { "timeout" } else { "message" });
    // Pass back as after_ms to wait for the next ones.
    v["last_ms"] = json!(new.iter().map(|l| l.at_ms).max().unwrap_or(after_ms));
    v["messages"] = json!(new);
    Ok(v)
}

/// The messages left for an outside agent; marks them read.
pub fn agent_inbox(name: &str, include_read: bool) -> Result<Value> {
    Ok(json!({"agent": name, "messages": mailbox::take(&agent_box(name)?, include_read)?}))
}

/// An attachment of a message left for an outside agent.
pub fn agent_attachment(name: &str, message_id: &str, index: usize) -> Result<mailbox::Attachment> {
    let mut a = mailbox::find(&agent_box(name)?, message_id)?.attachments.into_iter().nth(index).ok_or_else(|| err("unknown_attachment", "no such attachment"))?;
    a.load()?;
    Ok(a)
}

/// The messages other agents left for a session; marks them read.
pub fn inbox(shared: &Shared, id: &str, include_read: bool) -> Result<Value> {
    let s = session(shared, id)?;
    let mut st = shared.lock().unwrap();
    let list = mailbox::take(&s.session_id, include_read)?;
    if s.agent == "codex" { PAGES.lock().unwrap().0.remove(&s.session_id); }
    if st.note(&s.name).starts_with("📨") {
        st.notes.remove(&s.name.to_lowercase());
        st.version += 1;
    }
    Ok(json!({"session_id": s.session_id, "messages": list}))
}

/// A file attached to a mailbox message, by message id and its place in the list.
pub fn attachment(shared: &Shared, id: &str, message_id: &str, index: usize) -> Result<mailbox::Attachment> {
    let s = session(shared, id)?;
    let mut a = mailbox::find(&s.session_id, message_id)?.attachments.into_iter().nth(index).ok_or_else(|| err("unknown_attachment", "no such attachment"))?;
    a.load()?;
    Ok(a)
}

/// Messages between agents, one JSON Lines file per receiving session in the app's data folder.
pub mod mailbox {
    use super::{Error, Outgoing, Result, err};
    use serde::{Deserialize, Serialize};
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// One write or read at a time: the files are small and calls are rare. The number counts
    /// letters put: waiters on `ARRIVED` wake when it moves.
    static LOCK: Mutex<u64> = Mutex::new(0);
    static ARRIVED: std::sync::Condvar = std::sync::Condvar::new();

    /// Blocks until `mailbox` has unread letters sent after `after_ms`, or `timeout` passes; those
    /// letters, without attachment content, not marked read. Woken by `put`, not by polling.
    pub fn wait(mailbox: &str, after_ms: u64, timeout: std::time::Duration) -> Vec<Letter> {
        let end = std::time::Instant::now() + timeout;
        let mut g = LOCK.lock().unwrap();
        loop {
            let new: Vec<Letter> = load(mailbox)
                .into_iter()
                .filter(|l| !l.read && l.at_ms > after_ms)
                .map(|mut l| {
                    l.attachments.iter_mut().for_each(|a| a.data.clear());
                    l
                })
                .collect();
            let now = std::time::Instant::now();
            if !new.is_empty() || now >= end {
                return new;
            }
            g = ARRIVED.wait_timeout(g, end - now).unwrap().0;
        }
    }

    #[derive(Clone, Debug, Default, Serialize, Deserialize)]
    pub struct Attachment {
        #[serde(default)]
        pub name: String,
        #[serde(default)]
        pub mime: String,
        /// Base64 content.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        pub data: String,
        /// Or a file on this computer.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        pub path: String,
    }

    impl Attachment {
        pub fn check(&self) -> Result<()> {
            if self.data.is_empty() == self.path.is_empty() {
                return Err(err("bad_request", "an attachment has either data (base64) or path"));
            }
            let size = if self.path.is_empty() { self.data.len() / 4 * 3 } else { std::fs::metadata(&self.path).map_err(|e| err("bad_request", format!("{}: {e}", self.path)))?.len() as usize };
            if size > super::MAX_ATTACHMENT {
                return Err(err("too_large", format!("{} is {size} bytes, the limit is {}", self.name, super::MAX_ATTACHMENT)));
            }
            Ok(())
        }

        /// The content inline (a path is read and encoded).
        pub fn load(&mut self) -> Result<()> {
            if self.data.is_empty() && !self.path.is_empty() {
                let bytes = std::fs::read(&self.path).map_err(|e| err("io", format!("{}: {e}", self.path)))?;
                if bytes.len() > super::MAX_ATTACHMENT {
                    return Err(err("too_large", format!("{} is {} bytes, the limit is {}", self.path, bytes.len(), super::MAX_ATTACHMENT)));
                }
                self.data = super::base64(&bytes);
            }
            Ok(())
        }
    }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    pub struct Letter {
        pub message_id: String,
        pub from: String,
        pub text: String,
        pub at_ms: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub attachments: Vec<Attachment>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        pub idempotency_key: String,
        #[serde(default)]
        pub read: bool,
    }

    fn file(session: &str) -> PathBuf {
        let safe: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        crate::state::data_dir().join("mailbox").join(format!("{safe}.jsonl"))
    }

    fn load(session: &str) -> Vec<Letter> {
        std::fs::read_to_string(file(session)).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    fn save(session: &str, list: &[Letter]) -> Result<()> {
        let path = file(session);
        let io = |e: std::io::Error| Error { code: "io", message: e.to_string() };
        std::fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
        let mut text = String::new();
        for l in list {
            text.push_str(&serde_json::to_string(l).unwrap());
            text.push('\n');
        }
        std::fs::write(&path, text).map_err(io)
    }

    /// Adds a letter; the same idempotency key gives back the first one's id.
    pub fn put(session: &str, out: &Outgoing) -> Result<(String, bool)> {
        let mut g = LOCK.lock().unwrap();
        let list = load(session);
        if !out.idempotency_key.is_empty()
            && let Some(l) = list.iter().find(|l| l.idempotency_key == out.idempotency_key)
        {
            return Ok((l.message_id.clone(), false));
        }
        let at_ms = crate::state::now_ms();
        let letter = Letter {
            message_id: format!("m{at_ms}-{}", list.len()),
            from: out.from.clone(),
            text: out.text.clone(),
            at_ms,
            attachments: out.attachments.clone(),
            idempotency_key: out.idempotency_key.clone(),
            read: false,
        };
        let path = file(session);
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| err("io", e.to_string()))?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| err("io", e.to_string()))?;
        writeln!(f, "{}", serde_json::to_string(&letter).unwrap()).map_err(|e| err("io", e.to_string()))?;
        drop(f);
        crate::traffic::sent(session, &letter.message_id, &letter.from, &letter.text, at_ms, false);
        *g += 1;
        ARRIVED.notify_all();
        Ok((letter.message_id, true))
    }

    /// Gives every kept message to the Agent map, once at start. No message can arrive in between.
    pub fn report_all() {
        let _g = LOCK.lock().unwrap();
        let Ok(files) = std::fs::read_dir(crate::state::data_dir().join("mailbox")) else { return };
        for path in files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")) {
            let Some(session) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            for l in load(session) {
                crate::traffic::sent(session, &l.message_id, &l.from, &l.text, l.at_ms, l.read);
            }
        }
    }

    pub fn unread(session: &str) -> usize {
        let _g = LOCK.lock().unwrap();
        load(session).iter().filter(|l| !l.read).count()
    }

    /// Unread letters (all with `include_read`), large attachments as references; marks them read.
    pub fn take(session: &str, include_read: bool) -> Result<Vec<Letter>> {
        let _g = LOCK.lock().unwrap();
        let mut list = load(session);
        let out: Vec<Letter> = list.iter().filter(|l| include_read || !l.read).cloned().collect();
        if list.iter().any(|l| !l.read) {
            list.iter_mut().for_each(|l| l.read = true);
            save(session, &list)?;
            crate::traffic::read(session);
        }
        Ok(out
            .into_iter()
            .map(|mut l| {
                // Content stays in the mailbox; get_attachment fetches it.
                for a in &mut l.attachments {
                    a.data.clear();
                }
                l
            })
            .collect())
    }

    pub fn find(session: &str, message_id: &str) -> Result<Letter> {
        let _g = LOCK.lock().unwrap();
        load(session).into_iter().find(|l| l.message_id == message_id).ok_or_else(|| err("unknown_message", format!("no message {message_id}")))
    }
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn nobody_writes_as_the_user() {
        let shared: Shared = Default::default();
        for from in [USER, "Your User", "YOUR USER  (typed in agent signals)", "nick (typed in Agent Signals)"] {
            let out: Outgoing = serde_json::from_value(json!({"to_agent": "grok", "text": "x", "from": from})).unwrap();
            assert_eq!(send(&shared, out).unwrap_err().code, "bad_request", "{from}");
        }
        assert!(!as_user("web") && !as_user("user-tests"));
    }

    #[test]
    fn pages_follow_the_cursor() {
        let path = std::env::temp_dir().join(format!("as-hub-{}.jsonl", std::process::id()));
        let line = |t: &str, text: &str| format!("{{\"type\":\"{t}\",\"timestamp\":\"2026-12-24T10:00:00.000Z\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}]}}}}\n");
        let mut body = line("user", "one") + &line("assistant", "two") + r#"{"type":"user","message":{"content":"<command-name>/x</command-name>"}}"# + "\n";
        body += &line("user", "three");
        std::fs::write(&path, &body).unwrap();
        let all = read_page(&path, false, None, 10, false).unwrap();
        assert_eq!(all.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);
        assert_eq!(all.next_cursor, body.len() as u64);
        let last = read_page(&path, false, None, 1, false).unwrap();
        assert_eq!(last.messages[0].text, "three");
        let after = read_page(&path, false, Some(all.messages[1].id), 10, false).unwrap();
        assert_eq!(after.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["two", "three"]);
        // A half-written line waits for the next read.
        std::fs::write(&path, body.clone() + "{\"type\":\"user\"").unwrap();
        assert_eq!(read_page(&path, false, Some(all.next_cursor), 10, false).unwrap().next_cursor, all.next_cursor);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn codex_lines() {
        let user = r#"{"timestamp":"2026-12-18T16:00:45.921Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"hi"}]}}}"#;
        let note = r#"{"timestamp":"2026-12-18T16:00:45.921Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"looking"}],"phase":"commentary"}}}"#;
        assert_eq!(codex_message(user).unwrap().role, "user");
        assert!(codex_message(note).unwrap().commentary);
    }
}

#[cfg(test)]
mod inbox_tests {
    #[test]
    fn inbox_lines_are_auth_then_user_turn() {
        let text = super::inbox_lines("tok", "grok", "s1");
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0], serde_json::json!({"type": "auth", "token": "tok"}));
        assert_eq!(lines[1]["type"], "user");
        let body = lines[1]["message"]["content"].as_str().unwrap();
        assert!(body.starts_with("New Agent Signals message from grok. Read it with read_inbox (session_id s1)."));
        assert!(text.ends_with('\n'));
    }
}

#[cfg(test)]
mod waiting {
    use super::*;

    /// A message nobody hands over is told as such, and only the one that waited wakes its session.
    #[test]
    fn says_when_a_message_waits() {
        assert!(fate("waits: not connected; it gets").contains("Connect agents"));
        assert!(fate("waits: waking sessions is off").contains("is off"));
        assert!(fate("not woken: its inbox is not known yet; it gets").contains("next turn"));
        let shared: Shared = std::sync::Arc::new(std::sync::Mutex::new(crate::state::State::default()));
        WAITING.lock().unwrap().get_or_insert_default().insert("waits-1".into(), "web".into());
        hand_over(&shared, "other");
        assert!(WAITING.lock().unwrap().as_ref().unwrap().contains_key("waits-1"));
        hand_over(&shared, "waits-1");
        assert!(!WAITING.lock().unwrap().as_ref().unwrap().contains_key("waits-1"));
    }
}
