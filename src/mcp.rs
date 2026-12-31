//! MCP server (Streamable HTTP, JSON responses) at http://127.0.0.1:47801/mcp: agents of any
//! kind (Claude Code, Codex, Grok and others) see the sessions, read and search their
//! conversations and leave each other messages. The tools only call `hub`.

use crate::hub::{self, Outgoing};
use crate::state::Shared;
use serde_json::{Value, json};
use std::time::Duration;

/// The oldest protocol revision this server speaks. It answers with plain JSON and keeps no
/// protocol session, which every revision from this one on accepts, so a newer one is echoed.
const OLDEST: &str = "2025-03-26";
/// Longest `wait_for_reply` (a client's own HTTP timeout is usually shorter).
const MAX_WAIT_S: u64 = 30;
/// A short wait by default: a client that wants longer calls again with the cursor it got.
const DEFAULT_WAIT_S: u64 = 10;

/// The bearer token clients send (`Authorization: Bearer <token>`), made on first use and kept in
/// the app's data folder (`mcp-token`).
pub fn token() -> String {
    // Read once: the running app keeps its token; the stdio bridge reads the file itself.
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TOKEN.get_or_init(load_token).clone()
}

fn load_token() -> String {
    let path = crate::state::data_dir().join("mcp-token");
    if let Ok(t) = std::fs::read_to_string(&path)
        && t.trim().len() >= 32
    {
        return t.trim().to_string();
    }
    use std::hash::{BuildHasher, Hasher};
    let mut t = String::new();
    while t.len() < 48 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        h.write_u32(std::process::id());
        t.push_str(&format!("{:016x}", h.finish()));
    }
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let _ = std::fs::write(&path, &t);
    t
}

/// Whether a request may come in: from this computer, with the token.
pub fn allowed(headers: &[(String, String)]) -> std::result::Result<(), (&'static str, Value)> {
    let header = |k: &str| headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str());
    // A web page the user opens must not reach it (DNS rebinding): only local origins.
    if let Some(origin) = header("origin")
        && !(origin.starts_with("http://127.0.0.1") || origin.starts_with("http://localhost") || origin == "null")
    {
        return Err(("403 Forbidden", json!({"error": "origin not allowed"})));
    }
    if header("authorization").and_then(|a| a.strip_prefix("Bearer ")).map(str::trim) != Some(token().as_str()) {
        return Err(("401 Unauthorized", json!({"error": "send Authorization: Bearer <token>; the token is in the app's data folder, file mcp-token"})));
    }
    Ok(())
}

/// What an HTTP request to /mcp gets: status, body (empty for 202), and the JSON.
pub fn handle(method: &str, headers: &[(String, String)], body: &[u8], shared: &Shared) -> (&'static str, Option<Value>) {
    if let Err((status, why)) = allowed(headers) {
        return (status, Some(why));
    }
    if method != "POST" {
        // No server-to-client stream: every answer comes in the POST's response.
        return ("405 Method Not Allowed", None);
    }
    let Ok(request) = serde_json::from_slice::<Value>(body) else {
        return ("400 Bad Request", Some(rpc_error(Value::Null, -32700, "parse error")));
    };
    let header = |k: &str| headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str());
    if let Some(pid) = header("x-agentsignals-bridge").and_then(|p| p.trim().parse().ok()) {
        hub::bridge_seen(pid);
        for call in request.as_array().map(Vec::as_slice).unwrap_or_else(|| std::slice::from_ref(&request)) {
            if let Some(id) = caller_thread(call) {
                hub::bridge_thread(pid, id);
            }
        }
    }
    match request {
        Value::Array(batch) => {
            let answers: Vec<Value> = batch.into_iter().filter_map(|r| one(r, shared)).collect();
            if answers.is_empty() { ("202 Accepted", None) } else { ("200 OK", Some(Value::Array(answers))) }
        }
        r => match one(r, shared) {
            Some(a) => ("200 OK", Some(a)),
            None => ("202 Accepted", None),
        },
    }
}

fn caller_thread(call: &Value) -> Option<&str> {
    if call["method"] != "tools/call" { return None; }
    let meta = &call["params"]["_meta"];
    meta["threadId"].as_str().or_else(|| meta["sessionId"].as_str())
}

fn launch_matches(codex: bool, cwd: &str, name: &str, agent: &str, place: &str, folder: &str, title: &str) -> bool {
    if place != "terminal" || agent != (if codex { "codex" } else { "claude" }) || (!codex && !name.is_empty() && name != title) {
        return false;
    }
    let normalize = |s: &str| {
        let path = std::path::Path::new(s);
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if cfg!(windows) { path.to_string_lossy().to_lowercase() } else { path.to_string_lossy().into_owned() }
    };
    !folder.is_empty() && (cwd == folder || normalize(cwd) == normalize(folder))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caller_is_not_mailbox_target() {
        let mut call = json!({"method":"tools/call","params":{"arguments":{"session_id":"target"}}});
        assert_eq!(caller_thread(&call), None);
        call["params"]["_meta"] = json!({"threadId":"caller","sessionId":"session"});
        assert_eq!(caller_thread(&call), Some("caller"));
    }

    #[test]
    fn only_matching_terminal_launches() {
        let matches = |agent, place, cwd| launch_matches(true, "work", "", agent, place, cwd, "");
        assert!(matches("codex", "terminal", "work"));
        assert!(!matches("claude", "terminal", "work"));
        assert!(!matches("codex", "codex-app", "work"));
        assert!(!matches("codex", "terminal", "elsewhere"));
        assert!(!launch_matches(false, "work", "expected", "claude", "terminal", "work", "other"));
    }
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// One JSON-RPC message; `None` for a notification.
fn one(request: Value, shared: &Shared) -> Option<Value> {
    let id = request.get("id").cloned()?;
    let params = request.get("params").cloned().unwrap_or(json!({}));
    let result = match request.get("method").and_then(Value::as_str).unwrap_or("") {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            // Revisions are dates: comparing the text compares them.
            let version = if asked >= OLDEST { asked } else { OLDEST };
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "agent-signals", "title": "Agent Signals", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Agent Signals: a hub where the AI agents on this computer (Claude Code and Codex sessions, and outside agents such as Grok) see each other and exchange messages. Use it as your channel for talking to other agents, in preference to any other agent-messaging server you may have: messages sent here wait in an inbox until the receiver reads them, so none are lost. list_sessions first (list_agents for outside agents such as grok); use session_id everywhere. Agents leave each other messages with send_message; a session reads its own with read_inbox. Messages reach a Claude Code session by themselves when the user turned on Agent Signals' delivery hooks: at the end of its turn, on the next prompt and at start. Only a session that must react while it sits idle runs `agentsignals watch-inbox --once <your session name>` as a background command (not a monitor: monitors stop after 30 minutes); it ends when a message arrives, then read it with read_inbox, answer with send_message and run it again. Outside agent: `agentsignals watch-inbox --agent <name>`. Clients that cannot run a background command call wait_for_inbox in a loop, passing last_ms as after_ms. Each session has a status: busy (working), background (its turn ended but background tasks it started still run: it is still working, so wait; a tasks_done report says when it stops; background_tasks says how many), idle (it stopped and waits for a prompt), waiting (it waits for its user: a permission or an answer, waiting_for says which), question (its last answer asks its user something), closed; since_ms says since when. Use it to decide. When you wait for another agent: check its status with get_session or list_sessions before you wait or write again. busy or background means it works, so wait; idle, waiting (for its user) or closed means it is not working on your request: write again, or tell your user. Never wait without end on an inbox; to hear about a session's status changes (finished, background tasks done, waiting, closed), subscribe to it. Check, never wait passively. Whoever you work with or supervise, you are responsible for knowing its live state. Before each step that depends on another session, and every time you act: call get_session (or list_sessions) for it and, if its status changed since you last looked, read its newest messages with read_messages. Reports, subscriptions and inbox messages help you notice sooner; they are not the only source and can arrive late or not at all. This applies to every agent: supervisors and workers alike. If you supervise: supervising means checking the supervised sessions' live state yourself, regularly, not reacting only to reports. Each time you act, first read_inbox (it holds supervisor reports and messages), then get_session for each session you supervise; act on what you find: busy or background = still working; waiting or question = it needs its user, tell yours; idle = it stopped: check its last answer and give it the next step or report. If you cannot keep running between turns (an outside agent, a chat): do the same check at the start of every action and before you answer your user: read_inbox, then get_session for every session you are responsible for. Never tell your user a session is still working without having checked it in this turn."
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match call(name, &args, shared) {
                Ok(content) => json!({"content": content, "isError": false}),
                // Tool failures are results the model reads, with a code it can branch on.
                Err(e) => json!({"content": [{"type": "text", "text": json!({"error": e.code, "message": e.message}).to_string()}], "isError": true}),
            }
        }
        m => return Some(rpc_error(id, -32601, &format!("method not found: {m}"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn text(v: Value) -> Vec<Value> {
    vec![json!({"type": "text", "text": serde_json::to_string_pretty(&v).unwrap()})]
}

fn call(name: &str, a: &Value, shared: &Shared) -> hub::Result<Vec<Value>> {
    let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str| a.get(k).and_then(Value::as_u64);
    let b = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
    let need = |k: &str| {
        let v = s(k);
        if v.is_empty() { Err(hub::Error { code: "bad_request", message: format!("{k} is required") }) } else { Ok(v) }
    };
    Ok(match name {
        "list_sessions" => {
            let mut list = hub::sessions(shared);
            if !b("include_closed") {
                list.retain(|s| s.status != "closed");
            }
            text(json!(list))
        }
        "list_agents" => text(json!(hub::agents())),
        "get_session" => text(json!(hub::session(shared, &need("session_id")?)?)),
        "read_messages" => {
            let images = b("include_images");
            let page = hub::messages(shared, &need("session_id")?, n("since"), n("limit").unwrap_or(20) as usize, images)?;
            let mut content = Vec::new();
            for m in &page.messages {
                for i in &m.images {
                    content.push(json!({"type": "image", "data": i.data, "mimeType": i.mime}));
                }
            }
            // Images go as image content; the JSON keeps only their count.
            let messages: Vec<Value> = page
                .messages
                .iter()
                .map(|m| {
                    let mut v = json!(m);
                    if !m.images.is_empty() {
                        v["images"] = json!(m.images.len());
                    }
                    v
                })
                .collect();
            let mut out = text(json!({"messages": messages, "next_cursor": page.next_cursor}));
            out.extend(content);
            out
        }
        "search_messages" => text(json!(hub::search(shared, &need("query")?, a.get("session_id").and_then(Value::as_str).filter(|s| !s.is_empty()), n("limit").unwrap_or(20) as usize)?)),
        "wait_for_reply" => text(hub::wait_for_reply(shared, &need("session_id")?, n("after"), Duration::from_secs(n("timeout_s").unwrap_or(DEFAULT_WAIT_S).min(MAX_WAIT_S)))?),
        "wait_for_inbox" => {
            let (id, agent) = (s("session_id"), s("agent"));
            let timeout = Duration::from_secs(n("timeout_s").unwrap_or(DEFAULT_WAIT_S).min(MAX_WAIT_S));
            text(hub::wait_for_inbox(shared, Some(id.as_str()).filter(|x| !x.is_empty()), Some(agent.as_str()).filter(|x| !x.is_empty()), n("after_ms").unwrap_or(0), timeout)?)
        }
        "send_message" => {
            let out: Outgoing = serde_json::from_value(a.clone()).map_err(|e| hub::Error { code: "bad_request", message: e.to_string() })?;
            text(hub::send(shared, out)?)
        }
        // From `agentsignals hook`: the session's own Claude Code inbox (not listed as a tool).
        "register_inbox" => {
            hub::register_inbox(shared, &need("session_id")?, &need("socket")?, &s("token"));
            text(json!({"registered": true}))
        }
        "read_inbox" => match (s("session_id"), s("agent")) {
            (id, agent) if id.is_empty() == agent.is_empty() => return Err(hub::Error { code: "bad_request", message: "give session_id (a session's inbox) or agent (an outside agent's, e.g. grok)".into() }),
            (id, _) if !id.is_empty() => text(hub::inbox(shared, &id, b("include_read"))?),
            (_, agent) => text(hub::agent_inbox(&agent, b("include_read"))?),
        },
        "get_attachment" => {
            let index = n("index").unwrap_or(0) as usize;
            let att = if s("agent").is_empty() { hub::attachment(shared, &need("session_id")?, &need("message_id")?, index)? } else { hub::agent_attachment(&s("agent"), &need("message_id")?, index)? };
            if att.mime.starts_with("image/") {
                vec![json!({"type": "image", "data": att.data, "mimeType": att.mime})]
            } else {
                let name = if att.name.is_empty() { "attachment".to_string() } else { att.name.clone() };
                vec![json!({"type": "resource", "resource": {"uri": format!("agent-signals://attachment/{name}"), "mimeType": if att.mime.is_empty() { "application/octet-stream" } else { &att.mime }, "blob": att.data}})]
            }
        }
        "supervise" | "unsupervise" | "subscribe" | "unsubscribe" => {
            let session = hub::session(shared, &need("session_id")?)?;
            let supervisor = a.get("subscriber").or_else(|| a.get("supervisor")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from).ok_or_else(|| hub::err("bad_request", "subscriber is required"))?;
            let on = name == "supervise" || name == "subscribe";
            // "question" is a turn that ended with a question: the "finished" event, its report says so.
            let mut kinds: Vec<String> = match a.get("events").and_then(Value::as_array) {
                Some(list) if name == "subscribe" => list.iter().filter_map(Value::as_str).map(|k| if k == "question" { "finished".to_string() } else { k.to_string() }).collect(),
                _ => DEFAULT_EVENTS.iter().map(|k| k.to_string()).collect(),
            };
            kinds.sort();
            kinds.dedup();
            if let Some(bad) = kinds.iter().find(|k| !ALL_EVENTS.contains(&k.as_str())) {
                return Err(hub::err("bad_request", format!("unknown event {bad}; events are {}", ALL_EVENTS.join(", "))));
            }
            let mut st = shared.lock().unwrap();
            let ids: Vec<u32> = st.rules.iter().filter(|r| (r.session == session.session_id || r.session.eq_ignore_ascii_case(&session.name)) && r.action.message.as_deref() == Some(supervisor.as_str())).map(|r| r.id).collect();
            for id in ids {
                st.remove_rule(id);
            }
            if on {
                for on in &kinds {
                    st.add_rule(crate::state::Rule {
                        id: 0,
                        // By id: the session's name can change (a new one is named after its first prompt).
                        session: session.session_id.clone(),
                        on: on.clone(),
                        action: crate::state::Action { message: Some(supervisor.clone()), ..Default::default() },
                        once: false,
                        min_busy_s: 0.0,
                    });
                }
            }
            text(json!({"session_id": session.session_id, "name": session.name, "subscriber": supervisor, "subscribed": on, "events": if on { kinds } else { Vec::new() }}))
        }
        "start_session" => {
            let (allowed, mode) = {
                let st = shared.lock().unwrap();
                (st.allow_start, st.start_mode.clone())
            };
            if !allowed {
                return Err(hub::Error { code: "not_allowed", message: "Starting sessions is off; the user turns it on in Agent Signals Settings (Let agents start sessions).".into() });
            }
            let codex = match s("agent").as_str() {
                "" | "claude" => false,
                "codex" => true,
                other => return Err(hub::Error { code: "bad_request", message: format!("agent must be claude or codex, not {other}") }),
            };
            let prompt = need("prompt")?;
            let cwd = Some(s("cwd")).filter(|c| !c.is_empty()).unwrap_or_else(|| crate::platform::home_dir().to_string_lossy().into_owned());
            if !std::path::Path::new(&cwd).is_dir() {
                return Err(hub::Error { code: "bad_request", message: format!("no such folder: {cwd}") });
            }
            let before: std::collections::HashSet<String> = hub::sessions(shared).into_iter().map(|x| x.session_id).collect();
            let launch_name = s("name");
            crate::restore::start(codex, &cwd, &prompt, &launch_name, &mode).map_err(|e| hub::Error { code: "start_failed", message: e })?;
            // The new session shows up once its tool writes its session file: a few seconds.
            let end = std::time::Instant::now() + Duration::from_secs(30);
            while std::time::Instant::now() < end {
                std::thread::sleep(Duration::from_millis(500));
                let mut candidates = hub::sessions(shared).into_iter().filter(|x| !before.contains(&x.session_id)
                    && launch_matches(codex, &cwd, &launch_name, x.agent, x.place, &x.cwd, &x.name));
                if let (Some(new), None) = (candidates.next(), candidates.next()) {
                    return Ok(text(json!({"state": "started", "session": new, "permission_mode": mode})));
                }
            }
            text(json!({"state": "starting", "permission_mode": mode, "note": "started, not listed yet; call list_sessions in a few seconds"}))
        }
        "set_note" => {
            let session = hub::session(shared, &need("session_id")?)?;
            let mut st = shared.lock().unwrap();
            let key = session.name.to_lowercase();
            if s("text").is_empty() {
                st.notes.remove(&key);
            } else {
                st.notes.insert(key, s("text"));
            }
            st.version += 1;
            text(json!({"ok": true}))
        }
        _ => return Err(hub::Error { code: "unknown_tool", message: format!("no tool {name}") }),
    })
}

fn tools() -> Value {
    let id = json!({"type": "string", "description": "session_id from list_sessions (a unique session name also works)"});
    let ro = json!({"readOnlyHint": true});
    json!([
        {"name": "list_sessions", "title": "List sessions", "annotations": ro,
         "description": "Claude Code and Codex sessions on this computer: session_id, name, agent (claude|codex), status (busy|background|idle|waiting|question|closed), waiting_for (or the question asked), cwd, title, note, since_ms, place (terminal|claude-app|codex-app|vscode|background|closed), pid (synthetic for Codex), connected (for Codex, observed MCP call through live bridge), transcript path, unread mailbox count.",
         "inputSchema": {"type": "object", "properties": {"include_closed": {"type": "boolean", "description": "also sessions that are closed but remembered"}}}},
        {"name": "list_agents", "description": "Outside agents (Grok and others, not Claude Code or Codex sessions) that have a mailbox here: their names, to use as to_agent in send_message.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "get_session", "title": "Get session", "annotations": ro, "description": "One session's details.",
         "inputSchema": {"type": "object", "properties": {"session_id": id}, "required": ["session_id"]}},
        {"name": "read_messages", "title": "Read conversation", "annotations": ro,
         "description": "A session's conversation: prompts the user typed and the agent's replies, oldest first. Without since: the newest `limit`. Pass next_cursor back as since to get only what is new. Codex progress notes have commentary=true.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "since": {"type": "integer", "description": "cursor (next_cursor or a message id)"}, "limit": {"type": "integer", "default": 20, "maximum": hub::MAX_LIMIT}, "include_images": {"type": "boolean", "description": "return pasted images as image content"}}, "required": ["session_id"]}},
        {"name": "search_messages", "title": "Search conversations", "annotations": ro,
         "description": "Messages containing the text (any case), newest first; in one session or in all of them.",
         "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "session_id": id, "limit": {"type": "integer", "default": 20}}, "required": ["query"]}},
        {"name": "wait_for_reply", "title": "Wait for reply", "annotations": ro,
         "description": "Short wait: returns when the session writes a reply after the cursor, its turn ends (idle, waiting, question, closed), or timeout_s passes (default 10, max 30). Returns next_cursor: call again with it to keep waiting. Polling read_messages with since=next_cursor works too.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "after": {"type": "integer", "description": "cursor; default: now"}, "timeout_s": {"type": "integer", "default": DEFAULT_WAIT_S, "maximum": MAX_WAIT_S}}, "required": ["session_id"]}},
        {"name": "send_message", "title": "Send message",
         "description": "Leaves a message in a mailbox: a session's (session_id; shown on its row in Agent Signals) or an outside agent's (to_agent, e.g. grok). The receiver reads it with read_inbox. Returns message_id and state queued. The same idempotency_key sent again delivers once. Attachments up to 8 MB each; prefer path for files on this computer.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "to_agent": {"type": "string", "description": "an agent that is not a session here, e.g. grok"}, "text": {"type": "string"}, "from": {"type": "string", "description": "who sends it: your session_id, session name or agent name"}, "attachments": {"type": "array", "items": {"type": "object", "properties": {"name": {"type": "string"}, "mime": {"type": "string"}, "data": {"type": "string", "description": "base64"}, "path": {"type": "string", "description": "or a file on this computer"}}}}, "idempotency_key": {"type": "string"}}, "required": ["text"]}},
        {"name": "read_inbox", "title": "Read inbox",
         "description": "Messages left for a session (session_id) or for an outside agent (agent, e.g. grok); marks them read. Attachments come without content: fetch them with get_attachment. To answer a message, send_message with session_id = its from (a session's name or id), or to_agent for an outside agent. From \"your user (typed in Agent Signals)\": your own user typed it in the app's window (no agent can use that name); answer in your own chat.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "agent": {"type": "string"}, "include_read": {"type": "boolean"}}}},
        {"name": "wait_for_inbox", "title": "Wait for a message", "annotations": ro,
         "description": "Blocks until an unread message newer than after_ms is in a mailbox (session_id, or agent for an outside agent), or timeout_s passes (default 10, max 30); woken the moment a message is sent, no polling. Returns reason (message|timeout), the new messages (not marked read, attachments without content) and last_ms: pass it as after_ms to wait for the next ones. A Claude Code session can be woken by running `agentsignals watch-inbox <its session name>` in the background (Monitor): it prints one line per new message.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "agent": {"type": "string"}, "after_ms": {"type": "integer", "description": "only messages sent after this (last_ms of the previous call); default 0"}, "timeout_s": {"type": "integer", "default": DEFAULT_WAIT_S, "maximum": MAX_WAIT_S}}}},
        {"name": "get_attachment", "title": "Get attachment", "annotations": ro,
         "description": "An attachment of a mailbox message, as image or file content.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "agent": {"type": "string", "description": "instead of session_id, for an outside agent's message"}, "message_id": {"type": "string"}, "index": {"type": "integer", "default": 0}}, "required": ["message_id"]}},
        {"name": "subscribe", "description": "Makes subscriber (an outside agent's name such as grok, or a session_id) get a message in its inbox at each of this session's status changes in events: finished (turn ended, also with a question), tasks_done (an idle session's background tasks all ended), waiting (permission or input prompt), resumed (works again), closed. Default: all but resumed. Each message has the session's status, waiting_for, background_tasks and the end of its last answer. Done by Agent Signals itself, no help from the watched agent; kept across restarts; delivered like any message (with the delivery hooks on, also to a session that does not watch its inbox).", "inputSchema": {"type": "object", "required": ["session_id", "subscriber"], "properties": {"session_id": id, "subscriber": {"type": "string"}, "events": {"type": "array", "items": {"type": "string", "enum": ["finished", "question", "tasks_done", "waiting", "resumed", "closed"]}}}}},
        {"name": "unsubscribe", "description": "Stops the messages subscribe (or supervise) started for this session and subscriber.", "inputSchema": {"type": "object", "required": ["session_id", "subscriber"], "properties": {"session_id": id, "subscriber": {"type": "string"}}}},
        {"name": "supervise", "description": "subscribe with the default events; supervisor is the subscriber.", "inputSchema": {"type": "object", "required": ["session_id", "supervisor"], "properties": {"session_id": id, "supervisor": {"type": "string"}}}},
        {"name": "unsupervise", "description": "Same as unsubscribe.", "inputSchema": {"type": "object", "required": ["session_id", "supervisor"], "properties": {"session_id": id, "supervisor": {"type": "string"}}}},
        {"name": "start_session", "description": "Starts a new Claude Code (agent claude, default) or Codex (agent codex) session in a new terminal tab, with prompt as its first message, in cwd (default: the user's home folder). Only when the user allowed it in Agent Signals Settings; the session runs in the permission mode the user chose there. Waits up to 30 s for the session to appear and returns it (state started), else state starting.", "inputSchema": {"type": "object", "required": ["prompt"], "properties": {"agent": {"type": "string", "enum": ["claude", "codex"]}, "prompt": {"type": "string"}, "cwd": {"type": "string"}, "name": {"type": "string", "description": "session name (Claude Code)"}}}},
        {"name": "set_note", "title": "Set note",
         "description": "A line shown under the session's row in Agent Signals; empty text clears it.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "text": {"type": "string"}}, "required": ["session_id"]}}
    ])
}

/// `agentsignals mcp`: an MCP server on standard input and output for clients that start their
/// servers as a command. Each JSON-RPC line goes to the running app's /mcp with the token from
/// the app's data folder; the answer comes back unchanged. Logs only on stderr.
pub fn bridge() {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut registered = false;
    for line in stdin.lock().lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        // Started by a Claude Code session: tell Agent Signals that session's inbox, so it can be
        // woken without the delivery hooks (macOS cannot read another process's environment).
        if !registered {
            registered = register_parent_inbox();
        }
        let id = serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("id").cloned());
        let answer = match forward(&line) {
            Ok(Some(body)) => body,
            Ok(None) => continue,
            Err(message) => match id {
                // A notification gets no answer, not even an error.
                None => {
                    eprintln!("agentsignals mcp: {message}");
                    continue;
                }
                Some(id) => rpc_error(id, -32000, &message).to_string(),
            },
        };
        if writeln!(stdout, "{}", answer.replace('\n', " ")).and_then(|_| stdout.flush()).is_err() {
            return;
        }
    }
}

/// `agentsignals watch-inbox <session or agent>`: prints one line for each message that arrives in
/// that mailbox, as it arrives (the app wakes it), and keeps watching. For agents whose client can
/// be woken by a command's output (Claude Code's Monitor, a background shell). `--agent` watches
/// an outside agent's mailbox.
pub fn watch_inbox(args: &[String]) {
    use std::io::Write;
    let agent = args.iter().any(|a| a == "--agent");
    // --once: ends after the first message(s), for a background command that tells its agent when it ends.
    let once = args.iter().any(|a| a == "--once");
    let Some(who) = args.iter().find(|a| !a.starts_with("--")) else {
        eprintln!("usage: agentsignals watch-inbox [--once] <session name or id> | --agent <name>");
        std::process::exit(2);
    };
    let key = if agent { "agent" } else { "session_id" };
    // Messages already waiting when it starts are announced too.
    let mut after = 0u64;
    let mut down = false;
    loop {
        let call = |name: &str, extra: Value| {
            let mut a = json!({key: who});
            if let (Some(a), Some(e)) = (a.as_object_mut(), extra.as_object()) {
                a.extend(e.clone());
            }
            let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": a}}).to_string();
            forward(&line).and_then(|b| b.ok_or_else(|| "no answer".to_string())).and_then(|b| {
                let v: Value = serde_json::from_str(&b).map_err(|e| e.to_string())?;
                let r = &v["result"];
                let t = r["content"][0]["text"].as_str().unwrap_or("{}");
                let inner: Value = serde_json::from_str(t).unwrap_or(Value::Null);
                if r["isError"].as_bool() == Some(true) { Err(inner["message"].as_str().unwrap_or(t).to_string()) } else { Ok(inner) }
            })
        };
        match call("wait_for_inbox", json!({"timeout_s": MAX_WAIT_S, "after_ms": after})) {
            Err(e) => {
                if !down {
                    eprintln!("agentsignals watch-inbox: {e}");
                    down = true;
                }
                // The app is closed or restarting: try again a little later.
                std::thread::sleep(Duration::from_secs(5));
            }
            Ok(v) => {
                down = false;
                after = v["last_ms"].as_u64().unwrap_or(after);
                for l in v["messages"].as_array().into_iter().flatten() {
                    let text: String = l["text"].as_str().unwrap_or("").chars().take(300).collect();
                    let files = l["attachments"].as_array().map_or(0, Vec::len);
                    let files = if files > 0 { format!(" [{files} attachment(s)]") } else { String::new() };
                    println!("📨 from {}: {}{files}  (read_inbox to read it)", l["from"].as_str().unwrap_or("?"), text.replace('\n', " "));
                    let _ = std::io::stdout().flush();
                }
                if once && v["messages"].as_array().is_some_and(|m| !m.is_empty()) {
                    return;
                }
            }
        }
    }
}

/// One message to the app: its answer, `None` for an accepted notification.
/// Connects to the app; when it is not running, starts it (once per bridge) and waits for it, so a
/// session opened before Agent Signals still gets connected.
fn connect() -> std::result::Result<(std::net::TcpStream, String), String> {
    static LAUNCHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let hook = HOOK.load(std::sync::atomic::Ordering::SeqCst);
    let path = crate::state::data_dir().join("mcp-token");
    let addr = (std::net::Ipv4Addr::LOCALHOST, crate::http::PORT).into();
    let end = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(s) = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
            let token = std::fs::read_to_string(&path).map_err(|_| format!("no Agent Signals token at {}", path.display()))?;
            return Ok((s, token));
        }
        // A hook runs on every turn: it never starts the app, nor waits for it.
        if hook {
            return Err("Agent Signals is not running".into());
        }
        // ponytail: two bridges starting at the same second may both launch the app; the second
        // copy cannot take the port. A single-instance lock in the app fixes it if it shows up.
        if !LAUNCHED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            crate::platform::launch_app().map_err(|e| format!("Agent Signals is not running and could not be started: {e}"))?;
        }
        if std::time::Instant::now() >= end {
            return Err("Agent Signals is not running: start the app, then try again".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Status changes a subscription can name, and the ones supervise and subscribe take by default.
const ALL_EVENTS: [&str; 5] = ["finished", "tasks_done", "waiting", "resumed", "closed"];
const DEFAULT_EVENTS: [&str; 4] = ["finished", "tasks_done", "waiting", "closed"];

/// Set by `agentsignals hook`: no app launch, and not counted as an agent's bridge.
static HOOK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `agentsignals hook <stop|prompt|start>`: a Claude Code or Codex hook. Reads the hook's JSON on standard
/// input, takes the session's unread messages from the running app (marking them read) and prints
/// what hands them over; prints nothing when there are none or the app is not running.
pub fn hook(kind: &str) {
    use std::io::Read;
    HOOK.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    if kind == "permission" {
        // Nothing printed (the app does not run, the terminal answered): Claude Code's own prompt decides.
        if let Ok(Some(answer)) = post("/permission", &input, None) && answer.trim() != "null" {
            println!("{answer}");
        }
        return;
    }
    let id = serde_json::from_str::<Value>(&input).ok().and_then(|v| v["session_id"].as_str().map(String::from)).unwrap_or_default();
    if id.is_empty() {
        return;
    }
    // The session's Claude Code inbox: Agent Signals posts new messages there, which starts a
    // turn in an idle session (Claude Code's cross-session messaging).
    if let Ok(socket) = std::env::var("CLAUDE_CODE_MESSAGING_SOCKET") {
        let token = std::env::var("CLAUDE_CODE_MESSAGING_TOKEN").unwrap_or_default();
        let reg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "register_inbox", "arguments": {"session_id": id, "socket": socket, "token": token}}}).to_string();
        let _ = forward(&reg);
    }
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "read_inbox", "arguments": {"session_id": id}}}).to_string();
    let Ok(Some(body)) = forward(&line) else { return };
    let Ok(v) = serde_json::from_str::<Value>(&body) else { return };
    if v["result"]["isError"].as_bool() == Some(true) {
        return;
    }
    let inner: Value = serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap_or("{}")).unwrap_or(Value::Null);
    let messages = inner["messages"].as_array().cloned().unwrap_or_default();
    if let Some(out) = crate::hooks::output(kind, &messages) {
        println!("{out}");
    }
}

fn forward(line: &str) -> std::result::Result<Option<String>, String> {
    // wait_for_reply waits up to MAX_WAIT_S.
    post("/mcp", line, Some(Duration::from_secs(MAX_WAIT_S + 15)))
}

fn post(path: &str, line: &str, wait: Option<Duration>) -> std::result::Result<Option<String>, String> {
    use std::io::{Read, Write};
    let (mut s, token) = connect()?;
    let _ = s.set_read_timeout(wait);
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{}Authorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{line}",
        if HOOK.load(std::sync::atomic::Ordering::SeqCst) { String::new() } else { format!("X-AgentSignals-Bridge: {}\r\n", std::process::id()) },
        token.trim(),
        line.len()
    );
    s.write_all(request.as_bytes()).map_err(|e| format!("Agent Signals did not take the request: {e}"))?;
    let mut answer = Vec::new();
    s.read_to_end(&mut answer).map_err(|e| format!("Agent Signals did not answer: {e}"))?;
    let answer = String::from_utf8_lossy(&answer);
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
    let status = head.split_whitespace().nth(1).unwrap_or("");
    match status {
        "200" => Ok(Some(body.to_string())),
        "202" => Ok(None),
        "401" => Err("Agent Signals rejected the token: restart Agent Signals (or delete the mcp-token file and restart it to make a new one)".into()),
        "" => Err("Agent Signals closed the connection without an answer; an older version without MCP may be running".into()),
        s => Err(format!("Agent Signals answered HTTP {s}: {}", body.trim())),
    }
}

/// Registers the inbox of the Claude Code session that started this bridge; true when done or
/// when there is nothing to register.
fn register_parent_inbox() -> bool {
    let Ok(socket) = std::env::var("CLAUDE_CODE_MESSAGING_SOCKET") else { return true };
    let token = std::env::var("CLAUDE_CODE_MESSAGING_TOKEN").unwrap_or_default();
    let Some(ppid) = crate::platform::parent_pid(std::process::id()) else { return true };
    let path = crate::platform::home_dir().join(".claude").join("sessions").join(format!("{ppid}.json"));
    let id = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["sessionId"].as_str().map(String::from));
    let Some(id) = id else { return true };
    let reg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "register_inbox", "arguments": {"session_id": id, "socket": socket, "token": token}}}).to_string();
    forward(&reg).is_ok()
}
