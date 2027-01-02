//! Agent Signals: a board of the Claude Code sessions running on this machine, and signals
//! (sound, voice, toast, flash) that agents set up through a local HTTP API.

mod answers;
mod ask;
mod hooks;
mod setup;
mod tasks;
mod chat;
mod codex;
mod convo;
mod demo;
#[cfg(test)]
mod film;
mod gallery;
mod http;
mod hub;
mod graph;
mod map;
mod groups;
mod md;
mod mcp;
mod i18n;
mod icons;
mod restore;
mod pictures;
mod platform;
mod prompts;
mod state;
mod theme;
mod traffic;
mod typing;
mod turn;
mod update;
mod worker;

use drawnui::prelude::*;
use i18n::{tr, trf};
use theme::pal;
use restore::Saved;
use state::{Event, Rule, Session, Shared, Signal, State};
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::rc::Rc;
use worker::Cmd;

const TICK_MS: f32 = 1000.0;
/// The switches: the engine's default width, flatter. Off: the slate of the menu borders, a light
/// thumb; on: the accent blue.
const SWITCH_WIDTH: f32 = 46.0;
const SWITCH_HEIGHT: f32 = 22.0;
const MENU_WIDTH: f32 = 288.0;
const DROPDOWN_WIDTH: f32 = 220.0;
/// The window title; the Windows side finds the app's window by it.
pub(crate) const TITLE: &str = "Agent Signals";

/// The window's title: a development build (not from a release) says which build it is.
pub(crate) fn window_title() -> &'static str {
    static T: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| match option_env!("AGENTSIGNALS_DEV") {
        Some(n) if !state::DEMO.load(std::sync::atomic::Ordering::Relaxed) => format!("{TITLE} · dev build {n}"),
        _ => TITLE.to_string(),
    });
    &T
}

fn hex(rgb: u32) -> Color {
    Color::new(0xFF00_0000 | rgb)
}

struct App {
    shared: Shared,
    tx: Sender<Cmd>,
    /// `State::version` last copied.
    seen: u64,
    ticking: bool,
    now: u64,
    // Copies of the shared state, read by the observers.
    sessions: Vec<Session>,
    rules: Vec<Rule>,
    events: Vec<Event>,
    notes: HashMap<String, String>,
    muted: bool,
    /// Labels of the sessions a reboot closed, offered for reopening.
    reopen: Vec<String>,
    /// Terminal sessions not running now: gray rows, a click reopens one.
    inactive: Vec<Saved>,
    /// Lower-case session name to its row tint.
    tints: HashMap<String, u32>,
    /// Sessions pinned to the top (lowercase names).
    pinned: std::collections::BTreeSet<String>,
    groups: Vec<groups::Group>,
    /// The open tab: a group's id, 0 for General.
    group: u32,
    tabs: groups::Tabs,
    /// Ids of sessions that finished and were not clicked since: their dots are red.
    unseen: std::collections::HashSet<String>,
    /// Background tasks still running per session id (only sessions with some).
    tasks: std::collections::HashMap<String, usize>,
    /// What sessions ask a yes for.
    asks: convo::Asks,
    /// Messages written here that no conversation has yet.
    waits: convo::Waits,
    /// A newer release, and the version put off with Later: the banner shows the first unless it is the second.
    update: Option<update::Update>,
    skipped_update: String,
    update_check: update::Check,
    install: update::Install,
    /// Pinned answers of every session (copy of the shared state).
    pins: Vec<state::Pin>,
    /// The Answers screen while it is open, and the column its entries go in.
    answers: Option<AnswersView>,
    answers_list: Handle<SkiaLayout>,
    /// The window's shell, and its route now: "" the list, "answers", "settings".
    shell: Handle<SkiaShell>,
    route: String,
    /// The list's filter: rows whose name, title, remote id or second line hold it; its field.
    filter: String,
    filter_editor: Handle<SkiaEditor>,
    answers_editor: Handle<SkiaEditor>,
    /// The Settings page's scroll: the Language list opens under its button wherever it scrolled.
    settings_scroll: Handle<SkiaScroll>,
    /// The window on top of others (the header switch; kept across a rebuild).
    topmost: bool,
    /// Copies of the settings, for the Settings screen; `start_at_login` is read from the system.
    theme: String,
    language: String,
    detect_questions: bool,
    check_updates: bool,
    allow_start: bool,
    start_mode: String,
    show_usage: bool,
    /// The delivery hooks are in the user's Claude Code settings (read from there, not saved here).
    deliver_hooks: bool,
    /// The same hooks in Codex's settings.
    deliver_codex_hooks: bool,
    /// The hook that brings permission requests here, also in those settings.
    permission_hook: bool,
    wake_codex: bool,
    wake_claude: bool,
    connect_seen: bool,
    connecting: bool,
    connect_note: String,
    /// "Connect agents" was clicked in the banner: it stays to show the result until closed.
    connect_banner: bool,
    reopen_home_in: String,
    start_at_login: bool,
    /// Why the last setting could not be applied (the start-at-login entry, a missing folder).
    settings_note: String,
    /// The reopen folder typed in Settings is not a folder: said under its field.
    bad_folder: bool,
    /// The row under the mouse: `p<pid>` for a live session, `c<id>` for a closed one.
    hovered: Option<String>,
    /// What the rows were built from: rebuilt only when it changes.
    session_key: (Vec<(u32, String)>, Vec<String>),
    root: Handle<SkiaLayout>,
    session_stack: Handle<SkiaLayout>,
    /// The right-click menu of a session, while open, and the popup window showing it.
    menu: Option<Menu>,
    popup: Option<PopupId>,
    /// The button of the last press on a session row: only the left one focuses its tab.
    button: MouseButton,
    /// The row clicked last and when: the second click of a double click opens the map.
    clicked: Option<(String, std::time::Instant)>,
    size: Size,
    /// The Agent map beside the list.
    map: map::MapState,
    gallery: gallery::Gallery,
    chat: chat::Chat,
    convo: convo::Convo,
    prompts: prompts::Prompts,
}

/// The Answers screen: whose answers, the list once read, the search, the one open.
struct AnswersView {
    id: String,
    name: String,
    /// A running session (Go to session brings its tab forward); else a closed one (it reopens).
    live: bool,
    list: Option<Result<Vec<answers::Answer>, String>>,
    filter: String,
    /// The entries the search lets through, as indexes into `list`: what the recycled cells show.
    shown: Vec<usize>,
    open: Option<usize>,
    /// The entry whose right-click menu is open.
    menu: Option<usize>,
    /// Copy was chosen for the open answer.
    copied: bool,
}

struct Menu {
    name: String,
    /// The running session's process (0 for a closed one): close acts on it, not on the name.
    pid: u32,
    /// A closed session's id: the menu offers Reopen and Remove.
    closed: Option<String>,
    /// Where it was opened: the palette opens there too.
    at: Point,
    /// "Close session" chosen: the menu asks to confirm.
    confirm: bool,
    /// "Permission mode" chosen: the menu lists the modes.
    modes: bool,
}

impl App {
    fn session(&self, pid: u32) -> Option<&Session> {
        self.sessions.iter().find(|s| s.pid == pid)
    }

    fn inactive(&self, id: &str) -> Option<&Saved> {
        self.inactive.iter().find(|s| s.id == id)
    }

    fn tint(&self, name: &str) -> Option<u32> {
        self.tints.get(&name.to_lowercase()).copied()
    }
}

fn build(app: &mut App) -> Build<SkiaLayout> {
    SkiaLayer::new()
        .fill()
        .assign(&mut app.root)
        .consume_gestures(|_me, app: &mut App, cx, gesture| groups::drag(app, cx, gesture))
        .children((content(app), groups::ghost()))
}

/// Builds the window's content again under the same root, for a new theme (or language): the old
/// content goes in the same step, on the UI thread; the worker, the API and the update check live
/// outside it. Popups close; the rows, the Answers list and the screen that was open come back.
fn rebuild(app: &mut App, cx: &mut Cx) {
    close_popup(app, cx);
    app.menu = None;
    cx.clear_children(app.root);
    let keep = app.answers.take();
    let content = content(app);
    app.answers = keep;
    cx.add_child(app.root, content);
    cx.add_child(app.root, groups::ghost());
    // The rows come with the next tick's sync, once the shell has put the new list in the window.
    app.session_key = (Vec::new(), Vec::new());
    app.prompts.rebuilt();
    app.seen = u64::MAX;
    // The screen that was open comes back once the new shell has put up its root page (at its
    // first layout): a route pushed before that is dropped.
    let route = std::mem::take(&mut app.route);
    if !route.is_empty() {
        cx.after(app.root, 1.0, move |app: &mut App, cx| cx.go_to(app.shell, &route, false));
    }
}

fn content(app: &mut App) -> Build<SkiaLayout> {
    let shell = SkiaShell::new()
        .fill()
        .assign(&mut app.shell)
        // Each screen has its own header with Back: no bar of the shell's.
        .nav_bar_height(0.0)
        .page_background_color(hex(pal().bg))
        .use_browser_history(false)
        .on_route_changed(|_me, app: &mut App, _cx, route| {
            app.route = route.to_string();
            if route != "answers" {
                app.answers = None;
            }
        })
        .root(main_page(app))
        .route("answers", |app: &mut App, _: &ShellArguments| answers_page(app))
        .route("settings", |app: &mut App, _: &ShellArguments| settings_page(app));
    // The Agent map or the help, while one is open, takes the window's right side.
    map::beside(app, shell)
}

/// The list: the filter and the header icons, the sessions, the status bar.
fn main_page(app: &mut App) -> Build<SkiaLayout> {
    SkiaGrid::new().fill().column_definitions("*").row_definitions("Auto, Auto, *, Auto").row_spacing(0).children((
        SkiaGrid::new().row(0).fill_x().column_definitions("*, Auto").column_spacing(8).padding((12, 12, 10, 8)).children((
            filter_field(app),
            SkiaRow::new().column(1).spacing(2).vertical_options(LayoutOptions::Center).accessibility_role(Aria::TOOLBAR).children((
                toggle_button(icons::USER, tr("My prompts"), tr("Shows your last message to each session with its answer"), |app| app.prompts.on, prompts::toggle),
                toggle_button(icons::WAYPOINTS, tr("Agent map"), tr("Shows live who sends messages to whom"), |app| app.map.side == map::Side::Map, map::toggle),
                icon_button(icons::SETTINGS, tr("Settings"), tr("Opens the settings"), open_settings),
                toggle_button(icons::CIRCLE_QUESTION_MARK, tr("Help"), tr("Shows the help beside the list"), |app| app.map.side == map::Side::Help, open_help),
            )),
        )),
        groups::tabs(app).row(1),
        status_bar().row(3),
        // The open tab's page.
        SkiaShape::new().fill().row(2).observe(|me, app: &App| me.set_background_color(groups::page_color(app))).children((SkiaScroll::new()
            .fill()
            .assign(&mut app.prompts.scroll)
            // A vertical bar that stays visible, in the 12 pt right padding of the rows.
            .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
            .scroll_bar_thumb_color(hex(pal().scroll_thumb))
            .scroll_bar_track_color(Color::new(pal().scroll_track))
            .keep_scroll_bars_visible(true)
            .content(SkiaStack::new().padding((12, 8, 12, 16)).spacing(8).children((
                reopen_banner(),
                connect_banner(),
                update_banner(),
                prompts::list(app),
                SkiaStack::new().fill_x().spacing(8).observe(|me, app: &App| me.set_is_visible(!app.prompts.on)).children((
                // One Tab stop: the arrow keys move between the rows.
                SkiaStack::new().spacing(6).accessibility_role(Aria::LIST).accessibility_label(tr("Sessions")).assign(&mut app.session_stack),
                label("", 13).text_color(hex(pal().text_soft)).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                    let filtered = !app.filter.trim().is_empty();
                    let none = (filtered || app.group != 0) && !app.sessions.iter().any(|s| shows(app, s)) && !app.inactive.iter().any(|s| shows_closed(app, s));
                    me.set_is_visible(none);
                    me.set_text(if filtered { tr("No session matches.") } else { tr("No sessions here yet. Drag one from another tab onto this one.") });
                }),
                section(tr("Recent")),
                label("", 12).text_color(hex(pal().text_soft)).accessibility_role(Aria::TEXT).observe(|me, app: &App| me.set_text(recent(app))),
                // Which build this is, at the very bottom of the list.
                label(&trf("Version {version}", &[("version", env!("CARGO_PKG_VERSION"))]), 12).text_color(hex(pal().muted)).margin((4, 8, 0, 0)).accessibility_role(Aria::TEXT),
                )),
            ))),)),
    ))
}

/// The list's filter: a search icon, then the text, in the dark field of the app's search boxes.
fn filter_field(app: &mut App) -> Build<SkiaShape> {
    search_field(prompts::placeholder(app), &mut app.filter_editor, |app| app.filter.clone(), |app, _cx, text| app.filter = text.to_string())
}

/// The window's own keys.
fn keys(app: &mut App, event: &KeyEvent, cx: &mut Cx) -> bool {
    match event.key {
        // It closed the menu (`popup_closed` hears of it a frame later): no more than that.
        "Escape" if event.handled && app.popup.is_some() => {}
        "Escape" if groups::end_drag(app, cx) => {}
        "Escape" if !app.route.is_empty() => go_back(app, cx),
        "Escape" => return groups::escape(app, cx) || map::escape(app, cx) || clear_filter(app, cx),
        "ArrowLeft" => return gallery::step(app, cx, -1),
        "ArrowRight" => return gallery::step(app, cx, 1),
        "Comma" if event.keyboard.is_control_pressed() => open_settings(app, cx),
        "F1" => open_help(app, cx),
        _ => return false,
    }
    true
}

/// All sessions again. False when nothing was filtered.
fn clear_filter(app: &mut App, cx: &mut Cx) -> bool {
    if app.filter.is_empty() {
        return false;
    }
    app.filter.clear();
    if let Some(mut field) = cx.get_mut(app.filter_editor) {
        field.set_text(String::new());
    }
    true
}

/// The app's search box: a search icon, the text, and a small X that clears it while it holds text,
/// in a dark field with the menus' border. `value` is what it shows, `changed` gets each edit (and
/// the empty text from the X).
fn search_field(placeholder: &'static str, editor: &mut Handle<SkiaEditor>, value: fn(&App) -> String, changed: fn(&mut App, &mut Cx, &str)) -> Build<SkiaShape> {
    let mut field_slot = Handle::<SkiaEditor>::default();
    let built = SkiaEditor::new()
        .column(1)
        .fill_x()
        .font_size(13)
        .background_color(Color::TRANSPARENT)
        .stroke_width(0.0)
        .text_color(hex(pal().text))
        .placeholder_color(hex(pal().muted))
        .cursor_color(hex(pal().accent))
        .placeholder_text(placeholder)
        .accessibility_label(placeholder)
        .observe(move |me, app: &App| {
            if !me.is_focused() {
                me.set_text(value(app));
            }
        })
        .on_text_changed(move |_me, app: &mut App, cx, text| changed(app, cx, text))
        .assign(&mut field_slot);
    *editor = field_slot;
    SkiaShape::new()
        .fill_x()
        .corner_radius(8)
        .background_color(hex(pal().row))
        .stroke_color(hex(pal().border))
        .stroke_width(1.55)
        .padding((10, 0, 6, 0))
        .children((SkiaGrid::new().fill_x().column_definitions("Auto, *, Auto").column_spacing(6).children((
            SkiaSvg::from_string(icons::SEARCH).width_request(14).height_request(14).tint_color(hex(pal().muted)).vertical_options(LayoutOptions::Center).input_transparent(true),
            built,
            // Clears the text; there only while it holds some.
            SkiaShape::new()
                .column(2)
                .corner_radius(4)
                .width_request(20)
                .height_request(20)
                .vertical_options(LayoutOptions::Center)
                .accessibility_role(Aria::BUTTON)
                .accessibility_label(tr("Clear"))
                .tooltip(tr("Clear"))
                .observe(move |me, app: &App| me.set_is_visible(!value(app).is_empty()))
                .on_hovered(|me, _app: &mut App, _cx, on| me.set_background_color(if on { hex(mix(pal().row, pal().hover_toward, pal().hover_control)) } else { Color::TRANSPARENT }))
                .on_tapped(move |_me, app: &mut App, cx| {
                    changed(app, cx, "");
                    if let Some(mut editor) = cx.get_mut(field_slot) {
                        editor.set_text(String::new());
                    }
                })
                .children((SkiaSvg::from_string(icons::X).width_request(12).height_request(12).tint_color(hex(pal().text_soft)).horizontal_options(LayoutOptions::Center).vertical_options(LayoutOptions::Center),)),
        )),))
}

/// The filter's words, each in the session's name, title, remote id or second line (note, what
/// it waits for or asked, folder); never in the chat.
fn shows(app: &App, s: &Session) -> bool {
    let note = app.notes.get(&s.name.to_lowercase()).map_or("", String::as_str);
    groups::holds(app, &s.name) && matches_filter(&app.filter, &[&s.name, &s.title, &s.remote, &s.waiting_for, note, &s.cwd])
}

fn shows_closed(app: &App, s: &Saved) -> bool {
    groups::holds(app, &s.label) && matches_filter(&app.filter, &[&s.label, &s.cwd, &s.id])
}

fn matches_filter(filter: &str, fields: &[&str]) -> bool {
    let fields: Vec<String> = fields.iter().map(|f| f.to_lowercase()).collect();
    filter.split_whitespace().map(str::to_lowercase).all(|w| fields.iter().any(|f| f.contains(&w)))
}

/// The bottom line: how many sessions wait, work, asked, rest, are closed, each with its dot (none
/// for a count of zero), and the Muted chip at the right while signals are muted.
fn status_bar() -> Build<SkiaLayout> {
    let count = |status: &'static str, word: &'static str| {
        let n = move |app: &App| match status {
            "closed" => app.inactive.len(),
            _ => app.sessions.iter().filter(|s| s.status == status).count(),
        };
        let color = match status {
            "waiting" => Some(pal().waiting),
            "question" => Some(pal().question),
            "busy" => Some(pal().busy),
            "idle" => Some(pal().idle),
            "background" => Some(pal().background),
            _ => None,
        };
        SkiaRow::new().spacing(5).observe(move |me, app: &App| me.set_is_visible(n(app) > 0)).children((
            SkiaShape::new()
                .corner_radius(3.5)
                .width_request(7)
                .height_request(7)
                .vertical_options(LayoutOptions::Center)
                .background_color(color.map_or(Color::TRANSPARENT, hex))
                .is_visible(color.is_some()),
            label("", 12).text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| me.set_text(trf("{count} {word}", &[("count", &n(app).to_string()), ("word", word)]))),
        ))
    };
    // A line on top keeps it apart from the list in both themes.
    SkiaStack::new().fill_x().spacing(0).children((
    SkiaShape::new().fill_x().height_request(1).background_color(hex(pal().border)),
    SkiaGrid::new()
        .fill_x()
        .column_definitions("*, Auto")
        .padding((14, 6, 10, 6))
        .background_color(hex(pal().row))
        .children((
            SkiaWrap::new()
                .spacing(14)
                .vertical_options(LayoutOptions::Center)
                .accessibility_role(Aria::STATUS)
                .observe(|me, app: &App| {
                    me.set_is_visible(!app.prompts.on);
                    let n = |s: &str| app.sessions.iter().filter(|x| x.status == s).count();
                    let parts = [(n("waiting"), tr("waiting")), (n("busy"), tr("working")), (n("background"), tr("in background")), (n("question"), tr("asked")), (n("idle"), tr("idle")), (app.inactive.len(), tr("closed"))];
                    let text: Vec<String> = parts.iter().filter(|(n, _)| *n > 0).map(|(n, w)| trf("{count} {word}", &[("count", &n.to_string()), ("word", w)])).collect();
                    me.set_accessibility_label(if text.is_empty() { tr("No sessions").to_string() } else { text.join(", ") });
                })
                .children((count("waiting", tr("waiting")), count("busy", tr("working")), count("background", tr("in background")), count("question", tr("asked")), count("idle", tr("idle")), count("closed", tr("closed")))),
            prompts::counts(),
            // While signals are muted the bar says so; a click turns them back on.
            SkiaShape::new()
                .column(1)
                .corner_radius(6)
                .padding((8, 2, 8, 2))
                .background_color(hex(pal().border))
                .vertical_options(LayoutOptions::Center)
                .accessibility_role(Aria::BUTTON)
                .accessibility_label(tr("Signals are muted. Click to turn them back on."))
                .observe(|me, app: &App| me.set_is_visible(app.muted))
                .on_hovered(|me, _app: &mut App, _cx, on| {
                    me.set_background_color(hex(if on { mix(pal().border, pal().hover_toward, pal().hover_control) } else { pal().border }))
                })
                .on_tapped(|_me, app: &mut App, _cx| set_muted(app, false))
                .children((label(tr("🔇 Muted"), 12).text_color(hex(pal().text)),)),
        )),
    ))
}

/// A header icon: a 28 pt square, the icon in the quiet text color, a veil under the mouse. The
/// name shows as its tooltip and is what screen readers read; the hint says what it opens.
fn icon_button(svg: &'static str, name: &str, hint: &str, tap: fn(&mut App, &mut Cx)) -> Build<SkiaShape> {
    let mut icon = Handle::<SkiaSvg>::default();
    let picture = SkiaSvg::from_string(svg).width_request(16).height_request(16).tint_color(hex(pal().text_soft)).horizontal_options(LayoutOptions::Center).vertical_options(LayoutOptions::Center).assign(&mut icon);
    SkiaShape::new()
        .corner_radius(6)
        .width_request(28)
        .height_request(28)
        .vertical_options(LayoutOptions::Center)
        .accessibility_role(Aria::BUTTON)
        .accessibility_label(name)
        .accessibility_hint(hint)
        // Only the icons have a tooltip: they show no text of their own.
        .tooltip(name)
        // Under the mouse the square lights up and the icon takes the bright text color.
        .on_hovered(move |me, _app: &mut App, cx, on| {
            me.set_background_color(if on { hex(mix(pal().bg, pal().hover_toward, pal().hover_control)) } else { Color::TRANSPARENT });
            if let Some(mut icon) = cx.get_mut(icon) {
                icon.set_tint_color(hex(if on { pal().text } else { pal().text_soft }));
            }
        })
        .on_tapped(move |_me, app: &mut App, cx| tap(app, cx))
        .children((picture,))
}

/// A header button for something that stays open: lit as long as it is there.
fn toggle_button(svg: &'static str, name: &'static str, hint: &str, on: fn(&App) -> bool, tap: fn(&mut App, &mut Cx)) -> Build<SkiaShape> {
    let over = move |app: &App| app.hovered.as_deref() == Some(name);
    SkiaShape::new()
        .corner_radius(6)
        .width_request(28)
        .height_request(28)
        .vertical_options(LayoutOptions::Center)
        .accessibility_role(Aria::BUTTON)
        .accessibility_label(name)
        .accessibility_hint(hint)
        .tooltip(name)
        .observe(move |me, app: &App| {
            let lit = mix(pal().bg, pal().accent, 0.38);
            me.set_accessibility_is_pressed(Some(on(app)));
            me.set_background_color(match (on(app), over(app)) {
                (true, true) => hex(mix(lit, pal().hover_toward, pal().hover_control)),
                (true, false) => hex(lit),
                (false, true) => hex(mix(pal().bg, pal().hover_toward, pal().hover_control)),
                _ => Color::TRANSPARENT,
            });
        })
        .on_hovered(move |_me, app: &mut App, _cx, on| app.hovered = on.then(|| name.to_string()))
        .on_tapped(move |_me, app: &mut App, cx| tap(app, cx))
        .children((SkiaSvg::from_string(svg).width_request(16).height_request(16).center().observe(move |me, app: &App| me.set_tint_color(hex(if on(app) || over(app) { pal().text } else { pal().text_soft }))),))
}

fn open_settings(app: &mut App, cx: &mut Cx) {
    app.start_at_login = platform::starts_at_login();
    app.settings_note.clear();
    app.bad_folder = false;
    open_screen(app, cx, "settings");
}

fn open_help(app: &mut App, cx: &mut Cx) {
    close_popup(app, cx);
    map::show(app, cx, map::Side::Help);
}

/// Slides a screen in over the list; from another screen, back to the list first.
fn open_screen(app: &mut App, cx: &mut Cx, route: &str) {
    close_popup(app, cx);
    if app.route == route {
        return;
    }
    if !app.route.is_empty() {
        cx.pop_to_root(app.shell);
    }
    cx.go_to(app.shell, route, true);
}

/// A screen of the shell (Settings): Back and a title, then its content scrolling.
fn screen(title: &str, body: Build<SkiaLayout>, scroll: Option<&mut Handle<SkiaScroll>>) -> Build<SkiaShape> {
    let mut unused = Handle::default();
    let scroll = scroll.unwrap_or(&mut unused);
    SkiaShape::new()
        .fill()
        .background_color(hex(pal().bg))
        .padding((12, 10, 12, 12))
        .accessibility_role(Aria::DIALOG)
        .accessibility_label(title)
        .children(SkiaGrid::new().fill().column_definitions("*").row_definitions("Auto, *").row_spacing(12).children((
            SkiaGrid::new().fill_x().column_definitions("Auto, *").column_spacing(10).row(0).children((
                back_button(),
                label(title, 16).column(1).text_color(hex(pal().text)).vertical_options(LayoutOptions::Center).accessibility_role(Aria::HEADING),
            )),
            page(body).row(1).assign(scroll),
        )))
}

/// A page's content, scrolling.
fn page(body: Build<SkiaLayout>) -> Build<SkiaScroll> {
    SkiaScroll::new()
        .fill()
        .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
        .scroll_bar_thumb_color(hex(pal().scroll_thumb))
        .scroll_bar_track_color(Color::new(pal().scroll_track))
        .content(body.padding((0, 0, 12, 16)))
}

/// A language by its own name, so anyone finds theirs whatever the app shows now; "System" says
/// which one it follows.
fn language_name(code: &str) -> String {
    if code.is_empty() {
        format!("{} ({})", tr("System"), i18n::native_name(i18n::system()))
    } else {
        i18n::native_name(code).to_string()
    }
}

/// A choice of a dropdown: its text, whether it is the current one, and what picking it does.
struct Choice {
    text: String,
    chosen: Rc<dyn Fn(&App) -> bool>,
    pick: Rc<dyn Fn(&mut App, &mut Cx)>,
}

impl Choice {
    fn new(text: impl Into<String>, chosen: impl Fn(&App) -> bool + 'static, pick: impl Fn(&mut App, &mut Cx) + 'static) -> Choice {
        Choice { text: text.into(), chosen: Rc::new(chosen), pick: Rc::new(pick) }
    }
}

/// A dropdown: what it is for (when `titled`), the current choice and a chevron; the list opens
/// under it. `scroll`: the page it scrolls with.
fn dropdown(name: &'static str, titled: bool, current: impl Fn(&App) -> String + Clone + 'static, scroll: fn(&App) -> Handle<SkiaScroll>, choices: fn(&App) -> Vec<Choice>) -> Build<SkiaShape> {
    let shown = current.clone();
    let title = label(name, 13).text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center).is_visible(titled);
    SkiaShape::new()
        .corner_radius(6)
        .stroke_width(1.55)
        .stroke_color(hex(pal().border))
        .padding((10, 5, 8, 5))
        .vertical_options(LayoutOptions::Center)
        .accessibility_role(Aria::BUTTON)
        .observe(move |me, app: &App| me.set_accessibility_label(format!("{name}: {}", current(app))))
        .on_hovered(|me, _app: &mut App, _cx, over| {
            me.set_background_color(if over { hex(mix(pal().bg, pal().hover_toward, pal().hover_control)) } else { Color::TRANSPARENT });
        })
        .on_tapped(move |me, app: &mut App, cx| {
            close_popup(app, cx);
            // Under the button, right edges together: the list stays inside the window. The
            // button's rect is in layout pixels, before the page's scroll (0 at the start,
            // negative scrolled down).
            let s = me.base().scale.max(0.1);
            let r = me.base().rect;
            let scrolled = cx.find::<SkiaScroll>(scroll(app)).map_or(0.0, |sc| sc.viewport_offset_y());
            let anchor = drawnui::skia::Rect::new(r.right / s - DROPDOWN_WIDTH, r.top / s + scrolled, r.right / s, r.bottom / s + scrolled);
            let options = PopupWindowOptions { cpu: true, ..Default::default() };
            app.popup = Some(cx.open_popup_window(choice_menu(name, choices(app)), anchor, options));
        })
        .children(SkiaRow::new().spacing(6).vertical_options(LayoutOptions::Center).children((
            title,
            label("", 13).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| me.set_text(shown(app))),
            SkiaSvg::from_string(icons::CHEVRON_DOWN).width_request(14).height_request(14).tint_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center),
        )))
}

/// The list of a dropdown; the current choice carries a check.
fn choice_menu(name: &str, choices: Vec<Choice>) -> Build<SkiaShape> {
    let items: Vec<_> = choices
        .into_iter()
        .map(|Choice { text, chosen, pick }| {
            let checked = chosen.clone();
            SkiaShape::new()
                .corner_radius(6)
                .fill_x()
                .padding((10, 8, 12, 8))
                .accessibility_role(Aria::MENU_ITEM_RADIO)
                .accessibility_label(text.clone())
                .observe(move |me, app: &App| me.set_accessibility_is_pressed(Some(chosen(app))))
                .on_hovered(hover_item)
                .on_tapped(move |_me, app: &mut App, cx| {
                    close_popup(app, cx);
                    pick(app, cx);
                })
                .children(SkiaRow::new().spacing(8).children((
                    // The check's place stays when it is not there, so the names line up.
                    label("", 14).width_request(14).observe(move |me, app: &App| me.set_text(if checked(app) { "✓" } else { "" })),
                    label(&text, 14),
                )))
        })
        .collect();
    SkiaShape::new()
        .corner_radius(8)
        .background_color(hex(pal().panel))
        .stroke_color(hex(pal().border))
        .stroke_width(1.55)
        .width_request(DROPDOWN_WIDTH)
        .padding((4, 4, 4, 4))
        .children(SkiaStack::new().accessibility_role(Aria::MENU).accessibility_label(name).children(items))
}

/// System first, then every language.
fn languages(_app: &App) -> Vec<Choice> {
    std::iter::once("")
        .chain(i18n::LANGUAGES.iter().map(|&(code, _)| code))
        .map(|code| {
            Choice::new(language_name(code), move |app| app.language == code, move |app, cx| {
                if app.language != code {
                    app.language = code.to_string();
                    save_settings(app);
                    i18n::set(code);
                    rebuild(app, cx);
                }
            })
        })
        .collect()
}

/// A section title inside a screen.
fn heading(text: &str) -> Build<SkiaLabel> {
    label(text, 13).text_color(hex(pal().text_soft)).margin((0, 8, 0, 0)).accessibility_role(Aria::HEADING)
}

/// One choice of a group (a theme): the chosen one filled with the accent, the others outlined.
fn chip(text: &str, chosen: impl Fn(&App) -> bool + Clone + 'static, pick: impl Fn(&mut App, &mut Cx) + 'static) -> Build<SkiaShape> {
    let (look, chosen_text) = (chosen.clone(), chosen.clone());
    SkiaShape::new()
        .corner_radius(8)
        .padding((12, 6, 12, 6))
        .stroke_width(1.55)
        .accessibility_role(Aria::RADIO)
        .accessibility_label(text)
        .observe(move |me, app: &App| {
            let on = look(app);
            me.set_background_color(if on { hex(pal().accent) } else { Color::TRANSPARENT });
            me.set_stroke_color(if on { hex(pal().accent) } else { hex(pal().border) });
            me.set_accessibility_is_pressed(Some(on));
        })
        .on_hovered(move |me, app: &mut App, _cx, over| {
            if !chosen(app) {
                me.set_background_color(if over { hex(mix(pal().bg, pal().hover_toward, pal().hover_control)) } else { Color::TRANSPARENT });
            }
        })
        .on_tapped(move |_me, app: &mut App, cx| pick(app, cx))
        .children((label(text, 13).observe(move |me, app: &App| {
            me.set_text_color(if chosen_text(app) { Color::WHITE } else { hex(pal().text_body) });
        }),))
}

/// A permission mode for sessions agents start.
fn start_mode(mode: &'static str, text: &str) -> Build<SkiaShape> {
    chip(text, move |app: &App| app.start_mode == mode, move |app: &mut App, _cx| {
        app.start_mode = mode.to_string();
        save_settings(app);
    })
}

/// A setting that is on or off: its name and what it does, the switch at the right.
fn setting_switch(name: &str, about: &str, get: fn(&App) -> bool, set: fn(&mut App, &mut Cx, bool)) -> Build<SkiaLayout> {
    SkiaGrid::new().fill_x().column_definitions("*, Auto").column_spacing(12).children((
        SkiaStack::new().spacing(2).vertical_options(LayoutOptions::Center).children((
            label(name, 14).text_color(hex(pal().text)),
            label(about, 12).text_color(hex(pal().text_soft)),
        )),
        switch(name).column(1).observe(move |me, app: &App| me.set_is_toggled(get(app))).on_toggled(move |_me, app: &mut App, cx, on| {
            if get(app) != on {
                set(app, cx, on);
            }
        }),
    ))
}

/// Mute on or off, at once in the window's copy too: a switch observing it would flip back if the
/// copy still said the old value until the next sync.
fn set_muted(app: &mut App, on: bool) {
    app.muted = on;
    let mut st = app.shared.lock().unwrap();
    st.muted = on;
    st.version += 1;
}

/// The settings saved for the worker, the update check and the next start.
fn save_settings(app: &App) {
    let mut st = app.shared.lock().unwrap();
    st.theme = app.theme.clone();
    st.language = app.language.clone();
    st.detect_questions = app.detect_questions;
    st.check_updates = app.check_updates;
    st.allow_start = app.allow_start;
    st.start_mode = app.start_mode.clone();
    st.show_usage = app.show_usage;
    st.wake_codex = app.wake_codex;
    st.wake_claude = app.wake_claude;
    st.map_skin = app.map.skin().name().into();
    st.attachments = app.gallery.filter.into();
    st.attachments_by_date = app.gallery.by_date;
    st.connect_seen = app.connect_seen;
    st.settings_changed();
}

/// Settings: Appearance (theme), Sessions (questions, reopen folder), App (start at login, updates),
/// About.
fn settings_page(app: &mut App) -> Build<SkiaShape> {
    let theme = |name: &'static str, text: &'static str| {
        chip(text, move |app: &App| app.theme == name, move |app: &mut App, cx| {
            app.theme = name.to_string();
            save_settings(app);
            theme::set(name);
            let _ = app.tx.send(title_bar(name));
            rebuild(app, cx);
        })
    };
    let login = if cfg!(windows) { tr("Start with Windows") } else { tr("Open at login") };
    screen(
        tr("Settings"),
        SkiaStack::new().spacing(20).children((
            SkiaStack::new().spacing(10).children((
            heading(tr("Appearance")),
            label(tr("Theme"), 14).text_color(hex(pal().text)),
            SkiaWrap::new().spacing(8).accessibility_role(Aria::RADIO_GROUP).accessibility_label(tr("Theme")).children((
                theme("system", tr("System")),
                theme("dark", tr("Dark")),
                theme("light", tr("Light")),
            )),
            SkiaGrid::new().fill_x().column_definitions("*, Auto").margin((0, 6, 0, 0)).children((
                label(tr("Language"), 14).text_color(hex(pal().text)).vertical_options(LayoutOptions::Center),
                dropdown(tr("Language"), false, |app| language_name(&app.language), |app| app.settings_scroll, languages).column(1),
            )),
            )),
            SkiaStack::new().spacing(10).children((
            heading(tr("Signals")),
            setting_switch(
                tr("Mute all signals"),
                tr("Silences every sound, voice, notification and flash, for example during a call. Status changes still show under Recent."),
                |app| app.muted,
                |app, _cx, on| set_muted(app, on),
            ),
            )),
            SkiaStack::new().spacing(10).children((
            heading(tr("Sessions")),
            setting_switch(
                tr("Detect questions"),
                tr("A session whose last answer asks you something turns blue, with the question on its row."),
                |app| app.detect_questions,
                |app, _cx, on| {
                    app.detect_questions = on;
                    save_settings(app);
                },
            ),
            setting_switch(
                tr("Memory and CPU in the title"),
                tr("The window title shows how much of the computer's memory and processor is in use, every 3 seconds."),
                |app| app.show_usage,
                |app, _cx, on| {
                    app.show_usage = on;
                    save_settings(app);
                },
            ),
            label(tr("Reopen home-folder sessions in"), 14).text_color(hex(pal().text)),
            SkiaEditor::new()
                .fill_x()
                .font_size(13)
                .background_color(hex(pal().row))
                .text_color(hex(pal().text))
                .placeholder_color(hex(pal().muted))
                .cursor_color(hex(pal().accent))
                .stroke_color(hex(pal().border))
                .stroke_width(1.55)
                .corner_radius(8)
                .placeholder_text(tr("Their own folder"))
                .accessibility_label(tr("Reopen home-folder sessions in"))
                .observe(|me, app: &App| {
                    if !me.is_focused() {
                        me.set_text(app.reopen_home_in.clone());
                    }
                })
                .on_text_changed(|_me, app: &mut App, _cx, text| {
                    let folder = text.trim().to_string();
                    app.bad_folder = !(folder.is_empty() || std::path::Path::new(&folder).is_dir());
                    if !app.bad_folder {
                        app.reopen_home_in = folder.clone();
                        let _ = app.tx.send(Cmd::ReopenFolder(folder));
                    }
                }),
            label(tr("No such folder."), 12)
                .text_color(hex(pal().finished))
                .accessibility_role(Aria::TEXT)
                .accessibility_live(Aria::LIVE_POLITE)
                .observe(|me, app: &App| me.set_is_visible(app.bad_folder)),
            label(tr("Claude Code asks to trust the home folder every time; a folder you trusted once does not. Empty: each session reopens in its own folder."), 12).text_color(hex(pal().text_soft)),
            )),
            SkiaStack::new().spacing(10).children((
            heading(tr("Agents")),
            connect_block(),
            setting_switch(
                tr("Wake idle Claude sessions"),
                tr("When a message waits for an idle Claude Code session, it starts a turn and reads it. Claude Code shows its own notice under each such message. Off: the message waits for the session's next turn."),
                |app| app.wake_claude,
                |app, _cx, on| {
                    app.wake_claude = on;
                    save_settings(app);
                },
            ),
            setting_switch(
                tr("Wake idle Codex sessions"),
                tr("When a message waits for an idle Codex session, Agent Signals queues an inbox check in Codex and the session reads it."),
                |app| app.wake_codex,
                |app, _cx, on| {
                    app.wake_codex = on;
                    save_settings(app);
                },
            ),
            setting_switch(
                tr("Hand sessions their messages"),
                tr("Adds hooks to Claude Code: a session gets the messages other agents left it when its turn ends, on your next prompt and when it starts, even if it does not watch its inbox."),
                |app| app.deliver_hooks,
                |app, _cx, on| match hooks::set(on) {
                    Ok(()) => {
                        app.deliver_hooks = on;
                        app.settings_note.clear();
                    }
                    Err(e) => app.settings_note = e,
                },
            ),
            setting_switch(
                tr("Hand Codex sessions their messages"),
                tr("Adds hooks to Codex: a session gets its messages when its turn ends, on your next prompt and when it starts. Codex asks you to review them once (/hooks)."),
                |app| app.deliver_codex_hooks,
                |app, _cx, on| match hooks::set_codex(on) {
                    Ok(()) => {
                        app.deliver_codex_hooks = on;
                        app.settings_note.clear();
                    }
                    Err(e) => app.settings_note = e,
                },
            ),
            setting_switch(
                tr("Answer permissions here"),
                tr("Adds a hook to Claude Code: when a session in a terminal asks for a permission, its row in the list shows what it wants with Allow and Deny. The terminal asks too, the first answer counts, and only your click answers."),
                |app| app.permission_hook,
                |app, _cx, on| convo::permission_hook(app, on),
            ),
            setting_switch(
                tr("Let agents start sessions"),
                tr("Agents connected to Agent Signals can open a new Claude Code or Codex session with a task of theirs."),
                |app| app.allow_start,
                |app, _cx, on| {
                    app.allow_start = on;
                    save_settings(app);
                },
            ),
            label(tr("Permissions of sessions agents start"), 14).text_color(hex(pal().text)).observe(|me, app: &App| me.set_is_visible(app.allow_start)),
            SkiaWrap::new().spacing(8).accessibility_role(Aria::RADIO_GROUP).accessibility_label(tr("Permissions of sessions agents start")).observe(|me, app: &App| me.set_is_visible(app.allow_start)).children((
                start_mode("default", tr("Manual")),
                start_mode("acceptEdits", tr("Accept edits")),
                start_mode("auto", tr("Auto")),
                start_mode("bypassPermissions", tr("Bypass permissions")),
            )),
            )),
            SkiaStack::new().spacing(10).children((
            heading(tr("App")),
            setting_switch(tr("Keep window on top"), tr("Agent Signals stays above other windows."), |app| app.topmost, |app, _cx, on| {
                app.topmost = on;
                let _ = app.tx.send(Cmd::Topmost(on));
            }),
            setting_switch(login, tr("Agent Signals starts when you sign in, from where it is now."), |app| app.start_at_login, |app, _cx, on| {
                match platform::set_start_at_login(on) {
                    Ok(()) => {
                        app.start_at_login = on;
                        app.settings_note.clear();
                    }
                    Err(why) => app.settings_note = why,
                }
            }),
            setting_switch(
                tr("Check for updates"),
                tr("Asks GitHub for a newer version at start and once a day."),
                |app| app.check_updates,
                |app, _cx, on| {
                    app.check_updates = on;
                    save_settings(app);
                },
            ),
            check_now_row(),
            update_banner(),
            label("", 12).text_color(hex(pal().finished)).accessibility_role(Aria::TEXT).accessibility_live(Aria::LIVE_POLITE).observe(|me, app: &App| {
                me.set_is_visible(!app.settings_note.is_empty());
                me.set_text(app.settings_note.clone());
            }),
            )),
            SkiaStack::new().spacing(10).children((
            heading(tr("About")),
            label(concat!("Agent Signals ", env!("CARGO_PKG_VERSION")), 14).text_color(hex(pal().text)).accessibility_role(Aria::TEXT),
            tool_button(|_| ("↗", "github.com/taublast/AgentSignals")).on_tapped(|_me, _app: &mut App, _cx| platform::open_url("https://github.com/taublast/AgentSignals")),
            )),
        )),
        Some(&mut app.settings_scroll),
    )
}

/// A small link button, outlined; lighter under the mouse.
fn pill(text: &str) -> Build<SkiaShape> {
    let fill = pal().bg;
    SkiaShape::new()
        .corner_radius(6)
        .padding((12, 4, 12, 4))
        .background_color(hex(fill))
        .stroke_color(hex(pal().border))
        .stroke_width(1.55)
        .accessibility_role(Aria::BUTTON)
        .accessibility_label(text)
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .on_hovered(move |me, _app: &mut App, _cx, on| me.set_background_color(hex(if on { mix(fill, pal().hover_toward, pal().hover_control) } else { fill })))
        .children((label(text, 13).text_color(hex(pal().text)),))
}

/// A line of Help's color list: the status dot as on a row, then what it means.
fn dot_line(color: u32, text: &str) -> Build<SkiaLayout> {
    SkiaGrid::new().fill_x().column_definitions("Auto, *").column_spacing(10).children((
        SkiaShape::new().corner_radius(5).width_request(10).height_request(10).vertical_options(LayoutOptions::Center).background_color(hex(color)),
        label(text, 13).column(1).text_color(hex(pal().text_body)).accessibility_role(Aria::TEXT),
    ))
}

/// Help, at the right of the list: what the colors mean, what clicks and keys do, and where agents
/// talk to the app.
fn help_page() -> Build<SkiaScroll> {
    let text = |t: &str| label(t, 13).text_color(hex(pal().text_body)).accessibility_role(Aria::TEXT);
    page(
        SkiaStack::new().spacing(16).children((
            SkiaStack::new().spacing(6).children((
            heading(tr("The rows")),
            dot_line(pal().waiting, tr("Claude Code waits for you: a permission dialog or an input prompt.")),
            dot_line(pal().busy, tr("The session is working.")),
            dot_line(pal().background, tr("Its turn ended, but background tasks it started still run: it is still working.")),
            dot_line(pal().question, tr("The last answer asked you something; the question is on the row.")),
            dot_line(pal().finished, tr("It just finished and you have not looked yet.")),
            dot_line(pal().idle, tr("Idle, or closed.")),
            )),
            SkiaStack::new().spacing(6).children((
            heading(tr("Clicks")),
            text(tr("Click a row to bring its terminal tab, or its VS Code window, to the front. Click a closed row to reopen it.")),
            text(tr("The session you clicked last stays chosen, with a bar at its left edge in the list: the map and the attachments open with it. Double-click a row to open the map for it.")),
            text(tr("Right-click a row (or the Menu key) for its menu: copy its name, its Answers, signals for when it finishes, a tint, closing it.")),
            text(tr("Groups are the tabs over the list. Every session starts in General: + makes a group, and a session dragged onto a tab goes there (or use Move to group in its menu). Drag a tab, or press Shift and an arrow key, to reorder the groups. Double-click a tab to rename it, right-click it for its color.")),
            )),
            SkiaStack::new().spacing(6).children((
            heading(tr("My prompts")),
            text(tr("The button with a person shows your last message to each session, the newest first, with the answer to it, however much was said after that. Click one to open the chat at your message.")),
            )),
            SkiaStack::new().spacing(6).children((
            heading(tr("Answers")),
            text(tr("Every question you asked in a session with Claude's answer, newest first. Search them, open one to read or copy it, pin the ones that matter so they stay on top. Right-click an answer to open, pin or copy it.")),
            )),
            SkiaStack::new().spacing(6).children((
            heading(tr("Attachments")),
            text(tr("Pictures and artifacts of a session, newest first: what the agent looked at, what you pasted, what it sent or made, and the artifacts it published. The paperclip in a row opens them; click one to see it large, the arrow keys go to the next.")),
            text(tr("On the Agent map the paperclip at an agent does the same, and the agent in the middle has its first ones under the map. Escape or ← brings you back to the map.")),
            text(tr("Right-click a picture or a file to open it in its app, to show it in its folder or to copy it.")),
            )),
            SkiaStack::new().spacing(6).children((
            heading(tr("Agent map")),
            text(tr("Shows live who sends messages to whom. Click an agent to put it in the middle with everybody it talks to; click beside the agents to see everybody again. Right-click one for its menu, with its attachments. A click on a row of the list does the same and brings its terminal to the front. The frame has the color of what the session does.")),
            text(tr("Write to the agent in the middle in the field under the map: Enter sends, Shift+Enter starts a new line. An idle agent wakes up and reads it, a working one gets it when its turn ends. Its last answer stands under the field. Send a message in a row's menu brings you there.")),
            text(tr("When an agent asks for your permission, answer in its own chat: a message from the map can reach it as another agent's, which gives no permission.")),
            )),
            SkiaStack::new().spacing(6).children((
            heading(tr("Keys")),
            text(if cfg!(target_os = "macos") {
                tr("Tab and the arrow keys move through the list, Return clicks, Escape goes back. Cmd+, opens Settings, fn+F1 this help.")
            } else {
                tr("Tab and the arrow keys move through the list, Enter clicks, Escape goes back. Ctrl+, opens Settings, F1 this help.")
            }),
            )),
            SkiaStack::new().spacing(6).children((
            heading(tr("For agents")),
            text(tr("Claude agents set up signals through the app's local API at http://127.0.0.1:47801; open it in a browser for the list of calls.")),
            )),
            SkiaStack::new().spacing(6).children((
            heading(tr("About")),
            text(&trf("Agent Signals {version}, free and open source (MIT).", &[("version", env!("CARGO_PKG_VERSION"))])),
            SkiaRow::new().spacing(4).children((
                text(tr("Built with")).vertical_options(LayoutOptions::Center),
                tool_button(|_| ("↗", "DrawnUI for Rust")).on_tapped(|_me, _app: &mut App, _cx| platform::open_url("https://github.com/DrawnUi/DrawnUi.Rust")),
            )),
            SkiaRow::new().spacing(8).margin((0, 4, 0, 0)).children((
                pill(tr("GitHub")).on_tapped(|_me, _app: &mut App, _cx| platform::open_url("https://github.com/taublast/AgentSignals")),
                pill(tr("Report an issue")).on_tapped(|_me, _app: &mut App, _cx| platform::open_url("https://github.com/taublast/AgentSignals/issues/new")),
            )),
            )),
        )),
    )
}

/// A header switch, named for screen readers; under the mouse its track is a little lighter.
fn switch(name: &str) -> Build<SkiaSwitch> {
    let (on, off) = (pal().accent, pal().border);
    SkiaSwitch::new()
        .color_frame_on(hex(on))
        .width_request(SWITCH_WIDTH)
        .height_request(SWITCH_HEIGHT)
        .color_frame_off(hex(off))
        .color_thumb_off(hex(pal().thumb_off))
        .accessibility_label(name)
        .vertical_options(LayoutOptions::Center)
        .on_hovered(move |me, _app: &mut App, _cx, hovered| {
            let lift = |c: u32| hex(if hovered { mix(c, pal().hover_toward, pal().hover_control) } else { c });
            me.set_color_frame_on(Some(lift(on)));
            me.set_color_frame_off(Some(lift(off)));
        })
}


/// A button in the app's colors; under the mouse it is a little lighter, as the switches are.
/// Screen readers and the keyboard take it as a button (`ui`) and read its caption.
fn button(text: &str, color: u32) -> Build<SkiaButton> {
    SkiaButton::new(text).font_size(13).background_color(hex(color)).on_hovered(move |me, _app: &mut App, _cx, hovered| {
        me.set_background_color(hex(if hovered { mix(color, pal().hover_toward, pal().hover_control) } else { color }));
    })
}

/// After a reboot: the sessions open last time, with a button that reopens them all.
fn reopen_banner() -> Build<SkiaShape> {
    SkiaShape::new()
        .corner_radius(10)
        .background_color(hex(pal().banner))
        .stroke_color(hex(pal().accent))
        .stroke_width(1.55)
        .padding((12, 10, 12, 12))
        .fill_x()
        .observe(|me, app: &App| me.set_is_visible(!app.reopen.is_empty()))
        .accessibility_role(Aria::REGION)
        .accessibility_label(tr("Sessions from last time"))
        .children(SkiaStack::new().spacing(8).children((
            label("", 14).text_color(hex(pal().text)).accessibility_role(Aria::TEXT).accessibility_live(Aria::LIVE_POLITE).observe(|me, app: &App| {
                let n = app.reopen.len();
                me.set_text(trf("Sessions from last time that are closed: {count}", &[("count", &n.to_string())]));
            }),
            label("", 12).text_color(hex(pal().text_soft)).max_lines(4).accessibility_role(Aria::TEXT).observe(|me, app: &App| me.set_text(app.reopen.join(", "))),
            SkiaRow::new().spacing(8).children((
                button("", pal().accent)
                    .accessibility_label(tr("Reopen sessions from last time"))
                    .observe(|me, app: &App| {
                        let n = app.reopen.len();
                        me.set_text(trf("Reopen sessions from last time ({count})", &[("count", &n.to_string())]));
                    })
                    .on_tapped(|_me, app: &mut App, _cx| {
                        let _ = app.tx.send(Cmd::Reopen);
                    }),
                button(tr("Not now"), pal().border).on_tapped(|_me, app: &mut App, _cx| {
                    let _ = app.tx.send(Cmd::Dismiss);
                }),
            )),
        )))
}

/// A newer release on GitHub: its download for this system, or Later (no banner for that version again).
fn update_banner() -> Build<SkiaShape> {
    SkiaShape::new()
        .corner_radius(10)
        .background_color(hex(pal().banner))
        .stroke_color(hex(pal().accent))
        .stroke_width(1.55)
        .padding((12, 10, 12, 12))
        .fill_x()
        .observe(|me, app: &App| me.set_is_visible(offered(app).is_some()))
        .accessibility_role(Aria::REGION)
        .accessibility_label(tr("Update"))
        .children(SkiaStack::new().spacing(8).children((
            label("", 14).text_color(hex(pal().text)).accessibility_role(Aria::TEXT).accessibility_live(Aria::LIVE_POLITE).observe(|me, app: &App| {
                if let Some(u) = offered(app) {
                    me.set_text(match &app.install {
                        update::Install::Idle => trf("Agent Signals {version} is available", &[("version", &u.version)]),
                        update::Install::Downloading => trf("Downloading Agent Signals {version}…", &[("version", &u.version)]),
                        update::Install::Failed(why) => trf("Agent Signals {version} could not be installed: {why}", &[("version", &u.version), ("why", why)]),
                    });
                }
            }),
            // While it downloads: no buttons. After a failure the browser takes over.
            SkiaRow::new().spacing(8).observe(|me, app: &App| me.set_is_visible(app.install != update::Install::Downloading)).children((
                button(tr("Update and restart"), pal().accent)
                    .observe(|me, app: &App| me.set_is_visible(app.install == update::Install::Idle))
                    .on_tapped(|_me, app: &mut App, _cx| {
                        if let Some(u) = offered(app).cloned() {
                            // The window's copy too, at once: the buttons go now, not at the next sync.
                            app.install = update::Install::Downloading;
                            update::install(app.shared.clone(), u);
                        }
                    }),
                button(tr("Download"), pal().accent)
                    .observe(|me, app: &App| me.set_is_visible(matches!(app.install, update::Install::Failed(_))))
                    .on_tapped(|_me, app: &mut App, _cx| {
                        if let Some(u) = offered(app) {
                            platform::open_url(&u.url);
                        }
                    }),
                button(tr("Later"), pal().border).on_tapped(move |_me, app: &mut App, _cx| {
                    if let Some(version) = offered(app).map(|u| u.version.clone()) {
                        // The window's copy too, at once: the banner goes now, not at the next sync.
                        app.skipped_update = version.clone();
                        app.shared.lock().unwrap().skip_update(&version);
                    }
                }),
            )),
        )))
}

/// "Check now" and what came of it; a newer release shows in the banner under it.
fn check_now_row() -> Build<SkiaLayout> {
    SkiaRow::new().fill_x().spacing(10).children((
        button(tr("Check now"), pal().border).vertical_options(LayoutOptions::Center).on_tapped(|_me, app: &mut App, _cx| {
            if app.update_check != update::Check::Asking && app.install != update::Install::Downloading {
                app.update_check = update::Check::Asking;
                app.install = update::Install::Idle;
                update::check_now(app.shared.clone());
            }
        }),
        label("", 12).fill_x().text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center).accessibility_role(Aria::TEXT).accessibility_live(Aria::LIVE_POLITE).observe(|me, app: &App| {
            me.set_text(match app.update_check {
                update::Check::Asking => tr("Asking GitHub…").to_string(),
                update::Check::NoAnswer => tr("GitHub did not answer. Try again later.").to_string(),
                update::Check::Done if app.update.is_none() => trf("Version {version} is the newest", &[("version", env!("CARGO_PKG_VERSION"))]),
                _ => String::new(),
            });
        }),
    ))
}

/// Registers Agent Signals with the Claude Code and Codex found here, on a thread of its own; the
/// result shows under the button. Codex registered: its idle threads are woken for their messages.
fn connect_agents(app: &mut App) {
    if app.connecting {
        return;
    }
    app.connect_banner = !app.connect_seen;
    app.connecting = true;
    app.connect_seen = true;
    save_settings(app);
    let shared = app.shared.clone();
    {
        let mut st = shared.lock().unwrap();
        st.connecting = true;
        st.version += 1;
    }
    std::thread::spawn(move || {
        let (codex, note) = setup::connect();
        let mut st = shared.lock().unwrap();
        st.connecting = false;
        st.connect_note = note;
        if codex {
            st.wake_codex = true;
        }
        st.settings_changed();
    });
}

/// "Connect agents" button with what it does, and the last run's result.
fn connect_block() -> Build<SkiaLayout> {
    SkiaStack::new().spacing(6).children((
        label(tr("Adds Agent Signals as a tool to Claude Code and Codex on this computer, so their sessions can message each other and you can see them. Idle Codex sessions are woken when a message waits for them."), 12).text_color(hex(pal().text_soft)),
        SkiaRow::new().spacing(8).children((
            button(tr("Connect agents"), pal().accent).observe(|me, app: &App| me.set_is_visible(!app.connecting)).on_tapped(|_me, app: &mut App, _cx| connect_agents(app)),
            label(tr("Connecting…"), 13).text_color(hex(pal().text)).vertical_options(LayoutOptions::Center).observe(|me, app: &App| me.set_is_visible(app.connecting)),
        )),
        label("", 12).text_color(hex(pal().text)).accessibility_role(Aria::TEXT).accessibility_live(Aria::LIVE_POLITE).observe(|me, app: &App| {
            me.set_is_visible(!app.connect_note.is_empty());
            me.set_text(app.connect_note.clone());
        }),
    ))
}

/// Shown until the user connects or picks Later: one click sets up the agents.
fn connect_banner() -> Build<SkiaShape> {
    SkiaShape::new()
        .corner_radius(10)
        .background_color(hex(pal().banner))
        .stroke_color(hex(pal().accent))
        .stroke_width(1.55)
        .padding((12, 10, 12, 12))
        .fill_x()
        .observe(|me, app: &App| me.set_is_visible(!app.connect_seen || app.connect_banner))
        .accessibility_role(Aria::REGION)
        .accessibility_label(tr("Connect agents"))
        .children(SkiaStack::new().spacing(8).children((
            label(tr("Connect your agents"), 14).text_color(hex(pal().text)),
            connect_block(),
            button(tr("Later"), pal().border)
                .observe(|me, app: &App| {
                    me.set_is_visible(!app.connecting);
                    me.set_text(if app.connect_note.is_empty() { tr("Later") } else { tr("Close") });
                })
                .on_tapped(|_me, app: &mut App, _cx| {
                    app.connect_banner = false;
                    app.connect_seen = true;
                    save_settings(app);
                }),
        )))
}

/// Opens the Answers screen for the menu's session and reads its conversation on a thread of
/// its own (a long one is hundreds of MB); the list fills when it is read.
/// The session's pictures, in place of what stands at the right of the list.
fn open_pictures(app: &mut App, cx: &mut Cx) {
    let Some(m) = app.menu.take() else { return };
    let found = match &m.closed {
        Some(id) => app.inactive(id).map(|s| (id.clone(), s.codex)),
        None => app.sessions.iter().find(|s| s.name == m.name).map(|s| (s.transcript_id().to_string(), s.codex)),
    };
    if let Some((id, codex)) = found {
        gallery::show(app, cx, id, m.name, codex);
    }
}

fn open_answers(app: &mut App, cx: &mut Cx) {
    let Some(m) = app.menu.take() else { return };
    let (id, live) = match &m.closed {
        Some(id) => (id.clone(), false),
        None => match app.sessions.iter().find(|s| s.name == m.name) {
            Some(s) => (s.transcript_id().to_string(), true),
            None => return,
        },
    };
    app.answers = Some(AnswersView { id: id.clone(), name: m.name, live, list: None, filter: String::new(), shown: Vec::new(), open: None, menu: None, copied: false });
    open_screen(app, cx, "answers");
    let shared = app.shared.clone();
    shared.lock().unwrap().answers = None;
    std::thread::spawn(move || {
        let list = answers::read(&id);
        let mut st = shared.lock().unwrap();
        st.answers = Some((id, list));
        st.version += 1;
    });
}

/// The entries the search lets through: the pinned ones first, newest asked first, then the rest
/// newest first; the recycled cells show them again.
fn fill_answers(app: &mut App, cx: &mut Cx) {
    let pins = &app.pins;
    if let Some(view) = &mut app.answers {
        view.shown = match &view.list {
            Some(Ok(list)) => {
                let (mut pinned, rest): (Vec<usize>, Vec<usize>) =
                    answers::matching(list, &view.filter).into_iter().map(|(i, _)| i).partition(|&i| pins.iter().any(|p| p.is(&view.id, &list[i])));
                pinned.sort_by_key(|&i| std::cmp::Reverse(list[i].at_ms));
                pinned.extend(rest);
                pinned
            }
            _ => Vec::new(),
        };
    }
    cx.items_reset(app.answers_list);
}

/// Whether an answer of the open panel's session is pinned.
fn pinned(app: &App, entry: &answers::Answer) -> bool {
    app.answers.as_ref().is_some_and(|view| app.pins.iter().any(|p| p.is(&view.id, entry)))
}

/// A list cell's background: pinned ones carry a hint of the accent; lighter under the mouse.
fn cell_color(pinned: bool, hovered: bool) -> Color {
    row_color(pinned.then_some(pal().accent), false, hovered, false)
}

/// The entry a recycled cell shows now.
fn cell_entry<'a>(app: &'a App, row: Option<usize>) -> Option<&'a answers::Answer> {
    let view = app.answers.as_ref()?;
    let Some(Ok(list)) = &view.list else { return None };
    list.get(*view.shown.get(row?)?)
}

/// The parts of a recycled entry cell that its bind fills.
#[derive(Default)]
struct AnswerCell {
    cell: Handle<SkiaShape>,
    question: Handle<SkiaLabel>,
    when: Handle<SkiaLabel>,
    answer: Handle<SkiaLabel>,
}

/// One entry: the question and when it was asked on a quiet line, the answer, which is what is
/// looked for, on two brighter lines; a click opens the answer.
fn answer_cell() -> (Build<SkiaShape>, AnswerCell) {
    let mut handles = AnswerCell::default();
    let cell = SkiaShape::new()
        .corner_radius(8)
        .background_color(hex(pal().row))
        .padding((10, 8, 10, 8))
        .fill_x()
        // One bitmap per cell, blitted while scrolling; the ripple is drawn over it.
        .use_cache(CacheType::Image)
        .accessibility_role(Aria::BUTTON)
        .accessibility_hint(tr("Opens the full answer"))
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .on_hovered(|me, app: &mut App, _cx, on| {
            let pinned = cell_entry(app, me.base().context_index).is_some_and(|e| pinned(app, e));
            me.set_background_color(cell_color(pinned, on));
        })
        // Every button taps: remember which one pressed, so a right click only opens the menu.
        .consume_gestures(|_me, app: &mut App, _cx, gesture| {
            app.button = gesture.button;
            false
        })
        .on_tapped(|me, app: &mut App, _cx| {
            if app.button != MouseButton::Left {
                return;
            }
            let row = me.base().context_index;
            if let Some(view) = &mut app.answers {
                view.open = row.and_then(|row| view.shown.get(row).copied());
                view.copied = false;
            }
        })
        .on_context_menu(|me, app: &mut App, cx, at| {
            let row = me.base().context_index;
            let Some(view) = &mut app.answers else { return false };
            view.menu = row.and_then(|row| view.shown.get(row).copied());
            if view.menu.is_some() {
                show_popup(app, cx, answer_menu_panel(), at.location);
            }
            true
        })
        .assign(&mut handles.cell)
        .children(SkiaStack::new().spacing(3).children((
            SkiaGrid::new().fill_x().column_definitions("*, Auto").column_spacing(8).children((
                label("", 12).text_color(hex(pal().text_soft)).max_lines(1).assign(&mut handles.question),
                label("", 12).text_color(hex(pal().muted)).column(1).assign(&mut handles.when),
            )),
            label("", 13).text_color(hex(pal().answer)).max_lines(3).assign(&mut handles.answer),
        )));
    (cell, handles)
}

fn bind_answer(cell: &AnswerCell, app: &App, row: usize, cx: &mut Cx) {
    let Some(view) = &app.answers else { return };
    let Some(Ok(list)) = &view.list else { return };
    let Some(entry) = view.shown.get(row).and_then(|&i| list.get(i)) else { return };
    let flat = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (question, answer) = (flat(&entry.question), flat(&entry.answer));
    let is_pinned = pinned(app, entry);
    if let Some(mut me) = cx.get_mut(cell.cell) {
        me.set_background_color(cell_color(is_pinned, false));
        // The answer first, as on screen; then the question it answers.
        let when = asked(app, entry);
        let pin = if is_pinned { format!("{} ", tr("Pinned.")) } else { String::new() };
        me.set_accessibility_label(if when.is_empty() { format!("{pin}{answer} {}", trf("Question: {question}", &[("question", &question)])) } else { format!("{pin}{answer} {}", trf("Asked {when}: {question}", &[("when", &when), ("question", &question)])) });
    }
    if let Some(mut me) = cx.get_mut(cell.question) {
        me.set_text(if is_pinned { format!("📌 {question}") } else { question });
    }
    if let Some(mut me) = cx.get_mut(cell.when) {
        me.set_text(asked(app, entry));
    }
    if let Some(mut me) = cx.get_mut(cell.answer) {
        // While searching: the passage with the hit, so it is seen why the entry is listed.
        let hit = Some(view.filter.as_str()).filter(|f| !f.trim().is_empty()).and_then(|f| answers::snippet(&entry.answer, f));
        me.set_text(hit.unwrap_or(answer));
    }
}

/// When a question was asked: "5m ago", empty when the transcript has no time for it.
fn asked(app: &App, entry: &answers::Answer) -> String {
    if entry.at_ms == 0 { String::new() } else { trf("{age} ago", &[("age", &state::age(app.now.saturating_sub(entry.at_ms)))]) }
}

/// The open answer, if any.
fn opened(app: &App) -> Option<&answers::Answer> {
    let view = app.answers.as_ref()?;
    let Some(Ok(list)) = &view.list else { return None };
    list.get(view.open?)
}

/// Answers: a screen over the whole window. A header with Back and whose answers they are; then
/// the search and the list, or one answer in full under a toolbar (Pin, Copy, Go to session).
fn answers_page(app: &mut App) -> Build<SkiaShape> {
    let listing = |app: &App| app.answers.as_ref().is_some_and(|v| v.open.is_none());
    SkiaShape::new()
        .fill()
        .background_color(hex(pal().bg))
        .padding((12, 10, 12, 12))
        .observe(|me, app: &App| {
            if let Some(view) = &app.answers {
                me.set_accessibility_label(trf("Answers of {name}", &[("name", &view.name)]));
            }
        })
        .accessibility_role(Aria::DIALOG)
        .children(SkiaGrid::new().fill().column_definitions("*").row_definitions("Auto, Auto, *").row_spacing(10).children((
            // Header: Back, then the title and the session.
            SkiaGrid::new().fill_x().column_definitions("Auto, *").column_spacing(10).row(0).children((
                back_button(),
                SkiaStack::new().column(1).spacing(0).vertical_options(LayoutOptions::Center).children((
                    label(tr("Answers"), 16).text_color(hex(pal().text)).accessibility_role(Aria::HEADING),
                    label("", 12).text_color(hex(pal().text_soft)).max_lines(1).observe(|me, app: &App| {
                        if let Some(view) = &app.answers {
                            me.set_text(view.name.clone());
                        }
                    }),
                )),
            )),
            // The list's search, or the open answer's toolbar.
            search_field(
                tr("Search questions and answers"),
                &mut app.answers_editor,
                |app| app.answers.as_ref().map_or(String::new(), |v| v.filter.clone()),
                |app, cx, text| {
                    if let Some(view) = &mut app.answers {
                        view.filter = text.to_string();
                    }
                    fill_answers(app, cx);
                },
            )
            .row(1)
            .observe(move |me, app: &App| me.set_is_visible(listing(app))),
            SkiaRow::new()
                .row(1)
                .spacing(4)
                .accessibility_role(Aria::TOOLBAR)
                .accessibility_label(tr("Answer"))
                .observe(|me, app: &App| me.set_is_visible(opened(app).is_some()))
                .children((
                    tool_button(|app| if opened(app).is_some_and(|e| pinned(app, e)) { ("📌", tr("Unpin")) } else { ("📌", tr("Pin")) }).on_tapped(|_me, app: &mut App, cx| {
                        if let Some(index) = app.answers.as_ref().and_then(|v| v.open) {
                            toggle_pin(app, cx, index);
                        }
                    }),
                    tool_button(|app| if app.answers.as_ref().is_some_and(|v| v.copied) { ("✓", tr("Copied")) } else { ("📋", tr("Copy")) }).on_tapped(|_me, app: &mut App, cx| {
                        if let Some(index) = app.answers.as_ref().and_then(|v| v.open) {
                            copy_answer(app, cx, index);
                            if let Some(view) = &mut app.answers {
                                view.copied = true;
                            }
                        }
                    }),
                    tool_button(|_| ("↗", tr("Go to session"))).on_tapped(|_me, app: &mut App, cx| {
                        if let Some(view) = app.answers.take() {
                            close_popup(app, cx);
                            cx.go_back(app.shell, true);
                            let _ = app.tx.send(if view.live { Cmd::Focus(view.name) } else { Cmd::ReopenOne(view.id) });
                        }
                    }),
                )),
            // The list, or why there is none.
            SkiaLayer::new().fill().row(2).observe(move |me, app: &App| me.set_is_visible(listing(app))).children((
                label("", 13).text_color(hex(pal().text_soft)).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                    let Some(view) = &app.answers else { return };
                    let text = match &view.list {
                        None => tr("Reading the conversation…").to_string(),
                        Some(Err(why)) => trf("The conversation could not be read: {why}", &[("why", &why.to_string())]),
                        Some(Ok(list)) if list.is_empty() => tr("No answers yet.").to_string(),
                        Some(Ok(list)) if answers::matching(list, &view.filter).is_empty() => tr("Nothing matches.").to_string(),
                        Some(Ok(_)) => String::new(),
                    };
                    me.set_is_visible(!text.is_empty());
                    me.set_text(text);
                }),
                SkiaScroll::new()
                    .fill()
                    .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
                    .scroll_bar_thumb_color(hex(pal().scroll_thumb))
                    .scroll_bar_track_color(Color::new(pal().scroll_track))
                    .content(
                        // Recycled cells, measured as they come into view: rows differ in height.
                        SkiaStack::new()
                            .recycling_template(RecyclingTemplate::Enabled)
                            .measure_items_strategy(MeasuringStrategy::MeasureVisible)
                            .spacing(6)
                            .padding((0, 0, 10, 0))
                            .accessibility_role(Aria::LIST)
                            .accessibility_label(tr("Questions and answers"))
                            .assign(&mut app.answers_list)
                            .items(|app: &App| app.answers.as_ref().map_or(0, |v| v.shown.len()), answer_cell, bind_answer),
                    ),
            )),
            // One answer in full: when, the question above it, the text selectable.
            SkiaScroll::new()
                .fill()
                .row(2)
                .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
                .scroll_bar_thumb_color(hex(pal().scroll_thumb))
                .scroll_bar_track_color(Color::new(pal().scroll_track))
                .observe(|me, app: &App| me.set_is_visible(opened(app).is_some()))
                .content(SkiaStack::new().spacing(10).padding((0, 0, 10, 0)).children((
                    label("", 12).text_color(hex(pal().muted)).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                        let when = opened(app).map(|e| asked(app, e)).unwrap_or_default();
                        me.set_is_visible(!when.is_empty());
                        me.set_text(when);
                    }),
                    label("", 13).text_color(hex(pal().text_soft)).accessibility_role(Aria::TEXT).accessibility_text_selectable(true).observe(|me, app: &App| {
                        if let Some(entry) = opened(app) {
                            me.set_text(entry.question.clone());
                        }
                    }),
                    md::rich(14).accessibility_role(Aria::TEXT).accessibility_text_selectable(true).observe(|me, app: &App| {
                        if let Some(entry) = opened(app) {
                            me.set_text(md::source(&entry.answer));
                        }
                    }),
                ))),
        )))
}

/// Back: from an open answer to the list, from the list out of the screen.
fn back_button() -> Build<SkiaShape> {
    SkiaShape::new()
        .corner_radius(8)
        .padding((8, 5, 12, 5))
        .vertical_options(LayoutOptions::Center)
        .stroke_color(hex(pal().border))
        .stroke_width(1.55)
        .accessibility_role(Aria::BUTTON)
        .accessibility_label(tr("Back"))
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .on_hovered(hover_item)
        .on_tapped(|_me, app: &mut App, cx| go_back(app, cx))
        .children((label(tr("←  Back"), 13).text_color(hex(pal().text)),))
}

/// Back: from an open answer to the answers, from a screen to the list.
fn go_back(app: &mut App, cx: &mut Cx) {
    close_popup(app, cx);
    match &mut app.answers {
        Some(view) if view.open.is_some() => view.open = None,
        _ => cx.go_back(app.shell, true),
    }
}

/// A menu closed: by a choice, Escape, a press elsewhere or the mouse leaving.
fn popup_closed(app: &mut App, id: PopupId, cx: &mut Cx) {
    groups::submenu_closed(app, id, cx);
    if app.popup == Some(id) {
        close_popup(app, cx);
    }
}

fn close_popup(app: &mut App, cx: &mut Cx) {
    if let Some(popup) = app.popup.take() {
        cx.close_popup_window(popup);
    }
    groups::close_submenu(app, cx);
}

/// A toolbar button: small, an icon and a word (from the app's state: Pin turns into Unpin), lighter
/// under the mouse; screen readers read the word.
fn tool_button(look: impl Fn(&App) -> (&'static str, &'static str) + Clone + 'static) -> Build<SkiaShape> {
    let (icon, word) = (look.clone(), look.clone());
    SkiaShape::new()
        .corner_radius(6)
        .padding((8, 5, 8, 5))
        .accessibility_role(Aria::BUTTON)
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .on_hovered(hover_item)
        .observe(move |me, app: &App| me.set_accessibility_label(look(app).1.to_string()))
        .children((SkiaRow::new().spacing(5).children((
            label("", 13).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| me.set_text(icon(app).0)),
            label("", 13).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| me.set_text(word(app).1)),
        )),))
}

/// Pins an entry of the open screen, or unpins it, and puts the list in its new order.
fn toggle_pin(app: &mut App, cx: &mut Cx, index: usize) {
    let Some(view) = &app.answers else { return };
    let Some(Ok(list)) = &view.list else { return };
    let Some(entry) = list.get(index).cloned() else { return };
    let id = view.id.clone();
    let mut st = app.shared.lock().unwrap();
    st.toggle_pin(&id, &entry);
    // The window's copy too, at once: the toolbar and the list change now.
    app.pins = st.pins.clone();
    drop(st);
    fill_answers(app, cx);
}

fn copy_answer(app: &mut App, cx: &mut Cx, index: usize) {
    let text = app.answers.as_ref().and_then(|v| match &v.list {
        Some(Ok(list)) => list.get(index).map(|e| e.answer.clone()),
        _ => None,
    });
    if let Some(text) = text {
        cx.set_clipboard(text);
    }
}

/// An entry's right-click menu: Open, Pin or Unpin, Copy, without opening the answer first.
fn answer_menu_panel() -> Build<SkiaShape> {
    let target = |app: &App| app.answers.as_ref().and_then(|v| v.menu);
    let is_pinned = move |app: &App| {
        let Some(view) = &app.answers else { return false };
        let Some(Ok(list)) = &view.list else { return false };
        target(app).and_then(|i| list.get(i)).is_some_and(|e| pinned(app, e))
    };
    SkiaShape::new()
        .corner_radius(8)
        .background_color(hex(pal().panel))
        .stroke_color(hex(pal().border))
        .stroke_width(1.55)
        .width_request(MENU_WIDTH)
        .padding((4, 4, 4, 4))
        .children(SkiaStack::new().children((
            // Title bar: which question this answer belongs to, one line.
            label("", 12).text_color(hex(pal().text_soft)).max_lines(1).padding((12, 4, 12, 4)).observe(move |me, app: &App| {
                let Some(view) = &app.answers else { return };
                let Some(Ok(list)) = &view.list else { return };
                if let Some(entry) = target(app).and_then(|i| list.get(i)) {
                    me.set_text(entry.question.split_whitespace().collect::<Vec<_>>().join(" "));
                }
            }),
            SkiaShape::new().fill_x().height_request(1).margin((4, 0, 4, 4)).background_color(hex(pal().border)),
            SkiaStack::new().accessibility_role(Aria::MENU).accessibility_label(tr("Answer")).children((
                menu_item("📖", tr("Open"), |app, _cx| {
                    if let Some(view) = &mut app.answers {
                        view.open = view.menu.take();
                        view.copied = false;
                    }
                }),
                menu_item("📌", tr("Pin"), |app, cx| {
                    if let Some(index) = app.answers.as_mut().and_then(|v| v.menu.take()) {
                        toggle_pin(app, cx, index);
                    }
                })
                .observe(move |me, app: &App| me.set_is_visible(!is_pinned(app))),
                menu_item("📌", tr("Unpin"), |app, cx| {
                    if let Some(index) = app.answers.as_mut().and_then(|v| v.menu.take()) {
                        toggle_pin(app, cx, index);
                    }
                })
                .observe(move |me, app: &App| me.set_is_visible(is_pinned(app))),
                menu_item("📋", tr("Copy"), |app, cx| {
                    if let Some(index) = app.answers.as_mut().and_then(|v| v.menu.take()) {
                        copy_answer(app, cx, index);
                    }
                }),
            )),
        )))
}

/// The release the banner offers: the newer one, unless the user chose Later for it.
fn offered(app: &App) -> Option<&update::Update> {
    app.update.as_ref().filter(|u| u.version != app.skipped_update)
}

/// Opens a session's menu where the right click was, in a popup window of its own: it may reach
/// past the app window's edges. The engine closes it on a press outside, Escape, or when another
/// app takes the keyboard; on Windows the mouse leaving both windows closes it too.
fn open_menu(app: &mut App, cx: &mut Cx, menu: Menu) {
    let at = menu.at;
    app.menu = Some(menu);
    show_popup(app, cx, menu_panel(), at);
}

/// The menu's 🎨 Tint: the palette replaces the menu, at the same place.
fn open_palette(app: &mut App, cx: &mut Cx) {
    let Some(at) = app.menu.as_ref().map(|m| m.at) else { return };
    show_popup(app, cx, palette_panel(), at);
}

fn show_popup<T: Control + 'static>(app: &mut App, cx: &mut Cx, content: Build<T>, at: Point) {
    close_popup(app, cx);
    app.popup = Some(cx.open_popup_window(content, at, menu_window()));
}

fn menu_window() -> PopupWindowOptions {
    // Drawn on the CPU: a transparent window on every GPU, so the round corners show the desktop.
    // Small popups that change only on hover: the CPU upload is cheap.
    // macOS menus stay open wherever the mouse goes; and one that opens under a resting mouse there
    // does not hear that the mouse is over it.
    PopupWindowOptions { close_on_pointer_leave: !cfg!(target_os = "macos"), cpu: true, ..Default::default() }
}

/// The palette's colors, "None" first, then by hue; every one stays readable under white text.
const TINTS: [(&str, Option<u32>); 9] = [
    ("None", None),
    ("Orange", Some(0xF97316)),
    ("Amber", Some(0xF59E0B)),
    ("Green", Some(0x22C55E)),
    ("Teal", Some(0x14B8A6)),
    ("Blue", Some(0x3B82F6)),
    ("Purple", Some(0x8B5CF6)),
    ("Pink", Some(0xEC4899)),
    ("Slate", Some(0x64748B)),
];
const SWATCH: f32 = 26.0;
const PALETTE_WIDTH: f32 = 9.0 * SWATCH + 8.0 * 6.0 + 2.0 * 12.0 + 8.0;

/// A session row's background: the active or the resting row, with its tint mixed in, 30 % while
/// active and 10 % at rest, so text stays readable either way.
/// The chosen one has some accent in it. Under the mouse it is a little lighter.
fn row_color(tint: Option<u32>, active: bool, hovered: bool, chosen: bool) -> Color {
    let (base, amount) = if active { (pal().row_active, 0.3) } else { (pal().row, 0.1) };
    let row = tint.map_or(base, |t| mix(base, t, amount));
    let row = if chosen { mix(row, pal().accent, 0.18) } else { row };
    hex(if hovered { mix(row, pal().hover_toward, pal().hover_row) } else { row })
}

/// The background of what agents say under the map.
fn talk_color(hovered: bool) -> Color {
    hex(if hovered { mix(pal().talk, pal().hover_toward, pal().hover_row) } else { pal().talk })
}

/// Whether this session is the one the map and the attachments show, or will when they open.
fn is_chosen(app: &App, id: &str, name: &str) -> bool {
    map::chosen(app).is_some_and(|t| t.0 == id && t.1 == name)
}

/// The bar at the left edge of the chosen row.
fn chosen_bar(chosen: impl Fn(&App) -> bool + 'static) -> Build<SkiaShape> {
    SkiaShape::new()
        .corner_radius(1.5)
        .width_request(3)
        .height_request(20)
        .translation_x(-8)
        .vertical_options(LayoutOptions::Center)
        .background_color(hex(pal().accent))
        .is_visible(false)
        .observe(move |me, app: &App| me.set_is_visible(chosen(app)))
}

/// `amount` of `to` mixed into `from`, per channel.
fn mix(from: u32, to: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let (a, b) = (((from >> shift) & 0xFF) as f32, ((to >> shift) & 0xFF) as f32);
        (a + (b - a) * amount) as u32
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

/// The tint palette: the session's name, then the colors in one row.
fn palette_panel() -> Build<SkiaShape> {
    SkiaShape::new()
        .corner_radius(8)
        .background_color(hex(pal().panel))
        .stroke_color(hex(pal().border))
        .stroke_width(1.55)
        .width_request(PALETTE_WIDTH)
        .padding((4, 4, 4, 4))
        .children(SkiaStack::new().children((
            label("", 12).text_color(hex(pal().text_soft)).max_lines(1).padding((12, 4, 12, 4)).observe(|me, app: &App| {
                if let Some(m) = &app.menu {
                    me.set_text(m.name.clone());
                }
            }),
            SkiaShape::new().fill_x().height_request(1).margin((4, 0, 4, 4)).background_color(hex(pal().border)),
            // The menu role on the row that holds the colors: Left / Right move between them.
            SkiaRow::new()
                .spacing(6)
                .padding((12, 6, 12, 10))
                .accessibility_role(Aria::MENU)
                .observe(|me, app: &App| {
                    if let Some(m) = &app.menu {
                        me.set_accessibility_label(trf("Tint of {name}", &[("name", &m.name)]));
                    }
                })
                .children(TINTS.iter().map(|&(name, color)| {
                    let is = move |app: &App| app.menu.as_ref().is_some_and(|m| app.tint(&m.name) == color);
                    swatch(name, color, is, move |app| {
                        if let Some(m) = app.menu.take() {
                            app.shared.lock().unwrap().set_tint(&m.name, color);
                        }
                    })
                }).collect::<Vec<_>>()),
        )))
}

/// One color of a palette; a ring marks the current one (`is`), a gray one the color under the mouse.
/// A tint's name in the current language.
fn tint_name(name: &str) -> &'static str {
    match name {
        "Orange" => tr("Orange"),
        "Amber" => tr("Amber"),
        "Green" => tr("Green"),
        "Teal" => tr("Teal"),
        "Blue" => tr("Blue"),
        "Purple" => tr("Purple"),
        "Pink" => tr("Pink"),
        "Slate" => tr("Slate"),
        _ => tr("None"),
    }
}

fn swatch(name: &'static str, color: Option<u32>, is: impl Fn(&App) -> bool + Copy + 'static, pick: impl Fn(&mut App) + 'static) -> Build<SkiaShape> {
    let ring = move |app: &App, hovered: bool| {
        if is(app) {
            hex(pal().text)
        } else if hovered {
            hex(pal().text_soft)
        } else {
            Color::TRANSPARENT
        }
    };
    SkiaShape::new()
        .corner_radius(SWATCH / 2.0)
        .width_request(SWATCH)
        .height_request(SWATCH)
        .background_color(color.map_or(hex(pal().row), hex))
        .stroke_width(2)
        .accessibility_role(Aria::MENU_ITEM_RADIO)
        .accessibility_label(tint_name(name))
        .observe(move |me, app: &App| {
            me.set_stroke_color(ring(app, false));
            me.set_accessibility_is_pressed(Some(is(app)));
        })
        .on_hovered(move |me, app: &mut App, _cx, on| me.set_stroke_color(ring(app, on)))
        .on_tapped(move |_me, app: &mut App, cx| {
            pick(app);
            sync(app, cx);
            menu_done(app, cx);
        })
        // "None" is the plain row with a cross on it.
        .children((label(if color.is_none() { "✕" } else { "" }, 12).text_color(hex(pal().text_soft)).horizontal_options(LayoutOptions::Center).vertical_options(LayoutOptions::Center),))
}

/// After a menu action: an action that is done with the menu (took `app.menu`) closes its popup.
fn menu_done(app: &mut App, cx: &mut Cx) {
    if app.menu.is_none() {
        close_popup(app, cx);
    }
}

/// The session menu's panel, the content of its popup window.
fn menu_panel() -> Build<SkiaShape> {
    SkiaShape::new()
            .corner_radius(8)
            .background_color(hex(pal().panel))
            .stroke_color(hex(pal().border))
            .stroke_width(1.55)
            .width_request(MENU_WIDTH)
            .padding((4, 4, 4, 4))
            // Taller than the screen: the popup is cut to it and the lines scroll.
            .children(SkiaScroll::new().content(SkiaStack::new().children((
                // Title bar: whose menu this is, one line, so the wrong session is not touched.
                label("", 12)
                    .text_color(hex(pal().text_soft))
                    .max_lines(1)
                    .padding((12, 4, 12, 4))
                    .observe(|me, app: &App| {
                        if let Some(m) = &app.menu {
                            me.set_text(m.name.clone());
                        }
                    }),
                SkiaShape::new().fill_x().height_request(1).margin((4, 0, 4, 4)).background_color(hex(pal().border)),
                // The menu role sits on the column that holds the items: the arrows move between them.
                SkiaStack::new().accessibility_role(Aria::MENU).observe(|me, app: &App| {
                    me.set_is_visible(app.menu.as_ref().is_some_and(|m| m.closed.is_none() && !m.confirm && !m.modes));
                    menu_name(me, app);
                }).children((
                    // First: pinning is the menu's most used action. One slot: the menu's children are a tuple of at most 12.
                    SkiaStack::new().children((
                        menu_item("📌", tr("Pin to top"), |app, _cx| toggle_session_pin(app)).observe(|me, app: &App| me.set_is_visible(!menu_pinned(app))),
                        menu_item("📌", tr("Unpin"), |app, _cx| toggle_session_pin(app)).observe(|me, app: &App| me.set_is_visible(menu_pinned(app))),
                        groups::move_item(),
                    )),
                    // A background job: its main action, right after pinning.
                    menu_item("🖥", tr("Open in terminal"), |app, _cx| {
                        if let Some(m) = app.menu.take() {
                            let _ = app.tx.send(Cmd::Focus(m.name));
                        }
                    })
                    .observe(|me, app: &App| me.set_is_visible(menu_is_background(app))),
                    menu_item("📋", tr("Copy name"), |app, cx| {
                        if let Some(m) = app.menu.take() {
                            cx.set_clipboard(m.name);
                        }
                    }),
                    // One slot again.
                    SkiaStack::new().children((
                        menu_item(icons::MESSAGE_CIRCLE, tr("Chat"), convo::open),
                        menu_item("📨", tr("Send a message"), chat::open),
                        menu_item("💬", tr("Answers"), open_answers).observe(|me, app: &App| me.set_is_visible(!menu_is_codex(app))),
                        menu_item("📎", tr("Attachments"), open_pictures),
                    )),
                    signal_item(Signal::Say),
                    signal_item(Signal::Sound),
                    signal_item(Signal::Toast),
                    signal_item(Signal::Flash),
                    menu_item("🎨", tr("Tint"), open_palette),
                    // A terminal tab only: the session restarts there in the new mode.
                    menu_item("🔐", tr("Permission mode"), show_modes).observe(|me, app: &App| {
                        let elsewhere = app.menu.as_ref().is_some_and(|m| app.sessions.iter().any(|s| (s.vscode || s.background) && s.name == m.name));
                        me.set_is_visible(!elsewhere && !menu_is_codex(app));
                    }),
                    // A terminal tab only: a VS Code panel is closed in VS Code, a background job is
                    // stopped instead.
                    menu_item("❌", tr("Close session"), |app, _cx| {
                        if let Some(m) = &mut app.menu {
                            m.confirm = true;
                        }
                    })
                    .observe(|me, app: &App| {
                        let elsewhere = app.menu.as_ref().is_some_and(|m| app.sessions.iter().any(|s| (s.vscode || s.background || s.desktop()) && (s.name == m.name || s.pid == m.pid)));
                        me.set_is_visible(!elsewhere);
                    }),
                    menu_item("⏹", tr("Stop job"), |app, _cx| {
                        if let Some(m) = &mut app.menu {
                            m.confirm = true;
                        }
                    })
                    .observe(|me, app: &App| me.set_is_visible(menu_is_background(app))),
                )),
                // A closed session.
                SkiaStack::new().accessibility_role(Aria::MENU).observe(|me, app: &App| {
                    me.set_is_visible(app.menu.as_ref().is_some_and(|m| m.closed.is_some() && !m.modes));
                    menu_name(me, app);
                }).children((
                    menu_item("📋", tr("Copy name"), |app, cx| {
                        if let Some(m) = app.menu.take() {
                            cx.set_clipboard(m.name);
                        }
                    }),
                    menu_item(icons::MESSAGE_CIRCLE, tr("Chat"), convo::open),
                        menu_item("📨", tr("Send a message"), chat::open),
                    menu_item("💬", tr("Answers"), open_answers).observe(|me, app: &App| me.set_is_visible(!menu_is_codex(app))),
                    menu_item("📎", tr("Attachments"), open_pictures),
                    menu_item("🔄", tr("Reopen"), |app, _cx| {
                        if let Some(id) = app.menu.take().and_then(|m| m.closed) {
                            let _ = app.tx.send(Cmd::ReopenOne(id));
                        }
                    }),
                    menu_item("🔐", tr("Permission mode"), show_modes).observe(|me, app: &App| me.set_is_visible(!menu_is_codex(app))),
                    groups::move_item(),
                    menu_item("🎨", tr("Tint"), open_palette),
                    menu_item("🗑", tr("Remove"), |app, _cx| {
                        if let Some(id) = app.menu.take().and_then(|m| m.closed) {
                            let _ = app.tx.send(Cmd::Forget(id));
                        }
                    }),
                )),
                // The permission modes, in Claude Code's Shift+Tab order; the names are Claude Code's.
                SkiaStack::new().accessibility_role(Aria::MENU).observe(|me, app: &App| {
                    me.set_is_visible(app.menu.as_ref().is_some_and(|m| m.modes));
                    menu_name(me, app);
                }).children((
                    label("", 12).text_color(hex(pal().text_soft)).padding((12, 4, 12, 6)).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                        me.set_text(if app.menu.as_ref().is_some_and(|m| m.closed.is_none()) {
                            tr("Restarts the session in this mode. A reply in progress stops.")
                        } else {
                            tr("Reopens the session in this mode.")
                        });
                    }),
                    mode_item("Manual", "default"),
                    mode_item("Accept edits", "acceptEdits"),
                    mode_item("Plan", "plan"),
                    mode_item("Auto", "auto"),
                    mode_item("Bypass permissions", "bypassPermissions"),
                )),
                SkiaStack::new()
                    .padding((10, 8, 10, 8))
                    .spacing(10)
                    .observe(|me, app: &App| me.set_is_visible(app.menu.as_ref().is_some_and(|m| m.confirm)))
                    .accessibility_role(Aria::ALERT_DIALOG)
                    .observe(|me, app: &App| me.set_accessibility_label(if menu_is_background(app) { tr("Stop job") } else { tr("Close session") }.to_string()))
                    .children((
                        label("", 13).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                            if let Some(m) = &app.menu {
                                me.set_text(if menu_is_background(app) {
                                    trf("Stop the background job of {name}? Its conversation ends there.", &[("name", &m.name)])
                                } else {
                                    trf("Close the terminal tab of {name}? It stays in the list: click it to reopen.", &[("name", &m.name)])
                                });
                            }
                        }),
                        SkiaRow::new().spacing(8).children((
                            button(tr("Close tab"), pal().danger)
                                .width_request(100)
                                .observe(|me, app: &App| me.set_text(if menu_is_background(app) { tr("Stop job") } else { tr("Close tab") }))
                                .on_tapped(|_me, app: &mut App, cx| {
                                    let background = menu_is_background(app);
                                    if let Some(m) = app.menu.take() {
                                        let _ = app.tx.send(if background { Cmd::StopJob(m.name, m.pid) } else { Cmd::CloseTab(m.name, m.pid) });
                                    }
                                    menu_done(app, cx);
                                }),
                            button(tr("Cancel"), pal().border).width_request(100).on_tapped(|_me, app: &mut App, cx| {
                                app.menu = None;
                                menu_done(app, cx);
                            }),
                        )),
                    )),
            ))))
}

/// A menu's name for screen readers: whose menu it is.
fn menu_name(me: &mut Mut<'_, SkiaLayout>, app: &App) {
    if let Some(m) = &app.menu {
        me.set_accessibility_label(trf("Menu of {name}", &[("name", &m.name)]));
    }
}

/// A menu toggle: this signal when the session finishes, on or off.
fn signal_item(signal: Signal) -> Build<SkiaShape> {
    let (_, _, name) = signal.labels();
    // "🔊 Announce when finished": the icon in its column, the words beside it.
    let part = move |icon: bool| label("", 14).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
        if let Some(m) = &app.menu {
            let (turn_on, turn_off, _) = signal.labels();
            let text = if state::finished_signal(&app.rules, &m.name, signal) { turn_off } else { turn_on };
            let (first, words) = text.split_once(' ').unwrap_or(("", text));
            me.set_text(if icon { first } else { words });
        }
    });
    SkiaShape::new()
        .corner_radius(6)
        .fill_x()
        .padding((12, 9, 12, 9))
        .accessibility_role(Aria::MENU_ITEM_CHECKBOX)
        .accessibility_label(name)
        .observe(move |me, app: &App| {
            if let Some(m) = &app.menu {
                me.set_accessibility_is_pressed(Some(state::finished_signal(&app.rules, &m.name, signal)));
            }
        })
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .on_hovered(hover_item)
        .on_tapped(move |_me, app: &mut App, cx| {
            if let Some(m) = app.menu.take() {
                let on = !state::finished_signal(&app.rules, &m.name, signal);
                app.shared.lock().unwrap().set_finished_signal(&m.name, signal, on);
                sync(app, cx);
            }
            menu_done(app, cx);
        })
        .children((SkiaRow::new().fill_x().spacing(6).children((part(true).width_request(20), part(false).fill_x())),))
}

fn show_modes(app: &mut App, _cx: &mut Cx) {
    if let Some(m) = &mut app.menu {
        m.modes = true;
    }
}

/// A permission mode: a closed session reopens in it, a running one restarts in it.
fn mode_item(text: &str, mode: &'static str) -> Build<SkiaShape> {
    SkiaShape::new()
        .corner_radius(6)
        .fill_x()
        .padding((12, 9, 12, 9))
        .accessibility_role(Aria::MENU_ITEM)
        .accessibility_label(text)
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .on_hovered(hover_item)
        .on_tapped(move |_me, app: &mut App, cx| {
            if let Some(m) = app.menu.take() {
                let _ = app.tx.send(match m.closed {
                    Some(id) => Cmd::ReopenAs(id, mode.into()),
                    None => Cmd::RestartAs(m.name, m.pid, mode.into()),
                });
            }
            menu_done(app, cx);
        })
        .children((label(text, 14),))
}

/// Every menu item shows an icon before its text; screen readers get the text alone.
/// The menu's session is pinned to the top.
fn menu_pinned(app: &App) -> bool {
    app.menu.as_ref().is_some_and(|m| app.pinned.contains(&m.name.to_lowercase()))
}

fn toggle_session_pin(app: &mut App) {
    if let Some(m) = app.menu.take() {
        let on = !app.pinned.contains(&m.name.to_lowercase());
        app.shared.lock().unwrap().set_pinned(&m.name, on);
    }
}

/// `icon` is an emoji, or one of `icons`: macOS draws 🗨 and ➕ in dark gray, lost on a dark menu.
fn menu_item(icon: &str, text: &str, action: impl Fn(&mut App, &mut Cx) + 'static) -> Build<SkiaShape> {
    let drawn = icon.starts_with("<svg");
    SkiaShape::new()
        .corner_radius(6)
        .fill_x()
        .padding((12, 9, 12, 9))
        .accessibility_role(Aria::MENU_ITEM)
        .accessibility_label(text)
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .on_hovered(hover_item)
        .on_tapped(move |_me, app: &mut App, cx| {
            action(app, cx);
            menu_done(app, cx);
        })
        // One column for the icons: they are not equally wide.
        .children((SkiaRow::new().fill_x().spacing(6).children((
            SkiaLayer::new().width_request(20).vertical_options(LayoutOptions::Center).children((
                label(if drawn { "" } else { icon }, 14).is_visible(!drawn).vertical_options(LayoutOptions::Center),
                SkiaSvg::from_string(if drawn { icon } else { icons::PLUS }).width_request(16).height_request(16).tint_color(hex(pal().accent)).is_visible(drawn).vertical_options(LayoutOptions::Center),
            )),
            label(text, 14).fill_x().vertical_options(LayoutOptions::Center),
        )),))
}

/// A menu item under the mouse takes the panel's border color.
fn hover_item(me: &mut Mut<'_, SkiaShape>, app: &mut App, cx: &mut Cx, on: bool) {
    if on {
        groups::leave_submenu(app, cx, me.id());
    }
    me.set_background_color(if on { hex(pal().border) } else { Color::TRANSPARENT });
}

/// Emoji (status, rule icons, agents' notes) come from the system's emoji font.
fn label(text: &str, size: i32) -> Build<SkiaLabel> {
    SkiaLabel::new(text).font_size(size).text_color(hex(pal().text_body)).system_font_fallback(true)
}

fn section(title: &str) -> Build<SkiaLabel> {
    label(title, 13).text_color(hex(pal().text_soft)).margin((4, 12, 0, 0)).accessibility_role(Aria::HEADING)
}


fn status_color(status: &str) -> Color {
    match status {
        // Yellow: Claude Code waits for you (a permission dialog, an input prompt). Blue: the last
        // answer asked you something. Green works, gray rests (as closed sessions are gray); red is
        // `FINISHED`, an idle session not looked at yet.
        "waiting" => hex(pal().waiting),
        "question" => hex(pal().question),
        "busy" => hex(pal().busy),
        "background" => hex(pal().background),
        _ => hex(pal().idle),
    }
}

/// What a session does, for screen readers.
fn status_words(s: &state::Session, unseen: bool) -> String {
    match s.status.as_str() {
        "waiting" if s.waiting_for.is_empty() => tr("waiting for you").to_string(),
        "waiting" => trf("waiting for you: {what}", &[("what", &s.waiting_for)]),
        "question" => trf("asks you: {what}", &[("what", &s.waiting_for)]),
        "busy" => tr("working").into(),
        "background" => tr("working in background").into(),
        _ if unseen => tr("finished").into(),
        _ => tr("idle").into(),
    }
}

/// One session: status dot, name, note / what it waits for / folder, status and for how long.
/// Left click: select its terminal tab. Right click / Menu key: copy its name, close it.
fn session_row(pid: u32, name: String) -> Build<SkiaShape> {
    let held = name.clone();
    let (focus, menu, tint) = (name.clone(), name.clone(), name.clone());
    let key = format!("p{pid}");
    let color = move |app: &App| {
        // Brighter while it needs a look: not idle, or just finished.
        let active = app.session(pid).is_some_and(|s| s.status != "idle" || app.unseen.contains(&s.id));
        row_color(app.tint(&tint), active, app.hovered.as_deref() == Some(key.as_str()), app.session(pid).is_some_and(|s| is_chosen(app, s.transcript_id(), &s.name)))
    };
    let shade = color.clone();
    SkiaShape::new()
        .corner_radius(10)
        .background_color(hex(pal().row))
        .observe(move |me, app: &App| {
            me.set_background_color(color(app));
            // Read out: the name, what it does now, where it runs.
            let Some(s) = app.session(pid) else { return };
            me.set_is_visible(shows(app, s));
            me.set_opacity(if groups::carried(app, &s.name) { 0.45 } else { 1.0 });
            me.set_accessibility_is_pressed(Some(is_chosen(app, s.transcript_id(), &s.name)));
            let status = status_words(s, app.unseen.contains(&s.id));
            let place = if s.vscode {
                format!(", {}", tr("in VS Code"))
            } else if s.claude_app {
                format!(", {}", tr("in the Claude app"))
            } else if s.desktop() {
                format!(", {}", tr("in the Codex app"))
            } else if s.background {
                format!(", {}", tr("in the background"))
            } else {
                String::new()
            };
            let agent = if s.codex { ", Codex" } else { "" };
            me.set_accessibility_label(format!("{}{agent}, {status}{place}", s.name));
            let hint = if s.vscode {
                tr("Brings its VS Code window to the front")
            } else if s.background {
                tr("Runs in the background; a click opens it in a terminal tab")
            } else {
                tr("Brings its terminal tab to the front")
            };
            me.set_accessibility_hint(hint.to_string());
        })
        .on_hovered(move |me, app: &mut App, _cx, on| {
            app.hovered = on.then(|| format!("p{pid}"));
            me.set_background_color(shade(app));
        })
        .padding((12, 10, 12, 10))
        .fill_x()
        .accessibility_role(Aria::BUTTON)
        .accessibility_label(name.clone())
        .animation_tapped(SkiaTouchAnimation::Ripple)
        // Every button taps: remember which one pressed.
        .consume_gestures(move |_me, app: &mut App, _cx, gesture| {
            groups::press(app, &held, gesture);
            false
        })
        .on_tapped(move |_me, app: &mut App, cx| {
            if app.button == MouseButton::Left {
                let talk = app.session(pid).map(|s| (s.transcript_id().to_string(), s.name.clone(), s.codex));
                row_click(app, cx, talk, Cmd::Focus(focus.clone()));
            }
        })
        .on_context_menu(move |_me, app: &mut App, cx, at| {
            open_menu(app, cx, Menu { name: menu.clone(), pid, closed: None, at: at.location, confirm: false, modes: false });
            true
        })
        .children((SkiaStack::new().fill_x().spacing(0).children((SkiaLayer::new().fill_x().children((
            chosen_bar(move |app| app.session(pid).is_some_and(|s| is_chosen(app, s.transcript_id(), &s.name))),
            SkiaShape::new()
                .corner_radius(5)
                .width_request(10)
                .height_request(10)
                .vertical_options(LayoutOptions::Center)
                .observe(move |me, app: &App| {
                    let Some(s) = app.session(pid) else { return };
                    // A question stays blue until it is answered; else red until the row is clicked.
                    let unseen = app.unseen.contains(&s.id) && s.status != "question";
                    me.set_background_color(if unseen { hex(pal().finished) } else { status_color(&s.status) });
                }),
            SkiaStack::new().margin((22, 0, 112, 0)).spacing(2).children((
                SkiaRow::new().spacing(6).children((
                    agent_mark(false).observe(move |me, app: &App| me.set_is_visible(app.session(pid).is_some_and(|s| !s.codex))),
                    agent_mark(true).observe(move |me, app: &App| me.set_is_visible(app.session(pid).is_some_and(|s| s.codex))),
                    label(&name, 15).text_color(hex(pal().text)).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
                        let icons = state::rule_icons(&app.rules, &name);
                        let pin = if app.pinned.contains(&name.to_lowercase()) { "📌 " } else { "" };
                        me.set_text(if icons.is_empty() { format!("{pin}{name}") } else { format!("{pin}{name} {icons}") });
                    }),
                    // Runs in VS Code, or as a background job, not in a terminal.
                    SkiaShape::new()
                        .corner_radius(4)
                        .background_color(hex(pal().border))
                        .padding((5, 1, 5, 1))
                        .vertical_options(LayoutOptions::Center)
                        .observe(move |me, app: &App| me.set_is_visible(app.session(pid).is_some_and(|s| s.vscode || s.background || s.desktop())))
                        .children((label("", 10).text_color(hex(pal().text_body)).observe(move |me, app: &App| {
                            me.set_text(match app.session(pid) {
                                Some(s) if s.background => "BG",
                                Some(s) if s.desktop() => "APP",
                                _ => "VSC",
                            });
                        }),)),
                )),
                label("", 12).text_color(hex(pal().text_soft)).max_lines(2).observe(move |me, app: &App| {
                    let Some(s) = app.session(pid) else { return };
                    let note = app.notes.get(&s.name.to_lowercase()).map_or("", |n| n.as_str());
                    let tasks = app.tasks.get(s.transcript_id()).copied().unwrap_or(0);
                    let text = if let Some(r) = convo::request(app, s) {
                        convo::wants_to(r)
                    } else if !note.is_empty() {
                        note.to_string()
                    } else if tasks > 0 && s.status == "background" {
                        trf("{count} background tasks running", &[("count", &tasks.to_string())])
                    } else if !s.waiting_for.is_empty() {
                        s.waiting_for.clone()
                    } else if !s.title.is_empty() && !s.codex {
                        // A Codex session's title is its name and project: the folder says more.
                        s.title.clone()
                    } else {
                        s.cwd.clone()
                    };
                    me.set_is_visible(!text.is_empty());
                    me.set_text(text);
                }),
            )),
            // Left of the status, at the same place in every row.
            gallery::row_icon(pid).horizontal_options(LayoutOptions::End).margin((0, 0, 54, 0)),
            gallery::chat_icon(pid).horizontal_options(LayoutOptions::End).margin((0, 0, 82, 0)),
            SkiaRow::new().spacing(4).horizontal_options(LayoutOptions::End).vertical_options(LayoutOptions::Center).children((
                // A question: a speech bubble with a question mark, in the question's blue.
                SkiaSvg::from_string(icons::MESSAGE_CIRCLE_QUESTION)
                    .width_request(13)
                    .height_request(13)
                    .vertical_options(LayoutOptions::Center)
                    .tint_color(hex(pal().question))
                    .observe(move |me, app: &App| me.set_is_visible(app.session(pid).is_some_and(|s| s.status == "question"))),
                label("", 12).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
                    let Some(s) = app.session(pid) else { return };
                    me.set_text_color(status_color(&s.status));
                    // Idle needs no icon: the gray dot says it.
                    let icon = match s.status.as_str() {
                        "busy" => "⚙ ", // no U+FE0F: without text shaping it only adds an empty advance
                        "waiting" => "✋ ",
                        _ => "",
                    };
                    me.set_text(format!("{icon}{}", state::age(app.now.saturating_sub(s.since_ms))));
                }),
            )),
        )), convo::row_card(pid))),))
}

/// Which program a row's session runs in: Claude Code (an asterisk in Claude's orange) or Codex (a
/// badge with a terminal prompt, in the text color).
fn agent_mark(codex: bool) -> Build<SkiaSvg> {
    let (svg, color) = if codex { (icons::CODEX, pal().text) } else { (icons::ASTERISK, 0xD97757) };
    SkiaSvg::from_string(svg).width_request(AGENT_MARK).height_request(AGENT_MARK).vertical_options(LayoutOptions::Center).tint_color(hex(color))
}

/// The marks' size, the same on every system.
const AGENT_MARK: f32 = 12.33;

/// A terminal session that is not running: gray, a click reopens it in a terminal tab.
fn closed_row(id: String, name: String) -> Build<SkiaShape> {
    let held = name.clone();
    let (reopen, menu, folder, tint, filter_id) = (id.clone(), id.clone(), id.clone(), name.clone(), id.clone());
    let (agent_id, codex_id, bar_id) = (id.clone(), id.clone(), id.clone());
    let key = format!("c{id}");
    let chosen_id = id.clone();
    let color = move |app: &App| row_color(app.tint(&tint), false, app.hovered.as_deref() == Some(key.as_str()), app.inactive(&chosen_id).is_some_and(|s| is_chosen(app, &s.id, &s.label)));
    let (shade, hover_key) = (color.clone(), format!("c{id}"));
    SkiaShape::new()
        .corner_radius(10)
        .background_color(hex(pal().row))
        .observe(move |me, app: &App| {
            me.set_background_color(color(app));
            me.set_is_visible(app.inactive(&filter_id).is_some_and(|s| shows_closed(app, s)));
            me.set_opacity(if app.inactive(&filter_id).is_some_and(|s| groups::carried(app, &s.label)) { 0.45 } else { 1.0 });
            me.set_accessibility_is_pressed(Some(app.inactive(&filter_id).is_some_and(|s| is_chosen(app, &s.id, &s.label))));
        })
        .on_hovered(move |me, app: &mut App, _cx, on| {
            app.hovered = on.then(|| hover_key.clone());
            me.set_background_color(shade(app));
        })
        .padding((12, 10, 12, 10))
        .fill_x()
        .accessibility_role(Aria::BUTTON)
        .accessibility_label(format!("{name}, {}", tr("closed")))
        .accessibility_hint(tr("Reopens it in a terminal"))
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .consume_gestures(move |_me, app: &mut App, _cx, gesture| {
            groups::press(app, &held, gesture);
            false
        })
        .on_tapped(move |_me, app: &mut App, cx| {
            if app.button == MouseButton::Left {
                let talk = app.inactive(&reopen).map(|s| (s.id.clone(), s.label.clone(), s.codex));
                row_click(app, cx, talk, Cmd::ReopenOne(reopen.clone()));
            }
        })
        .on_context_menu(move |_me, app: &mut App, cx, at| {
            let name = app.inactive(&menu).map_or(String::new(), |s| s.label.clone());
            open_menu(app, cx, Menu { name, pid: 0, closed: Some(menu.clone()), at: at.location, confirm: false, modes: false });
            true
        })
        .children((
            chosen_bar(move |app| app.inactive(&bar_id).is_some_and(|s| is_chosen(app, &s.id, &s.label))),
            SkiaShape::new().corner_radius(5).width_request(10).height_request(10).vertical_options(LayoutOptions::Center).background_color(hex(pal().muted)),
            SkiaStack::new().margin((22, 0, 84, 0)).spacing(2).children((
                SkiaRow::new().spacing(6).children((
                    agent_mark(false).observe(move |me, app: &App| me.set_is_visible(app.inactive(&agent_id).is_some_and(|s| !s.codex))),
                    agent_mark(true).observe(move |me, app: &App| me.set_is_visible(app.inactive(&codex_id).is_some_and(|s| s.codex))),
                    label(&name, 15).text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center),
                )),
                label("", 12).text_color(hex(pal().muted)).max_lines(2).observe(move |me, app: &App| {
                    let cwd = app.inactive(&folder).map_or("", |s| s.cwd.as_str());
                    me.set_is_visible(!cwd.is_empty());
                    me.set_text(cwd.to_string());
                }),
            )),
            label("", 12)
                .text_color(hex(pal().muted))
                .horizontal_options(LayoutOptions::End)
                .vertical_options(LayoutOptions::Center)
                .observe(move |me, app: &App| {
                    let at = app.inactive(&id).map_or(0, |s| s.closed_at);
                    me.set_text(if at == 0 { tr("closed").to_string() } else { trf("closed {age} ago", &[("age", &state::age(app.now.saturating_sub(at)))]) });
                }),
        ))
}

/// A click on a row: the map and the attachments show its session, and `go` brings its terminal. A
/// double click opens the map for it when the map is closed, in front of the terminal.
fn row_click(app: &mut App, cx: &mut Cx, talk: Option<gallery::Talk>, go: Cmd) {
    if let Some(talk) = talk {
        prompts::saw(app, &talk.0);
        let twice = app.clicked.take().is_some_and(|(id, at)| id == talk.0 && at.elapsed() < std::time::Duration::from_millis(500));
        if twice && app.map.side != map::Side::Map {
            map::choose(app, talk);
            map::show(app, cx, map::Side::Map);
            let _ = app.tx.send(Cmd::Front);
            return;
        }
        app.clicked = Some((talk.0.clone(), std::time::Instant::now()));
        map::pick(app, cx, talk);
    }
    let _ = app.tx.send(go);
}

/// An event's kind as the list shows it.
fn event_word(kind: &str) -> &'static str {
    match kind {
        "finished" => tr("finished"),
        "waiting" => tr("waiting"),
        "started" => tr("started"),
        "closed" => tr("closed"),
        "question" => tr("asked"),
        "tasks_done" => tr("finished"),
        "resumed" => tr("working"),
        _ => tr("signal"),
    }
}

fn recent(app: &App) -> String {
    if app.events.is_empty() {
        return tr("Nothing yet.").into();
    }
    let lines: Vec<String> = app
        .events
        .iter()
        .map(|e| {
            let ago = state::age(app.now.saturating_sub(e.at_ms));
            let busy = if e.kind == "finished" { format!(" {}", trf("after {age}", &[("age", &state::age(e.busy_ms))])) } else { String::new() };
            let fired = if e.fired.is_empty() { String::new() } else { format!(" · {}", e.fired) };
            format!("{}  {} {}{busy}{fired}", trf("{age} ago", &[("age", &ago)]), e.session, event_word(&e.kind))
        })
        .collect();
    lines.join("\n")
}

/// Copies the shared state once a second; rows are rebuilt only when the list changed.
fn tick(app: &mut App, cx: &mut Cx) {
    app.now = state::now_ms();
    sync(app, cx);
    map::refresh(app, cx);
    gallery::refresh(app, cx);
    prompts::refresh(app, cx);
    convo::refresh(app, cx);
    let root = app.root;
    cx.after(root, TICK_MS, tick);
}

/// A click that could not be done, said in a toast at the bottom of the window for a few
/// seconds; screen readers read it out.
fn show_notice(app: &App, cx: &mut Cx, notice: &state::Notice) {
    let text = match notice {
        state::Notice::NoEditor => tr("No running VS Code detected.").to_string(),
        state::Notice::NoTab => tr("Its terminal tab was not found.").to_string(),
        state::Notice::Failed(why) => trf("That did not work: {why}", &[("why", why)]),
    };
    // A surface of its own, lighter than the page with a line on top, so it is seen rising from the
    // bottom edge; the shell's default dark toast disappears against the dark theme.
    let toast = SkiaStack::new().fill_x().spacing(0).background_color(hex(pal().panel)).children((
        SkiaShape::new().fill_x().height_request(1).background_color(hex(pal().border)),
        label(&text, 14)
            .text_color(hex(pal().text))
            .margin((16, 12, 16, 14))
            .fill_x()
            .accessibility_role(Aria::STATUS)
            .accessibility_live(Aria::LIVE_POLITE)
            .accessibility_label(text.clone()),
    ));
    cx.show_toast_content(app.shell, toast, 3500.0);
}

/// The menu is a Codex session's: Codex has no permission modes like Claude Code's, and its
/// answers are not read yet.
fn menu_is_codex(app: &App) -> bool {
    app.menu.as_ref().is_some_and(|m| match &m.closed {
        Some(id) => app.inactive(id).is_some_and(|s| s.codex),
        None => app.sessions.iter().any(|s| s.codex && s.name == m.name),
    })
}

/// The open menu belongs to a background job.
fn menu_is_background(app: &App) -> bool {
    app.menu.as_ref().is_some_and(|m| m.closed.is_none() && app.sessions.iter().any(|s| s.background && s.name == m.name))
}

/// Copies the shared state when it changed; rebuilds the rows whose list changed.
fn sync(app: &mut App, cx: &mut Cx) {
    let shared = app.shared.clone();
    let mut st = shared.lock().unwrap();
    if let Some(notice) = st.notice.take() {
        show_notice(app, cx, &notice);
    }
    if st.version != app.seen {
        app.seen = st.version;
        app.sessions = st.sessions.clone();
        app.rules = st.rules.clone();
        app.events = st.events.iter().take(15).cloned().collect();
        app.notes = st.notes.clone();
        app.muted = st.muted;
        app.reopen = st.reopen.iter().map(|s| s.label.clone()).collect();
        app.inactive = st.inactive.clone();
        app.tints = st.tints.clone();
        app.pinned = st.pinned.clone();
        app.groups = st.groups.clone();
        app.group = st.group;
        app.unseen = st.unseen.clone();
        app.tasks = st.tasks.clone();
        app.update = st.update.clone();
        app.update_check = st.update_check;
        app.install = st.install.clone();
        app.theme = st.theme.clone();
        app.language = st.language.clone();
        app.detect_questions = st.detect_questions;
        app.check_updates = st.check_updates;
        app.allow_start = st.allow_start;
        app.start_mode = st.start_mode.clone();
        app.show_usage = st.show_usage;
        app.wake_codex = st.wake_codex;
        app.wake_claude = st.wake_claude;
        app.map.wear(graph::Skin::of(&st.map_skin));
        app.gallery.filter = gallery::filter(&st.attachments);
        app.gallery.by_date = st.attachments_by_date;
        app.connect_seen = st.connect_seen;
        app.connecting = st.connecting;
        app.connect_note = st.connect_note.clone();
        app.reopen_home_in = st.reopen_home_in.clone();
        app.pins = st.pins.clone();
        let read = st.answers.clone();
        app.skipped_update = st.skipped_update.clone();
        drop(st);
        let key = (
            app.sessions.iter().map(|s| (s.pid, s.name.clone())).collect::<Vec<_>>(),
            app.inactive.iter().map(|s| s.id.clone()).collect::<Vec<_>>(),
        );
        if let (Some(view), Some((id, list))) = (&mut app.answers, read) {
            if view.list.is_none() && view.id == id {
                // Pinned answers the conversation no longer holds come from the pins.
                view.list = Some(list.map(|mut list| {
                    for pin in app.pins.iter().filter(|p| p.session == id) {
                        if !list.iter().any(|a| pin.is(&id, a)) {
                            list.push(answers::Answer { question: pin.question.clone(), answer: pin.answer.clone(), at_ms: pin.at_ms });
                        }
                    }
                    list
                }));
                fill_answers(app, cx);
            }
        }
        // The list is in the window once the shell has laid out its root: until then the rows
        // wait, and the next tick tries again (the key stays old).
        if key != app.session_key && cx.find::<SkiaLayout>(app.session_stack).is_some() {
            cx.clear_children(app.session_stack);
            for (pid, name) in &key.0 {
                cx.add_child(app.session_stack, session_row(*pid, name.clone()));
            }
            for s in &app.inactive {
                cx.add_child(app.session_stack, closed_row(s.id.clone(), s.label.clone()));
            }
            app.session_key = key;
        } else if key != app.session_key {
            // Not in the window yet: copy the state again at the next tick.
            app.seen = u64::MAX;
        }
        if !groups::follow(app, cx) {
            app.seen = u64::MAX;
        }
    }
    convo::look(app);
}

/// The window. Every SkiaButton is a button for screen readers and the keyboard (the engine gives
/// it no role of its own).
fn ui(app: App) -> Ui<App> {
    let mut ui = Ui::new(app, build).default_accessibility_role::<SkiaButton>(Aria::BUTTON).on_system_theme_changed(follow_system_theme).on_key_down(keys).on_popup_window_closed(popup_closed);
    // Bold has a face of its own: one made from the regular face is weak on macOS.
    ui.fonts.add("Default", include_bytes!("../assets/OpenSans-Regular.ttf"));
    ui.fonts.add_weight("Default", 600, include_bytes!("../assets/OpenSans-Semibold.ttf"));
    // What people and agents write is lighter than the window's own words.
    ui.fonts.add("Chat", include_bytes!("../assets/OpenSans-Light.ttf"));
    ui.fonts.add_weight("Chat", 600, include_bytes!("../assets/OpenSans-Semibold.ttf"));
    ui
}

/// The title bar for a theme choice: a chosen theme's, or the system's for System. A title bar set
/// to one stops following the system (on macOS the window then stops reporting system changes).
fn title_bar(choice: &str) -> Cmd {
    Cmd::TitleBar(match choice {
        "dark" => Some(true),
        "light" => Some(false),
        _ => None,
    })
}

/// The system turned light or dark: a window on the System theme follows it at once.
fn follow_system_theme(app: &mut App, theme: SystemTheme, cx: &mut Cx) {
    let dark = theme == SystemTheme::Dark;
    if app.theme != "system" || dark == theme::is_dark() {
        return;
    }
    theme::set_dark(dark);
    let _ = app.tx.send(title_bar("system"));
    rebuild(app, cx);
}

pub(crate) static STARTED: OnceLock<(Shared, Sender<Cmd>)> = OnceLock::new();

/// `agentsignals mcp`: see `mcp::bridge`.
pub fn mcp_bridge() {
    mcp::bridge();
}

/// `agentsignals hook`: see `mcp::hook`.
pub fn hook(kind: &str) {
    mcp::hook(kind);
}

/// `agentsignals type <pid>`: see `platform::type_into`.
#[cfg(windows)]
pub fn type_here(pid: &str) -> i32 {
    platform::type_here(pid)
}

/// `agentsignals watch-inbox`: see `mcp::watch_inbox`.
pub fn watch_inbox(args: &[String]) {
    mcp::watch_inbox(args);
}

/// While the setting is on, the PC's memory and CPU use in the window title, every 3 seconds; the
/// plain title again when it goes off. One system call each, the title set only when it changes.
fn usage_in_title(shared: Shared) {
    std::thread::spawn(move || {
        let mut prev = None;
        let mut shown = String::new();
        loop {
            let title = if shared.lock().unwrap().show_usage {
                match platform::system_usage(&mut prev) {
                    Some((ram, cpu)) => format!("{} · RAM {ram:.0}% · CPU {cpu:.0}%", window_title()),
                    None => window_title().to_string(),
                }
            } else {
                prev = None;
                window_title().to_string()
            };
            if title != shown && platform::set_title(&title) {
                shown = title;
            }
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
    });
}

pub fn run() {
    // A release build has no console: a panic would vanish with the process. Keep it in a file.
    std::panic::set_hook(Box::new(|info| {
        let text = format!("--- {} ms\n{info}\n{}\n", state::now_ms(), std::backtrace::Backtrace::force_capture());
        let _ = std::fs::create_dir_all(state::data_dir());
        let log = std::fs::OpenOptions::new().create(true).append(true).open(state::data_dir().join("crash.log"));
        let _ = log.and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()));
    }));
    let Some(listener) = http::bind().or_else(http::take_over) else {
        // Already running: wave from the running one instead. An older one that cannot be asked to
        // close, or another program on the port: say so, never quit without a word.
        if http::older_running() {
            platform::error_box(tr("An older version of Agent Signals is still running. Quit it, then open this version again."));
        } else if !http::poke_running() {
            platform::error_box(&trf("Agent Signals cannot start: another program uses port {port}, which the app needs for its API. Close that program and start Agent Signals again.",
                &[("port", &http::PORT.to_string())],
            ));
        }
        return;
    };
    let shared: Shared = Arc::new(Mutex::new(State::load()));
    let tx = worker::start(shared.clone());
    usage_in_title(shared.clone());
    http::start(listener, shared.clone(), tx.clone());
    update::start(shared.clone());
    look_for_pictures(shared.clone());
    // The Agent map's past week.
    std::thread::spawn(|| {
        hub::mailbox::report_all();
        traffic::read_names();
    });
    // `agentsignals mcp` by name, for agents' clients.
    std::thread::spawn(|| {
        if let Err(e) = platform::install_command() {
            eprintln!("agentsignals command: {e}");
        }
    });
    let _ = STARTED.set((shared, tx));
    open_window();
}

/// `agentsignals --version`, `--help`, or an argument it does not know: said in the terminal.
pub fn say_usage(argument: &str) {
    // A release build has no console of its own: it speaks in the one it was started from.
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::System::Console::AttachConsole(windows::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
    let version = concat!("Agent Signals ", env!("CARGO_PKG_VERSION"));
    let usage = "agentsignals                       opens the window\n\
                 agentsignals demo                  opens it with invented agents\n\
                 agentsignals mcp                   MCP server on standard input and output\n\
                 agentsignals watch-inbox <name>    waits for messages to a session\n\
                 agentsignals --version             says the version";
    match argument {
        "--version" | "-V" | "version" => println!("{version}"),
        "--help" | "-h" | "help" => println!("{version}\n\n{usage}"),
        _ => {
            eprintln!("Unknown argument: {argument}\n\n{usage}");
            std::process::exit(2);
        }
    }
}

/// `agentsignals demo`: the window with invented agents, for a look at the Agent map or a film of it.
pub fn run_demo() {
    state::DEMO.store(true, std::sync::atomic::Ordering::SeqCst);
    let shared: Shared = Arc::new(Mutex::new(State::load()));
    let (tx, commands) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for command in commands {
            match command {
                Cmd::Resize(size) => platform::resize_window(size.width, size.height),
                Cmd::TitleBar(dark) => platform::set_title_bar(dark),
                _ => {}
            }
        }
    });
    demo::start(&shared);
    let _ = STARTED.set((shared, tx));
    open_window();
}

/// Finds out which sessions have pictures, for the icon in their rows.
fn look_for_pictures(shared: Shared) {
    std::thread::spawn(move || {
        loop {
            // The open ones first; the closed ones stand on the map too.
            let sessions: Vec<(String, bool)> = {
                let st = shared.lock().unwrap();
                st.sessions.iter().map(|s| (s.transcript_id().to_string(), s.codex)).chain(st.inactive.iter().map(|s| (s.id.clone(), s.codex))).collect()
            };
            if pictures::look(&sessions) {
                shared.lock().unwrap().version += 1;
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    });
}

fn open_window() {
    drawnui::run_sized(window_title(), 380.0, 640.0, || {
        let (shared, tx) = STARTED.get().unwrap().clone();
        { let st = shared.lock().unwrap(); theme::set(&st.theme); i18n::set(&st.language); }
        let app = App {
            shared,
            tx,
            seen: u64::MAX,
            ticking: false,
            now: 0,
            sessions: Vec::new(),
            rules: Vec::new(),
            events: Vec::new(),
            notes: HashMap::new(),
            muted: false,
            reopen: Vec::new(),
            session_key: (Vec::new(), Vec::new()),
            inactive: Vec::new(),
            tints: HashMap::new(),
            pinned: Default::default(),
            groups: Vec::new(),
            group: 0,
            tabs: Default::default(),
            unseen: Default::default(),
            tasks: Default::default(),
            asks: Default::default(),
            waits: Default::default(),
            hovered: None,
            shell: Handle::default(),
            route: String::new(),
            filter: String::new(),
            filter_editor: Handle::default(),
            answers_editor: Handle::default(),
            settings_scroll: Handle::default(),
            topmost: false,
            theme: String::new(),
            language: String::new(),
            detect_questions: true,
            check_updates: true,
            allow_start: false,
            deliver_hooks: hooks::installed(),
            deliver_codex_hooks: hooks::codex_installed(),
            permission_hook: hooks::permission_installed(),
            wake_codex: false,
            wake_claude: true,
            connect_seen: true,
            connecting: false,
            connect_note: String::new(),
            connect_banner: false,
            show_usage: false,
            start_mode: String::new(),
            reopen_home_in: String::new(),
            start_at_login: false,
            settings_note: String::new(),
            bad_folder: false,
            pins: Vec::new(),
            answers: None,
            answers_list: Handle::default(),
            update: None,
            skipped_update: String::new(),
            update_check: Default::default(),
            install: update::Install::Idle,
            root: Handle::default(),
            session_stack: Handle::default(),
            menu: None,
            popup: None,
            button: MouseButton::Left,
            clicked: None,
            size: Size::default(),
            gallery: Default::default(),
            chat: Default::default(),
            convo: Default::default(),
            prompts: Default::default(),
            map: Default::default(),
        };
        Box::new(
            ui(app)
                .background(hex(pal().bg))
                .on_canvas_resized(|app, size, cx| {
                    app.size = size;
                    map::fit(app, cx);
                    if !std::mem::replace(&mut app.ticking, true) {
                        let _ = app.tx.send(Cmd::WindowReady);
                        let choice = app.shared.lock().unwrap().theme.clone();
                        let _ = app.tx.send(title_bar(&choice));
                        tick(app, cx);
                    }
                }),
        )
    });
}

/// The session menu and the tint palette take the keyboard as native menus do. Nothing here picks
/// an item: the items would write the app's real rules and settings files.
#[cfg(test)]
mod menu_keys {
    use super::*;
    use drawnui::testing::Headless;

    pub(crate) fn host(rules: Vec<Rule>) -> Headless<App> {
        host_at(rules, 1.0)
    }

    /// The window at so many pixels a point.
    pub(crate) fn host_at(rules: Vec<Rule>, scale: f32) -> Headless<App> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::mem::forget(rx);
        let app = App {
            shared: Arc::new(Mutex::new(State::default())),
            tx,
            seen: 0,
            ticking: true,
            now: 0,
            sessions: Vec::new(),
            rules,
            events: Vec::new(),
            notes: HashMap::new(),
            muted: false,
            reopen: Vec::new(),
            session_key: (Vec::new(), Vec::new()),
            inactive: Vec::new(),
            tints: HashMap::new(),
            pinned: Default::default(),
            groups: Vec::new(),
            group: 0,
            tabs: Default::default(),
            unseen: Default::default(),
            tasks: Default::default(),
            asks: Default::default(),
            waits: Default::default(),
            hovered: None,
            shell: Handle::default(),
            route: String::new(),
            filter: String::new(),
            filter_editor: Handle::default(),
            answers_editor: Handle::default(),
            settings_scroll: Handle::default(),
            topmost: false,
            theme: String::new(),
            language: String::new(),
            detect_questions: true,
            check_updates: true,
            allow_start: false,
            deliver_hooks: hooks::installed(),
            deliver_codex_hooks: hooks::codex_installed(),
            permission_hook: hooks::permission_installed(),
            wake_codex: false,
            wake_claude: true,
            connect_seen: true,
            connecting: false,
            connect_note: String::new(),
            connect_banner: false,
            show_usage: false,
            start_mode: String::new(),
            reopen_home_in: String::new(),
            start_at_login: false,
            settings_note: String::new(),
            bad_folder: false,
            pins: Vec::new(),
            answers: None,
            answers_list: Handle::default(),
            update: None,
            skipped_update: String::new(),
            update_check: Default::default(),
            install: update::Install::Idle,
            root: Handle::default(),
            session_stack: Handle::default(),
            menu: None,
            popup: None,
            button: MouseButton::Left,
            clicked: None,
            size: Size::default(),
            gallery: Default::default(),
            chat: Default::default(),
            convo: Default::default(),
            prompts: Default::default(),
            map: Default::default(),
        };
        let mut host = Headless::new(ui(app), (600.0 * scale) as i32, (600.0 * scale) as i32, scale);
        host.ui.set_keyboard_navigation(true);
        host.ui.set_accessibility_enabled(true);
        host.settle();
        host
    }

    /// A theme or language change rebuilds the window and keeps the screen that was open.
    #[test]
    fn rebuild_keeps_the_open_screen() {
        let mut host = host(Vec::new());
        let shell = host.ui.state.shell;
        host.ui.tree.cx().go_to(shell, "settings", false);
        host.settle();
        assert_eq!(host.ui.state.route, "settings");
        rebuild(&mut host.ui.state, &mut host.ui.tree.cx());
        host.settle();
        host.frame_after(500.0);
        host.settle();
        let heading = host.ui.accessibility_nodes().iter().any(|n| n.role == Aria::DIALOG && n.label == "Settings");
        assert!(heading && host.ui.state.route == "settings");
    }

    /// On the System theme the window follows the system turning light or dark while it runs, and
    /// keeps the screen that was open; a chosen theme stays as it is.
    #[test]
    fn follows_the_system_theme() {
        let mut host = host(Vec::new());
        host.ui.state.theme = "system".into();
        theme::set_dark(true);
        let shell = host.ui.state.shell;
        host.ui.tree.cx().go_to(shell, "settings", false);
        host.settle();
        host.system_theme(SystemTheme::Light);
        host.settle();
        host.frame_after(500.0);
        host.settle();
        assert!(!theme::is_dark());
        assert_eq!(host.ui.state.route, "settings");
        host.ui.state.theme = "light".into();
        host.system_theme(SystemTheme::Dark);
        host.settle();
        assert!(!theme::is_dark(), "a chosen theme does not follow the system");
    }

    fn focused(host: &Headless<App>) -> String {
        let id = host.ui.accessibility_focused();
        host.ui.accessibility_nodes().iter().find(|n| Some(n.control) == id).map_or(String::new(), |n| n.label.clone())
    }

    fn key(host: &mut Headless<App>, key: &str) -> String {
        host.press_key(key);
        host.settle();
        focused(host)
    }

    fn open(host: &mut Headless<App>) {
        let menu = Menu { name: "api".into(), pid: 0, closed: None, at: Point::new(20.0, 20.0), confirm: false, modes: false };
        open_menu(&mut host.ui.state, &mut host.ui.tree.cx(), menu);
        host.ui.state_changed();
        host.settle();
    }

    /// The Answers screen lists the entries, a search narrows them, a click shows one in full.
    #[test]
    fn last_answers_panel() {
        let mut host = host(Vec::new());
        let list = vec![
            answers::Answer { question: "where are the logs?".into(), answer: "In C:\\logs, one file a day.".into(), at_ms: 0 },
            answers::Answer { question: "how do I deploy?".into(), answer: "Run dev/deploy.ps1 from the repo.".into(), at_ms: 0 },
        ];
        host.ui.state.answers = Some(AnswersView { id: "a".into(), name: "api".into(), live: true, list: Some(Ok(list)), filter: String::new(), shown: Vec::new(), open: None, menu: None, copied: false });
        // The screen comes up as the menu's Answers brings it: pushed on the shell.
        let shell = host.ui.state.shell;
        host.ui.tree.cx().go_to(shell, "answers", false);
        host.settle();
        fill_answers(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        host.settle();
        let has = |host: &Headless<App>, role: &str, label: &str| host.ui.accessibility_nodes().iter().any(|n| n.role == role && n.label == label);
        let (logs, deploy) = ("In C:\\logs, one file a day. Question: where are the logs?", "Run dev/deploy.ps1 from the repo. Question: how do I deploy?");
        assert!(has(&host, Aria::BUTTON, logs) && has(&host, Aria::BUTTON, deploy));

        // A right click on an entry opens its menu, never the answer.
        let at = host.ui.accessibility_nodes().iter().find(|n| n.label == logs).map(|n| n.rect.center()).unwrap();
        assert!(host.right_click(at.x, at.y));
        let view = host.ui.state.answers.as_ref().unwrap();
        assert_eq!((view.open, view.menu), (None, Some(0)), "menu for the entry, nothing opened");
        assert!(host.ui.state.popup.is_some());

        host.ui.state.answers.as_mut().unwrap().filter = "deploy".into();
        fill_answers(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        host.settle();
        assert!(!has(&host, Aria::BUTTON, logs) && has(&host, Aria::BUTTON, deploy));

        host.ui.state.answers.as_mut().unwrap().open = Some(1);
        host.ui.state_changed();
        host.settle();
        assert!(has(&host, Aria::TEXT, "Run dev/deploy.ps1 from the repo."));
        assert!(has(&host, Aria::BUTTON, "Back") && has(&host, Aria::BUTTON, "Copy") && has(&host, Aria::BUTTON, "Pin") && has(&host, Aria::BUTTON, "Go to session"));

        // A pinned answer comes first and says so; the button turns into Unpin. (Pins set in the
        // window's state only: the Pin button would write the real pins.json.)
        host.ui.state.pins = vec![state::Pin { session: "a".into(), question: "how do I deploy?".into(), answer: "Run dev/deploy.ps1 from the repo.".into(), at_ms: 0 }];
        host.ui.state.answers.as_mut().unwrap().filter = String::new();
        fill_answers(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        host.settle();
        assert_eq!(host.ui.state.answers.as_ref().unwrap().shown, [1, 0], "the pinned one first");
        assert!(has(&host, Aria::BUTTON, "Unpin"));
        host.ui.state.answers.as_mut().unwrap().open = None;
        host.ui.state_changed();
        host.settle();
        assert!(has(&host, Aria::BUTTON, "Pinned. Run dev/deploy.ps1 from the repo. Question: how do I deploy?"));
    }

    /// Settings says what "Check now" found. SETTINGS_PNG keeps pictures.
    #[test]
    fn check_now_says_what_it_found() {
        let mut host = host(Vec::new());
        host.resize(520, 1900);
        host.ui.state.size = Size::new(520.0, 1900.0);
        open_settings(&mut host.ui.state, &mut host.ui.tree.cx());
        let newer = update::Update { version: "9.9.9".into(), url: "https://example.invalid".into() };
        let newest = concat!("Version ", env!("CARGO_PKG_VERSION"), " is the newest");
        for (check, found, says) in [
            (update::Check::Asking, None, "Asking GitHub…"),
            (update::Check::NoAnswer, None, "GitHub did not answer. Try again later."),
            (update::Check::Done, None, newest),
            (update::Check::Done, Some(newer), "Agent Signals 9.9.9 is available"),
        ] {
            host.ui.state.update_check = check;
            host.ui.state.update = found;
            host.ui.state_changed();
            host.settle();
            let nodes = host.ui.accessibility_nodes();
            assert!(nodes.iter().any(|n| n.role == Aria::BUTTON && n.label == "Check now" && n.can_interact));
            assert!(nodes.iter().any(|n| n.label == says), "{says}");
            if let Ok(folder) = std::env::var("SETTINGS_PNG") {
                host.save_png(&format!("{folder}/check-{}.png", says.len()));
            }
        }
    }

    #[test]
    fn escape_empties_the_filter() {
        let mut host = host(Vec::new());
        let field = host.ui.state.filter_editor;
        for _ in 0..2 {
            host.ui.tree.cx().focus(Some(field.id()));
            host.frame_after(16.0);
            host.type_text("api");
            assert_eq!(host.ui.state.filter, "api");
            host.press_key("Escape");
            host.frame_after(16.0);
            assert!(host.ui.state.filter.is_empty());
        }
    }

    /// The filter: every word somewhere in the fields, ignoring case.
    #[test]
    fn filter_words() {
        assert!(matches_filter("", &["api"]));
        assert!(matches_filter("API serv", &["api-server", "C:\\Work"]));
        assert!(matches_filter("work api", &["api-server", "C:\\Work"]));
        assert!(!matches_filter("api zzz", &["api-server", "C:\\Work"]));
    }

    #[test]
    fn menus_work_from_the_keyboard() {
        let mut host = host(Vec::new());
        open(&mut host);
        assert_eq!(focused(&host), "Pin to top", "the menu opens on its first item");
        assert_eq!(key(&mut host, "ArrowDown"), "Move to group");
        // Its submenu opens beside it and closes alone; the filter keeps its text.
        host.ui.state.filter = "x".into();
        for (open, close) in [("ArrowRight", "ArrowLeft"), ("Enter", "Escape")] {
            assert_eq!(key(&mut host, open), "General");
            assert_eq!(key(&mut host, "ArrowDown"), "New group");
            assert_eq!(key(&mut host, close), "Move to group", "{close}");
        }
        host.ui.state.filter.clear();
        assert_eq!(key(&mut host, "ArrowDown"), "Copy name");
        assert_eq!(key(&mut host, "ArrowDown"), "Chat");
        assert_eq!(key(&mut host, "ArrowUp"), "Copy name");

        open_palette(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        host.settle();
        assert_eq!(focused(&host), "None", "the palette opens on the current tint");
        assert_eq!(key(&mut host, "ArrowRight"), "Orange");

        // A newer release shows the update banner, read out with its version.
        host.ui.state.update = Some(update::Update { version: "9.9.9".into(), url: "https://example.invalid".into() });
        host.ui.state_changed();
        host.settle();
        let nodes = host.ui.accessibility_nodes();
        assert!(nodes.iter().any(|n| n.label == "Agent Signals 9.9.9 is available"));
        for name in ["Update and restart", "Later"] {
            assert!(nodes.iter().any(|n| n.role == Aria::BUTTON && n.label == name && n.can_interact), "{name} is a button");
        }

        // A signal that is on is not a current choice: the menu still opens on its first item.
        let say: Rule = serde_json::from_str(r#"{"session":"api","on":"finished","say":"{name} finished"}"#).unwrap();
        let mut host = self::host(vec![say]);
        open(&mut host);
        assert_eq!(focused(&host), "Pin to top");

        // A window lower than the menu: its last line scrolls into view.
        let mut host = self::host(Vec::new());
        host.resize(600, 320);
        host.settle();
        open(&mut host);
        let last = key(&mut host, "End");
        assert_eq!(last, "Close session");
        let line = host.ui.accessibility_nodes().into_iter().find(|n| n.label == last).unwrap().rect;
        assert!(line.top >= 0.0 && line.bottom <= 320.0, "{line:?}");
    }
}
