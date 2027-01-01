//! What the worker, the HTTP server and the UI share: sessions, rules, notes, the event log.

use crate::i18n::tr;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub type Shared = std::sync::Arc<std::sync::Mutex<State>>;

impl Session {
    /// The id of the transcript that holds the conversation now.
    pub fn transcript_id(&self) -> &str {
        if self.conversation.is_empty() { &self.id } else { &self.conversation }
    }

    /// A thread in the Codex desktop app: no terminal tab and no process of its own (its key is
    /// synthetic), so no tab or process action applies to it.
    pub fn desktop(&self) -> bool {
        self.claude_app || (self.codex && !self.interactive && !self.vscode)
    }
}

/// One live Claude Code session, read from `~/.claude/sessions/<pid>.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Session {
    pub pid: u32,
    /// Claude Code's session (conversation) id: `claude --resume <id>` reopens it.
    pub id: String,
    pub name: String,
    /// The user named it (`-n`, `/rename`); otherwise Claude Code made the name up.
    pub named: bool,
    /// A session in a terminal (kind `interactive`, entrypoint `cli`); one-shot `-p` runs, SDK
    /// runs and background workers are never reopened.
    pub interactive: bool,
    /// Runs in the Claude Code panel of VS Code (entrypoint `claude-vscode`): no terminal tab, a
    /// click brings its VS Code window to the front instead.
    pub vscode: bool,
    /// A background job (kind `bg`) no terminal tab shows any more: nothing to bring forward, it
    /// can only be stopped.
    pub background: bool,
    /// An OpenAI Codex CLI session in a terminal tab (`id` is its thread id), not a Claude Code one.
    pub codex: bool,
    /// A Claude Code session in the Claude desktop app (entrypoint `claude-desktop`): no terminal tab.
    pub claude_app: bool,
    /// The conversation's own id when it moved to a background job (the job's session id): its
    /// transcript holds what the conversation does now. Empty: `id`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub conversation: String,
    /// What its terminal tab shows when it has no name of its own (custom or AI title).
    pub title: String,
    /// Its Remote Control session id (claude.ai/code), when Remote Control is on.
    pub remote: String,
    /// `busy`, `idle` or `waiting`.
    pub status: String,
    /// What a `waiting` session waits for (`input needed`, `dialog open`...).
    pub waiting_for: String,
    pub cwd: String,
    /// Epoch ms the status started.
    pub since_ms: u64,
}

/// What a signal does. Text fields take `{name}` and `{waiting}`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Action {
    /// A sound file: a name in the app's sounds folder or the system sounds, or a full path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    /// Text the system voice speaks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub say: Option<String>,
    /// Text of a system notification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toast: Option<String>,
    /// Toast title (default: the session name, or "Agent Signals").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Flash this app on the taskbar.
    #[serde(default)]
    pub flash: bool,
    /// Bring this app to the front.
    #[serde(default)]
    pub raise: bool,
    /// Report the change to this agent's inbox: an outside agent's name, or a session id or name
    /// (a supervisor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Action {
    pub fn is_empty(&self) -> bool {
        self.sound.is_none() && self.say.is_none() && self.toast.is_none() && !self.flash && !self.raise && self.message.is_none()
    }
}

/// "When <session> <on>, do <action>."
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    #[serde(default)]
    pub id: u32,
    /// Session name, `*` for any.
    pub session: String,
    /// `finished`, `waiting`, `started` or `closed`.
    pub on: String,
    #[serde(flatten)]
    pub action: Action,
    /// Removed after it fired once.
    #[serde(default)]
    pub once: bool,
    /// `finished` only: ignore busy spells shorter than this.
    #[serde(default)]
    pub min_busy_s: f64,
}

pub const EVENTS: [&str; 4] = ["finished", "waiting", "started", "closed"];

impl Rule {
    pub fn matches(&self, name: &str, event: &Event) -> bool {
        (self.session == "*" || self.session.eq_ignore_ascii_case(name) || (!event.id.is_empty() && self.session == event.id))
            && self.on == event.kind
            && (event.kind != "finished" || event.busy_ms as f64 >= self.min_busy_s * 1000.0)
    }
}

/// A status change of a session.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Event {
    /// The session's id (empty for app events); rules may name a session by it.
    #[serde(skip)]
    pub id: String,
    pub at_ms: u64,
    pub pid: u32,
    pub session: String,
    /// `finished`, `waiting`, `started` or `closed`.
    pub kind: String,
    /// How long it was busy, for `finished`.
    pub busy_ms: u64,
    /// What the rules did.
    pub fired: String,
}

/// Why a session could not be brought forward or closed.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// A VS Code session, and no VS Code window has its folder open.
    NoEditor,
    /// A terminal session whose tab was not found.
    NoTab,
    /// The system refused or failed, in its own words.
    Failed(String),
}

/// Writes a file on a thread of its own, in the order asked. The state is changed under its lock,
/// often on the window's thread; a write that Windows holds up (an antivirus scan, a busy disk) must
/// stop neither that lock nor the window. Writes of one file land in order, so the last one wins.
pub fn save_later(path: PathBuf, bytes: Vec<u8>) {
    static SAVER: std::sync::OnceLock<std::sync::Mutex<std::sync::mpsc::Sender<(PathBuf, Vec<u8>)>>> = std::sync::OnceLock::new();
    let sender = SAVER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<(PathBuf, Vec<u8>)>();
        std::thread::spawn(move || {
            for (path, bytes) in rx {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Err(e) = std::fs::write(&path, &bytes) {
                    eprintln!("saving {}: {e}", path.display());
                }
            }
        });
        std::sync::Mutex::new(tx)
    });
    let _ = sender.lock().unwrap().send((path, bytes));
}

#[derive(Default)]
pub struct State {
    /// Grows on every change; the UI rebuilds when it moved.
    pub version: u64,
    /// Sorted: waiting, busy, idle, then by name.
    pub sessions: Vec<Session>,
    pub rules: Vec<Rule>,
    /// Newest first.
    pub events: VecDeque<Event>,
    /// Lower-case session name to the line an agent shows under it.
    pub notes: HashMap<String, String>,
    pub muted: bool,
    /// Sessions open last time and closed now (a reboot): the window offers to reopen them.
    pub reopen: Vec<crate::restore::Saved>,
    /// Remembered terminal sessions not running now (closed, or closed by a reboot), last closed first.
    pub inactive: Vec<crate::restore::Saved>,
    /// Lower-case session name to the color its row is tinted with (0xRRGGBB); in settings.json.
    pub tints: HashMap<String, u32>,
    /// Ids of sessions that finished and were not clicked since: a red dot until
    /// the user clicks the row (or its notification), or the session works again.
    pub unseen: std::collections::HashSet<String>,
    /// Background tasks still running per session id (transcript id), only sessions with some.
    pub tasks: HashMap<String, usize>,
    /// A newer release on GitHub (`update`), and the version the user put off with Later (settings.json).
    pub update: Option<crate::update::Update>,
    pub update_check: crate::update::Check,
    pub skipped_update: String,
    /// "Update and restart" under way, or why it failed.
    pub install: crate::update::Install,
    /// A click the window asked for that could not be done, for a toast: what went wrong and the
    /// system's words for it. The window takes it when it shows it.
    pub notice: Option<Notice>,
    /// Settings (settings.json): "system", "dark" or "light"; a language code, empty for the
    /// system's; detect questions from the transcripts; check GitHub for new versions.
    pub theme: String,
    pub language: String,
    pub detect_questions: bool,
    pub check_updates: bool,
    /// Connected agents may start new sessions (MCP start_session), and the permission mode those
    /// start in ("default", "acceptEdits", "auto", "bypassPermissions").
    pub allow_start: bool,
    pub start_mode: String,
    /// The PC's memory and CPU use in the window title.
    pub show_usage: bool,
    /// Sessions pinned to the top of the list (lowercase names), saved.
    pub pinned: std::collections::BTreeSet<String>,
    pub groups: Vec<crate::groups::Group>,
    /// The group whose tab is open, 0 for General.
    pub group: u32,
    /// Idle Claude Code sessions are woken through their inbox when a message waits for them.
    pub wake_claude: bool,
    /// The Agent map's look.
    pub map_skin: String,
    /// Which attachments are shown (gallery.rs), for every session.
    pub attachments: String,
    /// The newest first, whatever its type; by type otherwise.
    pub attachments_by_date: bool,
    /// Idle Codex threads get an inbox check queued when a message waits for them.
    pub wake_codex: bool,
    /// The user answered the "Connect agents" banner (connected or Later): it stays away.
    pub connect_seen: bool,
    /// "Connect agents" runs (`connecting`), and what the last run said.
    pub connecting: bool,
    pub connect_note: String,
    /// Where sessions started in the home folder reopen (sessions.json, kept by the worker).
    pub reopen_home_in: String,
    /// Answers the user pinned in Answers, kept in pins.json with their text.
    pub pins: Vec<Pin>,
    /// The questions and answers of the session the Answers screen shows (its id), once read.
    pub answers: Option<(String, Result<Vec<crate::answers::Answer>, String>)>,
}

/// An answer the user pinned: it stays first in its session's Answers, also when the
/// conversation file is cut or gone, so its text is kept here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    /// The session's id.
    pub session: String,
    pub question: String,
    pub answer: String,
    /// When the question was asked; with the question it tells the answer apart.
    pub at_ms: u64,
}

impl Pin {
    pub fn is(&self, session: &str, entry: &crate::answers::Answer) -> bool {
        self.session == session && self.at_ms == entry.at_ms && self.question == entry.question
    }
}

/// settings.json: what the user set in the window that is not a rule.
#[derive(Serialize, Deserialize)]
struct Settings {
    /// Session name to "#RRGGBB".
    #[serde(default)]
    tints: std::collections::BTreeMap<String, String>,
    /// The release the user chose Later for: its banner stays away until a newer one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    skipped_update: String,
    #[serde(default = "dark")]
    theme: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    language: String,
    #[serde(default = "yes")]
    detect_questions: bool,
    #[serde(default = "yes")]
    check_updates: bool,
    #[serde(default)]
    allow_start: bool,
    #[serde(default = "ask")]
    start_mode: String,
    #[serde(default)]
    show_usage: bool,
    /// Missing in files from before the switch: on when the Codex hooks were already installed.
    #[serde(default)]
    wake_codex: Option<bool>,
    #[serde(default)]
    connect_seen: bool,
    #[serde(default = "yes")]
    wake_claude: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    map_skin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    attachments: String,
    #[serde(default)]
    attachments_by_date: bool,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pinned: std::collections::BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<crate::groups::Group>,
    #[serde(default)]
    group: u32,
}

fn ask() -> String {
    "default".into()
}

// The look the app had before themes, for settings.json files written before them.
fn dark() -> String {
    "dark".into()
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings { tints: Default::default(), skipped_update: String::new(), theme: dark(), language: String::new(), detect_questions: true, check_updates: true, allow_start: false, start_mode: ask(), show_usage: false, wake_codex: None, connect_seen: false, wake_claude: true, map_skin: String::new(), attachments: String::new(), attachments_by_date: false, pinned: Default::default(), groups: Vec::new(), group: 0 }
    }
}

/// "#RRGGBB" (or "RRGGBB") to 0xRRGGBB.
pub fn parse_color(text: &str) -> Option<u32> {
    let hex = text.trim().trim_start_matches('#');
    (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok()).flatten()
}

pub fn color_text(rgb: u32) -> String {
    format!("#{rgb:06X}")
}

impl State {
    pub fn load() -> State {
        let mut rules: Vec<Rule> = std::fs::read(rules_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if upgrade_supervision(&mut rules) {
            save_later(rules_path(), serde_json::to_vec_pretty(&rules).unwrap());
        }
        let settings: Settings = std::fs::read(settings_path()).map_or_else(|_| Settings::default(), |b| {
            serde_json::from_slice(&b).unwrap_or_else(|e| {
                // The next save writes over the file: what the user had stays beside it.
                eprintln!("reading {}: {e}", settings_path().display());
                let _ = std::fs::copy(settings_path(), settings_path().with_extension("json.unread"));
                Settings::default()
            })
        });
        let tints = settings.tints.iter().filter_map(|(name, c)| Some((name.to_lowercase(), parse_color(c)?))).collect();
        let pins = std::fs::read(pins_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        State {
            rules,
            tints,
            pins,
            skipped_update: settings.skipped_update,
            theme: settings.theme,
            language: settings.language,
            detect_questions: settings.detect_questions,
            check_updates: settings.check_updates,
            allow_start: settings.allow_start,
            start_mode: settings.start_mode,
            show_usage: settings.show_usage,
            wake_codex: settings.wake_codex.unwrap_or_else(crate::hooks::codex_installed),
            connect_seen: settings.connect_seen || crate::setup::already_connected(),
            pinned: settings.pinned,
            group: if settings.groups.iter().any(|g| g.id == settings.group) { settings.group } else { 0 },
            groups: settings.groups,
            wake_claude: settings.wake_claude,
            map_skin: settings.map_skin,
            attachments: settings.attachments,
            attachments_by_date: settings.attachments_by_date,
            ..State::default()
        }
    }

    /// Pins an answer of a session, or unpins it when it was pinned, and saves the pins.
    pub fn toggle_pin(&mut self, session: &str, entry: &crate::answers::Answer) {
        let before = self.pins.len();
        self.pins.retain(|p| !p.is(session, entry));
        if self.pins.len() == before {
            self.pins.push(Pin { session: session.to_string(), question: entry.question.clone(), answer: entry.answer.clone(), at_ms: entry.at_ms });
        }
        self.version += 1;
        save_later(pins_path(), serde_json::to_vec_pretty(&self.pins).unwrap());
    }

    /// Later on the update banner: no banner for this version again.
    pub fn skip_update(&mut self, version: &str) {
        self.skipped_update = version.to_string();
        self.version += 1;
        self.save_settings();
    }

    /// A setting of the Settings screen changed: saved, and the window copies it at its next sync.
    pub fn settings_changed(&mut self) {
        self.version += 1;
        self.save_settings();
    }

    fn save_settings(&self) {
        let settings = Settings {
            tints: self.tints.iter().map(|(n, c)| (n.clone(), color_text(*c))).collect(),
            skipped_update: self.skipped_update.clone(),
            theme: self.theme.clone(),
            language: self.language.clone(),
            detect_questions: self.detect_questions,
            check_updates: self.check_updates,
            allow_start: self.allow_start,
            start_mode: self.start_mode.clone(),
            show_usage: self.show_usage,
            wake_codex: Some(self.wake_codex),
            connect_seen: self.connect_seen,
            pinned: self.pinned.clone(),
            groups: self.groups.clone(),
            group: self.group,
            wake_claude: self.wake_claude,
            map_skin: self.map_skin.clone(),
            attachments: self.attachments.clone(),
            attachments_by_date: self.attachments_by_date,
        };
        save_later(settings_path(), serde_json::to_vec_pretty(&settings).unwrap());
    }

    /// Tints a session's row (`None`: back to the plain row) and saves it.
    /// Pins a session to the top of the list or unpins it; the list is sorted again at once.
    pub fn set_pinned(&mut self, name: &str, on: bool) {
        let name = name.to_lowercase();
        if on { self.pinned.insert(name); } else { self.pinned.remove(&name); }
        let pinned = self.pinned.clone();
        sort_sessions(&mut self.sessions, &pinned);
        self.version += 1;
        self.save_settings();
    }

    pub fn set_tint(&mut self, name: &str, color: Option<u32>) {
        match color {
            Some(c) => self.tints.insert(name.to_lowercase(), c),
            None => self.tints.remove(&name.to_lowercase()),
        };
        self.version += 1;
        self.save_settings();
    }

    pub fn add_rule(&mut self, mut rule: Rule) -> u32 {
        rule.id = self.rules.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        let id = rule.id;
        self.rules.push(rule);
        self.save_rules();
        id
    }

    pub fn remove_rule(&mut self, id: u32) -> bool {
        let before = self.rules.len();
        self.rules.retain(|r| r.id != id);
        let removed = self.rules.len() != before;
        if removed {
            self.save_rules();
        }
        removed
    }

    pub fn save_rules(&mut self) {
        self.version += 1;
        save_later(rules_path(), serde_json::to_vec_pretty(&self.rules).unwrap());
    }

    pub fn log(&mut self, event: Event) {
        self.events.push_front(event);
        self.events.truncate(50);
        self.version += 1;
    }

    /// The menu's toggles: one signal for when the session finishes, on or off.
    pub fn set_finished_signal(&mut self, name: &str, signal: Signal, on: bool) {
        toggle_finished_signal(&mut self.rules, name, signal, on);
        self.save_rules();
    }

    pub fn note(&self, name: &str) -> &str {
        self.notes.get(&name.to_lowercase()).map_or("", |s| s.as_str())
    }
}

/// The app's own folder: AgentSignals in the per-user app data folder (%APPDATA% on Windows).
/// `agentsignals demo` keeps its settings away from the app's own.
pub static DEMO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn data_dir() -> PathBuf {
    if DEMO.load(std::sync::atomic::Ordering::Relaxed) {
        return std::env::temp_dir().join("AgentSignals-demo");
    }
    crate::platform::data_dir().join("AgentSignals")
}

fn rules_path() -> PathBuf {
    data_dir().join("rules.json")
}

fn pins_path() -> PathBuf {
    data_dir().join("pins.json")
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// A terminal tab title is `<marker> <session name>` (`✳ idle`, `◐ busy`...).
pub fn tab_is(title: &str, name: &str) -> bool {
    let title = title.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
    // Codex puts "[ ! ] Action Required | " before its title while it waits for the user.
    let title = title.strip_prefix(CODEX_ACTION).map_or(title, |t| t.trim_start_matches([' ', '|']));
    // Claude Code numbers a tab whose name another live session already has: "api-server (2)".
    let unnumbered = title
        .strip_suffix(')')
        .and_then(|t| t.rsplit_once(" ("))
        .filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .map(|(t, _)| t);
    title.eq_ignore_ascii_case(name) || unnumbered.is_some_and(|t| t.eq_ignore_ascii_case(name))
}

/// What Codex's tab title says (after its "[ ! ] " marker) while Codex waits for the user. Codex
/// writes it in English whatever the language.
pub const CODEX_ACTION: &str = "Action Required";

/// A VS Code window title (`file - folder - Visual Studio Code`, `folder (Workspace) - ...`) shows
/// the folder `cwd` is in.
pub fn editor_title_is(title: &str, cwd: &str) -> bool {
    let folder = cwd.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("");
    !folder.is_empty()
        && title.contains("Visual Studio Code")
        && title.split(" - ").any(|part| {
            let part = part.trim().trim_end_matches(" (Workspace)");
            part.eq_ignore_ascii_case(folder)
        })
}

/// The time a film is at (`film.rs`).
#[cfg(test)]
pub static CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn now_ms() -> u64 {
    #[cfg(test)]
    if let at @ 1.. = CLOCK.load(std::sync::atomic::Ordering::SeqCst) {
        return at;
    }
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Status changes between two polls, keyed by PID.
pub fn diff(old: &HashMap<u32, Session>, new: &HashMap<u32, Session>, now: u64) -> Vec<Event> {
    let event = |s: &Session, kind: &str, busy_ms: u64| Event {
        id: s.id.clone(),
        at_ms: now,
        pid: s.pid,
        session: s.name.clone(),
        kind: kind.into(),
        busy_ms,
        fired: String::new(),
    };
    let mut events = Vec::new();
    for (pid, n) in new {
        match old.get(pid) {
            None => events.push(event(n, "started", 0)),
            Some(o) if o.status == n.status => {}
            Some(_) if n.status == "waiting" => events.push(event(n, "waiting", 0)),
            // A turn that ended with a question is finished too: the session stopped and waits.
            Some(o) if o.status == "busy" && matches!(n.status.as_str(), "idle" | "question" | "background") => events.push(event(n, "finished", now.saturating_sub(o.since_ms))),
            // Its last background task ended.
            Some(o) if o.status == "background" && n.status == "idle" => events.push(event(n, "tasks_done", 0)),
            Some(o) if n.status == "busy" && matches!(o.status.as_str(), "idle" | "question" | "background") => events.push(event(n, "resumed", 0)),
            Some(_) => {}
        }
    }
    for (pid, o) in old {
        if !new.contains_key(pid) {
            events.push(event(o, "closed", 0));
        }
    }
    events.sort_by_key(|e| e.pid);
    events
}

/// A signal the session menu turns on or off for when a session finishes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Signal {
    Say,
    Sound,
    Toast,
    Flash,
}

impl Signal {
    fn get(self, a: &Action) -> bool {
        match self {
            Signal::Say => a.say.is_some(),
            Signal::Sound => a.sound.is_some(),
            Signal::Toast => a.toast.is_some(),
            Signal::Flash => a.flash,
        }
    }

    fn set(self, a: &mut Action, on: bool) {
        match self {
            Signal::Say => a.say = on.then(|| tr("{name} finished").into()),
            Signal::Sound => a.sound = on.then(|| crate::platform::FINISHED_SOUND.into()),
            Signal::Toast => a.toast = on.then(|| tr("{name} finished").into()),
            Signal::Flash => a.flash = on,
        }
    }

    /// Menu text to turn it on, to turn it off, and its name for screen readers.
    pub fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Signal::Say => (tr("🔊 Announce when finished"), tr("🔇 Stop announcing"), tr("Announce when finished")),
            Signal::Sound => (tr("🔔 Play a sound when finished"), tr("🔕 Stop the sound"), tr("Play a sound when finished")),
            Signal::Toast => (tr("💬 Notify when finished"), tr("💬 Stop notifying"), tr("Notify when finished")),
            Signal::Flash if cfg!(target_os = "macos") => (tr("⚡ Bounce in the Dock when finished"), tr("⚡ Stop bouncing"), tr("Bounce in the Dock when finished")),
            Signal::Flash => (tr("⚡ Flash taskbar when finished"), tr("⚡ Stop flashing"), tr("Flash taskbar when finished")),
        }
    }
}

fn own_finished(r: &Rule, name: &str) -> bool {
    r.session.eq_ignore_ascii_case(name) && r.on == "finished"
}

/// One of the session's own rules gives this signal when it finishes.
/// Supervision made when supervise meant only finished and waiting gets the events it has now
/// (tasks_done, closed); true when a rule was added.
pub fn upgrade_supervision(rules: &mut Vec<Rule>) -> bool {
    let mut add = Vec::new();
    for r in rules.iter().filter(|r| r.on == "finished" && r.action.message.is_some()) {
        let has = |on: &str| rules.iter().any(|o| o.on == on && o.session == r.session && o.action.message == r.action.message);
        if has("waiting") {
            for on in ["tasks_done", "closed"] {
                if !has(on) {
                    add.push(Rule { id: 0, session: r.session.clone(), on: on.into(), action: Action { message: r.action.message.clone(), ..Default::default() }, once: false, min_busy_s: 0.0 });
                }
            }
        }
    }
    let changed = !add.is_empty();
    for mut rule in add {
        rule.id = rules.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        rules.push(rule);
    }
    changed
}

pub fn finished_signal(rules: &[Rule], name: &str, signal: Signal) -> bool {
    rules.iter().any(|r| own_finished(r, name) && signal.get(&r.action))
}

/// On: adds the signal to the session's own `finished` rule, or makes one. Off: takes it out of
/// every such rule and drops the rules left with nothing to do.
pub fn toggle_finished_signal(rules: &mut Vec<Rule>, name: &str, signal: Signal, on: bool) {
    if on {
        if let Some(r) = rules.iter_mut().find(|r| own_finished(r, name) && !r.once) {
            signal.set(&mut r.action, true);
            return;
        }
        let mut action = Action::default();
        signal.set(&mut action, true);
        let id = rules.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        rules.push(Rule { id, session: name.into(), on: "finished".into(), action, once: false, min_busy_s: 0.0 });
        return;
    }
    for r in rules.iter_mut().filter(|r| own_finished(r, name)) {
        signal.set(&mut r.action, false);
    }
    rules.retain(|r| !r.action.is_empty());
}

/// What the rules do for a session, shown after its name: 🔊 speech, 🔔 sound, 💬 toast, ⚡ flash.
pub fn rule_icons(rules: &[Rule], name: &str) -> String {
    let mine: Vec<&Rule> = rules.iter().filter(|r| r.session == "*" || r.session.eq_ignore_ascii_case(name)).collect();
    let mut icons = String::new();
    for (has, icon) in [
        (mine.iter().any(|r| r.action.say.is_some()), "🔊"),
        (mine.iter().any(|r| r.action.sound.is_some()), "🔔"),
        (mine.iter().any(|r| r.action.toast.is_some()), "💬"),
        (mine.iter().any(|r| r.action.flash), "⚡"),
    ] {
        if has {
            icons.push_str(icon);
        }
    }
    icons
}

/// The board's order: waiting, busy, asked you something, then idle with the one that went idle last on top; by name
/// within. A key, not a comparator: the order is total for any status.
/// Pinned sessions (`pinned`, lowercase names) come first, by name, whatever their status.
pub fn sort_sessions(list: &mut [Session], pinned: &std::collections::BTreeSet<String>) {
    list.sort_by_cached_key(|s| {
        let name = s.name.to_lowercase();
        if pinned.contains(&name) {
            return (0, 0, std::cmp::Reverse(0), name);
        }
        let rank = match s.status.as_str() {
            "waiting" => 0,
            "busy" => 1,
            "background" => 2,
            "question" => 3,
            _ => 4,
        };
        // Within a status, the newest change on top: the question asked last, the session that
        // started working or waiting last, the one that finished last.
        (1, rank, std::cmp::Reverse(s.since_ms), name)
    });
}

/// `{name}` and `{waiting}` filled in.
pub fn expand(text: &str, name: &str, waiting: &str) -> String {
    text.replace("{name}", name).replace("{waiting}", waiting)
}

/// "4m", "2h", "35s".
/// A duration in the largest whole unit; under a minute "<1m", so a row's time changes once a
/// minute, not every second.
pub fn age(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => "<1m".to_string(),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(pid: u32, status: &str, since_ms: u64) -> Session {
        Session { pid, id: String::new(), name: format!("s{pid}"), named: true, interactive: true, vscode: false, background: false, codex: false, claude_app: false, conversation: String::new(), title: String::new(), remote: String::new(), status: status.into(), waiting_for: String::new(), cwd: String::new(), since_ms }
    }

    fn map(list: &[Session]) -> HashMap<u32, Session> {
        list.iter().map(|s| (s.pid, s.clone())).collect()
    }

    // A settings.json from an older version lacks the newer fields: it must still be read.
    #[test]
    fn older_settings_are_read() {
        let old: Settings = serde_json::from_str(r##"{ "tints": { "api": "#EC4899" }, "pinned": ["api"] }"##).unwrap();
        assert_eq!((old.tints.len(), old.pinned.len(), old.attachments.as_str()), (1, 1, ""));
    }

    #[test]
    fn tab_titles() {
        assert!(tab_is("✳ api-server", "api-server"));
        assert!(tab_is("◑ docs-writer", "docs-writer"));
        assert!(tab_is("✳ Fix login redirect loop", "Fix login redirect loop"));
        assert!(!tab_is("✳ api-server", "api-serve"));
        assert!(tab_is("◑ app-claude (2)", "app-claude"));
        assert!(tab_is("✳ Fix (old) bug (12)", "Fix (old) bug"));
        assert!(!tab_is("✳ app-claude (x)", "app-claude"));
        assert!(tab_is("✳ app-claude (x)", "app-claude (x)"));
        assert!(tab_is("⠋ Fix login | shop", "Fix login | shop"));
        assert!(tab_is("[ ! ] Action Required | Fix login | shop", "Fix login | shop"));
        assert!(tab_is("[ . ] Action Required | Fix login | shop", "Fix login | shop"));
    }

    #[test]
    fn editor_titles() {
        assert!(editor_title_is("lib.rs - DrawnUi.Rust - Visual Studio Code", r"c:\Dev\Cases\GitHub\DrawnUi.Rust"));
        assert!(editor_title_is("● main.rs - drawnui.rust - Visual Studio Code", r"C:\Dev\DrawnUi.Rust\"));
        assert!(editor_title_is("shop - Visual Studio Code", "/Users/me/shop"));
        assert!(editor_title_is("api.rs - shop (Workspace) - Visual Studio Code", "/Users/me/shop"));
        assert!(!editor_title_is("lib.rs - DrawnUi.Rust - Visual Studio Code", r"C:\Dev\DrawnUi"));
        assert!(!editor_title_is("DrawnUi.Rust - Notepad", r"C:\Dev\DrawnUi.Rust"));
    }

    #[test]
    fn transitions() {
        let old = map(&[s(1, "busy", 1_000), s(2, "idle", 0), s(3, "busy", 0), s(4, "idle", 0), s(5, "waiting", 0)]);
        let new = map(&[s(1, "idle", 9_000), s(2, "idle", 0), s(3, "waiting", 0), s(5, "busy", 0), s(6, "idle", 0)]);
        let kinds: Vec<(u32, String, u64)> = diff(&old, &new, 10_000).into_iter().map(|e| (e.pid, e.kind, e.busy_ms)).collect();
        assert_eq!(
            kinds,
            vec![(1, "finished".into(), 9_000), (3, "waiting".into(), 0), (4, "closed".into(), 0), (6, "started".into(), 0)]
        );
    }

    #[test]
    fn background_transitions() {
        let old = map(&[s(1, "busy", 1_000), s(2, "background", 0), s(3, "background", 0)]);
        let new = map(&[s(1, "background", 9_000), s(2, "idle", 0), s(3, "busy", 0)]);
        let kinds: Vec<(u32, String)> = diff(&old, &new, 10_000).into_iter().map(|e| (e.pid, e.kind)).collect();
        assert_eq!(kinds, vec![(1, "finished".into()), (2, "tasks_done".into()), (3, "resumed".into())]);
        let mut list = vec![s(1, "idle", 0), s(2, "question", 0), s(3, "background", 0), s(4, "busy", 0), s(5, "waiting", 0)];
        sort_sessions(&mut list, &Default::default());
        assert_eq!(list.iter().map(|x| x.status.as_str()).collect::<Vec<_>>(), ["waiting", "busy", "background", "question", "idle"]);
    }

    #[test]
    fn rule_matching() {
        let rule = |session: &str, min_busy_s: f64| Rule {
            id: 1,
            session: session.into(),
            on: "finished".into(),
            action: Action::default(),
            once: false,
            min_busy_s,
        };
        let e = Event { id: String::new(), at_ms: 0, pid: 1, session: "api-server".into(), kind: "finished".into(), busy_ms: 4_000, fired: String::new() };
        assert!(rule("*", 0.0).matches("api-server", &e));
        assert!(rule("Api-Server", 3.0).matches("api-server", &e));
        assert!(!rule("api-server", 5.0).matches("api-server", &e));
        assert!(!rule("build-bot", 0.0).matches("api-server", &e));
    }

    #[test]
    fn order() {
        let mut list = vec![s(1, "idle", 10), s(2, "busy", 5), s(3, "idle", 30), s(4, "waiting", 0), s(5, "idle", 20), s(6, "idle", 30), s(7, "question", 7), s(8, "question", 9), s(9, "busy", 8)];
        sort_sessions(&mut list, &Default::default());
        let pids: Vec<u32> = list.iter().map(|s| s.pid).collect();
        // Each status group newest first; the same time by name.
        assert_eq!(pids, vec![4, 9, 2, 8, 7, 3, 6, 5, 1]);
        // Pinned first by name, whatever their status: s1 (idle) and s7 (question).
        sort_sessions(&mut list, &["s7".to_string(), "s1".to_string()].into());
        assert_eq!(list.iter().map(|s| s.pid).take(3).collect::<Vec<_>>(), vec![1, 7, 4]);
    }

    #[test]
    fn icons() {
        let rule = |session: &str, on: &str, action: Action| Rule { id: 1, session: session.into(), on: on.into(), action, once: false, min_busy_s: 0.0 };
        let say = Action { say: Some("{name} finished".into()), ..Action::default() };
        let sound = Action { sound: Some("tada".into()), ..Action::default() };
        let rules = vec![rule("api-server", "finished", say), rule("*", "waiting", sound)];
        assert_eq!(rule_icons(&rules, "API-Server"), "🔊🔔");
        assert_eq!(rule_icons(&rules, "build-bot"), "🔔");
        assert!(finished_signal(&rules, "api-server", Signal::Say));
        assert!(!finished_signal(&rules, "build-bot", Signal::Say));
    }

    #[test]
    fn menu_toggles() {
        let mut rules = Vec::new();
        toggle_finished_signal(&mut rules, "api-server", Signal::Say, true);
        toggle_finished_signal(&mut rules, "api-server", Signal::Flash, true);
        assert_eq!(rules.len(), 1, "both signals in one rule");
        assert_eq!(rule_icons(&rules, "api-server"), "🔊⚡");
        toggle_finished_signal(&mut rules, "api-server", Signal::Say, false);
        assert!(!finished_signal(&rules, "api-server", Signal::Say));
        assert!(finished_signal(&rules, "api-server", Signal::Flash));
        toggle_finished_signal(&mut rules, "api-server", Signal::Flash, false);
        assert!(rules.is_empty(), "a rule left with nothing to do goes");
    }

    #[test]
    fn old_supervision_gets_new_events() {
        let r = |on: &str, to: Option<&str>| Rule { id: 0, session: "s1".into(), on: on.into(), action: Action { message: to.map(String::from), ..Default::default() }, once: false, min_busy_s: 0.0 };
        let mut rules = vec![r("finished", Some("grok")), r("waiting", Some("grok")), r("finished", None)];
        assert!(upgrade_supervision(&mut rules));
        assert_eq!(rules.iter().filter(|x| x.action.message.is_some()).map(|x| x.on.as_str()).collect::<Vec<_>>(), ["finished", "waiting", "tasks_done", "closed"]);
        assert!(!upgrade_supervision(&mut rules));
    }
}