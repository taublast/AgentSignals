//! A session's chat at the right of the list: the whole conversation as it goes on, what you typed at the
//! right, the agent's words at the left, its tool work folded into a line, messages of other agents as
//! cards, and what it needs from you above the field.
// ponytail: Codex sessions ask in their terminal only.

use super::*;
use crate::ask::{self, Request};
use crate::gallery::Talk;
use serde_json::Value;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::sync::atomic::Ordering::Relaxed;

/// How much of a conversation's end is read first when it opens, and how many pieces are enough: pictures
/// in it can fill megabytes, then more is read.
// ponytail: what was said before those pieces is not shown; read on from there if anyone scrolls that far.
const TAIL: u64 = 6 * 1024 * 1024;
const ENOUGH: usize = 400;
/// How many pieces the list shows first, and how many more each time. All are measured, so that the end is the end.
const PAGE: usize = 80;

#[derive(Clone, Debug, PartialEq)]
pub enum By {
    You,
    Agent,
    /// Another agent, by its name.
    Peer(String),
    /// Tool work between two texts: a kind and what it was, for each step.
    Work(Vec<(Tool, String)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Ran,
    Edited,
    Read,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub by: By,
    pub text: String,
    pub at_ms: u64,
}

#[derive(Default)]
pub struct Convo {
    pub of: Option<Talk>,
    pub pieces: Vec<Piece>,
    /// The first one the list shows.
    start: usize,
    ready: bool,
    /// How many of the last pieces are messages of `app.waits`: written here, not in the conversation yet.
    own: usize,
    /// The pieces shown whole, by their place.
    open: std::collections::HashSet<usize>,
    /// Your message it was opened at, where that stands, and where what came after its answer begins, with how
    /// many texts that is.
    mark: Option<Mark>,
    marked: Option<usize>,
    later: Option<(usize, usize)>,
    pub list: Handle<SkiaLayout>,
    pub scroll: Handle<SkiaScroll>,
}

/// A message of yours to open the chat at: its time, its answer's, and where it stands in the file.
pub struct Mark {
    pub at_ms: u64,
    pub answer_ms: Option<u64>,
    pub from: u64,
}

impl Convo {
    /// The marked message has its answer now.
    pub fn answered(&mut self, at_ms: u64, answer_ms: Option<u64>) {
        if let Some(mark) = self.mark.as_mut().filter(|m| m.at_ms == at_ms && m.answer_ms != answer_ms) {
            mark.answer_ms = answer_ms;
            self.find_mark();
        }
    }

    /// Where the marked message stands, and how many texts came after its answer.
    #[cfg(test)]
    pub fn place(&self) -> (Option<usize>, usize) {
        (self.marked, self.later.map_or(0, |l| l.1))
    }

    fn find_mark(&mut self) {
        let pieces = &self.pieces[..self.pieces.len() - self.own];
        let find = |by: By, at_ms: u64| pieces.iter().rposition(|p| p.by == by && p.at_ms == at_ms);
        self.marked = self.mark.as_ref().and_then(|m| find(By::You, m.at_ms));
        self.later = self.mark.as_ref().and_then(|m| find(By::Agent, m.answer_ms?)).map(|at| (at + 1, pieces[at + 1..].iter().filter(|p| p.by == By::Agent).count())).filter(|l| l.1 > 0);
    }
}

/// A message written here, from Enter until the conversation has it.
pub struct Wait {
    piece: Piece,
    /// Its id once it is handed over.
    pub id: Option<String>,
}

/// The messages on their way, by session.
pub type Waits = std::collections::HashMap<String, Vec<Wait>>;

/// The user wrote `text`: it shows in the chat at once.
pub fn wrote(app: &mut App, cx: &mut Cx, id: &str, text: &str) {
    // On from here: what the chat was opened at is the past.
    app.convo.mark = None;
    app.convo.find_mark();
    app.waits.entry(id.into()).or_default().push(Wait { piece: Piece { by: By::You, text: text.into(), at_ms: state::now_ms() }, id: None });
    if app.map.side == map::Side::Chat {
        refresh(app, cx);
        end(app, cx, 220.0);
    }
}

/// The newest message on its way to a session.
pub fn on_its_way<'a>(app: &'a App, id: &str) -> Option<&'a Piece> {
    let wait = app.waits.get(id)?.last()?;
    let read = wait.id.as_ref().is_some_and(|id| app.map.has_read(id));
    Some(&wait.piece).filter(|p| !read || app.now.saturating_sub(p.at_ms) < 60_000)
}

/// It was handed over (its id), or not (None): then it goes back to the field.
pub fn handed(app: &mut App, to: &str, text: &str, id: Option<&str>) {
    let Some(list) = app.waits.get_mut(to) else { return };
    let Some(at) = list.iter().position(|w| w.id.is_none() && w.piece.text == text) else { return };
    match id {
        Some(id) => list[at].id = Some(id.into()),
        None => drop(list.remove(at)),
    }
}

/// Drops the messages the conversation has by now, each for one of its own.
fn arrived(waits: &mut Vec<Wait>, pieces: &[Piece]) {
    let plain = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut seen: Vec<(String, u64)> = pieces.iter().filter(|p| p.by == By::You).map(|p| (plain(&p.text), p.at_ms)).collect();
    waits.retain(|w| {
        let text = plain(&w.piece.text);
        let found = seen.iter().position(|(t, at)| *t == text && at + 2000 >= w.piece.at_ms);
        found.map(|i| seen.remove(i)).is_none()
    });
}

/// The message on its way at this place of the chat.
fn waiting(app: &App, index: usize) -> Option<&Wait> {
    let first = app.convo.pieces.len() - app.convo.own;
    app.waits.get(&app.convo.of.as_ref()?.0)?.get(index.checked_sub(first)?)
}

/// What stands below a message on its way.
fn way(app: &App, index: usize) -> Option<&'static str> {
    let wait = waiting(app, index).filter(|w| !w.id.as_ref().is_some_and(|id| app.map.has_read(id)))?;
    Some(if wait.id.is_some() { tr("unread") } else { tr("Sending…") })
}

/// The reader's turn and what it read since the last look: the pieces so far, whole.
static NEWS: Mutex<(u64, Option<Vec<Piece>>)> = Mutex::new((0, None));

// ---------------------------------------------------------------- reading

/// Adds a line of a Codex rollout. Newer Codex writes every item once it is complete, older ones two events.
fn add_codex(list: &mut Vec<Piece>, line: &str) {
    if ![r#""type":"item_completed""#, r#""type":"user_message""#, r#""type":"agent_message""#].iter().any(|k| line.contains(k)) {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else { return };
    let at_ms = v["timestamp"].as_str().and_then(answers::epoch_ms).unwrap_or(0);
    let item = &v["payload"]["item"];
    let words = || item["content"].as_array().into_iter().flatten().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n");
    let text = |k: &str| item[k].as_str().unwrap_or_default();
    let file = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
    match v["payload"]["type"].as_str() {
        Some("user_message") => return said(list, &Value::Null, v["payload"]["message"].as_str().unwrap_or_default(), false, at_ms),
        Some("agent_message") => return agent(list, v["payload"]["message"].as_str().unwrap_or_default(), at_ms),
        Some("item_completed") => {}
        _ => return,
    }
    match item["type"].as_str() {
        Some("UserMessage") => said(list, &Value::Null, &words(), false, at_ms),
        Some("AgentMessage") => agent(list, &words(), at_ms),
        Some("CommandExecution") => {
            let cmd = item["parsed_cmd"][0]["cmd"].as_str().or_else(|| item["command"].as_array().and_then(|c| c.last()).and_then(Value::as_str)).unwrap_or_default();
            work(list, (Tool::Ran, cmd.trim().lines().next().unwrap_or_default().into()), at_ms);
        }
        Some("FileChange") => for path in item["changes"].as_object().into_iter().flat_map(|c| c.keys()) {
            work(list, (Tool::Edited, file(path)), at_ms);
        },
        Some("ImageView") => work(list, (Tool::Read, file(text("path"))), at_ms),
        // Its messages from here: the user's, and other agents'.
        Some("McpToolCall") if text("tool") == "read_inbox" => {
            let inbox = item["result"]["content"][0]["text"].as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()).unwrap_or_default();
            for m in inbox["messages"].as_array().into_iter().flatten() {
                let from = m["from"].as_str().unwrap_or("an agent");
                list.push(Piece { by: if from == hub::USER { By::You } else { By::Peer(from.into()) }, text: m["text"].as_str().unwrap_or_default().trim().into(), at_ms });
            }
        }
        Some("McpToolCall") => work(list, (Tool::Other, text("tool").replace('_', " ")), at_ms),
        Some("Extension") => work(list, (Tool::Other, format!("{} {}", text("kind").replace('.', " "), text("query"))), at_ms),
        _ => {}
    }
}

fn agent(list: &mut Vec<Piece>, text: &str, at_ms: u64) {
    if !text.trim().is_empty() {
        list.push(Piece { by: By::Agent, text: text.trim().into(), at_ms });
    }
}

fn work(list: &mut Vec<Piece>, step: (Tool, String), at_ms: u64) {
    match list.last_mut() {
        Some(Piece { by: By::Work(steps), .. }) => steps.push(step),
        _ => list.push(Piece { by: By::Work(vec![step]), text: String::new(), at_ms }),
    }
}

/// Adds what a line of a conversation says: Claude Code's transcript or Codex's rollout.
pub fn add(list: &mut Vec<Piece>, line: &str) {
    if line.contains(r#""type":"event_msg""#) && line.contains(r#""payload":"#) {
        return add_codex(list, line);
    }
    let kind = |k: &str| line.contains(&format!(r#""type":"{k}""#));
    // What a tool gave back is most of the file (pictures too), and nobody said it.
    if kind("tool_result") || !(kind("user") || kind("assistant") || kind("queued_command")) {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else { return };
    let flag = |k: &str| v[k].as_bool().unwrap_or(false);
    if flag("isSidechain") || flag("isCompactSummary") {
        return;
    }
    let at_ms = v["timestamp"].as_str().and_then(answers::epoch_ms).unwrap_or(0);
    match v["type"].as_str() {
        Some("assistant") => {
            for part in v["message"]["content"].as_array().into_iter().flatten() {
                match part["type"].as_str() {
                    Some("text") => agent(list, part["text"].as_str().unwrap_or(""), at_ms),
                    Some("tool_use") => work(list, step(part["name"].as_str().unwrap_or(""), &part["input"]), at_ms),
                    _ => {}
                }
            }
        }
        // Typed while it worked.
        Some("attachment") => said(list, &v["attachment"]["origin"], v["attachment"]["prompt"].as_str().unwrap_or(""), flag("isMeta") || v["attachment"]["isMeta"] == true, at_ms),
        Some("user") => {
            let content = &v["message"]["content"];
            let text = match content.as_str() {
                Some(s) => s.to_string(),
                None => content.as_array().into_iter().flatten().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
            };
            said(list, &v["origin"], &text, flag("isMeta"), at_ms);
        }
        _ => {}
    }
}

/// Something said to the agent: typed by its user, from another agent, or Claude Code's own notes (left out).
fn said(list: &mut Vec<Piece>, origin: &Value, text: &str, meta: bool, at_ms: u64) {
    let mut push = |by: By, text: &str| {
        let text = text.trim();
        if !text.is_empty() {
            list.push(Piece { by, text: text.into(), at_ms });
        }
    };
    if origin["kind"] == "peer" {
        let body = origin["body"].as_str().unwrap_or(text);
        let body = body.split("<artifact-content-authored-by-others/>").next().unwrap_or(body);
        // Claude Code indents it by two.
        let body: Vec<&str> = body.lines().map(|l| l.strip_prefix("  ").unwrap_or(l)).collect();
        return push(By::Peer(origin["name"].as_str().unwrap_or("an agent").into()), &body.join("\n"));
    }
    // Handed over by Agent Signals' hooks: "From <name>:" and the text, one after another.
    if meta {
        let mut rest = text;
        while let Some(at) = rest.find("From ").filter(|_| text.contains("hook")) {
            let Some((name, body)) = rest[at + 5..].split_once(":\n") else { break };
            let end = body.find("\n\nFrom ").unwrap_or(body.len());
            let words = body[..end].trim_end_matches("(Answer in this chat, not with send_message.)");
            push(if name == hub::USER { By::You } else { By::Peer(name.into()) }, words);
            rest = &body[end..];
        }
        return;
    }
    // A paste comes between tags.
    let bare = text.replace("</pasted_content>", "");
    let bare = bare.split("<pasted_content").enumerate().map(|(n, part)| if n == 0 { part } else { part.split_once('>').map_or(part, |p| p.1) }).collect::<String>();
    let text = bare.trim();
    // Commands, their output and notes start with a tag or a bracket.
    if !["<", "[Request interrupted", "# AGENTS.md", "Agent Signals: new message", "Agent Signals: your user typed"].iter().any(|s| text.starts_with(s)) {
        push(By::You, text);
    }
}

/// A tool call as a person would say it.
fn step(name: &str, input: &Value) -> (Tool, String) {
    let text = |k: &str| input[k].as_str().unwrap_or("").trim();
    let file = |k: &str| text(k).rsplit(['/', '\\']).next().unwrap_or("").to_string();
    match name {
        "Bash" | "PowerShell" => {
            let words = if text("description").is_empty() { text("command").lines().next().unwrap_or("") } else { text("description") };
            (Tool::Ran, words.to_string())
        }
        "Edit" | "Write" | "NotebookEdit" => (Tool::Edited, file("file_path")),
        "Read" => (Tool::Read, file("file_path")),
        "Grep" | "Glob" => (Tool::Read, format!("Searched for {}", text("pattern"))),
        "SendMessage" if text("to").contains(':') => (Tool::Other, format!("Wrote to another agent: {}", text("summary"))),
        "SendMessage" => (Tool::Other, format!("Wrote to {}", text("to"))),
        "Agent" | "Task" => (Tool::Other, format!("Started a helper: {}", text("description"))),
        "Skill" => (Tool::Other, format!("Loaded skill {}", text("skill"))),
        _ => (Tool::Other, name.rsplit("__").next().unwrap_or(name).replace('_', " ")),
    }
}

/// A step as it is written, not as markdown, and not longer than a line or two.
fn plain(step: &str) -> String {
    let short: String = step.chars().take(140).collect();
    let more = if short.len() < step.len() { "…" } else { "" };
    let marks = |c: char| if r"\*_`[]#~|<>".contains(c) { vec!['\\', c] } else { vec![c] };
    short.chars().flat_map(marks).collect::<String>() + more
}

/// "Commands run: 6 · files changed: 2": no plurals to decline.
fn summary(steps: &[(Tool, String)]) -> String {
    let count = |tool| steps.iter().filter(|s| s.0 == tool).count();
    let some = |n: usize, words: fn(&str) -> String| (n > 0).then(|| words(&n.to_string()));
    let parts: Vec<String> = [
        some(count(Tool::Ran), |n| trf("commands run: {n}", &[("n", n)])),
        some(count(Tool::Edited), |n| trf("files changed: {n}", &[("n", n)])),
        some(count(Tool::Read), |n| trf("files read: {n}", &[("n", n)])),
        some(count(Tool::Other), |n| trf("other steps: {n}", &[("n", n)])),
    ].into_iter().flatten().collect();
    let words = parts.join(" · ");
    words.chars().take(1).flat_map(char::to_uppercase).chain(words.chars().skip(1)).collect()
}

/// Follows a session's conversation until another one is followed; `need` is a place in the file to read from
/// at least.
fn read(of: Option<&Talk>, need: Option<u64>) {
    let turn = {
        let mut news = NEWS.lock().unwrap();
        *news = (news.0 + 1, None);
        news.0
    };
    let Some((id, _, codex)) = of.cloned() else { return };
    if state::DEMO.load(Relaxed) {
        NEWS.lock().unwrap().1 = Some(demo::conversation(&id));
        return;
    }
    // Tests never read the conversations of whoever runs them.
    if cfg!(test) {
        NEWS.lock().unwrap().1 = Some(Vec::new());
        return;
    }
    std::thread::spawn(move || {
        let mut from = None;
        let mut pieces = Vec::new();
        // The newest part at once; what was said before follows when it is read.
        if need.is_none() && let Some(path) = pictures::conversation(&id, codex) {
            read_on(&path, &mut None, &mut pieces, TAIL);
            let mut news = NEWS.lock().unwrap();
            if news.0 == turn && !pieces.is_empty() {
                news.1 = Some(pieces.clone());
            }
        }
        while NEWS.lock().unwrap().0 == turn {
            if let Some(path) = pictures::conversation(&id, codex) {
                let first = from.is_none();
                if follow(&path, &mut from, &mut pieces, need) || first {
                    let mut news = NEWS.lock().unwrap();
                    if news.0 == turn {
                        news.1 = Some(pieces.clone());
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
    });
}

/// Reads the whole lines written since `from`; false when there are none.
fn follow(path: &std::path::Path, from: &mut Option<u64>, pieces: &mut Vec<Piece>, need: Option<u64>) -> bool {
    if from.is_some() {
        return read_on(path, from, pieces, 0);
    }
    let len = std::fs::metadata(path).map_or(0, |m| m.len());
    // One more: a read from the middle leaves out its first line.
    let mut tail = need.map_or(TAIL, |n| TAIL.max(len.saturating_sub(n) + 1));
    loop {
        (*from, *pieces) = (None, Vec::new());
        let read = read_on(path, from, pieces, tail);
        if !read || pieces.len() >= ENOUGH || tail >= len {
            return read;
        }
        tail *= 4;
    }
}

fn read_on(path: &std::path::Path, from: &mut Option<u64>, pieces: &mut Vec<Piece>, tail: u64) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let len = file.metadata().map_or(0, |m| m.len());
    let mut at = from.unwrap_or(len.saturating_sub(tail));
    if from.is_some() && at >= len || file.seek(SeekFrom::Start(at)).is_err() {
        return false;
    }
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    // The first line of a read from the middle is a part of one.
    let mut part = from.is_none() && at > 0;
    let before = at;
    while let Ok(n) = reader.read_until(b'\n', &mut line) {
        if line.last() != Some(&b'\n') {
            break;
        }
        at += n as u64;
        if !std::mem::take(&mut part) {
            add(pieces, &String::from_utf8_lossy(&line));
        }
        line.clear();
    }
    *from = Some(at);
    at > before
}

// ---------------------------------------------------------------- opening and following

/// "Chat" on the map and in a session's menu.
pub fn show(app: &mut App, cx: &mut Cx, of: Talk) {
    map::choose(app, of.clone());
    if app.map.side == map::Side::Chat {
        turn_to(app, cx, of);
    } else {
        begin(app, of, None);
        map::show(app, cx, map::Side::Chat);
    }
}

/// The chat at a message of yours.
pub fn show_at(app: &mut App, cx: &mut Cx, of: Talk, mark: Mark) {
    map::choose(app, of.clone());
    if app.map.side != map::Side::Chat {
        begin(app, of, Some(mark));
        return map::show(app, cx, map::Side::Chat);
    }
    if app.convo.of.as_ref().is_some_and(|t| t.0 == of.0) {
        app.convo.mark = Some(mark);
        app.convo.find_mark();
        if let Some(at) = app.convo.marked {
            if at < app.convo.start {
                app.convo.start = at;
                cx.items_reset(app.convo.list);
            }
            return cx.scroll_to_index(app.convo.scroll, at - app.convo.start, RelativePositionType::Start, 220.0);
        }
        // Further back than what was read.
        let mark = app.convo.mark.take();
        return turn(app, cx, of, mark);
    }
    turn(app, cx, of, Some(mark));
}

pub fn open(app: &mut App, cx: &mut Cx) {
    let Some(m) = app.menu.take() else { return };
    let found = match &m.closed {
        Some(id) => app.inactive(id).map(|s| (id.clone(), s.codex)),
        None => app.sessions.iter().find(|s| s.name == m.name).map(|s| (s.transcript_id().to_string(), s.codex)),
    };
    if let Some((id, codex)) = found {
        show(app, cx, (id, m.name, codex));
    }
}

fn begin(app: &mut App, of: Talk, mark: Option<Mark>) {
    read(Some(&of), mark.as_ref().map(|m| m.from));
    app.convo = Convo { of: Some(of), mark, ..Default::default() };
}

/// The open chat shows this session's.
pub fn turn_to(app: &mut App, cx: &mut Cx, of: Talk) {
    if app.convo.of.as_ref().is_some_and(|t| t.0 == of.0) {
        return;
    }
    turn(app, cx, of, None);
}

fn turn(app: &mut App, cx: &mut Cx, of: Talk, mark: Option<Mark>) {
    map::choose(app, of.clone());
    begin(app, of, mark);
    cx.remove(app.map.panel);
    let panel = panel(app);
    cx.add_child(app.map.grid, panel);
    refresh(app, cx);
}

pub fn left(app: &mut App) {
    read(None, None);
    chat::left(app);
    app.convo = Convo::default();
}

/// Back to the map when it was opened there, else away.
pub fn leave(app: &mut App, cx: &mut Cx) {
    let side = if app.map.waits() { map::Side::Map } else { map::Side::Chat };
    map::show(app, cx, side);
}

/// The open requests, by their session, each with the time it began to show.
pub type Asks = std::collections::HashMap<String, (Request, u64)>;

/// Looks for new requests and drops the answered ones.
pub fn look(app: &mut App) {
    let demo = state::DEMO.load(Relaxed);
    let mut asks = Asks::new();
    for s in &app.sessions {
        let found = if demo { demo::request(&s.id).filter(|_| s.status == "waiting") } else { ask::of(&s.id) };
        if let Some(request) = found {
            let since = app.asks.get(&s.id).filter(|a| a.0 == request).map_or_else(state::now_ms, |a| a.1);
            asks.insert(s.id.clone(), (request, since));
        }
    }
    app.asks = asks;
}

pub fn request<'a>(app: &'a App, s: &state::Session) -> Option<&'a Request> {
    app.asks.get(&s.id).map(|a| &a.0)
}

/// Shows what came. Who reads the end stays at the end; who reads further up is not moved.
pub fn refresh(app: &mut App, cx: &mut Cx) {
    if app.map.side != map::Side::Chat {
        return;
    }
    chat::follow(app, cx);
    let Some(id) = app.convo.of.as_ref().map(|t| t.0.clone()) else { return };
    let new = NEWS.lock().unwrap().1.take();
    let own = app.convo.own;
    let waits = app.waits.entry(id).or_default();
    // Read, but never written down as the user's: it does not stand at the end for good.
    waits.retain(|w| app.now.saturating_sub(w.piece.at_ms) < 60_000 || !w.id.as_ref().is_some_and(|id| app.map.has_read(id)));
    let shown = &app.convo.pieces[app.convo.pieces.len() - own..];
    if new.is_none() && (!app.convo.ready || shown.iter().eq(waits.iter().map(|w| &w.piece))) {
        return;
    }
    let mut new = new.unwrap_or_else(|| app.convo.pieces[..app.convo.pieces.len() - own].to_vec());
    arrived(waits, &new);
    new.extend(waits.iter().map(|w| w.piece.clone()));
    app.convo.own = waits.len();
    let old = std::mem::replace(&mut app.convo.pieces, new);
    let first = !std::mem::replace(&mut app.convo.ready, true);
    app.convo.find_mark();
    let now = app.convo.pieces.len();
    if first || now < old.len() || old.first() != app.convo.pieces.first() {
        app.convo.start = now.saturating_sub(PAGE).min(app.convo.marked.unwrap_or(now));
        cx.items_reset(app.convo.list);
        return match app.convo.marked {
            Some(at) => cx.scroll_to_index(app.convo.scroll, at - app.convo.start, RelativePositionType::Start, 0.0),
            None => end(app, cx, 0.0),
        };
    }
    let low = at_end(app, cx, old.len() - app.convo.start);
    // Work goes on growing in its line.
    let start = app.convo.start;
    for at in old.len().saturating_sub(own + 1).max(start)..old.len() {
        if old[at] != app.convo.pieces[at] {
            cx.items_changed(app.convo.list, at - start);
        }
    }
    if now > old.len() {
        cx.items_inserted(app.convo.list, old.len() - start, now - old.len());
    }
    if low {
        end(app, cx, 220.0);
    }
}

fn at_end(app: &App, cx: &mut Cx, count: usize) -> bool {
    cx.get_mut(app.convo.scroll).and_then(|s| s.visible_items()).is_none_or(|(_, last)| last + 1 >= count)
}

fn end(app: &mut App, cx: &mut Cx, ms: f32) {
    if let Some(last) = (app.convo.pieces.len() - app.convo.start).checked_sub(1) {
        cx.scroll_to_index(app.convo.scroll, last, RelativePositionType::End, ms);
    }
}

/// More of what was said before; the reader's place stays.
fn earlier(app: &mut App, cx: &mut Cx) {
    let more = app.convo.start.min(PAGE);
    app.convo.start -= more;
    cx.items_reset(app.convo.list);
    cx.scroll_to_index(app.convo.scroll, more, RelativePositionType::Start, 0.0);
}

/// Adds to the demo's conversation.
pub fn put(app: &mut App, cx: &mut Cx, by: By, text: &str) {
    let mut pieces = app.convo.pieces.clone();
    pieces.push(Piece { by, text: text.into(), at_ms: state::now_ms() });
    NEWS.lock().unwrap().1 = Some(pieces);
    refresh(app, cx);
    end(app, cx, 220.0);
}

/// Only this: a real click on a button of a card. Nothing else answers a request.
fn answer(app: &mut App, cx: &mut Cx, of: Talk, yes: bool, always: bool) {
    // A click meant for what was there a moment ago does not count for a request that just came in its place.
    if app.asks.get(&of.0).is_none_or(|a| state::now_ms().saturating_sub(a.1) < 600) {
        return;
    }
    let Some((request, _)) = app.asks.remove(&of.0) else { return };
    if !state::DEMO.load(Relaxed) {
        ask::answer(request.id, yes, always);
        return;
    }
    let id = Some(of.0);
    if app.convo.of.as_ref().map(|t| t.0.clone()) == id {
        put(app, cx, By::You, match (yes, always) {
            (true, false) => "Allowed once",
            (true, true) => "Allowed, also from now on",
            _ => "Denied",
        });
    }
    // The demo's agent goes on working.
    let mut st = app.shared.lock().unwrap();
    if let Some(s) = st.sessions.iter_mut().find(|s| Some(&s.id) == id.as_ref()) {
        (s.status, s.waiting_for, s.since_ms) = ("busy".into(), String::new(), state::now_ms());
    }
    st.version += 1;
    drop(st);
    cx.after(app.root, 1100.0, move |app: &mut App, cx| {
        if app.convo.of.as_ref().map(|t| t.0.clone()) != id {
            return;
        }
        if yes {
            put(app, cx, By::Work(vec![(Tool::Ran, "Tag 2.4 and push it".into())]), "");
            put(app, cx, By::Agent, "**2.4 is tagged and pushed.** The build has started, I'll tell you when the files are ready.");
        } else {
            put(app, cx, By::Agent, "OK, no tag yet. Everything stays ready on the release branch.");
        }
    });
}

// ---------------------------------------------------------------- the panel

fn session(app: &App) -> Option<&state::Session> {
    let id = &app.convo.of.as_ref()?.0;
    app.sessions.iter().find(|s| s.transcript_id() == id)
}

pub fn panel(app: &mut App) -> Build<SkiaShape> {
    let composer = chat::composer(app, false);
    let name = app.convo.of.as_ref().map_or(String::new(), |t| t.1.clone());
    let codex = app.convo.of.as_ref().is_some_and(|t| t.2);
    SkiaShape::new()
        .column(1)
        .fill()
        .background_color(hex(pal().bg))
        .accessibility_role(Aria::REGION)
        .accessibility_label(trf("Chat with {name}", &[("name", &name)]))
        .assign(&mut app.map.panel)
        .children(SkiaGrid::new().fill().column_definitions("1, *").row_definitions("Auto, 1, *, Auto, Auto").row_spacing(0).column_spacing(0).children((
            SkiaShape::new().fill().row_span(5).background_color(hex(pal().border)),
            SkiaGrid::new().column(1).fill_x().column_definitions("Auto, *, Auto, Auto").column_spacing(8).padding((16, 10, 10, 10)).children((
                tool_button(|_| ("←", tr("Agent map")))
                    .stroke_color(hex(pal().border))
                    .stroke_width(1.55)
                    .margin((0, 0, 4, 0))
                    .vertical_options(LayoutOptions::Center)
                    .is_visible(app.map.waits())
                    .on_tapped(|_me, app: &mut App, cx| leave(app, cx)),
                SkiaStack::new().column(1).margin((if app.map.waits() { 0.0 } else { -8.0 }, 0.0, 0.0, 0.0)).spacing(1).vertical_options(LayoutOptions::Center).children((
                    SkiaRow::new().spacing(6).children((
                        SkiaSvg::from_string(if codex { icons::CODEX } else { icons::ASTERISK }).width_request(12).height_request(12).vertical_options(LayoutOptions::Center).tint_color(hex(if codex { pal().text } else { 0xE88968 })),
                        label(&name, 16).text_color(hex(pal().text)).max_lines(1).vertical_options(LayoutOptions::Center).accessibility_role(Aria::HEADING),
                    )),
                    SkiaRow::new().spacing(6).children((
                        SkiaShape::new().width_request(8).height_request(8).corner_radius(4).vertical_options(LayoutOptions::Center).observe(|me, app: &App| {
                            me.set_background_color(session(app).map_or(hex(pal().idle), |s| status_color(&s.status)));
                        }),
                        label("", 12).text_color(hex(pal().text_soft)).max_lines(1).vertical_options(LayoutOptions::Center).accessibility_role(Aria::STATUS).observe(|me, app: &App| {
                            me.set_text(session(app).map_or(tr("closed").to_string(), |s| format!("{} · {}", status_words(s, false), state::age(app.now.saturating_sub(s.since_ms)))));
                        }),
                    )),
                )),
                tool_button(|_| ("↗", tr("Open terminal")))
                    .column(2)
                    .stroke_color(hex(pal().border))
                    .stroke_width(1.55)
                    .vertical_options(LayoutOptions::Center)
                    .observe(|me, app: &App| me.set_is_visible(session(app).is_some()))
                    .on_tapped(|_me, app: &mut App, _cx| terminal(app)),
                icon_button(icons::X, tr("Close the chat"), "", |app, cx| map::show(app, cx, map::Side::Chat)).column(3),
            )),
            SkiaShape::new().column(1).row(1).fill_x().height_request(1).background_color(hex(pal().border)),
            SkiaShape::new().column(1).row(2).fill().background_color(talk_color(false)).children((
                SkiaScroll::new()
                    .fill()
                    .track_index_position(RelativePositionType::End)
                    .assign(&mut app.convo.scroll)
                    .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
                    .scroll_bar_thumb_color(hex(pal().scroll_thumb))
                    .scroll_bar_track_color(Color::new(pal().scroll_track))
                    .content(SkiaStack::new().spacing(0).children((
                        tool_button(|_| ("↑", tr("Show earlier")))
                            .margin((0, 10, 0, 0))
                            .horizontal_options(LayoutOptions::Center)
                            .stroke_color(hex(pal().border))
                            .stroke_width(1.55)
                            .observe(|me, app: &App| me.set_is_visible(app.convo.start > 0))
                            .on_tapped(|_me, app: &mut App, cx| { cx.after(app.root, 1.0, earlier); }),
                        SkiaStack::new()
                            .recycling_template(RecyclingTemplate::Enabled)
                            .measure_items_strategy(MeasuringStrategy::MeasureAll)
                            .spacing(0)
                            .padding((16, 8, 18, 0))
                            .accessibility_role(Aria::LIST)
                            .accessibility_label(tr("Conversation"))
                            .assign(&mut app.convo.list)
                            .items(|app: &App| app.convo.pieces.len() - app.convo.start, cell, bind),
                    ))),
                label("", 13).center().text_color(hex(pal().text_soft)).accessibility_role(Aria::STATUS).observe(|me, app: &App| {
                    me.set_is_visible(app.convo.pieces.is_empty());
                    me.set_text(if app.convo.ready { tr("Nothing said yet.") } else { tr("Reading the conversation…") });
                }),
            )),
            card().column(1).row(3),
            composer.column(1).row(4).margin((0, 0, 0, 10)),
        )))
}

fn terminal(app: &mut App) {
    if let Some(name) = session(app).map(|s| s.name.clone()) {
        let _ = app.tx.send(Cmd::Focus(name));
    }
}

/// What it asks for, in a few words.
pub fn wants(name: &str, r: &Request) -> String {
    match r.tool.as_str() {
        "Bash" | "PowerShell" | "Monitor" => trf("{name} wants to run a command", &[("name", name)]),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => trf("{name} wants to change a file", &[("name", name)]),
        tool => trf("{name} wants to use {tool}", &[("name", name), ("tool", tool)]),
    }
}

/// The same under its name.
pub fn wants_to(r: &Request) -> String {
    match r.tool.as_str() {
        "Bash" | "PowerShell" | "Monitor" => tr("Wants to run a command").into(),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => tr("Wants to change a file").into(),
        tool => trf("Wants to use {tool}", &[("tool", tool)]),
    }
}

/// The switch in Settings and the cards' offer.
pub fn permission_hook(app: &mut App, on: bool) {
    match hooks::set_permission(on) {
        Ok(()) => {
            app.permission_hook = on;
            app.settings_note.clear();
        }
        Err(e) => app.settings_note = e,
    }
}

/// What a session needs from you, in the chat: the request with its buttons, or the way to the terminal that asks.
fn card() -> Build<SkiaShape> {
    ask(false, session)
        .margin((12, 10, 14, 0))
        .padding((14, 11, 14, 13))
        .background_color(hex(pal().row))
        .stroke_color(hex(pal().waiting))
        .stroke_width(1.55)
}

/// The same under its name in the list, where it is seen first. The row says what it wants and a click on it
/// goes to the terminal: here are only the request and its buttons.
pub fn row_card(pid: u32) -> Build<SkiaShape> {
    ask(true, move |app: &App| app.session(pid)).margin((22, 9, 0, 2))
}

fn ask(row: bool, of: impl for<'a> Fn(&'a App) -> Option<&'a state::Session> + Copy + 'static) -> Build<SkiaShape> {
    // A row has the color of these buttons, or a tint: they stand out from both.
    let gray = if row { mix(pal().border, pal().text, 0.16) } else { pal().border };
    let act = |text: &str, color: u32, hint: &str, tap: fn(&mut App, &mut Cx, Talk)| {
        button(text, color).text_color(if color == gray { hex(pal().text) } else { Color::WHITE }).accessibility_role(Aria::BUTTON).accessibility_hint(hint).on_tapped(move |_me, app: &mut App, cx| {
            if let Some(talk) = of(app).map(|s| (s.id.clone(), s.name.clone(), s.codex)) {
                tap(app, cx, talk);
            }
        })
    };
    let request = move |app: &App| of(app).and_then(|s| request(app, s)).cloned();
    let waits = move |app: &App| of(app).is_some_and(|s| self::request(app, s).is_none() && s.status == "waiting");
    // A permission only its terminal asks for: it began before the requests showed here.
    let elsewhere = move |app: &App| waits(app) && of(app).is_some_and(|s| s.interactive && !s.codex && s.waiting_for.to_lowercase().contains("permission"));
    let offers = move |app: &App| elsewhere(app) && !app.permission_hook;
    SkiaShape::new()
        .fill_x()
        .corner_radius(10)
        .accessibility_role(Aria::GROUP)
        .accessibility_live(Aria::LIVE_POLITE)
        .observe(move |me, app: &App| {
            let (Some(s), asked) = (of(app), request(app)) else { return me.set_is_visible(false) };
            me.set_is_visible(asked.is_some() || if row { elsewhere(app) } else { waits(app) });
            me.set_accessibility_label(asked.map_or(tr("Answer it in its terminal.").to_string(), |r| format!("{}: {}", wants(&s.name, &r), r.detail)));
        })
        .children((SkiaStack::new().fill_x().spacing(8).children((
            SkiaRow::new().fill_x().spacing(8).is_visible(!row).children((
                label("✋", 15).vertical_options(LayoutOptions::Center),
                label("", 14).fill_x().text_color(hex(pal().text)).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
                    me.set_text(match (request(app), of(app)) {
                        (Some(r), Some(s)) => wants(&s.name, &r),
                        (_, Some(s)) => format!("{}: {}", s.name, status_words(s, false)),
                        _ => String::new(),
                    });
                }),
            )),
            SkiaShape::new().fill_x().corner_radius(6).background_color(hex(mix(pal().row, 0x000000, if pal().bg > 0x808080 { 0.06 } else { 0.45 }))).padding((10, 8, 10, 8)).observe(move |me, app: &App| me.set_is_visible(request(app).is_some())).children((
                // The whole of it: nothing is allowed that cannot be read here.
                SkiaScroll::new()
                    .fill_x()
                    .maximum_height_request(if row { 110 } else { 170 })
                    .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
                    .scroll_bar_thumb_color(hex(pal().scroll_thumb))
                    .scroll_bar_track_color(Color::new(pal().scroll_track))
                    .content(label("", 13).fill_x().padding((0, 0, 10, 0)).text_color(hex(pal().answer)).observe(move |me, app: &App| if let Some(r) = request(app) { me.set_text(r.detail) })),
            )),
            label("", 12).fill_x().text_color(hex(pal().text_soft)).observe(move |me, app: &App| {
                let text = request(app).map_or_else(
                    || match (elsewhere(app), app.permission_hook) {
                        (true, false) => tr("Answer this one in its terminal. The next ones can show Allow and Deny here."),
                        (true, true) => tr("Answer this one in its terminal. The next ones show Allow and Deny here."),
                        _ => tr("Answer it in its terminal."),
                    }
                    .to_string(),
                    |r| r.why,
                );
                me.set_is_visible(!text.is_empty());
                me.set_text(text);
            }),
            // In a narrow list the buttons go on below.
            SkiaWrap::new().fill_x().spacing(8).observe(move |me, app: &App| me.set_is_visible(request(app).is_some())).children((
                act(tr("Allow"), 0x15803D, tr("Only this time"), |app, cx, of| answer(app, cx, of, true, false)),
                act(tr("Always allow"), gray, tr("Also from now on"), |app, cx, of| answer(app, cx, of, true, true))
                    .observe(move |me, app: &App| me.set_is_visible(request(app).is_some_and(|r| !r.always.is_empty()))),
                act(tr("Deny"), gray, tr("It goes on without it"), |app, cx, of| answer(app, cx, of, false, false)),
            )),
            label("", 12).fill_x().text_color(hex(pal().text_soft)).observe(move |me, app: &App| {
                let rule = request(app).map_or(String::new(), |r| r.always);
                me.set_is_visible(!rule.is_empty());
                me.set_text(trf("Always allow covers: {rule}", &[("rule", &rule)]));
            }),
            SkiaWrap::new().fill_x().spacing(8).observe(move |me, app: &App| me.set_is_visible(waits(app))).children((
                act(tr("Open terminal"), pal().accent, "", |app, _cx, of| drop(app.tx.send(Cmd::Focus(of.1)))),
                act(tr("Ask me here next time"), gray, tr("Adds a hook to Claude Code: its permission requests also show here"), |app, _cx, _of| permission_hook(app, true))
                    .observe(move |me, app: &App| me.set_is_visible(offers(app))),
            )),
        )),))
}

/// The color behind what you wrote: dark navy on black, never a bright blue.
pub fn yours() -> Color {
    hex(mix(pal().talk, pal().accent, 0.2))
}

/// What the line over this piece says: here begins what came after the answer.
fn divides(app: &App, index: usize) -> Option<String> {
    app.convo.later.filter(|l| l.0 == index).map(|l| prompts::later_line(l.1))
}

/// The message the chat was opened at stands out.
fn outline(me: &mut Mut<'_, SkiaShape>, app: &App, index: usize) {
    me.set_stroke_width(if app.convo.marked == Some(index) { 2.0 } else { 0.0 });
}

#[derive(Default)]
struct Handles {
    at: Rc<std::cell::Cell<usize>>,
    row: Handle<SkiaShape>,
    line: Handle<SkiaLayout>,
    words: Handle<SkiaLabel>,
    you: Handle<SkiaShape>,
    mine: Handle<SkiaLabel>,
    way: Handle<SkiaLabel>,
    agent: Handle<SkiaRichLabel>,
    fold: Handle<SkiaShape>,
    mark: Handle<SkiaSvg>,
    title: Handle<SkiaLabel>,
    gist: Handle<SkiaLabel>,
    whole: Handle<SkiaRichLabel>,
}

fn cell() -> (Build<SkiaShape>, Handles) {
    let mut h = Handles::default();
    let (tapped, aged, own, marked, parted, count) = (h.at.clone(), h.at.clone(), h.at.clone(), h.at.clone(), h.at.clone(), h.at.clone());
    let rule = |column: i32| SkiaShape::new().column(column).fill_x().height_request(1).vertical_options(LayoutOptions::Center).background_color(hex(pal().border));
    let view = SkiaShape::new().fill_x().padding((0, 6, 0, 6)).use_cache(CacheType::Image).assign(&mut h.row).children(SkiaStack::new().fill_x().spacing(0).children((
        // After the answer.
        SkiaGrid::new().fill_x().margin((0, 6, 0, 12)).column_definitions("*, Auto, *").column_spacing(10).accessibility_role(Aria::SEPARATOR)
            .observe(move |me, app: &App| me.set_is_visible(divides(app, parted.get()).is_some()))
            .assign(&mut h.line)
            .children((rule(0), label("", 12).column(1).text_color(hex(pal().text_soft)).observe(move |me, app: &App| if let Some(text) = divides(app, count.get()) { me.set_text(text) }).assign(&mut h.words), rule(2))),
        // You, at the right.
        SkiaShape::new()
            .horizontal_options(LayoutOptions::End)
            .margin((70, 6, 0, 6))
            .padding((13, 8, 13, 9))
            .corner_radius(13)
            .background_color(yours())
            .stroke_color(hex(pal().accent))
            .observe(move |me, app: &App| outline(me, app, marked.get()))
            .assign(&mut h.you)
            .children((label("", 14).font_family(md::font()).text_color(hex(pal().text)).assign(&mut h.mine),)),
        label("", 12).horizontal_options(LayoutOptions::End).margin((0, 0, 4, 2)).text_color(hex(pal().text_soft)).observe(move |me, app: &App| {
            let way = way(app, own.get());
            me.set_is_visible(way.is_some());
            me.set_text(way.unwrap_or_default());
        }).assign(&mut h.way),
        md::rich(14).fill_x().assign(&mut h.agent),
        // Work and other agents' messages: a line that opens.
        SkiaShape::new()
            .fill_x()
            .corner_radius(8)
            .padding((10, 6, 10, 7))
            .accessibility_role(Aria::BUTTON)
            .accessibility_hint(tr("Shows all of it"))
            .on_hovered(|me, _app: &mut App, _cx, on| me.set_background_color(fold_color(on)))
            .on_tapped(move |_me, app: &mut App, cx| {
                let at = tapped.get();
                if !app.convo.open.remove(&at) {
                    app.convo.open.insert(at);
                }
                cx.items_changed(app.convo.list, at - app.convo.start);
            })
            .assign(&mut h.fold)
            .children((SkiaStack::new().fill_x().spacing(3).children((
                SkiaGrid::new().fill_x().column_definitions("Auto, *, Auto").column_spacing(7).children((
                    SkiaSvg::from_string(icons::CHEVRON_DOWN).width_request(14).height_request(14).tint_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center).assign(&mut h.mark),
                    label("", 13).column(1).max_lines(1).text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center).assign(&mut h.title),
                    label("", 12).column(2).text_color(hex(pal().muted)).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
                        if let Some(piece) = app.convo.pieces.get(aged.get()) {
                            me.set_text(trf("{time} ago", &[("time", &state::age(app.now.saturating_sub(piece.at_ms)))]));
                        }
                    }),
                )),
                label("", 13).font_family(md::font()).fill_x().max_lines(2).text_color(hex(pal().answer)).assign(&mut h.gist),
                md::rich(13).fill_x().assign(&mut h.whole),
            )),)),
    )));
    (view, h)
}

fn fold_color(hovered: bool) -> Color {
    let rest = mix(pal().talk, pal().hover_toward, 0.05);
    hex(if hovered { mix(rest, pal().hover_toward, pal().hover_row) } else { rest })
}

fn bind(h: &Handles, app: &App, row: usize, cx: &mut Cx) {
    let index = app.convo.start + row;
    let Some(piece) = app.convo.pieces.get(index) else { return };
    h.at.set(index);
    let open = app.convo.open.contains(&index);
    let folds = matches!(piece.by, By::Work(_) | By::Peer(_));
    let over = divides(app, index);
    if let Some(mut me) = cx.get_mut(h.line) {
        me.set_is_visible(over.is_some());
    }
    if let Some(mut me) = cx.get_mut(h.words) {
        me.set_text(over.unwrap_or_default());
    }
    if let Some(mut me) = cx.get_mut(h.you) {
        outline(&mut me, app, index);
        me.set_is_visible(piece.by == By::You);
        me.set_accessibility_label(format!("{}: {}", tr("You"), piece.text));
    }
    if let Some(mut me) = cx.get_mut(h.mine) {
        me.set_text(if piece.by == By::You { piece.text.clone() } else { String::new() });
    }
    // Here too: the row has its full height before the chat scrolls to it.
    if let Some(mut me) = cx.get_mut(h.way) {
        let way = way(app, index);
        me.set_is_visible(way.is_some());
        me.set_text(way.unwrap_or_default());
    }
    if let Some(mut me) = cx.get_mut(h.agent) {
        me.set_is_visible(piece.by == By::Agent);
        me.set_text(if piece.by == By::Agent { md::source(&piece.text) } else { String::new() });
    }
    if let Some(mut me) = cx.get_mut(h.fold) {
        me.set_is_visible(folds);
        me.set_background_color(fold_color(false));
    }
    if !folds {
        return;
    }
    let (title, gist, whole) = match &piece.by {
        By::Work(steps) => (summary(steps), String::new(), steps.iter().map(|s| format!("- {}", plain(&s.1))).collect::<Vec<_>>().join("\n")),
        By::Peer(name) => (trf("From {name}", &[("name", name)]), md::gist(&piece.text, 60), md::source(&piece.text)),
        _ => return,
    };
    if let Some(mut me) = cx.get_mut(h.fold) {
        me.set_accessibility_label(format!("{title} {gist}"));
    }
    if let Some(mut me) = cx.get_mut(h.mark) {
        me.set_rotation(if open { 0.0 } else { -90.0 });
    }
    if let Some(mut me) = cx.get_mut(h.title) {
        me.set_text_color(hex(if matches!(piece.by, By::Peer(_)) { pal().question } else { pal().text_soft }));
        me.set_text(title);
    }
    if let Some(mut me) = cx.get_mut(h.gist) {
        me.set_is_visible(!open && !gist.is_empty());
        me.set_text(gist);
    }
    if let Some(mut me) = cx.get_mut(h.whole) {
        me.set_is_visible(open);
        me.set_text(if open { whole } else { String::new() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is written here shows at once and gives way to the conversation's own line, one for one.
    #[test]
    fn a_message_shows_while_it_is_on_its_way() {
        let you = |text: &str, at_ms: u64| Piece { by: By::You, text: text.into(), at_ms };
        let wait = |text: &str, at_ms: u64| Wait { piece: you(text, at_ms), id: None };
        let left = |waits: &[Wait]| waits.iter().map(|w| w.piece.at_ms).collect::<Vec<_>>();
        let mut waits = vec![wait("ok", 10_000), wait("ok", 11_000), wait("two\n lines", 12_000)];
        arrived(&mut waits, &[you("ok", 1_000), Piece { by: By::Agent, text: "ok".into(), at_ms: 13_000 }]);
        assert_eq!(left(&waits), [10_000, 11_000, 12_000], "an older one, or the agent's, is not it");
        arrived(&mut waits, &[you("ok", 10_400), you("two lines", 12_500)]);
        assert_eq!(left(&waits), [11_000]);
    }

    #[test]
    fn reads_a_conversation() {
        let mut list = Vec::new();
        for line in [
            r#"{"type":"user","origin":{"kind":"human"},"message":{"content":"add paging"},"timestamp":"2026-12-31T10:00:00.000Z"}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"x"},{"type":"tool_use","name":"Bash","input":{"command":"ls","description":"List files"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"a"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"C:\\a\\b.rs"}}]}}"#,
            r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"and tests","origin":{"kind":"human"}}}"#,
            r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"<task-notification>x","origin":{"kind":"task-notification"}}}"#,
            r#"{"type":"user","isMeta":true,"origin":{"kind":"peer","name":"docs","body":"  Page is live\n    deep"},"message":{"content":"Another Claude session sent a message: x"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"Stop hook feedback:\nFrom web:\nHi there\n\nFrom your user (typed in Agent Signals):\nship it\n(Answer in this chat, not with send_message.)"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"Base directory for this skill"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"**Done.**"}]}}"#,
        ] {
            add(&mut list, line);
        }
        let short: Vec<(By, &str)> = list.iter().map(|p| (p.by.clone(), p.text.as_str())).collect();
        assert_eq!(short, [
            (By::You, "add paging"),
            (By::Work(vec![(Tool::Ran, "List files".into()), (Tool::Edited, "b.rs".into())]), ""),
            (By::You, "and tests"),
            (By::Peer("docs".into()), "Page is live\n  deep"),
            (By::Peer("web".into()), "Hi there"),
            (By::You, "ship it"),
            (By::Agent, "**Done.**"),
        ]);
        assert!(list[0].at_ms > 0);
        let By::Work(steps) = &list[1].by else { panic!() };
        assert_eq!(summary(steps), "Commands run: 1 · files changed: 1");
    }

    #[test]
    fn reads_a_codex_conversation() {
        let item = |item: Value| serde_json::json!({"timestamp": "2026-12-31T12:00:00.000Z", "type": "event_msg", "payload": {"type": "item_completed", "item": item}}).to_string();
        let inbox = serde_json::json!({"messages": [{"from": hub::USER, "text": "ship it"}, {"from": "api", "text": "done"}]}).to_string();
        let mut list = Vec::new();
        for line in [
            item(serde_json::json!({"type": "UserMessage", "content": [{"type": "text", "text": "fix the icon"}]})),
            item(serde_json::json!({"type": "Reasoning"})),
            item(serde_json::json!({"type": "CommandExecution", "command": ["pwsh", "-c", "cargo test"], "parsed_cmd": [{"cmd": "cargo test"}]})),
            item(serde_json::json!({"type": "FileChange", "changes": {"C:\\a\\icon.rs": {}, "C:\\a\\b.rs": {}}})),
            item(serde_json::json!({"type": "AgentMessage", "content": [{"type": "Text", "text": "Fixed."}]})),
            item(serde_json::json!({"type": "UserMessage", "content": [{"type": "text", "text": "Agent Signals: your user typed a message for you"}]})),
            item(serde_json::json!({"type": "McpToolCall", "tool": "read_inbox", "result": {"content": [{"type": "text", "text": inbox}]}})),
        ] {
            add(&mut list, &line);
        }
        let by: Vec<&By> = list.iter().map(|p| &p.by).collect();
        let steps = vec![(Tool::Ran, "cargo test".into()), (Tool::Edited, "icon.rs".into()), (Tool::Edited, "b.rs".into())];
        assert_eq!(by, [&By::You, &By::Work(steps), &By::Agent, &By::You, &By::Peer("api".into())]);
        assert!(list[0].at_ms > 0 && list[3].text == "ship it");
    }

    /// The whole way with the mouse: a row's menu, Chat, Allow, and the X. CHAT_PNG keeps pictures.
    #[test]
    fn clicks_through_a_chat() {
        let _alone = traffic::alone();
        state::DEMO.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut host = menu_keys::host_at(Vec::new(), 1.5);
        demo::fill(&host.ui.state.shared);
        host.resize(1740, 1290);
        host.ui.state.size = Size::new(1160.0, 860.0);
        let rest = |host: &mut drawnui::testing::Headless<App>, name: &str| {
            for _ in 0..40 {
                sync(&mut host.ui.state, &mut host.ui.tree.cx());
                host.ui.state.now = state::now_ms();
                refresh(&mut host.ui.state, &mut host.ui.tree.cx());
                host.ui.state_changed();
                host.frame_after(30.0);
            }
            if let Ok(folder) = std::env::var("CHAT_PNG") {
                host.save_png(&format!("{folder}/{name}.png"));
            }
        };
        // Its place in pixels, by what a screen reader reads.
        let find = |host: &drawnui::testing::Headless<App>, role: &str, label: &str| {
            host.ui.accessibility_nodes().iter().filter(|n| n.role == role && n.label.starts_with(label)).map(|n| n.rect.center()).next_back().map(|p| (p.x * 1.5, p.y * 1.5))
        };
        let click = |host: &mut drawnui::testing::Headless<App>, (x, y): (f32, f32)| {
            for kind in [drawnui::PointerKind::Down, drawnui::PointerKind::Up] {
                host.ui.pointer(kind, x, y, host.time_ms());
                host.frame_after(60.0);
            }
        };
        rest(&mut host, "click-list");
        // The request is in its row already: answered there, no chat opened. Too early does not count.
        let allow = find(&host, Aria::BUTTON, "Allow").expect("Allow in the row");
        host.ui.state.asks.values_mut().for_each(|a| a.1 = state::now_ms());
        click(&mut host, allow);
        assert!(!host.ui.state.asks.is_empty());
        host.ui.state.asks.values_mut().for_each(|a| a.1 = 0);
        click(&mut host, allow);
        rest(&mut host, "click-row-allowed");
        assert!(host.ui.state.asks.is_empty() && find(&host, Aria::BUTTON, "Allow").is_none());
        assert_eq!((host.ui.state.map.side, host.ui.state.sessions.iter().find(|s| s.name == "release").unwrap().status.as_str()), (map::Side::None, "busy"));
        // Its chat button opens the chat, and closes it.
        for side in [map::Side::Chat, map::Side::None] {
            let at = find(&host, Aria::BUTTON, "Chat with release").expect("the chat button");
            click(&mut host, at);
            rest(&mut host, "click-button");
            assert_eq!(host.ui.state.map.side, side);
        }
        // A permission only the terminal asks for: the row says so and leads there.
        let mobile = |host: &drawnui::testing::Headless<App>, status: &str, what: &str| {
            let mut st = host.ui.state.shared.lock().unwrap();
            let s = st.sessions.iter_mut().find(|s| s.name == "mobile").unwrap();
            (s.status, s.waiting_for) = (status.into(), what.into());
            st.version += 1;
        };
        mobile(&host, "waiting", "permission prompt");
        for on in [false, true] {
            host.ui.state.permission_hook = on;
            rest(&mut host, if on { "click-elsewhere-on" } else { "click-elsewhere" });
            assert!(find(&host, Aria::BUTTON, "Open terminal").is_some());
            assert_eq!(find(&host, Aria::BUTTON, "Ask me here next time").is_none(), on);
        }
        mobile(&host, "busy", "");
        // It asks again.
        {
            let mut st = host.ui.state.shared.lock().unwrap();
            let s = st.sessions.iter_mut().find(|s| s.name == "release").unwrap();
            (s.status, s.waiting_for) = ("waiting".into(), "Permission to tag 2.4".into());
            st.version += 1;
        }
        rest(&mut host, "click-asks-again");
        let row = host.ui.accessibility_nodes().iter().find(|n| n.label.starts_with("release, ")).map(|n| n.rect.center()).expect("its row");
        host.right_click(row.x * 1.5, row.y * 1.5);
        rest(&mut host, "click-menu");
        let at = find(&host, Aria::MENU_ITEM, "Chat").expect("Chat in the menu");
        click(&mut host, at);
        rest(&mut host, "click-chat");
        // A click right after the card came does not count.
        let allow = find(&host, Aria::BUTTON, "Allow").expect("Allow");
        host.ui.state.asks.values_mut().for_each(|a| a.1 = state::now_ms());
        click(&mut host, allow);
        assert!(!host.ui.state.asks.is_empty());
        host.ui.state.asks.values_mut().for_each(|a| a.1 = 0);
        click(&mut host, allow);
        assert!(host.ui.state.asks.is_empty());
        rest(&mut host, "click-allowed");
        assert!(find(&host, Aria::BUTTON, "Allow").is_none(), "the card goes");
        assert_eq!(session(&host.ui.state).unwrap().status, "busy");
        let at = find(&host, Aria::BUTTON, "Close the chat").expect("the X");
        click(&mut host, at);
        rest(&mut host, "click-closed");
        assert_eq!(host.ui.state.map.side, map::Side::None);
    }

    /// The chat of the demo's release agent: its request is answered by a click on Allow only.
    /// CHAT_PNG set to a folder keeps pictures; CHAT_REAL set to a transcript shows that one.
    #[test]
    fn asks_and_goes_on() {
        let _alone = traffic::alone();
        state::DEMO.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut host = menu_keys::host_at(Vec::new(), 1.5);
        demo::fill(&host.ui.state.shared);
        if std::env::var("AGENT_MAP_LIGHT").is_ok() {
            theme::set_dark(false);
            rebuild(&mut host.ui.state, &mut host.ui.tree.cx());
        }
        host.resize(1740, 1290);
        host.ui.state.size = Size::new(1160.0, 860.0);
        host.frame_after(16.0);
        sync(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state.now = state::now_ms();
        host.ui.state_changed();
        let of = gallery::talk(&host.ui.state, "release").unwrap();
        show(&mut host.ui.state, &mut host.ui.tree.cx(), of);
        let rest = |host: &mut drawnui::testing::Headless<App>, name: &str| {
            for _ in 0..50 {
                refresh(&mut host.ui.state, &mut host.ui.tree.cx());
                host.ui.state_changed();
                host.frame_after(40.0);
            }
            if let Ok(folder) = std::env::var("CHAT_PNG") {
                host.save_png(&format!("{folder}/{name}.png"));
            }
        };
        rest(&mut host, "chat-ask");
        let before = host.ui.state.convo.pieces.len();
        assert!(before > 3 && !host.ui.state.asks.is_empty());
        host.ui.state.asks.values_mut().for_each(|a| a.1 = 0);
        let of = host.ui.state.convo.of.clone().unwrap();
        answer(&mut host.ui.state, &mut host.ui.tree.cx(), of, true, false);
        rest(&mut host, "chat-allowed");
        assert!(host.ui.state.asks.is_empty());
        assert_eq!(host.ui.state.convo.pieces.len(), before + 3);
        assert_eq!(host.ui.state.convo.pieces[before].by, By::You);
        sync(&mut host.ui.state, &mut host.ui.tree.cx());
        assert_eq!(session(&host.ui.state).unwrap().status, "busy");
        // From the map and back to it, the same agent in its middle; a row turns the chat to its session.
        let side = |host: &drawnui::testing::Headless<App>| host.ui.state.map.side;
        leave(&mut host.ui.state, &mut host.ui.tree.cx());
        assert_eq!(side(&host), map::Side::None);
        map::toggle(&mut host.ui.state, &mut host.ui.tree.cx());
        rest(&mut host, "map");
        let of = map::chosen(&host.ui.state).unwrap();
        assert_eq!(of.1, "release");
        show(&mut host.ui.state, &mut host.ui.tree.cx(), of);
        rest(&mut host, "chat-from-map");
        let of = gallery::talk(&host.ui.state, "api").unwrap();
        map::pick(&mut host.ui.state, &mut host.ui.tree.cx(), of);
        rest(&mut host, "chat-api");
        assert_eq!(host.ui.state.convo.of.as_ref().unwrap().1, "api");
        // A message shows at once, before the session has it; one that did not go out leaves.
        let id = host.ui.state.convo.of.as_ref().unwrap().0.clone();
        let count = host.ui.state.convo.pieces.len();
        wrote(&mut host.ui.state, &mut host.ui.tree.cx(), &id, "Keep the old endpoint until 2.5, please");
        rest(&mut host, "chat-sending");
        assert_eq!((host.ui.state.convo.pieces.len(), host.ui.state.convo.own), (count + 1, 1));
        assert!(waiting(&host.ui.state, count).is_some_and(|w| w.id.is_none()));
        handed(&mut host.ui.state, &id, "Keep the old endpoint until 2.5, please", None);
        rest(&mut host, "chat-not-sent");
        assert_eq!((host.ui.state.convo.pieces.len(), host.ui.state.convo.own), (count, 0));
        map::escape(&mut host.ui.state, &mut host.ui.tree.cx());
        rest(&mut host, "map-again");
        assert_eq!((side(&host), map::chosen(&host.ui.state).unwrap().1.as_str()), (map::Side::Map, "api"));
        let of = map::chosen(&host.ui.state).unwrap();
        show(&mut host.ui.state, &mut host.ui.tree.cx(), of);
        rest(&mut host, "chat-api-again");
        // A long one opens at its end, and stays there while it grows.
        let long: Vec<Piece> = (0..300).map(|i| Piece { by: if i % 7 == 0 { By::You } else { By::Agent }, text: "words that go on and on ".repeat(i * 13 % 23 + 1), at_ms: 1 }).collect();
        let gap = |host: &mut drawnui::testing::Headless<App>| {
            let me = host.ui.state.convo.scroll;
            let cx = &mut host.ui.tree.cx();
            let scroll = cx.get_mut(me).unwrap();
            (scroll.viewport_offset_y(), scroll.content_size().height / 1.5, scroll.base().rect.height() / 1.5)
        };
        host.ui.state.convo.ready = false;
        for (n, name) in [(299, "chat-long"), (300, "chat-longer")] {
            NEWS.lock().unwrap().1 = Some(long[..n].to_vec());
            rest(&mut host, name);
            let (offset, all, high) = gap(&mut host);
            assert!((offset + all - high).abs() < 2.0, "{name}: at {offset} of {all}, {high} high");
        }
        assert_eq!(host.ui.state.convo.start, 299 - PAGE);
        // A message on its way shows whole, with the line below it.
        wrote(&mut host.ui.state, &mut host.ui.tree.cx(), &id, "And one more");
        rest(&mut host, "chat-long-sending");
        let (offset, all, high) = gap(&mut host);
        assert!((offset + all - high).abs() < 2.0, "sending: at {offset} of {all}, {high} high");
        if let Ok(path) = std::env::var("CHAT_REAL") {
            let (mut from, mut pieces) = (None, Vec::new());
            // CHAT_FROM: opened at the last message of yours, as My prompts does.
            if std::env::var("CHAT_FROM").is_ok() {
                let (at_ms, from) = prompts::last(&path).unwrap();
                let mut pieces = Vec::new();
                let begun = std::time::Instant::now();
                follow(std::path::Path::new(&path), &mut None, &mut pieces, Some(from));
                println!("read {} pieces in {:?}", pieces.len(), begun.elapsed());
                NEWS.lock().unwrap().1 = Some(pieces);
                (host.ui.state.convo.ready, host.ui.state.convo.mark) = (false, Some(Mark { at_ms, answer_ms: None, from }));
                let begun = std::time::Instant::now();
                refresh(&mut host.ui.state, &mut host.ui.tree.cx());
                host.ui.state_changed();
                host.frame_after(30.0);
                println!("first frame of {} rows in {:?}", host.ui.state.convo.pieces.len() - host.ui.state.convo.start, begun.elapsed());
                assert!(host.ui.state.convo.marked.is_some());
                return rest(&mut host, "chat-real-from");
            }
            let begun = std::time::Instant::now();
            assert!(follow(std::path::Path::new(&path), &mut from, &mut pieces, None));
            println!("{} pieces in {:?}", pieces.len(), begun.elapsed());
            NEWS.lock().unwrap().1 = Some(pieces);
            host.ui.state.convo.ready = false;
            rest(&mut host, "chat-real");
            let last = host.ui.state.convo.pieces.len();
            let start = host.ui.state.convo.start;
            host.ui.state.convo.open.extend([last - 2, last - 3, last - 4]);
            let list = host.ui.state.convo.list;
            for i in 2..5 {
                host.ui.tree.cx().items_changed(list, last - i - start);
            }
            rest(&mut host, "chat-real-open");
            earlier(&mut host.ui.state, &mut host.ui.tree.cx());
            rest(&mut host, "chat-real-earlier");
        }
    }
}
