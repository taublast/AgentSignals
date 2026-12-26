//! Remembers the open Claude Code sessions, so that they can be reopened after a reboot closed
//! them all: `claude --resume <id>` in Windows Terminal, in their windows and tab order.

use crate::platform;
use crate::state::{self, Session};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A session as it is reopened.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub id: String,
    /// Its own name for `-n`; empty when Claude Code made the name up.
    pub name: String,
    /// What the window shows for it.
    pub label: String,
    /// The folder it was started in.
    pub cwd: String,
    /// The `--permission-mode` it last ran with; empty for the default.
    pub mode: String,
    /// Its terminal window (tabs of one window share the number) and tab position.
    pub window: u32,
    pub tab: u32,
    /// An OpenAI Codex thread (`codex resume <id>`), not a Claude Code session.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub codex: bool,
    /// Epoch ms it closed while the app was running; 0 = open when the app last saw it, also when
    /// a reboot closed it.
    #[serde(default)]
    pub closed_at: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    /// Sessions started in the home folder reopen in this folder instead: Claude Code asks to
    /// trust the home folder every time, a folder trusted once stays trusted. Empty: as started.
    #[serde(default)]
    reopen_home_in: String,
    #[serde(default)]
    sessions: Vec<Saved>,
}

/// A session that disappears counts as closed only this long after: a shutdown ends the sessions
/// one by one before it ends the app, so the ones a reboot closed stay marked open.
const CLOSED_AFTER: Duration = Duration::from_secs(30);

pub struct Memory {
    pub saved: Vec<Saved>,
    pub reopen_home_in: String,
    /// Ids seen running since the app started.
    seen: HashSet<String>,
    /// Ids that stopped running, and when.
    gone: HashMap<String, Instant>,
    /// Ids being reopened, and since when.
    pub reopening: HashMap<String, Instant>,
    /// When sessions.json was last written before this start (epoch ms, 0 unknown): sessions that
    /// were running then were closed by a reboot only if the computer started after it.
    written_ms: u64,
}

fn path() -> PathBuf {
    state::data_dir().join("sessions.json")
}

impl Memory {
    pub fn load() -> Memory {
        let written_ms = std::fs::metadata(path()).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
        let mut file: File = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // A session without a conversation (closed before its first message) cannot be resumed;
        // the running ones come back with the first poll.
        file.sessions.retain(|s| conversation(s).is_some());
        Memory { saved: file.sessions, reopen_home_in: file.reopen_home_in, seen: HashSet::new(), gone: HashMap::new(), reopening: HashMap::new(), written_ms }
    }

    pub fn save(&self) {
        let file = File { reopen_home_in: self.reopen_home_in.clone(), sessions: self.saved.clone() };
        let _ = std::fs::create_dir_all(state::data_dir());
        if let Err(e) = std::fs::write(path(), serde_json::to_vec_pretty(&file).unwrap()) {
            eprintln!("saving {}: {e}", path().display());
        }
    }

    /// Remembered sessions that were open when the app last ran and are not running now: what a
    /// reboot closed.
    /// Without a reboot since then they were closed while the app was not running: they are marked
    /// closed (as of the last write) and not offered.
    pub fn closed(&mut self, live: &[Session]) -> Vec<Saved> {
        let stopped: Vec<String> = self.saved.iter().filter(|s| s.closed_at == 0 && !self.seen.contains(&s.id) && !live.iter().any(|l| l.id == s.id)).map(|s| s.id.clone()).collect();
        if stopped.is_empty() {
            return Vec::new();
        }
        let rebooted = self.written_ms == 0 || platform::boot_ms().is_none_or(|boot| boot > self.written_ms);
        if !rebooted {
            for s in self.saved.iter_mut().filter(|s| stopped.contains(&s.id)) {
                s.closed_at = self.written_ms;
            }
            self.save();
            return Vec::new();
        }
        self.saved.iter().filter(|s| stopped.contains(&s.id)).cloned().collect()
    }

    /// Every remembered session that is not running, the last closed first; sessions are told apart
    /// by id, so two conversations with one name are two rows.
    pub fn inactive(&self, live: &[Session]) -> Vec<Saved> {
        let mut list: Vec<Saved> = self.saved.iter().filter(|s| !live.iter().any(|l| l.id == s.id)).cloned().collect();
        list.sort_by_cached_key(|s| (std::cmp::Reverse(if s.closed_at == 0 { u64::MAX } else { s.closed_at }), s.label.to_lowercase()));
        list
    }

    /// The running sessions now: new ones are remembered, positions refreshed from `layout`
    /// (window, tab, tab title), stopped ones queued to be forgotten.
    pub fn update(&mut self, live: &[Session], layout: &[(u32, u32, String)]) {
        let now = Instant::now();
        for s in live.iter().filter(|s| !s.id.is_empty() && s.interactive) {
            self.seen.insert(s.id.clone());
            self.gone.remove(&s.id);
            let tab_title = if s.title.is_empty() { &s.name } else { &s.title };
            let place = layout.iter().find(|(_, _, t)| state::tab_is(t, tab_title)).map(|(w, t, _)| (*w, *t));
            let label = if s.named { s.name.clone() } else { tab_title.clone() };
            match self.saved.iter_mut().find(|x| x.id == s.id) {
                Some(x) => {
                    x.closed_at = 0;
                    x.label = label;
                    x.name = if s.named { s.name.clone() } else { String::new() };
                    if let Some((w, t)) = place {
                        (x.window, x.tab) = (w, t);
                    }
                }
                None => {
                    let info = if s.codex { None } else { launch_info(&s.id) };
                    let (cwd, mode) = info.unwrap_or_else(|| (s.cwd.clone(), String::new()));
                    let (window, tab) = place.unwrap_or((u32::MAX, u32::MAX));
                    let name = if s.named { s.name.clone() } else { String::new() };
                    self.saved.push(Saved { id: s.id.clone(), name, label, cwd, mode, window, tab, codex: s.codex, closed_at: 0 });
                }
            }
        }
        for id in &self.seen {
            if !live.iter().any(|l| &l.id == id) {
                self.gone.entry(id.clone()).or_insert(now);
            }
        }
        self.save();
    }

    /// Marks the sessions that stopped `CLOSED_AFTER` ago closed, as of when they stopped.
    pub fn close_expired(&mut self) {
        let now = state::now_ms();
        let expired: Vec<(String, u64)> = self
            .gone
            .iter()
            .filter(|(_, t)| t.elapsed() >= CLOSED_AFTER)
            .map(|(id, t)| (id.clone(), now.saturating_sub(t.elapsed().as_millis() as u64)))
            .collect();
        if expired.is_empty() {
            return;
        }
        for (id, at) in expired {
            self.gone.remove(&id);
            self.seen.remove(&id);
            if let Some(s) = self.saved.iter_mut().find(|s| s.id == id) {
                s.closed_at = at;
            }
        }
        // A session closed before its first message has no conversation to resume.
        self.saved.retain(|s| s.closed_at == 0 || conversation(s).is_some());
        self.save();
    }

    /// Marks sessions closed now: offered after a reboot and declined, they stay in the list.
    pub fn mark_closed(&mut self, ids: &[String]) {
        let now = state::now_ms();
        for s in self.saved.iter_mut().filter(|s| ids.contains(&s.id)) {
            s.closed_at = now;
        }
        self.save();
    }

    pub fn forget(&mut self, ids: &[String]) {
        self.saved.retain(|s| !ids.contains(&s.id));
        for id in ids {
            self.gone.remove(id);
            self.seen.remove(id);
        }
        self.save();
    }
}

/// The transcript of a session, in whichever project folder Claude Code put it.
pub(crate) fn transcript(id: &str) -> Option<PathBuf> {
    let projects = platform::home_dir().join(".claude").join("projects");
    std::fs::read_dir(projects).ok()?.flatten().map(|d| d.path().join(format!("{id}.jsonl"))).find(|p| p.is_file())
}

/// What a remembered session's conversation is kept in: Claude Code's transcript or Codex's rollout.
fn conversation(s: &Saved) -> Option<PathBuf> {
    if s.codex { crate::codex::rollout(&s.id) } else { transcript(&s.id) }
}

/// The folder a session was started in (its first `cwd`) and its last permission mode.
fn launch_info(id: &str) -> Option<(String, String)> {
    let path = transcript(id)?;
    let field = |line: &str, key: &str| serde_json::from_str::<Value>(line).ok()?.get(key)?.as_str().map(str::to_string);
    let mut file = std::fs::File::open(&path).ok()?;
    let cwd = BufReader::new(&mut file).lines().take(200).map_while(Result::ok).find_map(|l| field(&l, "cwd"))?;
    Some((cwd, last_mode(&path).unwrap_or_default()))
}

/// The permission mode of a conversation's last prompt, read from the end of its transcript back,
/// however far: tool output can fill megabytes after it.
fn last_mode(path: &std::path::Path) -> Option<String> {
    last_line(path, |l| {
        l.contains("\"permissionMode\"").then_some(())?;
        serde_json::from_str::<Value>(l).ok()?.get("permissionMode")?.as_str().map(str::to_string)
    })
}

/// The last line of a JSON lines file `pick` gives a value for, read from the end back in 1 MB
/// chunks, however far.
pub(crate) fn last_line<T>(path: &std::path::Path, pick: impl Fn(&str) -> Option<T>) -> Option<T> {
    const CHUNK: u64 = 1024 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let mut end = file.metadata().ok()?.len();
    // The start of the line cut by the previous chunk's beginning.
    let mut carry: Vec<u8> = Vec::new();
    while end > 0 {
        let start = end.saturating_sub(CHUNK);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut buf = vec![0; (end - start) as usize];
        file.read_exact(&mut buf).ok()?;
        buf.extend_from_slice(&carry);
        // Unless this is the file's start, the first line is partial: kept for the next chunk.
        let cut = if start == 0 { 0 } else { buf.iter().position(|&b| b == b'\n').map_or(buf.len(), |i| i + 1) };
        let found = String::from_utf8_lossy(&buf[cut..]).lines().rev().find_map(&pick);
        if found.is_some() {
            return found;
        }
        buf.truncate(cut);
        carry = buf;
        end = start;
    }
    None
}

/// The folder a session reopens in: `home_in` for one started in the home folder, when set. A
/// folder that is gone (moved, deleted) gives `home_in` or the home folder: Windows Terminal starts
/// nothing in a missing folder. On macOS the app never looks at the folder: looking inside Desktop,
/// Documents or Downloads makes macOS ask for access in Agent Signals' name. The shell there falls
/// back to the home folder itself (`platform::open_session`).
fn start_folder(cwd: &str, home: &str, home_in: &str) -> String {
    start_folder_in(cwd, home, home_in, !cfg!(target_os = "macos"))
}

fn start_folder_in(cwd: &str, home: &str, home_in: &str, look: bool) -> String {
    let is_dir = |f: &str| !f.is_empty() && (!look || std::path::Path::new(f).is_dir());
    let from_home = cwd.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(home.trim_end_matches(['\\', '/']));
    if (from_home || !is_dir(cwd)) && is_dir(home_in) {
        home_in.to_string()
    } else if !is_dir(cwd) {
        home.to_string()
    } else {
        cwd.to_string()
    }
}

/// Claude Code's program: the first of `names` (`platform::CLAUDE_PROGRAMS`) in `dirs`, by its full
/// path: a terminal may not search PATH the way a shell does.
fn find_claude(dirs: impl IntoIterator<Item = PathBuf>, names: &[&str]) -> Option<PathBuf> {
    dirs.into_iter().flat_map(|d| names.iter().map(move |f| d.join(f))).find(|p| p.is_file())
}

/// Claude Code on this machine: on PATH, else where its installers put it.
pub(crate) fn claude() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_claude(std::env::split_paths(&path).chain(platform::claude_dirs()), platform::CLAUDE_PROGRAMS)
}

/// Codex on this machine, found the same way.
pub(crate) fn codex() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_claude(std::env::split_paths(&path).chain(platform::codex_dirs()), platform::CODEX_PROGRAMS)
}

/// The command that reopens one session: Claude Code (`claude`, its path) with its conversation,
/// permission mode and name.
fn claude_command(s: &Saved, claude: &str) -> Vec<String> {
    let mut args: Vec<String> = [claude, "--resume", &s.id].map(String::from).to_vec();
    if !s.mode.is_empty() {
        args.extend(["--permission-mode".into(), s.mode.clone()]);
    }
    if !s.name.is_empty() {
        args.extend(["-n".into(), s.name.clone()]);
    }
    args
}

/// Removes this process's `CLAUDE*` variables from a command: started from inside a Claude session,
/// the app carries its markers, and a session that inherits them runs as that session's child (no
/// transcript saving).
pub fn without_claude_markers(command: &mut std::process::Command) {
    for key in claude_markers() {
        command.env_remove(key);
    }
}

/// The names of this process's `CLAUDE*` variables. A platform that starts the session through a
/// terminal of its own, not as a child of this process, drops them in the command line instead.
pub fn claude_markers() -> Vec<String> {
    std::env::vars().map(|(k, _)| k).filter(|k| k.starts_with("CLAUDE")).collect()
}

/// Reopens the sessions in their windows and tab order, a few seconds apart, on a thread of its own;
/// sessions started in the home folder in `home_in` when it is set. `failed` hears why one could not
/// be started; the rest are not tried then (the same reason would stop them all).
pub fn reopen(mut list: Vec<Saved>, home_in: &str, failed: impl Fn(&Saved, String) + Send + 'static) {
    list.sort_by_key(|s| (s.window, s.tab));
    let home = platform::home_dir().to_string_lossy().into_owned();
    for s in &mut list {
        s.cwd = start_folder(&s.cwd, &home, home_in);
    }
    std::thread::spawn(move || {
        // Windows get fresh numbers in the order they come, sessions without a known window go last.
        let mut numbers: Vec<u32> = Vec::new();
        for s in &list {
            if !numbers.contains(&s.window) {
                numbers.push(s.window);
            }
            if let Err(e) = open_tab(s, Some(&format!("agents-{}", numbers.iter().position(|w| *w == s.window).unwrap() + 1)), None) {
                failed(s, e);
                return;
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

/// Reopens one session in a new tab of the terminal window used last, in `mode` when given.
pub fn reopen_one(mut s: Saved, home_in: &str, mode: Option<String>) -> Result<(), String> {
    s.cwd = start_folder(&s.cwd, &platform::home_dir().to_string_lossy(), home_in);
    open_tab(&s, None, mode)
}

/// Opens a background job in a new tab of the terminal window used last (`claude attach <name>`).
pub fn attach(cwd: &str, name: &str) -> Result<(), String> {
    let claude = claude().ok_or("Claude Code (claude) not found")?;
    platform::open_session(cwd, &[claude.to_string_lossy().into_owned(), "attach".into(), name.into()], None, Some(name))
}

/// Starts a new Claude Code or Codex session in `cwd` with `prompt` as its first message, in a new
/// tab of the terminal window used last; `mode` is a Claude permission mode, mapped for Codex.
pub fn start(codex_agent: bool, cwd: &str, prompt: &str, name: &str, mode: &str) -> Result<(), String> {
    let mut args = Vec::new();
    if codex_agent {
        args.push(codex().ok_or("Codex (codex) not found")?.to_string_lossy().into_owned());
        match mode {
            "bypassPermissions" => args.push("--dangerously-bypass-approvals-and-sandbox".into()),
            // What --full-auto meant before Codex dropped it (0.177): edits in the workspace, asks for the rest.
            "acceptEdits" | "auto" => args.extend(["--sandbox".into(), "workspace-write".into(), "--ask-for-approval".into(), "on-request".into()]),
            _ => {}
        }
        // The prompt after "--": text that starts with a dash cannot pass for one of the settings.
        args.push("--".into());
    } else {
        args.push(claude().ok_or("Claude Code (claude) not found")?.to_string_lossy().into_owned());
        args.extend(["--permission-mode".into(), mode.to_string()]);
        if !name.is_empty() {
            args.extend(["-n".into(), name.to_string()]);
        }
    }
    // ponytail: Windows Terminal re-splits its command line and drops double quotes inside an
    // argument; single quotes keep the prompt readable. Pass the prompt through a file if exact text matters.
    args.push(if cfg!(windows) { prompt.replace('"', "'") } else { prompt.to_string() });
    platform::open_session(cwd, &args, None, Some(name).filter(|n| !n.is_empty()))
}

/// Opens the session's tab, in `mode`, else in the mode it ran in at the end (not the one it was
/// first seen with).
fn open_tab(s: &Saved, group: Option<&str>, mode: Option<String>) -> Result<(), String> {
    if s.codex {
        // Codex keeps the thread's name and its own settings.
        let codex = codex().ok_or("Codex (codex) not found")?;
        return platform::open_session(&s.cwd, &[codex.to_string_lossy().into_owned(), "resume".into(), s.id.clone()], group, None);
    }
    let claude = claude().ok_or("Claude Code (claude) not found")?;
    let mut s = s.clone();
    if let Some(mode) = mode.or_else(|| transcript(&s.id).and_then(|p| last_mode(&p))) {
        s.mode = mode;
    }
    platform::open_session(&s.cwd, &claude_command(&s, &claude.to_string_lossy()), group, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_mode_far_back() {
        let path = std::env::temp_dir().join(format!("as-mode-{}.jsonl", std::process::id()));
        let filler = format!("{{\"type\":\"tool\",\"out\":\"{}\"}}
", "x".repeat(3000));
        let mut text = String::from("{\"permissionMode\":\"auto\"}
{\"permissionMode\":\"bypassPermissions\"}
");
        for _ in 0..1500 {
            text.push_str(&filler);
        }
        std::fs::write(&path, &text).unwrap();
        assert_eq!(last_mode(&path).as_deref(), Some("bypassPermissions"));
        std::fs::write(&path, &filler).unwrap();
        assert_eq!(last_mode(&path), None);
        let _ = std::fs::remove_file(&path);
    }

    /// A fresh folder under the system temp folder.
    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("agentsignals-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn start_folders() {
        let root = temp("folders");
        let (home, agents, work) = (root.join("me"), root.join("me").join("Agents"), root.join("work"));
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let [home, agents, work] = [&home, &agents, &work].map(|p| p.to_string_lossy().into_owned());
        let gone = root.join("deleted").to_string_lossy().into_owned();
        // Started in the home folder: reopens in home_in when set, else at home.
        assert_eq!(start_folder(&home, &home, &agents), agents);
        assert_eq!(start_folder(&(home.to_uppercase() + "\\"), &home, &agents), agents);
        assert_eq!(start_folder(&home, &home, ""), home);
        // Started elsewhere: there.
        assert_eq!(start_folder(&work, &home, &agents), work);
        // That folder is gone: home_in, else home; a missing home_in counts as unset.
        assert_eq!(start_folder_in(&gone, &home, &agents, true), agents);
        // Without looking (macOS): home_in for the home folder, else the folder as it was.
        assert_eq!(start_folder_in(&home, &home, &agents, false), agents);
        assert_eq!(start_folder_in(&gone, &home, &agents, false), gone);
        assert_eq!(start_folder_in(&home, &home, "", false), home);
        assert_eq!(start_folder_in(&gone, &home, "", true), home);
        assert_eq!(start_folder_in(&home, &home, &gone, true), home);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn claude_from_any_installer() {
        let root = temp("claude");
        let (native, npm, empty) = (root.join("native"), root.join("npm"), root.join("empty"));
        for d in [&native, &npm, &empty] {
            std::fs::create_dir_all(d).unwrap();
        }
        // Windows' names; other systems list theirs in platform::CLAUDE_PROGRAMS.
        let names = &["claude.exe", "claude.cmd", "claude.bat"];
        std::fs::write(native.join("claude.exe"), "").unwrap();
        std::fs::write(npm.join("claude.cmd"), "").unwrap();
        // npm's claude.cmd alone: found by its full path.
        assert_eq!(find_claude([empty.clone(), npm.clone()], names), Some(npm.join("claude.cmd")));
        // The first folder on PATH wins, as in a terminal.
        assert_eq!(find_claude([npm.clone(), native.clone()], names), Some(npm.join("claude.cmd")));
        assert_eq!(find_claude([native.clone(), npm.clone()], names), Some(native.join("claude.exe")));
        assert_eq!(find_claude([empty.clone()], names), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn inactive_last_closed_first() {
        let saved = |id: &str, closed_at| Saved { id: id.into(), label: id.into(), closed_at, ..Saved::default() };
        let mut memory = Memory {
            saved: vec![saved("a", 100), saved("live", 0), saved("b", 0), saved("c", 300)],
            reopen_home_in: String::new(),
            seen: HashSet::new(),
            gone: HashMap::new(),
            reopening: HashMap::new(),
            written_ms: 0,
        };
        let live = [Session { pid: 1, id: "live".into(), name: "live".into(), named: true, interactive: true, vscode: false, background: false, codex: false, claude_app: false, conversation: String::new(), title: String::new(), remote: String::new(), status: "idle".into(), waiting_for: String::new(), cwd: String::new(), since_ms: 0 }];
        // Open when the app last saw it (a reboot closed it) first, then the last closed.
        let ids: Vec<String> = memory.inactive(&live).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["b", "c", "a"]);
        // Only the one never closed while the app ran is offered after a reboot.
        assert_eq!(memory.closed(&live).len(), 1);
    }

    #[test]
    fn reopen_command() {
        let s = Saved { id: "abc".into(), name: "api-server".into(), mode: "bypassPermissions".into(), ..Saved::default() };
        assert_eq!(claude_command(&s, "/bin/claude").join(" "), "/bin/claude --resume abc --permission-mode bypassPermissions -n api-server");
        let unnamed = Saved { id: "abc".into(), ..Saved::default() };
        assert_eq!(claude_command(&unnamed, "claude").join(" "), "claude --resume abc");
    }
}
