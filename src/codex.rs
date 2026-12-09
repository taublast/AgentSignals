//! OpenAI Codex CLI sessions. Codex runs its conversations (threads) in one background server and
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
    index_path().is_file()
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

/// The rollout file of a thread, wherever Codex put it.
pub fn rollout(id: &str) -> Option<PathBuf> {
    static FOUND: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    let found = FOUND.get_or_init(Default::default);
    if let Some(p) = found.lock().unwrap().get(id).filter(|p| p.is_file()) {
        return Some(p.clone());
    }
    // ponytail: a thread whose rollout is gone walks the folders on every ask; cache misses if it shows up.
    let mut all = HashMap::new();
    let mut dirs = vec![home().join("sessions")];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() {
                dirs.push(path);
            } else if let Some(stem) = path.file_stem().and_then(|s| s.to_str()).filter(|s| s.starts_with("rollout-")) {
                // rollout-2026-12-09T13-45-17-<36-character id>
                if let Some(at) = stem.len().checked_sub(36) {
                    all.insert(stem[at..].to_string(), path.clone());
                }
            }
        }
    }
    let path = all.get(id).cloned();
    *found.lock().unwrap() = all;
    path
}

/// The folder a thread works in, from its rollout's first line.
pub fn cwd(path: &Path) -> Option<String> {
    use std::io::BufRead;
    let line = std::io::BufReader::new(std::fs::File::open(path).ok()?).lines().next()?.ok()?;
    serde_json::from_str::<Value>(&line).ok()?.get("payload")?.get("cwd")?.as_str().map(str::to_string)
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

#[derive(Default)]
pub struct Codex {
    /// session_index.jsonl's length when read, and its threads (id, name), the last named last.
    index_len: u64,
    names: Vec<(String, String)>,
    /// Per thread: its rollout, its length when read, a turn runs, its folder.
    threads: HashMap<String, (PathBuf, u64, bool, String)>,
    /// The folder of each rollout looked at for an unnamed thread.
    folders: HashMap<PathBuf, String>,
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
        if tabs.is_empty() {
            return Vec::new();
        }
        self.read_index();
        let mut out: Vec<Session> = Vec::new();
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
                self.names.iter().rev().find(|(_, n)| shown(n) == tab.name).cloned()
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
                codex: true,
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
        let changed = now != self.seen;
        self.seen = now;
        changed
    }

    /// Threads of the two newest days that have no name yet (id, folder), newest first.
    fn unnamed(&mut self) -> Vec<(String, String)> {
        let mut list = Vec::new();
        for path in recent_rollouts() {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            let Some(id) = stem.len().checked_sub(36).map(|at| stem[at..].to_string()) else { continue };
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

#[cfg(test)]
mod tests {
    use super::*;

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
