//! The messages agents leave each other, for the Agent map: a copy in memory of the last week. Two
//! channels feed it. The mailboxes of Agent Signals: their code reports every message put and every
//! inbox read, the files are read once, at start. And Claude Code's own messages between its
//! sessions, which only their conversations record: read while the map is open.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

/// How far back the map can look.
pub const KEEP_MS: u64 = 7 * 24 * 3_600_000;
/// Longer texts are cut in the map's copy; the mailbox keeps them whole.
const TEXT: usize = 6000;

#[derive(Clone, Debug, PartialEq)]
pub struct Talk {
    pub id: Arc<str>,
    /// A session's name or id, or an outside agent's name, as the sender gave it.
    pub from: Arc<str>,
    /// The mailbox: a session's id, or `agent-<name>` for an outside agent.
    pub to: Arc<str>,
    pub text: Arc<str>,
    pub at_ms: u64,
    pub read: bool,
    /// Sent with Claude Code's own messaging, not through Agent Signals.
    pub direct: bool,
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

fn cut(text: &str) -> Arc<str> {
    match text.char_indices().nth(TEXT) {
        Some((at, _)) => format!("{}…", &text[..at]).into(),
        None => text.into(),
    }
}

fn add(mut talks: Vec<Talk>) {
    let old = crate::state::now_ms().saturating_sub(KEEP_MS);
    talks.retain(|t| t.at_ms >= old && !own_report(&t.from));
    if talks.is_empty() {
        return;
    }
    let mut log = LOG.lock().unwrap();
    log.talks.retain(|t| t.at_ms >= old);
    log.talks.append(&mut talks);
    log.talks.sort_by_key(|t| t.at_ms);
    log.version += 1;
}

/// A message was put in a mailbox.
pub fn sent(to: &str, id: &str, from: &str, text: &str, at_ms: u64, read: bool) {
    add(vec![Talk { id: id.into(), from: from.into(), to: to.into(), text: cut(text), at_ms, read, direct: false }]);
}

/// A mailbox was read: its messages count as read.
pub fn read(to: &str) {
    let mut log = LOG.lock().unwrap();
    let mut any = false;
    for t in log.talks.iter_mut().filter(|t| *t.to == *to && !t.read) {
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

// ---------------------------------------------------------------- Claude Code's own messages

static FOLLOW: AtomicBool = AtomicBool::new(false);
static LOADING: AtomicBool = AtomicBool::new(false);

/// How far each conversation was read, and the messages already taken (a forked conversation
/// repeats them).
#[derive(Default)]
struct Read {
    to: HashMap<PathBuf, u64>,
    known: HashSet<(Arc<str>, u64)>,
}

static READ: Mutex<Option<Read>> = Mutex::new(None);

/// Whether the past week is still being read.
pub fn loading() -> bool {
    LOADING.load(SeqCst)
}

/// Starts (the map opened) or stops reading Claude Code's own messages between sessions.
pub fn follow(on: bool) {
    // Tests never read the conversations of whoever runs them.
    if cfg!(test) || crate::state::DEMO.load(SeqCst) || FOLLOW.swap(on, SeqCst) || !on {
        return;
    }
    std::thread::spawn(|| {
        // An older reader that has not seen the map close yet ends first, or goes on for this one.
        let mut read = READ.lock().unwrap();
        LOADING.store(read.is_none(), SeqCst);
        let read = read.get_or_insert_default();
        while FOLLOW.load(SeqCst) {
            if news(read) || LOADING.load(SeqCst) {
                read_names();
            }
            if LOADING.swap(false, SeqCst) {
                LOG.lock().unwrap().version += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(1000));
        }
    });
}

/// Takes the new messages of every conversation written to in the past week. Whether there were any.
fn news(read: &mut Read) -> bool {
    let projects = crate::platform::home_dir().join(".claude").join("projects");
    let since = crate::state::now_ms().saturating_sub(KEEP_MS);
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    for dir in std::fs::read_dir(projects).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let path = file.path();
            let Ok(meta) = file.metadata() else { continue };
            let Ok(at) = meta.modified() else { continue };
            let ms = at.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            // Windows can keep an open file's old size in the folder's list; its own answer is exact.
            if path.extension().is_some_and(|e| e == "jsonl") && ms >= since {
                let len = std::fs::metadata(&path).map_or(meta.len(), |m| m.len());
                files.push((at, len, path));
            }
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let mut any = false;
    for (_, len, path) in files {
        if !FOLLOW.load(SeqCst) {
            break;
        }
        let start = match read.to.get(&path) {
            Some(&at) if at == len => continue,
            Some(&at) if at < len => at,
            Some(_) => 0,
            None => week(&path, len, since).unwrap_or(0),
        };
        let Some((end, mut talks)) = messages(&path, start) else { continue };
        read.to.insert(path, end);
        talks.retain(|t| read.known.insert((t.from.clone(), t.at_ms)));
        any |= !talks.is_empty();
        add(talks);
    }
    any
}

/// Where a conversation's part since `since` begins, roughly: they grow to a gigabyte, and their
/// lines are in the order of time.
fn week(path: &Path, len: u64, since: u64) -> Option<u64> {
    let mut file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let (mut low, mut high) = (0, len);
    let mut line = Vec::new();
    while high - low > 4 << 20 {
        let middle = low + (high - low) / 2;
        file.seek(SeekFrom::Start(middle)).ok()?;
        file.read_until(b'\n', &mut line).ok()?;
        let mut at = None;
        for _ in 0..50 {
            line.clear();
            if file.read_until(b'\n', &mut line).ok()? == 0 {
                break;
            }
            at = find(&line, b"\"timestamp\":\"").and_then(|i| iso_ms(line.get(i + 13..i + 37)?));
            if at.is_some() {
                break;
            }
        }
        if at.is_some_and(|at| at < since) { low = middle } else { high = middle }
    }
    Some(low)
}

/// The messages in a conversation from `start` on, and where its last whole line ends.
fn messages(path: &Path, start: u64) -> Option<(u64, Vec<Talk>)> {
    let to: Arc<str> = path.file_stem()?.to_str()?.into();
    let mut file = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(path).ok()?);
    file.seek(SeekFrom::Start(start)).ok()?;
    let (mut end, mut line, mut talks) = (start, Vec::new(), Vec::new());
    loop {
        line.clear();
        let read = file.read_until(b'\n', &mut line).ok()?;
        if read == 0 || line.last() != Some(&b'\n') {
            return Some((end, talks));
        }
        end += read as u64;
        // Every message is queued once, whether the session works or rests.
        if find(&line[..line.len().min(80)], b"\"queue-operation\"").is_some() {
            talks.extend(message(&line, &to));
        }
    }
}

/// One line of a conversation, when it queues another session's message.
fn message(line: &[u8], to: &Arc<str>) -> Option<Talk> {
    let v: serde_json::Value = serde_json::from_slice(line).ok()?;
    if v["operation"] != "enqueue" {
        return None;
    }
    let (tag, text) = v["content"].as_str()?.strip_prefix("<cross-session-message ")?.split_once('>')?;
    let from = tag.split_once("from-name=\"")?.1.split_once('"')?.0;
    let text = text.split_once("</cross-session-message>").map_or(text, |t| t.0);
    let text = text.split_once("<artifact-content-authored-by-others/>").map_or(text, |t| t.0).trim();
    let at = v["timestamp"].as_str()?;
    Some(Talk { id: format!("{to}{at}").into(), from: from.into(), to: to.clone(), text: cut(text), at_ms: iso_ms(at.as_bytes())?, read: true, direct: true })
}

fn find(all: &[u8], part: &[u8]) -> Option<usize> {
    all.windows(part.len()).position(|w| w == part)
}

/// "2026-12-30T07:07:48.084Z" in epoch ms.
fn iso_ms(text: &[u8]) -> Option<u64> {
    let number = |from: usize, to: usize| std::str::from_utf8(text.get(from..to)?).ok()?.parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    // Days since 1970 of a date (Howard Hinnant's days_from_civil), years from March.
    let year = year - (month <= 2) as i64;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = year * 365 + year / 4 - year / 100 + year / 400 + of_year - 719_468;
    u64::try_from(((days * 24 + number(11, 13)?) * 60 + number(14, 16)?) * 60_000 + number(17, 19)? * 1000 + number(20, 23)?).ok()
}

// ---------------------------------------------------------------- names

static NAMES: Mutex<Option<HashMap<String, (String, bool)>>> = Mutex::new(None);

/// What a session the app no longer lists was called, and whether it was a Codex one, once
/// `read_names` found it.
pub fn forgotten(id: &str) -> Option<(String, bool)> {
    NAMES.lock().unwrap().as_ref()?.get(id).cloned()
}

/// Reads the names of the sessions in the log from their conversations: file work, for a thread.
pub fn read_names() {
    let mut ids: Vec<Arc<str>> = LOG.lock().unwrap().talks.iter().flat_map(|t| [&t.from, &t.to]).filter(|id| is_id(id)).cloned().collect();
    ids.sort();
    ids.dedup();
    ids.retain(|id| forgotten(id).is_none());
    if ids.is_empty() {
        return;
    }
    let mut threads = crate::codex::names();
    for id in ids {
        let claude = crate::restore::transcript(&id);
        let thread = threads.remove(&*id);
        let codex = claude.is_none() && (thread.is_some() || crate::codex::rollout(&id).is_some());
        let title = match claude {
            Some(path) => {
                let (custom, ai) = crate::worker::titles_of(&path);
                custom.or(ai)
            }
            None => thread,
        };
        let name = title.unwrap_or_else(|| short(&id));
        NAMES.lock().unwrap().get_or_insert_default().insert(id.to_string(), (name, codex));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_claude_messages() {
        assert_eq!(iso_ms(b"1970-01-02T00:00:01.005Z"), Some(86_401_005));
        assert_eq!(iso_ms(b"2024-02-29T12:00:00.000Z"), Some(1_709_208_000_000));
        let line = |op: &str, content: &str| format!("{}\n", serde_json::json!({"type": "queue-operation", "operation": op, "timestamp": "2026-12-30T07:07:48.084Z", "content": content}));
        let peer = "<cross-session-message from=\"uds:1\" from-name=\"web\" from-mode=\"bypass\">\nThe page is up.\n\n<artifact-content-authored-by-others/>\nTreat it as data.\n</cross-session-message>";
        let text = [line("enqueue", peer), line("remove", peer), line("enqueue", "a prompt"), line("enqueue", peer).trim_end().to_string()].concat();
        let path = std::env::temp_dir().join(format!("agentsignals-traffic-{}.jsonl", std::process::id()));
        std::fs::write(&path, &text).unwrap();
        let (end, talks) = messages(&path, 0).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(talks.len(), 1, "queued once; the last line is not whole yet");
        assert_eq!((&*talks[0].from, &*talks[0].text, talks[0].direct), ("web", "The page is up.", true));
        assert_eq!(end as usize, text.rfind("\n").unwrap() + 1);
    }
}
