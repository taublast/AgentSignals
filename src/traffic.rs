//! The messages agents leave each other, for the Agent map: a copy in memory of the last week of the
//! mailboxes. The mailbox code reports every message put and every inbox read, so the map shows them
//! as they happen; the files are read once, at start.

use std::collections::HashMap;
use std::sync::Mutex;

/// How far back the map can look.
pub const KEEP_MS: u64 = 7 * 24 * 3_600_000;
/// Longer texts are cut in the map's copy; the mailbox keeps them whole.
const TEXT: usize = 6000;

#[derive(Clone, Debug, PartialEq)]
pub struct Talk {
    pub id: String,
    /// A session's name or id, or an outside agent's name, as the sender gave it.
    pub from: String,
    /// The mailbox: a session's id, or `agent-<name>` for an outside agent.
    pub to: String,
    pub text: String,
    pub at_ms: u64,
    pub read: bool,
}

#[derive(Default)]
struct Log {
    /// Oldest first.
    talks: Vec<Talk>,
    /// Grows on every change.
    version: u64,
}

static LOG: Mutex<Log> = Mutex::new(Log { talks: Vec::new(), version: 0 });

/// The app's own reports (a subscription, a message that could not be handed over): no agent talks.
fn own_report(from: &str) -> bool {
    from.to_lowercase().replace(' ', "-") == "agent-signals"
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(TEXT) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// A message was put in a mailbox.
pub fn sent(to: &str, id: &str, from: &str, text: &str, at_ms: u64, read: bool) {
    if own_report(from) {
        return;
    }
    let mut log = LOG.lock().unwrap();
    let old = crate::state::now_ms().saturating_sub(KEEP_MS);
    if at_ms < old {
        return;
    }
    log.talks.retain(|t| t.at_ms >= old);
    let at = log.talks.partition_point(|t| t.at_ms <= at_ms);
    log.talks.insert(at, Talk { id: id.into(), from: from.into(), to: to.into(), text: cut(text), at_ms, read });
    log.version += 1;
}

/// A mailbox was read: its messages count as read.
pub fn read(to: &str) {
    let mut log = LOG.lock().unwrap();
    let mut any = false;
    for t in log.talks.iter_mut().filter(|t| t.to == to && !t.read) {
        t.read = true;
        any = true;
    }
    log.version += any as u64;
}

pub fn version() -> u64 {
    LOG.lock().unwrap().version
}

/// The messages since `since_ms`, oldest first.
pub fn since(since_ms: u64) -> Vec<Talk> {
    let log = LOG.lock().unwrap();
    log.talks[log.talks.partition_point(|t| t.at_ms < since_ms)..].to_vec()
}

static NAMES: Mutex<Option<HashMap<String, (String, bool)>>> = Mutex::new(None);

/// What a session the app no longer lists was called, and whether it was a Codex one, once
/// `read_names` found it.
pub fn forgotten(id: &str) -> Option<(String, bool)> {
    NAMES.lock().unwrap().as_ref()?.get(id).cloned()
}

/// Reads the names of the sessions in the log from their conversations: file work, for a thread.
pub fn read_names() {
    let mut ids: Vec<String> = LOG.lock().unwrap().talks.iter().flat_map(|t| [&t.from, &t.to]).filter(|id| is_id(id)).cloned().collect();
    ids.sort();
    ids.dedup();
    let mut threads = crate::codex::names();
    for id in ids {
        let claude = crate::restore::transcript(&id);
        let thread = threads.remove(&id);
        let codex = claude.is_none() && (thread.is_some() || crate::codex::rollout(&id).is_some());
        let title = match claude {
            Some(path) => {
                let (custom, ai) = crate::worker::titles_of(&path);
                custom.or(ai)
            }
            None => thread,
        };
        let name = title.unwrap_or_else(|| short(&id));
        NAMES.lock().unwrap().get_or_insert_default().insert(id, (name, codex));
    }
    LOG.lock().unwrap().version += 1;
}

/// A session's id (a UUID), not a name.
pub fn is_id(who: &str) -> bool {
    who.len() == 36 && who.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// The start of an id, for a session with no name left.
pub fn short(id: &str) -> String {
    id.chars().take(8).collect()
}
