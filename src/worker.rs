//! The worker thread: polls Claude Code's session files and Codex's tabs, turns status changes into events,
//! fires the rules and runs every signal. It never waits on the UI, so signals work while the
//! window is minimized.

use crate::restore::{self, Memory};
use crate::state::{self, Action, Event, Notice, Session, Shared};
use crate::platform::{self, Signals};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

pub enum Cmd {
    /// A session file changed: look again soon.
    FilesChanged,
    /// Run a signal now; the name fills `{name}` and the toast title.
    Signal(Action, String),
    Focus(String),
    /// Close the session's terminal tab (confirmed in the UI).
    /// A session's name and process.
    CloseTab(String, u32),
    /// End a background job no terminal tab shows (confirmed in the UI).
    /// A background job's name and process.
    StopJob(String, u32),
    Topmost(bool),
    /// The app's own window to the front.
    Front,
    /// The inside of the window this many points large, the window kept on its screen.
    Resize(drawnui::skia::Size),
    /// The window's title bar in the app's theme: dark or light, `None` as the system's.
    TitleBar(Option<bool>),
    /// The app's window exists: settle what the window gets once (no maximize).
    WindowReady,
    /// Reopen the sessions a reboot closed (`State::reopen`).
    Reopen,
    /// Not now: they stay in the list as closed sessions.
    Dismiss,
    /// Reopen one closed session (its id).
    ReopenOne(String),
    /// A closed session reopened in a permission mode: id, mode.
    ReopenAs(String, String),
    /// A running session's tab closed and the session reopened in a permission mode: name, mode.
    /// A session's name and process, and the mode.
    RestartAs(String, u32, String),
    /// Remove a closed session from the list (its id).
    Forget(String),
    /// Settings: the folder sessions started in the home folder reopen in (empty: as started).
    ReopenFolder(String),
}

/// The tab layout is read again at least this often, to follow tabs moved by hand.
const LAYOUT_EVERY: Duration = Duration::from_secs(300);

/// With the files watched, the sessions are looked at again this often anyway: a process that ended
/// without removing its file (a crash) leaves no file event.
const POLL: Duration = Duration::from_secs(5);
/// Without a watcher (the system refused one), the files are looked at this often instead.
const POLL_UNWATCHED: Duration = Duration::from_millis(500);
/// While a Codex session works or waits, the tab titles are read this often.
const CODEX_POLL: Duration = Duration::from_secs(1);
/// A burst of writes (a session streaming its answer) is looked at once, this long after it began.
const SETTLE: Duration = Duration::from_millis(400);

pub fn start(shared: Shared) -> Sender<Cmd> {
    let (tx, rx) = channel();
    std::thread::Builder::new().name("signals".into()).spawn({ let tx = tx.clone(); move || run(shared, rx, tx) }).unwrap();
    tx
}

/// Watches the session files; any change sends one `FilesChanged` until the
/// worker has looked (it clears the flag returned). `None` when the system gives no watcher.
fn watch(tx: Sender<Cmd>) -> Option<(notify::RecommendedWatcher, std::sync::Arc<std::sync::atomic::AtomicBool>)> {
    use notify::Watcher;
    use std::sync::atomic::{AtomicBool, Ordering};
    let pending = std::sync::Arc::new(AtomicBool::new(false));
    let flag = pending.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok() && !flag.swap(true, Ordering::AcqRel) {
            let _ = tx.send(Cmd::FilesChanged);
        }
    })
    .ok()?;
    // Only the session files: Claude Code rewrites a session's file on every status change, after the
    // transcript was written, so a look then also sees how the turn ended. Watching the transcripts
    // as well would wake the worker on every streamed line of every busy session.
    let sessions = sessions_dir();
    let _ = std::fs::create_dir_all(&sessions);
    watcher.watch(&sessions, notify::RecursiveMode::NonRecursive).ok()?;
    // Codex's conversation files: a turn's start and end are written there, so a short turn is seen
    // between two reads of the tab titles. Absent until Codex first ran.
    let _ = watcher.watch(&crate::codex::home().join("sessions"), notify::RecursiveMode::Recursive);
    let _ = watcher.watch(&crate::codex::home().join("thread-writer-locks"), notify::RecursiveMode::NonRecursive);
    Some((watcher, pending))
}

fn sessions_dir() -> PathBuf {
    platform::home_dir().join(".claude").join("sessions")
}

fn run(shared: Shared, rx: Receiver<Cmd>, tx: Sender<Cmd>) {
    let signals = Signals::new();
    let dir = sessions_dir();
    // File -> (modified, parsed); a file is parsed again only when it changed.
    let mut files: HashMap<PathBuf, (SystemTime, Parsed)> = HashMap::new();
    let mut live: HashMap<u32, Session> = HashMap::new();
    let mut first = true;
    let mut next_poll = Instant::now();
    let mut memory = Memory::load();
    shared.lock().unwrap().reopen_home_in = memory.reopen_home_in.clone();
    // The session ids the layout was last read for, and when.
    let mut layout_ids: Vec<String> = Vec::new();
    let mut layout_at = Instant::now();
    // The terminal tabs' titles at the last layout read.
    let mut tab_titles: Vec<String> = Vec::new();
    let mut turns = crate::turn::Turns::default();
    let mut tasks = crate::tasks::Tasks::default();
    let mut inbox_tried = std::collections::HashSet::new();
    let mut codex = crate::codex::Codex::default();
    // The Codex sessions at the last read of the tab titles, and when.
    let mut codex_live: Vec<Session> = Vec::new();
    let mut codex_at: Option<Instant> = None;
    // Kept for the worker's life: dropping it stops the watching.
    let watcher = watch(tx.clone());
    let every = if watcher.is_some() { POLL } else { POLL_UNWATCHED };
    loop {
        match rx.recv_timeout(next_poll.saturating_duration_since(Instant::now())) {
            Ok(Cmd::FilesChanged) => {
                next_poll = next_poll.min(Instant::now() + SETTLE);
                continue;
            }
            Ok(cmd) => {
                command(&signals, &shared, &mut memory, &tx, cmd);
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Changes from here on wake the worker again.
        if let Some((_, pending)) = &watcher {
            pending.store(false, std::sync::atomic::Ordering::Release);
        }
        next_poll = Instant::now() + every;
        let now = state::now_ms();
        let mut new = poll(&dir, &mut files, |id| crate::restore::transcript(id).is_some());
        // Writer locks identify editor sessions. Terminal titles identify CLI sessions.
        // Read at most once a second while one works, else every `POLL`: not on every look a Claude
        // Code status change asks for (reading the titles costs ~20 ms of UI Automation, more through Apple Events).
        if crate::codex::used() {
            let working = codex_live.iter().any(|s| s.status != "idle");
            // A little early: the poll that comes on time must not find it a few ms too soon.
            let every = (if working { CODEX_POLL } else { POLL }).saturating_sub(Duration::from_millis(100));
            if codex.news() || codex_at.is_none_or(|t| t.elapsed() >= every) {
                tab_titles = signals.tab_layout().into_iter().map(|(_, _, title)| title).collect();
                codex_live = codex.sessions(&tab_titles);
                codex_at = Some(Instant::now());
            } else {
                codex.refresh(&mut codex_live);
            }
            new.extend(codex_live.iter().map(|s| (s.pid, s.clone())));
        }
        // A job a terminal tab shows (a `claude` attached to it, which writes no session file of
        // its own) is that tab's session, not one running without a window. A job's tab comes and
        // goes without any session file changing (detached with ←, attached again): its titles are
        // read on every poll while a job runs (~20 ms of UI Automation every `POLL`).
        if new.values().any(|s| s.background) && !(crate::codex::used() && codex_at.is_some_and(|t| t.elapsed() < Duration::from_millis(500))) {
            tab_titles = signals.tab_layout().into_iter().map(|(_, _, title)| title).collect();
        }
        for s in new.values_mut().filter(|s| s.background) {
            if tab_titles.iter().any(|t| state::tab_is(t, &s.name)) {
                s.background = false;
            }
        }
        // A turn that is over is not work, though a background shell runs; one that ended with a
        // question waits for the user.
        if shared.lock().unwrap().detect_questions {
            turns.apply(&mut new);
        }
        for s in new.values_mut() {
            // No statusUpdatedAt in the file: the status started when it was first seen.
            if s.since_ms == 0 {
                s.since_ms = live.get(&s.pid).filter(|o| o.status == s.status).map_or(now, |o| o.since_ms);
            }
        }
        // Sessions already open when the app starts are not "started".
        // A turn that ended while background tasks run is still work: status background.
        let running = tasks.count(&new);
        for s in new.values_mut().filter(|s| s.status == "idle" && running.contains_key(s.transcript_id())) {
            s.status = "background".into();
            s.since_ms = live.get(&s.pid).filter(|o| o.status == "background").map_or(now, |o| o.since_ms);
        }
        let events = if first { Vec::new() } else { state::diff(&live, &new, now) };
        let before = shared.lock().unwrap().tasks.clone();
        let changed = new != live || running != before;
        live = new;
        // Codex says only in its tab title that it waits for the user, which happens during a turn.
        if live.values().any(|s| s.codex && s.status != "idle") {
            next_poll = next_poll.min(Instant::now() + CODEX_POLL);
        }
        crate::hub::dispatch_codex_pages(&shared, &live);
        if changed || !events.is_empty() {
            crate::ask::settle(&live.values().cloned().collect::<Vec<_>>());
            // Outside the state lock: reading other processes takes a moment.
            crate::hub::learn_inboxes(&shared, &live.values().cloned().collect::<Vec<_>>(), &mut inbox_tried);
            let mut st = shared.lock().unwrap();
            let mut sessions: Vec<Session> = live.values().cloned().collect();
            state::sort_sessions(&mut sessions, &st.pinned);
            st.follow_names(&sessions);
            st.sessions = sessions;
            st.tasks = running;
            st.version += 1;
            // Every session that finishes gets a red dot, until you click it or it works again.
            for event in events.iter().filter(|e| e.kind == "finished" || e.kind == "tasks_done") {
                if let Some(s) = live.get(&event.pid).filter(|s| !s.id.is_empty()) {
                    st.unseen.insert(s.id.clone());
                }
            }
            // The rules each event fires, picked while the state is locked; once rules go now, so a
            // second poll cannot fire them again. Muted, they stay armed for the next event.
            let muted = st.muted;
            let mut due = Vec::new();
            for event in events {
                let rules: Vec<_> = st.rules.iter().filter(|r| r.matches(&event.session, &event)).cloned().collect();
                if !muted {
                    for rule in rules.iter().filter(|r| r.once) {
                        st.remove_rule(rule.id);
                    }
                }
                due.push((event, rules));
            }
            // The signals run with the state unlocked: finding a terminal tab asks Windows Terminal
            // through UI Automation, which can take seconds (or not answer while Terminal is busy),
            // and the window waits for this lock on every tick: it would stop responding meanwhile.
            drop(st);
            let mut fired_events = Vec::new();
            for (mut event, rules) in due {
                let waiting = live.get(&event.pid).map_or(String::new(), |s| s.waiting_for.clone());
                let tab = live.get(&event.pid).map_or(String::new(), tab_title);
                let fired: Vec<String> = rules
                    .iter()
                    .map(|rule| {
                        // A report to a supervisor is not a sound: it goes out muted too.
                        let report = rule.action.message.as_ref().map(|to| crate::hub::report(&shared, &event, &waiting, to));
                        let signal = if rule.action.message.is_some() && rule.action.sound.is_none() && rule.action.say.is_none() && rule.action.toast.is_none() && !rule.action.flash && !rule.action.raise {
                            String::new()
                        } else if muted {
                            "muted".into()
                        } else {
                            execute(&signals, &tx, &rule.action, &event.session, &waiting, &tab)
                        };
                        [signal, report.unwrap_or_default()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ")
                    })
                    .collect();
                event.fired = fired.join("; ");
                fired_events.push(event);
            }
            let mut st = shared.lock().unwrap();
            // Sessions working again and ended background tasks are logged only when they fired something.
            for event in fired_events.into_iter().filter(|e| !matches!(e.kind.as_str(), "resumed" | "tasks_done") || !e.fired.is_empty()) {
                st.log(event);
            }
        }
        unseen(&shared, &live);
        // After the list is out: reading the terminals' tab layout can be slow (a permission
        // prompt on macOS), and the window must not wait for it.
        remember(&signals, &shared, &mut memory, &live, first, &mut layout_ids, &mut layout_at, &mut tab_titles);
        first = false;
    }
}

/// A finished session's red dot goes when it works again or ends (a click on its row clears it too).
fn unseen(shared: &Shared, live: &HashMap<u32, Session>) {
    let ids: Vec<String> = shared.lock().unwrap().unseen.iter().cloned().collect();
    if ids.is_empty() {
        return;
    }
    let seen: Vec<String> = ids
        .into_iter()
        .filter(|id| live.values().find(|s| &s.id == id).is_none_or(|s| s.status != "idle"))
        .collect();
    if !seen.is_empty() {
        let mut st = shared.lock().unwrap();
        for id in &seen {
            st.unseen.remove(id);
        }
        st.version += 1;
    }
}

/// Keeps the remembered sessions up to date; at start, offers to reopen what a reboot closed.
fn remember(
    signals: &Signals,
    shared: &Shared,
    memory: &mut Memory,
    live: &HashMap<u32, Session>,
    first: bool,
    layout_ids: &mut Vec<String>,
    layout_at: &mut Instant,
    tab_titles: &mut Vec<String>,
) {
    let list: Vec<Session> = live.values().cloned().collect();
    if first {
        let closed = memory.closed(&list);
        if !closed.is_empty() {
            let mut st = shared.lock().unwrap();
            st.reopen = closed;
            st.version += 1;
        }
    }
    let mut ids: Vec<String> = list.iter().map(|s| s.id.clone()).collect();
    ids.sort();
    if first || ids != *layout_ids || layout_at.elapsed() >= LAYOUT_EVERY {
        let layout = signals.tab_layout();
        *tab_titles = layout.iter().map(|(_, _, title)| title.clone()).collect();
        memory.update(&list, &layout);
        *layout_ids = ids;
        *layout_at = Instant::now();
    }
    memory.close_expired();
    // Offered sessions that got opened some other way leave the offer.
    let mut st = shared.lock().unwrap();
    let before = st.reopen.len();
    st.reopen.retain(|r| !list.iter().any(|s| s.id == r.id));
    if st.reopen.len() != before {
        st.version += 1;
    }
    let inactive = memory.inactive(&list);
    if inactive != st.inactive {
        st.inactive = inactive;
        st.version += 1;
    }
}

/// A session that could not be reopened, and why, in Recent.
fn log_failed(shared: &Shared, label: &str, why: String) {
    shared.lock().unwrap().log(Event { id: String::new(), at_ms: state::now_ms(), pid: 0, session: label.into(), kind: "not reopened".into(), busy_ms: 0, fired: why });
}

fn log_reopen(st: &mut state::State, count: usize) {
    st.log(Event { id: String::new(), at_ms: state::now_ms(), pid: 0, session: format!("{count} sessions"), kind: "reopened".into(), busy_ms: 0, fired: String::new() });
}

/// Reopens a closed session, in `mode` when given, else in the mode it last ran in.
fn reopen_one(shared: &Shared, memory: &mut Memory, id: String, mode: Option<String>) {
    // Never a second process on one conversation: not while it runs, not while its tab
    // is still starting (a second click).
    let running = shared.lock().unwrap().sessions.iter().any(|s| s.id == id);
    if running || memory.reopening.get(&id).is_some_and(|t| t.elapsed() < Duration::from_secs(20)) {
        return;
    }
    let Some(s) = memory.saved.iter().find(|s| s.id == id).cloned() else { return };
    match restore::reopen_one(s.clone(), &memory.reopen_home_in, mode) {
        Ok(()) => {
            memory.reopening.insert(id, Instant::now());
            shared.lock().unwrap().log(Event { id: String::new(), at_ms: state::now_ms(), pid: 0, session: s.label, kind: "reopened".into(), busy_ms: 0, fired: String::new() });
        }
        Err(why) => log_failed(shared, &s.label, why),
    }
}

fn command(signals: &Signals, shared: &Shared, memory: &mut Memory, tx: &Sender<Cmd>, cmd: Cmd) {
    match cmd {
        // Handled by the loop: it schedules the next look.
        Cmd::FilesChanged => {}
        Cmd::Reopen => {
            let mut st = shared.lock().unwrap();
            let list = std::mem::take(&mut st.reopen);
            log_reopen(&mut st, list.len());
            memory.reopening.extend(list.iter().map(|s| (s.id.clone(), Instant::now())));
            let shared = shared.clone();
            restore::reopen(list, &memory.reopen_home_in, move |s, why| log_failed(&shared, &s.label, why));
        }
        Cmd::Dismiss => {
            let mut st = shared.lock().unwrap();
            let ids: Vec<String> = std::mem::take(&mut st.reopen).into_iter().map(|s| s.id).collect();
            st.version += 1;
            memory.mark_closed(&ids);
        }
        Cmd::ReopenOne(id) => reopen_one(shared, memory, id, None),
        Cmd::ReopenAs(id, mode) => reopen_one(shared, memory, id, Some(mode)),
        Cmd::RestartAs(name, pid, mode) => {
            let found = shared.lock().unwrap().sessions.iter().find(|s| s.pid == pid).map(|s| (s.id.clone(), tab_title(s)));
            let Some((id, title)) = found else { return };
            let _ = signals.close_tab(&title);
            // Another tab may share the title: the old process must end before the conversation reopens.
            let soon = Instant::now() + Duration::from_secs(3);
            while platform::pid_alive(pid) && Instant::now() < soon {
                std::thread::sleep(Duration::from_millis(100));
            }
            if platform::pid_alive(pid) {
                let _ = platform::end_process(pid);
            }
            // The conversation reopens only once its process is gone: never two on one conversation.
            let until = Instant::now() + Duration::from_secs(10);
            while platform::pid_alive(pid) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(100));
            }
            if platform::pid_alive(pid) {
                log_failed(shared, &name, "still running".into());
                return;
            }
            shared.lock().unwrap().sessions.retain(|s| s.pid != pid);
            reopen_one(shared, memory, id, Some(mode));
        }
        Cmd::Forget(id) => {
            memory.forget(&[id.clone()]);
            let mut st = shared.lock().unwrap();
            st.inactive.retain(|s| s.id != id);
            st.reopen.retain(|s| s.id != id);
            st.version += 1;
        }
        Cmd::Signal(action, name) => {
            let muted = shared.lock().unwrap().muted;
            let tab = shared.lock().unwrap().sessions.iter().find(|s| s.name.eq_ignore_ascii_case(&name)).map_or(String::new(), tab_title);
            let fired = if muted { "muted".into() } else { execute(signals, tx, &action, &name, "", &tab) };
            shared.lock().unwrap().log(Event {
                id: String::new(),
                at_ms: state::now_ms(),
                pid: 0,
                session: name,
                kind: "signal".into(),
                busy_ms: 0,
                fired,
            });
        }
        Cmd::Focus(name) if shared.lock().unwrap().sessions.iter().any(|s| s.background && s.name.eq_ignore_ascii_case(&name)) => {
            // A terminal tab may show the job (`claude` attached to it): that tab comes forward.
            // A job no tab shows opens in a new tab (`claude attach`); it keeps running either way.
            if !matches!(signals.focus_tab(&name), Ok(true)) {
                let cwd = shared.lock().unwrap().sessions.iter().find(|s| s.background && s.name.eq_ignore_ascii_case(&name)).map(|s| s.cwd.clone()).unwrap_or_default();
                if let Err(e) = crate::restore::attach(&cwd, &name) {
                    shared.lock().unwrap().notice = Some(Notice::Failed(e));
                }
            }
        }
        Cmd::StopJob(name, pid) => {
            let fired = match platform::end_process(pid) {
                Ok(()) => "done".to_string(),
                Err(e) => {
                    shared.lock().unwrap().notice = Some(Notice::Failed(e.clone()));
                    e
                }
            };
            shared.lock().unwrap().log(Event { id: String::new(), at_ms: state::now_ms(), pid, session: name, kind: "stop".into(), busy_ms: 0, fired });
        }
        Cmd::Focus(name) => {
            // Asked for by the user (a row or a notification): seen, also where the tab in front
            // cannot be read.
            {
                let mut st = shared.lock().unwrap();
                let ids: Vec<String> = st.sessions.iter().filter(|s| s.name.eq_ignore_ascii_case(&name)).map(|s| s.id.clone()).collect();
                if ids.iter().any(|id| st.unseen.remove(id)) {
                    st.version += 1;
                }
            }
            let desktop = shared.lock().unwrap().sessions.iter().find(|s| s.desktop() && s.name.eq_ignore_ascii_case(&name)).map(|s| s.claude_app);
            if let Some(claude) = desktop {
                let fired = match platform::focus_app(claude) {
                    Ok(true) => "done".to_string(),
                    Ok(false) => if claude { "the Claude app is not open" } else { "the Codex app is not open" }.to_string(),
                    Err(e) => e,
                };
                shared.lock().unwrap().log(Event { id: String::new(), at_ms: state::now_ms(), pid: 0, session: name, kind: "focus".into(), busy_ms: 0, fired });
                return;
            }
            let editor = shared.lock().unwrap().sessions.iter().find(|s| s.vscode && s.name.eq_ignore_ascii_case(&name)).map(|s| s.cwd.clone());
            match editor {
                Some(cwd) => {
                    let (fired, notice) = match platform::focus_editor(&cwd) {
                        Ok(true) => ("done".into(), None),
                        Ok(false) => ("no VS Code window with that folder".into(), Some(Notice::NoEditor)),
                        Err(e) => (e.clone(), Some(Notice::Failed(e))),
                    };
                    let mut st = shared.lock().unwrap();
                    st.notice = notice;
                    st.log(Event { id: String::new(), at_ms: state::now_ms(), pid: 0, session: name, kind: "focus".into(), busy_ms: 0, fired });
                }
                None => tab_command(signals, shared, name, "focus", Signals::focus_tab),
            }
        }
        Cmd::CloseTab(name, pid) => {
            // The tab is found by its title, which another tab can share (a reopened session next
            // to the dead tab of its old process): the session is closed only when its process ends.
            let title = shared.lock().unwrap().sessions.iter().find(|s| s.pid == pid).map(tab_title).unwrap_or_else(|| name.clone());
            let tab = signals.close_tab(&title);
            let until = Instant::now() + Duration::from_secs(3);
            while platform::pid_alive(pid) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(100));
            }
            let fired = if !platform::pid_alive(pid) {
                "done".to_string()
            } else {
                match platform::end_process(pid) {
                    Ok(()) => format!("ended its process ({})", match tab { Ok(true) => "another tab had its title", Ok(false) => "no tab with its title", Err(_) => "tab not reachable" }),
                    Err(e) => {
                        shared.lock().unwrap().notice = Some(Notice::Failed(e.clone()));
                        format!("failed: {e}")
                    }
                }
            };
            shared.lock().unwrap().log(Event { id: String::new(), at_ms: state::now_ms(), pid, session: name, kind: "close".into(), busy_ms: 0, fired });
        }
        Cmd::Topmost(on) => platform::set_topmost(on),
        Cmd::Front => platform::raise_app(),
        Cmd::Resize(size) => platform::resize_window(size.width, size.height),
        Cmd::TitleBar(dark) => platform::set_title_bar(dark),
        Cmd::WindowReady => platform::no_maximize(),
        Cmd::ReopenFolder(folder) => {
            memory.reopen_home_in = folder.clone();
            memory.save();
            let mut st = shared.lock().unwrap();
            st.reopen_home_in = folder;
            st.version += 1;
        }
    }
}

/// Runs a terminal tab command for a session and logs how it went. The tab shows the session's
/// title: a session without a name of its own is titled after its custom or AI title, not its
/// registry name (dev-3f).
fn tab_command(signals: &Signals, shared: &Shared, name: String, kind: &str, run: fn(&Signals, &str) -> Result<bool, String>) {
    let title = shared.lock().unwrap().sessions.iter().find(|s| s.name.eq_ignore_ascii_case(&name)).map(|s| s.title.clone());
    let tab = title.filter(|t| !t.is_empty()).unwrap_or_else(|| name.clone());
    let (fired, notice) = match run(signals, &tab) {
        Ok(true) => ("done".into(), None),
        Ok(false) => ("no terminal tab with that title".into(), Some(Notice::NoTab)),
        Err(e) => (format!("failed: {e}"), Some(Notice::Failed(e))),
    };
    let mut st = shared.lock().unwrap();
    st.notice = notice;
    st.log(Event { id: String::new(), at_ms: state::now_ms(), pid: 0, session: name, kind: kind.into(), busy_ms: 0, fired });
}

/// Runs an action; returns what it did, errors included.
/// The title of a session's terminal tab: its custom or AI title when it has no name of its own.
fn tab_title(s: &Session) -> String {
    if s.title.is_empty() { s.name.clone() } else { s.title.clone() }
}

/// Runs an action for a session whose terminal tab is titled `tab` ("" for none).
fn execute(signals: &Signals, tx: &Sender<Cmd>, a: &Action, name: &str, waiting: &str, tab: &str) -> String {
    let mut done = Vec::new();
    let mut report = |what: &str, r: Result<(), String>| match r {
        Ok(()) => done.push(what.to_string()),
        Err(e) => done.push(format!("{what} failed: {e}")),
    };
    if let Some(sound) = &a.sound {
        match find_sound(sound) {
            Some(path) => report("sound", signals.sound(&path)),
            None => report("sound", Err(format!("{sound} not found"))),
        }
    }
    if let Some(text) = &a.say {
        report("say", signals.say(&state::expand(text, name, waiting)));
    }
    if let Some(text) = &a.toast {
        let title = a.title.as_deref().map(|t| state::expand(t, name, waiting)).unwrap_or_else(|| {
            if name.is_empty() { "Agent Signals".into() } else { name.into() }
        });
        // A click on the toast focuses the session's terminal tab, as a click on its row does.
        let on_click: Option<Box<dyn Fn() + Send>> = (!name.is_empty()).then(|| {
            let (tx, name) = (tx.clone(), name.to_string());
            Box::new(move || {
                let _ = tx.send(Cmd::Focus(name.clone()));
            }) as Box<dyn Fn() + Send>
        });
        report("toast", signals.toast(&title, &state::expand(text, name, waiting), on_click));
    }
    if a.flash {
        // The agent's terminal window; Agent Signals itself when there is none (no session, or a
        // terminal the app does not know).
        if !tab.is_empty() && signals.flash_terminal(tab) {
            done.push("flash terminal".into());
        } else {
            platform::flash_app();
            done.push("flash app".into());
        }
    }
    if a.raise {
        platform::raise_app();
        done.push("raise".into());
    }
    done.join(", ")
}

/// Where sounds are looked up: the app's sounds folder, then the system sounds.
fn sound_dirs() -> Vec<PathBuf> {
    std::iter::once(state::data_dir().join("sounds")).chain(platform::sound_dirs()).collect()
}

fn is_sound(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|x| platform::SOUND_EXTENSIONS.iter().any(|e| x.eq_ignore_ascii_case(e)))
}

/// A full path, or a name (extension optional) in the app's sounds folder, then the system sounds.
pub fn find_sound(sound: &str) -> Option<PathBuf> {
    let direct = PathBuf::from(sound);
    if direct.is_absolute() {
        return direct.is_file().then_some(direct);
    }
    let files: Vec<String> = if is_sound(&direct) { vec![sound.into()] } else { platform::SOUND_EXTENSIONS.iter().map(|e| format!("{sound}.{e}")).collect() };
    sound_dirs().into_iter().flat_map(|d| files.iter().map(move |f| d.join(f))).find(|p| p.is_file())
}

/// Every sound name the app can play.
pub fn sound_names() -> Vec<String> {
    let mut names: Vec<String> = sound_dirs()
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            is_sound(&p).then(|| p.file_stem().unwrap().to_string_lossy().into_owned())
        })
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// A session file as read, kept until the file changes.
type Parsed = Option<FileInfo>;

/// The live sessions: `<pid>.json` files whose process still runs. A file left behind by a session
/// that ended without removing it (a restart, a crash) can name a PID the system has since given to
/// another program, which started after the session did: the session's own process started before
/// Claude Code wrote `startedAt` (a second of slack for clock rounding).
fn poll(dir: &PathBuf, files: &mut HashMap<PathBuf, (SystemTime, Parsed)>, has_transcript: impl Fn(&str) -> bool) -> HashMap<u32, Session> {
    let mut seen = HashMap::new();
    let mut jobs: HashMap<String, ((String, String, u64), Session)> = HashMap::new();
    let mut parked = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return seen };
    let mut present = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else { continue };
        present.push(path.clone());
        let parsed = match files.get(&path) {
            Some((m, s)) if *m == modified => s.clone(),
            _ => {
                let s = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| read_file(&v));
                files.insert(path.clone(), (modified, s.clone()));
                s
            }
        };
        let Some(file) = parsed else { continue };
        let same_process = match (file.started, platform::process_started_ms(file.pid)) {
            (Some(session), Some(process)) => process <= session + 1_000,
            _ => true,
        };
        if !same_process || !platform::pid_alive(file.pid) {
            continue;
        }
        if let (Some(job), Some(s)) = (&file.job, file.job_session) {
            jobs.insert(job.clone(), (file.state.clone(), s));
        }
        if let Some(s) = file.session {
            parked.push((s.pid, file.parked));
            seen.insert(s.pid, s);
        }
    }
    // A terminal session that handed its conversation to a background job (`/background`) stops
    // updating its own status: the job's status is the conversation's. Once the job has ended, the
    // conversation is no longer working.
    let mut shown = std::collections::HashSet::new();
    for (pid, job) in parked {
        let (Some(job), Some(s)) = (job, seen.get_mut(&pid)) else { continue };
        let (status, waiting_for, since_ms) = jobs.get(&job).map(|(state, _)| state.clone()).unwrap_or_else(|| ("idle".into(), String::new(), s.since_ms));
        (s.status, s.waiting_for, s.since_ms) = (status, waiting_for, since_ms);
        // Its questions and answers are in the job's transcript from now on.
        if let Some((_, j)) = jobs.get(&job) {
            s.conversation = j.id.clone();
        }
        shown.insert(job);
    }
    // A job no terminal tab shows (its tab was closed) still runs and uses resources: it gets a row
    // of its own, so it can be seen and stopped. One that never had a message (an empty agent
    // Claude Code keeps ready, no transcript yet) is not a conversation and is not listed.
    for (job, (_, s)) in jobs {
        if !shown.contains(&job) && has_transcript(&s.id) {
            seen.insert(s.pid, s);
        }
    }
    files.retain(|p, _| present.contains(p));
    seen
}

/// What one session file says: the listed session (none for a background job or a `-p` run), its
/// process, the background job it handed its conversation to (`parkedJobId`), the job it is
/// (`jobId`), and its own status, waiting reason and since when.
#[derive(Clone)]
struct FileInfo {
    pid: u32,
    started: Option<u64>,
    session: Option<Session>,
    parked: Option<String>,
    job: Option<String>,
    /// The job's own row, for when no terminal tab shows it.
    job_session: Option<Session>,
    state: (String, String, u64),
}

fn read_file(v: &Value) -> Option<FileInfo> {
    let pid = v.get("pid")?.as_u64()? as u32;
    let text = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    Some(FileInfo {
        pid,
        started: v.get("startedAt").and_then(Value::as_u64),
        session: parse(v),
        parked: text("parkedJobId"),
        job: (text("kind").as_deref() == Some("bg")).then(|| text("jobId")).flatten(),
        job_session: job_session(v),
        state: (status_of(v), text("waitingFor").unwrap_or_default(), v.get("statusUpdatedAt").and_then(Value::as_u64).unwrap_or(0)),
    })
}

/// Claude Code's statuses: busy, shell (running a shell command, which its own UI shows as
/// working), idle, waiting.
fn status_of(v: &Value) -> String {
    match v.get("status").and_then(Value::as_str).unwrap_or("idle") {
        "shell" => "busy",
        s => s,
    }
    .to_string()
}

fn parse(v: &Value) -> Option<Session> {
    let pid = v.get("pid")?.as_u64()? as u32;
    // A spare is a background process Claude Code keeps ready for the next job, not a session yet.
    if v.get("spare").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    // Only sessions a click can bring forward are listed: one in a terminal (kind `interactive`,
    // entrypoint `cli`) or in VS Code's panel. A background job (kind `bg`, run by Claude Code's
    // own service with no window) and a one-shot `-p` run (entrypoint `sdk-cli`) are not.
    let kind_ok = matches!(text("kind").as_str(), "interactive" | "");
    let vscode = text("entrypoint") == "claude-vscode";
    let app = text("entrypoint") == "claude-desktop";
    let terminal = kind_ok && matches!(text("entrypoint").as_str(), "cli" | "");
    if !terminal && !(kind_ok && (vscode || app)) {
        return None;
    }
    Some(session_of(v, pid, false))
}

/// A background job's session (kind `bg` with a `jobId`), listed only while no terminal tab shows it.
fn job_session(v: &Value) -> Option<Session> {
    let pid = v.get("pid")?.as_u64()? as u32;
    let is_job = v.get("kind").and_then(Value::as_str) == Some("bg") && v.get("jobId").and_then(Value::as_str).is_some_and(|j| !j.is_empty());
    is_job.then(|| session_of(v, pid, true))
}

fn session_of(v: &Value, pid: u32, background: bool) -> Session {
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let cwd = text("cwd");
    let mut name = text("name");
    if name.is_empty() {
        name = cwd.rsplit(['\\', '/']).next().unwrap_or("").to_string();
    }
    let mut named = text("nameSource") == "user";
    let mut title = String::new();
    if !named {
        // `/rename` names the session in its transcript, not in this file: that name is the
        // session's name. A title Claude Code made up (AI title) stays a second line.
        match transcript_titles(&cwd, &text("sessionId")) {
            (Some(custom), _) => (name, named) = (custom, true),
            (None, ai) => title = ai.unwrap_or_default(),
        }
    }
    Session {
        pid,
        id: text("sessionId"),
        name,
        named,
        // A terminal session is kind `interactive` with entrypoint `cli`; a one-shot `-p` run is
        // also `interactive`, but with entrypoint `sdk-cli`.
        interactive: matches!(text("kind").as_str(), "interactive" | "") && matches!(text("entrypoint").as_str(), "cli" | ""),
        vscode: text("entrypoint") == "claude-vscode",
        background,
        codex: false, claude_app: text("entrypoint") == "claude-desktop",
        conversation: String::new(),
        title,
        remote: text("bridgeSessionId"),
        status: status_of(v),
        waiting_for: text("waitingFor"),
        cwd,
        since_ms: v.get("statusUpdatedAt").and_then(Value::as_u64).unwrap_or(0),
    }
}

/// A session's titles from the end of its transcript: the custom title (`/rename`, which is its
/// name) and the AI title Claude Code made up. Claude Code appends both again and again, so the
/// last 512 KB hold the current ones.
// ponytail: a title older than the last 512 KB is missed; read further back if that shows up.
fn transcript_titles(cwd: &str, session_id: &str) -> (Option<String>, Option<String>) {
    if session_id.is_empty() {
        return (None, None);
    }
    let slug: String = cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let path = platform::home_dir()
        .join(".claude")
        .join("projects")
        .join(slug)
        .join(format!("{session_id}.jsonl"));
    titles_of(&path)
}

/// The custom and the AI title at the end of a transcript.
pub(crate) fn titles_of(path: &std::path::Path) -> (Option<String>, Option<String>) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else { return (None, None) };
    let len = file.metadata().map_or(0, |m| m.len());
    let _ = file.seek(SeekFrom::Start(len.saturating_sub(512 * 1024)));
    let mut tail = Vec::new();
    let _ = file.read_to_end(&mut tail);
    titles_in(&String::from_utf8_lossy(&tail))
}

/// The last custom title and the last AI title in transcript lines; empty ones count as none.
fn titles_in(tail: &str) -> (Option<String>, Option<String>) {
    let last = |kind: &str, field: &str| {
        tail.lines()
            .rev()
            .filter(|l| l.contains(kind))
            .find_map(|l| serde_json::from_str::<Value>(l).ok()?.get(field)?.as_str().map(str::to_string))
            .filter(|t| !t.trim().is_empty())
    };
    (last("\"custom-title\"", "customTitle"), last("\"ai-title\"", "aiTitle"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(json: &str) -> Option<Session> {
        parse(&serde_json::from_str(json).unwrap())
    }

    /// Session files of the kinds Claude Code writes, old and new: none may break the list.
    #[test]
    fn session_files() {
        let s = session(r#"{"pid":1,"sessionId":"a","cwd":"C:\\Work\\shop","name":"api","nameSource":"user","kind":"interactive","entrypoint":"cli","status":"shell","statusUpdatedAt":5}"#).unwrap();
        assert!(s.interactive && s.named);
        assert_eq!((s.name.as_str(), s.status.as_str(), s.since_ms), ("api", "busy", 5));
        // A background job and a one-shot `-p` run have no window to bring forward: not listed.
        assert!(session(r#"{"pid":2,"sessionId":"b","kind":"bg","entrypoint":"cli","name":"job"}"#).is_none());
        assert!(session(r#"{"pid":4,"sessionId":"d","kind":"bg","entrypoint":"cli","name":"d","spare":true}"#).is_none());
        assert!(session(r#"{"pid":3,"sessionId":"c","kind":"interactive","entrypoint":"sdk-cli"}"#).is_none());
        // VS Code's Claude Code panel: listed, no terminal tab, never reopened in a terminal.
        let desk = session(r#"{"pid":6,"sessionId":"f","kind":"interactive","entrypoint":"claude-desktop","name":"123"}"#).unwrap();
        assert!(desk.claude_app && desk.desktop() && !desk.interactive && !desk.vscode && !desk.codex);
        let vs = session(r#"{"pid":5,"sessionId":"e","kind":"interactive","entrypoint":"claude-vscode","name":"e"}"#).unwrap();
        assert!(vs.vscode && !vs.interactive && !s.vscode);
        // An older file: no kind, entrypoint, name or status.
        let old = session(r#"{"pid":4,"sessionId":"d","cwd":"C:\\Work\\shop"}"#).unwrap();
        assert!(old.interactive);
        assert_eq!((old.name.as_str(), old.status.as_str(), old.since_ms), ("shop", "idle", 0));
        // Not a session file.
        assert!(session(r#"{"name":"x"}"#).is_none());
        assert!(session(r#"{"pid":"x"}"#).is_none());
    }

    #[test]
    fn transcript_titles() {
        let lines = [
            r#"{"type":"ai-title","aiTitle":"Fix login loop"}"#,
            r#"{"type":"custom-title","customTitle":"old name"}"#,
            r#"{"type":"user","message":"hi"}"#,
            r#"{"type":"custom-title","customTitle":"filterscam-mac"}"#,
            r#"{"type":"ai-title","aiTitle":"Fix login redirect loop"}"#,
        ]
        .join("\n");
        // The newest of each kind wins.
        assert_eq!(titles_in(&lines), (Some("filterscam-mac".into()), Some("Fix login redirect loop".into())));
        assert_eq!(titles_in(r#"{"type":"ai-title","aiTitle":"Only AI"}"#), (None, Some("Only AI".into())));
        assert_eq!(titles_in(r#"{"type":"custom-title","customTitle":"  "}"#), (None, None));
        assert_eq!(titles_in(""), (None, None));
    }

    /// The sessions folder: missing, or holding broken and foreign files.
    #[test]
    fn sessions_folder() {
        let mut files = HashMap::new();
        let dir = std::env::temp_dir().join(format!("agentsignals-test-{}-sessions", std::process::id()));
        assert!(poll(&dir, &mut files, |_| true).is_empty());
        std::fs::create_dir_all(&dir).unwrap();
        let me = std::process::id();
        std::fs::write(dir.join(format!("{me}.json")), format!(r#"{{"pid":{me},"sessionId":"a","name":"me","nameSource":"user"}}"#)).unwrap();
        std::fs::write(dir.join("1.json"), "{ not json").unwrap();
        std::fs::write(dir.join("notes.txt"), "hello").unwrap();
        // A file of a process that ended.
        std::fs::write(dir.join("4000000.json"), r#"{"pid":4000000,"sessionId":"z","name":"gone"}"#).unwrap();
        let live = poll(&dir, &mut files, |_| true);
        assert_eq!(live.len(), 1);
        assert_eq!(live[&me].name, "me");
        // A session that started before this process did is an old file whose PID was reused: not
        // live. One that started after it is.
        let started = platform::process_started_ms(me).expect("this process's start time");
        std::fs::write(dir.join(format!("{me}.json")), format!(r#"{{"pid":{me},"sessionId":"a","name":"me","startedAt":{}}}"#, started - 60_000)).unwrap();
        files.clear();
        assert!(poll(&dir, &mut files, |_| true).is_empty());
        std::fs::write(dir.join(format!("{me}.json")), format!(r#"{{"pid":{me},"sessionId":"a","name":"me","startedAt":{}}}"#, started + 300)).unwrap();
        files.clear();
        assert_eq!(poll(&dir, &mut files, |_| true).len(), 1);
        // A terminal session that handed its conversation to a background job shows the job's
        // status, not its own last one; the job itself is not listed. Without the job: idle.
        std::fs::write(dir.join(format!("{me}.json")), format!(r#"{{"pid":{me},"sessionId":"a","name":"me","status":"busy","parkedJobId":"j1"}}"#)).unwrap();
        std::fs::write(dir.join("job.json"), format!(r#"{{"pid":{me},"sessionId":"b","name":"me","kind":"bg","jobId":"j1","status":"waiting","waitingFor":"input needed","statusUpdatedAt":7}}"#)).unwrap();
        files.clear();
        let live = poll(&dir, &mut files, |_| true);
        assert_eq!(live.len(), 1);
        assert_eq!((live[&me].status.as_str(), live[&me].waiting_for.as_str(), live[&me].since_ms), ("waiting", "input needed", 7));
        assert!(!live[&me].background);
        // Its questions are read from the job's transcript, where the conversation goes on.
        assert_eq!(live[&me].transcript_id(), "b");
        // The terminal tab closed, the job runs on: the job gets a row of its own, marked background.
        let terminal = std::fs::read(dir.join(format!("{me}.json"))).unwrap();
        std::fs::remove_file(dir.join(format!("{me}.json"))).unwrap();
        files.clear();
        assert!(poll(&dir, &mut files, |_| false).is_empty(), "a job that never had a message is not listed");
        let live = poll(&dir, &mut files, |_| true);
        assert!(live.len() == 1 && live[&me].background && live[&me].status == "waiting" && !live[&me].interactive);
        std::fs::write(dir.join(format!("{me}.json")), terminal).unwrap();
        std::fs::remove_file(dir.join("job.json")).unwrap();
        files.clear();
        assert_eq!(poll(&dir, &mut files, |_| true)[&me].status, "idle");
        let _ = std::fs::remove_dir_all(dir);
    }
}