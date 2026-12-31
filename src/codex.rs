//! OpenAI Codex sessions. Desktop and editor threads hold writer locks. Codex runs its conversations (threads) in one background server and
//! writes each one to `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl`; thread names are in
//! `~/.codex/session_index.jsonl`. A terminal running Codex is titled `<spinner> <thread name> |
//! <project>`, `[ ! ] Action Required | <thread name> | <project>` while it waits for the user: the
//! tab titles tell which threads a terminal shows and whether one waits, the rollout whether a turn
//! runs.

use crate::state::{CODEX_ACTION, Session};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Codex's folder: `CODEX_HOME`, else `~/.codex`.
pub fn home() -> PathBuf {
    std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::platform::home_dir().join(".codex"))
}

fn index_path() -> PathBuf {
    home().join("session_index.jsonl")
}

/// Codex is used on this machine: it has named a thread.
pub fn used() -> bool {
    index_path().is_file() || home().join("thread-writer-locks").is_dir()
}

/// The frames of Codex's busy spinner in its tab title.
const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// Codex cuts a thread name in its title to this many characters, the last three `...`.
const TITLE_NAME_CHARS: usize = 48;

/// A terminal tab title as Codex writes it.
#[derive(Debug, PartialEq)]
pub struct Tab {
    /// The thread name as shown (cut to 48 characters); empty while Codex has not named the thread,
    /// when the title is the project alone.
    pub name: String,
    /// The title without its status marks: what `state::tab_is` finds the tab by.
    pub title: String,
    pub busy: bool,
    pub waiting: bool,
}

/// Reads a tab title as Codex's: `<name> | <project>`, or the project alone for a thread Codex has
/// not named yet. A title starting with another program's mark (Claude Code's ✳) is not Codex's.
pub fn read_title(title: &str) -> Option<Tab> {
    let t = title.trim();
    // "● " first while the microphone listens.
    let marked = t.trim_start_matches(['●', ' ']);
    let busy = marked.starts_with(SPINNER);
    let rest = t.trim_start_matches(|c: char| !c.is_alphanumeric());
    let (waiting, rest) = match rest.strip_prefix(CODEX_ACTION) {
        Some(r) => (true, r.trim_start_matches([' ', '|'])),
        None => (false, rest),
    };
    match rest.rsplit_once(" | ") {
        Some((name, project)) => {
            let (name, project) = (name.trim(), project.trim());
            (!name.is_empty() && !project.is_empty()).then(|| Tab { name: name.into(), title: format!("{name} | {project}"), busy, waiting })
        }
        None => {
            let codex_start = busy || waiting || marked.starts_with(|c: char| c.is_alphanumeric());
            let project = rest.trim();
            (codex_start && !project.is_empty()).then(|| Tab { name: String::new(), title: project.into(), busy, waiting })
        }
    }
}

/// A project as Codex's title shows it (cut to 24 characters) is one of the folders of `cwd`: Codex
/// shows the repository's folder, else the working folder.
fn project_is(shown: &str, cwd: &str) -> bool {
    const PROJECT_CHARS: usize = 24;
    let head = shown.strip_suffix("...").filter(|_| shown.chars().count() == PROJECT_CHARS);
    cwd.split(['/', '\\']).filter(|p| !p.is_empty()).any(|part| head.map_or(part == shown, |h| part.starts_with(h)))
}

/// The rollouts of the two newest days, newest first: where a thread Codex has not named yet is.
fn recent_rollouts() -> Vec<PathBuf> {
    let newest = |dir: &Path, n: usize| -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        all.sort();
        all.into_iter().rev().take(n).collect()
    };
    let mut days = Vec::new();
    for year in newest(&home().join("sessions"), 2) {
        for month in newest(&year, 2) {
            days.extend(newest(&month, 2));
        }
    }
    days.sort();
    let mut files: Vec<PathBuf> = days
        .iter()
        .rev()
        .take(2)
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl")))
        .collect();
    // rollout-<local time>-<id>: the name sorts by when the thread started.
    files.sort();
    files.reverse();
    files
}

/// A thread name as its tab title shows it: whitespace collapsed, cut to 48 characters.
fn shown(name: &str) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() <= TITLE_NAME_CHARS {
        return name;
    }
    let head: String = name.chars().take(TITLE_NAME_CHARS - 3).collect();
    format!("{head}...")
}

fn uuid(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i,b)| match i {
        8 | 13 | 18 | 23 => b == b'-',
        _ => b.is_ascii_hexdigit(),
    })
}

// Paginated threads have rollout-<time>-<thread>_<segment>.jsonl.
// Only the first UUID identifies the mailbox and conversation.
fn rollout_id(path: &Path) -> Option<&str> {
    let stem = path.file_name()?.to_str()?.strip_prefix("rollout-")?.strip_suffix(".jsonl")?;
    let (thread, segment) = stem.split_once('_').unwrap_or((stem, ""));
    let id = thread.get(thread.len().checked_sub(36)?..)?;
    (uuid(id) && (segment.is_empty() || uuid(segment))).then_some(id)
}

static FOUND: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();

pub fn rollout(id: &str) -> Option<PathBuf> {
    let mut found = FOUND.get_or_init(Default::default).lock().unwrap();
    if let Some(p) = found.get(id).filter(|p| p.is_file()) {
        return Some(p.clone());
    }
    found.clear();
    let mut dirs = vec![home().join("sessions")];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                dirs.push(path);
            } else if let Some(id) = rollout_id(&path) {
                let slot = found.entry(id.to_owned()).or_default();
                if slot.file_name() < path.file_name() {
                    *slot = path;
                }
            }
        }
    }
    found.get(id).cloned()
}

fn metadata(path: &Path) -> Option<Value> {
    use std::io::BufRead;
    let line = std::io::BufReader::new(std::fs::File::open(path).ok()?).lines().next()?.ok()?;
    Some(serde_json::from_str::<Value>(&line).ok()?.get_mut("payload")?.take())
}

pub fn cwd(path: &Path) -> Option<String> {
    metadata(path)?.get("cwd")?.as_str().map(str::to_string)
}

// Leftover files are not sessions. Never acquire an exclusive writer lock.
fn held(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else { return false };
    #[cfg(windows)]
    {
        use std::io::Read;
        // Windows enforces byte-range locks even for zero-length files.
        (&file).read(&mut [0]).is_err_and(|e| e.raw_os_error() == Some(33))
    }
    #[cfg(not(windows))]
    {
        matches!(file.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock))
    }
}

fn writers(dir: &Path) -> Vec<String> {
    let mut ids = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(id) = path.file_name().and_then(|s| s.to_str()).and_then(|s| s.strip_suffix(".lock")) else { continue };
        if uuid(id) && held(&path) {
            ids.push(id.to_string());
        }
    }
    ids.sort();
    ids
}

/// A turn runs: the rollout's last turn event started one.
fn turn_runs(path: &Path) -> bool {
    crate::restore::last_line(path, |l| {
        // Inside a text, quotes are escaped: these only match the event's own type.
        if l.contains("\"type\":\"task_started\"") {
            Some(true)
        } else if l.contains("\"type\":\"task_complete\"") || l.contains("\"type\":\"turn_aborted\"") {
            Some(false)
        } else {
            None
        }
    })
    .unwrap_or(false)
}

/// A number for a thread that no process id takes (process ids stay far below 2^31).
fn pid_of(id: &str) -> u32 {
    let hash = id.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    0x8000_0000 | hash
}

/// The names of all threads Codex ever named, by id.
pub fn names() -> HashMap<String, String> {
    let mut index = Codex::default();
    index.read_index();
    index.names.into_iter().collect()
}

#[derive(Default)]
pub struct Codex {
    /// session_index.jsonl's length when read, and its threads (id, name), the last named last.
    index_len: u64,
    names: Vec<(String, String)>,
    /// Per thread: its rollout, its length when read, a turn runs, its folder.
    threads: HashMap<String, (PathBuf, u64, bool, String)>,
    /// The folder of each rollout looked at for an unnamed thread.
    folders: HashMap<PathBuf, String>,
    writers: Vec<String>,
    /// Thread id to where it runs, from its rollout's `originator`: (in a terminal, in VS Code);
    /// neither = the Codex app.
    editors: HashMap<String, (bool, bool)>,
    /// The newest rollout and the index's length at the last `news()`.
    seen: (Option<PathBuf>, u64),
}

impl Codex {
    fn read_index(&mut self) {
        let path = index_path();
        let len = std::fs::metadata(&path).map_or(0, |m| m.len());
        if len == self.index_len {
            return;
        }
        self.index_len = len;
        self.names.clear();
        for line in std::fs::read_to_string(&path).unwrap_or_default().lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let (Some(id), Some(name)) = (v.get("id").and_then(Value::as_str), v.get("thread_name").and_then(Value::as_str)) else { continue };
            self.names.retain(|(i, _)| i != id);
            self.names.push((id.into(), name.into()));
        }
    }

    /// The Codex sessions the terminal tabs titled `titles` show.
    pub fn sessions(&mut self, titles: &[String]) -> Vec<Session> {
        let tabs: Vec<Tab> = titles.iter().filter_map(|t| read_title(t)).collect();

        self.read_index();
        let mut out: Vec<Session> = Vec::new();
        for id in &self.writers {
            if !self.editors.contains_key(id) {
                let Some(meta) = rollout(id).and_then(|p| metadata(&p)) else { continue };
                if meta["id"] != *id || meta["source"] != "vscode" || meta["thread_source"].as_str().is_some_and(|s| !matches!(s, "user" | "agent_created_thread")) {
                    continue;
                }
                // All of them say source "vscode"; the originator tells the Codex app, the terminal
                // (codex-tui) and the editor apart.
                let place = match meta["originator"].as_str() {
                    Some("Codex Desktop") => (false, false),
                    Some("codex-tui") => (true, false),
                    _ => (false, true),
                };
                self.editors.insert(id.clone(), place);
            }
        }
        self.editors.retain(|id, _| self.writers.contains(id));
        for id in self.writers.clone() {
            let Some(&(interactive, vscode)) = self.editors.get(&id) else { continue };
            let (runs, cwd) = self.thread(&id);
            let name = self.names.iter().find(|(i, _)| i == &id).map(|(_, n)| n.clone()).filter(|n| !n.is_empty());
            out.push(Session {
                pid: pid_of(&id), named: name.is_some(),
                name: name.unwrap_or_else(|| format!("Codex-{}", &id[28..])), id,
                interactive, vscode, background: false, codex: true, claude_app: false,
                conversation: String::new(), title: String::new(), remote: String::new(),
                status: if runs { "busy" } else { "idle" }.into(),
                waiting_for: String::new(), cwd, since_ms: 0,
            });
        }
        // Threads Codex has not named yet (id, folder), newest first; read when a title asks for them.
        let mut unnamed: Option<Vec<(String, String)>> = None;
        for tab in tabs {
            let found = if tab.name.is_empty() {
                // The newest unnamed thread working in that project, under the project's name.
                let list = unnamed.get_or_insert_with(|| self.unnamed());
                let at = list.iter().position(|(id, cwd)| !out.iter().any(|s| &s.id == id) && project_is(&tab.title, cwd));
                at.map(|i| (list.remove(i).0, tab.title.clone()))
            } else {
                // Two threads under one name: the one named last.
                self.names.iter().rev().find(|(id, n)| !self.editors.contains_key(id) && shown(n) == tab.name).cloned()
            };
            let Some((id, name)) = found else { continue };
            if out.iter().any(|s| s.id == id) {
                continue;
            }
            let (runs, cwd) = self.thread(&id);
            let (status, waiting_for) = if tab.waiting {
                ("waiting", "action required")
            } else if tab.busy || runs {
                ("busy", "")
            } else {
                ("idle", "")
            };
            out.push(Session {
                pid: pid_of(&id),
                id,
                name,
                named: true,
                interactive: true,
                vscode: false,
                background: false,
                codex: true, claude_app: false,
                conversation: String::new(),
                title: tab.title,
                remote: String::new(),
                status: status.into(),
                waiting_for: waiting_for.into(),
                cwd,
                since_ms: 0,
            });
        }
        self.threads.retain(|id, _| out.iter().any(|s| &s.id == id));
        out
    }

    /// A thread started or got its name since the last call: its tab title is worth reading now, not
    /// at the next timed read (Codex names a thread about 3 s after its first message).
    pub fn news(&mut self) -> bool {
        let now = (recent_rollouts().into_iter().next(), std::fs::metadata(index_path()).map_or(0, |m| m.len()));
        let active = writers(&home().join("thread-writer-locks"));
        let changed = now != self.seen || active != self.writers;
        if now.0 != self.seen.0 || active != self.writers {
            FOUND.get_or_init(Default::default).lock().unwrap().clear();
            self.threads.clear();
        }
        self.writers = active;
        self.seen = now;
        changed
    }

    /// Threads of the two newest days that have no name yet (id, folder), newest first.
    fn unnamed(&mut self) -> Vec<(String, String)> {
        let mut list = Vec::new();
        for path in recent_rollouts() {
            let Some(id) = rollout_id(&path).map(str::to_owned) else { continue };
            if self.names.iter().any(|(i, _)| *i == id) {
                continue;
            }
            let folder = self.folders.entry(path.clone()).or_insert_with(|| cwd(&path).unwrap_or_default()).clone();
            if !folder.is_empty() {
                list.push((id, folder));
            }
        }
        list
    }

    /// Between two reads of the tab titles: whether a turn runs, from the rollouts. Waiting stays as
    /// the title last said.
    pub fn refresh(&mut self, sessions: &mut [Session]) {
        for s in sessions.iter_mut().filter(|s| s.status != "waiting") {
            let (runs, _) = self.thread(&s.id);
            s.status = if runs { "busy" } else { "idle" }.into();
        }
    }

    /// A thread's rollout read again when it grew: a turn runs, and its folder.
    fn thread(&mut self, id: &str) -> (bool, String) {
        if let Some((path, len, runs, cwd)) = self.threads.get_mut(id) {
            let now = std::fs::metadata(&*path).map_or(0, |m| m.len());
            if now != *len {
                (*len, *runs) = (now, turn_runs(path));
            }
            return (*runs, cwd.clone());
        }
        let Some(path) = rollout(id) else { return (false, String::new()) };
        let len = std::fs::metadata(&path).map_or(0, |m| m.len());
        let (runs, cwd) = (turn_runs(&path), cwd(&path).unwrap_or_default());
        self.threads.insert(id.into(), (path, len, runs, cwd.clone()));
        (runs, cwd)
    }
}


/// Only public identifiers and a fixed notice go to Codex. Neither a new thread nor a
/// second app server is needed. The app that owns the thread drains its native queue.
pub fn queue_inbox(id: &str, from: &str, pending: impl Fn() -> bool) -> Result<(), String> {
    if !uuid(id) { return Err("invalid thread ID".into()); }
    let cli = crate::setup::codex_cli().ok_or("Codex CLI not found")?;
    if !pending() { return Ok(()); }
    let from = if from.is_empty() { "an agent" } else { from };
    let notice = if from == crate::hub::USER {
        format!("Agent Signals: your user typed a message for you in its window. Read it with read_inbox (session_id {id}), do what it asks now, in this turn, and answer here in this chat.")
    } else {
        format!("Agent Signals: new message from {from}. Read it with read_inbox (session_id {id}). If it gives you work, do that work now in this turn and report with send_message when it is done or when you are blocked. A short reply alone does not finish the turn.")
    };
    again(&[2, 5, 15], pending, || match crate::setup::run(crate::setup::hidden(&cli).args(["queue", "--thread", id, "--message", &notice]))? {
        (true, _) => Ok(()),
        (false, why) => Err(why.lines().rfind(|l| !l.trim().is_empty()).map_or("codex queue was rejected".into(), |l| l.trim().chars().take(200).collect())),
    })
}

/// Codex drops the connection now and then before it stands ("Handshake not finished"): tried again after
/// these seconds, as long as there is something to say.
fn again(waits: &[u64], pending: impl Fn() -> bool, go: impl Fn() -> Result<(), String>) -> Result<(), String> {
    let mut last = go();
    for wait in waits {
        if last.is_ok() { break; }
        std::thread::sleep(std::time::Duration::from_secs(*wait));
        if !pending() { return Ok(()); }
        last = go();
    }
    last
}
#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn a_dropped_wake_is_tried_again() {
        use std::cell::Cell;
        let run = |works_at: u32, unread_until: u32| {
            let tries = Cell::new(0);
            let result = again(&[0, 0, 0], || tries.get() < unread_until, || {
                tries.set(tries.get() + 1);
                if tries.get() >= works_at { Ok(()) } else { Err("dropped".into()) }
            });
            (tries.get(), result.is_ok())
        };
        assert_eq!(run(1, 9), (1, true));
        assert_eq!(run(2, 9), (2, true));
        assert_eq!(run(9, 9), (4, false));
        assert_eq!(run(9, 2), (2, true), "read meanwhile");
    }

    #[test]
    fn paginated_rollouts_keep_thread_id() {
        let id = "01a25ad6-2ca0-7f51-8b48-3e06f2508594";
        let base = format!("rollout-2026-12-09T13-45-17-{id}");
        for tail in ["", "_01a25ad6-2ca0-7f51-8b48-3e06f2508595"] {
            assert_eq!(rollout_id(Path::new(&format!("{base}{tail}.jsonl"))), Some(id));
        }
        assert_eq!(rollout_id(Path::new("rollout-🧪12345678901234567890123456789012345.jsonl")), None);
    }

    #[test]
    fn only_held_thread_locks_count() {
        let dir = std::env::temp_dir().join(format!("as-writer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let id = "01a25ad6-2ca0-7f51-8b48-3e06f2508594";
        let path = dir.join(format!("{id}.lock"));
        let file = std::fs::File::create(&path).unwrap();
        assert!(writers(&dir).is_empty());
        file.try_lock().unwrap();
        assert_eq!(writers(&dir), [id]);
        drop(file);
        assert!(writers(&dir).is_empty());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    #[ignore = "requires running from a live Codex Desktop thread"]
    fn live_desktop() {
        let id = std::env::var("CODEX_THREAD_ID").unwrap();
        let mut codex = Codex::default();
        assert!(codex.news());
        let sessions = codex.sessions(&[]);
        for s in &sessions {
            println!("{} {} {:?}", s.name, s.status, rollout(&s.id).unwrap().file_name());
        }
        let me = sessions.iter().find(|s| s.id == id).unwrap();
        assert!(!me.vscode && !me.interactive && me.codex);
        assert_eq!(me.status, "busy");
        assert_eq!(sessions.iter().map(|s| s.pid).collect::<std::collections::HashSet<_>>().len(), sessions.len());
    }

    #[test]
    fn titles() {
        let tab = |name: &str, busy, waiting| Some(Tab { name: name.into(), title: format!("{name} | Agents"), busy, waiting });
        assert_eq!(read_title("Access shared Chrome instance | Agents"), tab("Access shared Chrome instance", false, false));
        assert_eq!(read_title("⠋ Access shared Chrome instance | Agents"), tab("Access shared Chrome instance", true, false));
        assert_eq!(read_title("● ⠴ Fix it | Agents"), tab("Fix it", true, false));
        assert_eq!(read_title("[ ! ] Action Required | Fix it | Agents"), tab("Fix it", false, true));
        assert_eq!(read_title("[ . ] Action Required | Fix it | Agents"), tab("Fix it", false, true));
        let unnamed = |busy, waiting| Some(Tab { name: String::new(), title: "Agents".into(), busy, waiting });
        assert_eq!(read_title("Agents"), unnamed(false, false));
        assert_eq!(read_title("⠙ Agents"), unnamed(true, false));
        assert_eq!(read_title("[ ! ] Action Required | Agents"), unnamed(false, true));
        assert_eq!(read_title("✳ api-server"), None);
        assert_eq!(read_title("◑ api-server"), None);
    }

    #[test]
    fn projects() {
        assert!(project_is("Agents", r"C:\Users\me\Agents"));
        assert!(project_is("AgentSignals", "/Users/me/AgentSignals/src"));
        assert!(!project_is("Agent", "/Users/me/Agents"));
        assert!(project_is("a-very-long-project-n...", "/Users/me/a-very-long-project-name-here"));
    }

    #[test]
    fn names_as_shown() {
        assert_eq!(shown("Access  shared\nChrome"), "Access shared Chrome");
        let long = "hi i would need you to work with an automated browser, can…";
        assert_eq!(shown(long), "hi i would need you to work with an automated...");
        assert_eq!(shown(long).chars().count(), 48);
    }

    #[test]
    fn turns() {
        let path = std::env::temp_dir().join(format!("as-codex-{}.jsonl", std::process::id()));
        let line = |t: &str| format!("{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"{t}\"}}}}\n");
        let text = "{\"type\":\"response_item\",\"payload\":{\"text\":\"\\\"type\\\":\\\"task_complete\\\"\"}}\n";
        std::fs::write(&path, line("task_started") + text).unwrap();
        assert!(turn_runs(&path));
        std::fs::write(&path, line("task_started") + &line("task_complete")).unwrap();
        assert!(!turn_runs(&path));
        std::fs::write(&path, line("task_started") + &line("turn_aborted")).unwrap();
        assert!(!turn_runs(&path));
        let _ = std::fs::remove_file(&path);
        assert!(pid_of("01a25ad6-2ca0-7f51-8b48-3e06f2508594") >= 0x8000_0000);
    }
}
