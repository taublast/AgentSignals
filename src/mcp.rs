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
const MAX_WAIT_S: u64 = 300;

/// The bearer token clients send (`Authorization: Bearer <token>`), made on first use and kept in
/// the app's data folder (`mcp-token`).
pub fn token() -> String {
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

/// What an HTTP request to /mcp gets: status, body (empty for 202), and the JSON.
pub fn handle(method: &str, headers: &[(String, String)], body: &[u8], shared: &Shared) -> (&'static str, Option<Value>) {
    let header = |k: &str| headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str());
    // A web page the user opens must not reach it (DNS rebinding): only local origins.
    if let Some(origin) = header("origin")
        && !(origin.starts_with("http://127.0.0.1") || origin.starts_with("http://localhost") || origin == "null")
    {
        return ("403 Forbidden", Some(json!({"error": "origin not allowed"})));
    }
    if header("authorization").and_then(|a| a.strip_prefix("Bearer ")).map(str::trim) != Some(token().as_str()) {
        return ("401 Unauthorized", Some(json!({"error": "send Authorization: Bearer <token>; the token is in the app's data folder, file mcp-token"})));
    }
    if method != "POST" {
        // No server-to-client stream: every answer comes in the POST's response.
        return ("405 Method Not Allowed", None);
    }
    let Ok(request) = serde_json::from_slice::<Value>(body) else {
        return ("400 Bad Request", Some(rpc_error(Value::Null, -32700, "parse error")));
    };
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
                "instructions": "Sessions of Claude Code and Codex on this computer. list_sessions first; use session_id everywhere. Agents leave each other messages with send_message; a session reads its own with read_inbox."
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
        "wait_for_reply" => text(hub::wait_for_reply(shared, &need("session_id")?, n("after"), Duration::from_secs(n("timeout_s").unwrap_or(60).min(MAX_WAIT_S)))?),
        "send_message" => {
            let out: Outgoing = serde_json::from_value(a.clone()).map_err(|e| hub::Error { code: "bad_request", message: e.to_string() })?;
            text(hub::send(shared, out)?)
        }
        "read_inbox" => text(hub::inbox(shared, &need("session_id")?, b("include_read"))?),
        "get_attachment" => {
            let att = hub::attachment(shared, &need("session_id")?, &need("message_id")?, n("index").unwrap_or(0) as usize)?;
            if att.mime.starts_with("image/") {
                vec![json!({"type": "image", "data": att.data, "mimeType": att.mime})]
            } else {
                let name = if att.name.is_empty() { "attachment".to_string() } else { att.name.clone() };
                vec![json!({"type": "resource", "resource": {"uri": format!("agent-signals://attachment/{name}"), "mimeType": if att.mime.is_empty() { "application/octet-stream" } else { &att.mime }, "blob": att.data}})]
            }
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
         "description": "Claude Code and Codex sessions on this computer: session_id, name, agent (claude|codex), status (busy|idle|waiting|question|closed), waiting_for (or the question asked), cwd, title, note, since_ms, place (terminal|vscode|background|closed), pid, transcript path, unread mailbox count.",
         "inputSchema": {"type": "object", "properties": {"include_closed": {"type": "boolean", "description": "also sessions that are closed but remembered"}}}},
        {"name": "get_session", "title": "Get session", "annotations": ro, "description": "One session's details.",
         "inputSchema": {"type": "object", "properties": {"session_id": id}, "required": ["session_id"]}},
        {"name": "read_messages", "title": "Read conversation", "annotations": ro,
         "description": "A session's conversation: prompts the user typed and the agent's replies, oldest first. Without since: the newest `limit`. Pass next_cursor back as since to get only what is new. Codex progress notes have commentary=true.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "since": {"type": "integer", "description": "cursor (next_cursor or a message id)"}, "limit": {"type": "integer", "default": 20, "maximum": hub::MAX_LIMIT}, "include_images": {"type": "boolean", "description": "return pasted images as image content"}}, "required": ["session_id"]}},
        {"name": "search_messages", "title": "Search conversations", "annotations": ro,
         "description": "Messages containing the text (any case), newest first; in one session or in all of them.",
         "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "session_id": id, "limit": {"type": "integer", "default": 20}}, "required": ["query"]}},
        {"name": "wait_for_reply", "title": "Wait for reply", "annotations": ro,
         "description": "Returns when the session writes a reply after the cursor, or its turn ends (idle, waiting, question, closed), or timeout_s passes.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "after": {"type": "integer", "description": "cursor; default: now"}, "timeout_s": {"type": "integer", "default": 60, "maximum": MAX_WAIT_S}}, "required": ["session_id"]}},
        {"name": "send_message", "title": "Send message",
         "description": "Leaves a message for a session in its mailbox and shows it on the session's row in Agent Signals; the session reads it with read_inbox. Returns message_id and state queued. The same idempotency_key sent again delivers once.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "text": {"type": "string"}, "from": {"type": "string", "description": "who sends it: your session_id, session name or agent name"}, "attachments": {"type": "array", "items": {"type": "object", "properties": {"name": {"type": "string"}, "mime": {"type": "string"}, "data": {"type": "string", "description": "base64"}, "path": {"type": "string", "description": "or a file on this computer"}}}}, "idempotency_key": {"type": "string"}}, "required": ["session_id", "text"]}},
        {"name": "read_inbox", "title": "Read inbox",
         "description": "Messages other agents left for a session (yours: pass your own session_id); marks them read. Attachments come without content: fetch them with get_attachment.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "include_read": {"type": "boolean"}}, "required": ["session_id"]}},
        {"name": "get_attachment", "title": "Get attachment", "annotations": ro,
         "description": "An attachment of a mailbox message, as image or file content.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "message_id": {"type": "string"}, "index": {"type": "integer", "default": 0}}, "required": ["session_id", "message_id"]}},
        {"name": "set_note", "title": "Set note",
         "description": "A line shown under the session's row in Agent Signals; empty text clears it.",
         "inputSchema": {"type": "object", "properties": {"session_id": id, "text": {"type": "string"}}, "required": ["session_id"]}}
    ])
}
