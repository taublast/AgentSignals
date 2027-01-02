//! The Agent map: who sends messages to whom through Agent Signals, live. It opens at the right of
//! the list and makes the window wider for it. A click on an agent, on the map or in the list, puts
//! it in the middle with everybody it talks to around it. Below the picture (`graph.rs`), the
//! messages themselves, newest first.

use super::*;
use crate::graph::{Agent, Arrow, CARD_WIDTH, Flight, Graph, Kind, ORB, ORB_MIDDLE, Part, Scene, Skin, WORDS_MS};
use crate::traffic::{self, Talk};
use drawnui::{FrameTick, downcast_state};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

/// How long agents take to their new places.
const GLIDE_MS: f64 = 650.0;
/// Under this the panel has no room beside the list and takes the whole window.
const MIN_WIDTH: f32 = 320.0;
/// Messages the list under the map shows at most.
const MAX_ROWS: usize = 300;
/// A message of the list, its sides named.
#[derive(Clone, Debug)]
struct Line {
    talk: Talk,
    from: (String, String, Kind),
    to: (String, String, Kind),
}

/// What stands at the right of the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    None,
    Map,
    Pictures,
    Chat,
    Help,
}

impl Side {
    /// What the window gets wider by.
    fn width(self) -> f32 {
        match self {
            Side::None => 0.0,
            Side::Map | Side::Pictures | Side::Chat => 780.0,
            Side::Help => 460.0,
        }
    }
}

pub struct MapState {
    pub side: Side,
    /// The window's width before the panel opened.
    before: f32,
    /// The list's width while the map is beside it.
    list_width: f32,
    /// When the panel last opened or closed.
    opened_at: u64,
    hours: u64,
    /// The agent in the middle (its key, its name, its program), with its own messages only.
    /// The same one is marked in the list and has its attachments shown; it stays while all is closed.
    selected: Option<(String, String, Kind)>,
    /// The session that was chosen, of several with one name: the name in lower case and its id.
    pub wanted: Option<(String, String)>,
    /// Its messages were not read yet: a longer time is tried when they are.
    seek: bool,
    /// The attachments stand in the map's place, and lead back to it.
    kept: bool,
    /// The pictures under the map.
    pub thumbs: Vec<gallery::Thumb>,
    /// The agent and the message under the mouse, and the message shown in full.
    hovered: Option<String>,
    hovered_line: Option<String>,
    expanded: Option<String>,
    /// How high an open message can be: as the list has room for, under its names.
    room: std::cell::Cell<f32>,
    /// The scroll around the messages.
    list: Handle<SkiaScroll>,
    /// The messages that came since the map opened, all of which flew once.
    flown: HashSet<Arc<str>>,
    /// What the scene was made from.
    seen: (u64, u64, u64, u64, usize, Option<String>, bool),
    total: usize,
    /// How many of them went through Agent Signals.
    ours: usize,
    agents_total: usize,
    lines: Vec<Line>,
    /// Session ids and what they were called, kept when a session leaves the list.
    names: HashMap<String, (String, Kind)>,
    scene: Rc<RefCell<Scene>>,
    pub grid: Handle<SkiaLayout>,
    shell: Handle<SkiaShell>,
    pub panel: Handle<SkiaShape>,
    /// The picture's three layers; the cards are in the last.
    back: Handle<Graph>,
    web: Handle<Graph>,
    graph: Handle<Graph>,
    feed: Handle<SkiaLayout>,
    /// The agents the cards were built for; the one in the middle can be larger.
    cards: Vec<(String, Kind, bool)>,
}

impl MapState {
    pub fn skin(&self) -> Skin {
        self.scene.borrow().skin
    }

    pub fn wear(&mut self, skin: Skin) {
        self.scene.borrow_mut().skin = skin;
    }

    pub fn selected_key(&self) -> Option<String> {
        self.selected.as_ref().map(|s| s.0.clone())
    }

    /// Whether a message the list shows was read.
    pub fn has_read(&self, id: &str) -> bool {
        self.lines.iter().any(|l| *l.talk.id == *id && l.talk.read)
    }

    /// Whether the attachments were opened from the map, which comes back after them.
    pub fn waits(&self) -> bool {
        self.kept
    }

    /// Whether a click on this session in the list puts it in the middle.
    pub fn offers(&self, name: &str) -> bool {
        self.side == Side::Map && self.selected.as_ref().is_none_or(|s| s.0 != name.to_lowercase())
    }
}

impl Default for MapState {
    fn default() -> Self {
        Self {
            side: Side::None,
            before: 0.0,
            list_width: 380.0,
            opened_at: 0,
            hours: 24,
            selected: None,
            wanted: None,
            seek: false,
            kept: false,
            thumbs: Vec::new(),
            hovered: None,
            hovered_line: None,
            expanded: None,
            room: Default::default(),
            list: Handle::default(),
            flown: HashSet::new(),
            seen: Default::default(),
            total: 0,
            ours: 0,
            agents_total: 0,
            lines: Vec::new(),
            names: HashMap::new(),
            scene: Default::default(),
            grid: Handle::default(),
            shell: Handle::default(),
            panel: Handle::default(),
            back: Handle::default(),
            web: Handle::default(),
            graph: Handle::default(),
            feed: Handle::default(),
            cards: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------- the window

/// The window's content: the list's shell and, while it is open, the map at its right.
pub fn beside(app: &mut App, shell: Build<SkiaShell>) -> Build<SkiaLayout> {
    app.map.cards.clear();
    app.map.seen = Default::default();
    let shell = shell.assign(&mut app.map.shell);
    let mut grid = Handle::default();
    let built = SkiaGrid::new().fill().background_color(hex(pal().bg)).column_definitions("*, 0").row_definitions("*").column_spacing(0).row_spacing(0).assign(&mut grid);
    app.map.grid = grid;
    if app.map.side == Side::None {
        return built.children((shell,));
    }
    let list = app.map.list_width;
    let panel = side_panel(app);
    built.column_definitions(vec![GridLength::Absolute(list), GridLength::STAR]).children((shell, panel))
}

/// The header's button: opens the map, or closes the panel at the right, whatever it shows.
pub fn toggle(app: &mut App, cx: &mut Cx) {
    show(app, cx, if is_open(app) { app.map.side } else { Side::Map });
}

/// The map, attachments or a chat are at the right of the list; the help has a button of its own.
pub fn is_open(app: &App) -> bool {
    !matches!(app.map.side, Side::None | Side::Help)
}

/// Shows the map, a session's pictures or the help at the right of the list, in place of another; the one that is
/// already there closes, and the window gets its old size back.
pub fn show(app: &mut App, cx: &mut Cx, side: Side) {
    let side = if app.map.side == side { Side::None } else { side };
    let was = std::mem::replace(&mut app.map.side, side);
    let now = state::now_ms();
    if was == Side::None {
        // Two quick presses: the window is still on its way back, its size now is not its own.
        if now.saturating_sub(app.map.opened_at) > 1000 {
            app.map.before = app.size.width;
        }
        app.map.list_width = app.map.before.clamp(300.0, 520.0);
    } else {
        cx.remove(app.map.panel);
    }
    if was == Side::Map {
        app.map.cards.clear();
        app.map.seen = Default::default();
        app.map.lines.clear();
        app.map.flown.clear();
        app.map.kept = matches!(side, Side::Pictures | Side::Chat);
        app.map.hovered = None;
        app.map.hovered_line = None;
        app.map.thumbs.clear();
        chat::left(app);
        let skin = app.map.skin();
        app.map.scene.take();
        app.map.wear(skin);
        if side != Side::Pictures {
            gallery::left(app);
        }
    }
    if was == Side::Pictures {
        app.map.kept = false;
        if side == Side::Map {
            gallery::shrink(app);
        } else {
            gallery::left(app);
        }
    }
    if was == Side::Chat {
        app.map.kept = false;
        convo::left(app);
    }
    traffic::follow(side == Side::Map || app.map.waits());
    app.map.opened_at = now;
    let before = app.map.before;
    if side == Side::None {
        let _ = app.tx.send(Cmd::Resize(before));
    } else {
        // Only the width: the height is the user's.
        let _ = app.tx.send(Cmd::Resize((before + side.width()).max(app.size.width)));
        let panel = side_panel(app);
        cx.add_child(app.map.grid, panel);
        // The cards and the list are filled once the panel is in the window; a window that could
        // not grow gives the panel all its room.
        cx.after(app.root, 30.0, |app: &mut App, cx| widen(app, cx));
    }
    // A window that did not get the asked width.
    cx.after(app.root, 900.0, |app: &mut App, cx| fit(app, cx));
    fit(app, cx);
}

/// Escape: everybody again, or the help closes.
pub fn escape(app: &mut App, cx: &mut Cx) -> bool {
    match app.map.side {
        Side::Map if app.map.selected.is_some() => select(app, cx, None),
        Side::Pictures => gallery::escape(app, cx),
        Side::Chat => convo::leave(app, cx),
        Side::Help => show(app, cx, Side::Help),
        _ => return false,
    }
    true
}

fn side_panel(app: &mut App) -> Build<SkiaShape> {
    match app.map.side {
        Side::Map => panel(app),
        Side::Pictures => gallery::panel(app),
        Side::Chat => convo::panel(app),
        _ => help(app),
    }
}

/// The help: its title and Close, then the page.
fn help(app: &mut App) -> Build<SkiaShape> {
    SkiaShape::new()
        .column(1)
        .fill()
        .background_color(hex(pal().bg))
        .accessibility_role(Aria::REGION)
        .accessibility_label(tr("Help"))
        .assign(&mut app.map.panel)
        .children(SkiaGrid::new().fill().column_definitions("1, *").row_definitions("Auto, *").row_spacing(0).column_spacing(0).children((
            SkiaShape::new().fill().row_span(2).background_color(hex(pal().border)),
            SkiaGrid::new().column(1).fill_x().column_definitions("*, Auto").padding((16, 12, 10, 6)).children((
                label(tr("Help"), 16).text_color(hex(pal().text)).vertical_options(LayoutOptions::Center).accessibility_role(Aria::HEADING),
                icon_button(icons::X, tr("Close the help"), "", |app, cx| show(app, cx, Side::Help)).column(1),
            )),
            help_page().column(1).row(1).margin((16, 0, 4, 0)),
        )))
}

/// Shares the window between the list and the map.
pub fn fit(app: &mut App, cx: &mut Cx) {
    let map = &app.map;
    let opening = state::now_ms().saturating_sub(map.opened_at) < 800;
    // Closed, and the window still has the panel's width: the list keeps its own until the window is small again.
    let open = map.side != Side::None || opening && app.size.width > map.before + 1.0;
    let list = !open || opening || app.size.width >= map.list_width + MIN_WIDTH;
    if let Some(mut grid) = cx.get_mut(map.grid) {
        grid.set_column_definitions(match (open, list) {
            (false, _) => vec![GridLength::STAR, GridLength::Absolute(0.0)],
            (true, true) => vec![GridLength::Absolute(map.list_width), GridLength::STAR],
            (true, false) => vec![GridLength::Absolute(0.0), GridLength::STAR],
        });
    }
    if let Some(mut shell) = cx.get_mut(map.shell) {
        shell.set_is_visible(list);
    }
    refresh(app, cx);
}

// ---------------------------------------------------------------- the messages

/// Who a message names: its key, its name to show, its program.
fn who(app: &App, talk_name: &str, direct: bool, pretty: &HashMap<String, String>) -> (String, String, Kind) {
    let named = |name: String, kind: Kind| (name.to_lowercase(), name, kind);
    if talk_name == hub::USER {
        return (hub::USER.to_string(), tr("You").to_string(), Kind::You);
    }
    if traffic::is_id(talk_name) {
        if let Some((name, kind)) = app.map.names.get(talk_name) {
            return named(name.clone(), *kind);
        }
        return named(traffic::short(talk_name), Kind::Claude);
    }
    // An outside agent's mailbox has its name in lower case: as it writes it itself, when it wrote.
    let name = match talk_name.strip_prefix("agent-") {
        Some(plain) => pretty.get(plain).cloned().unwrap_or_else(|| plain.to_string()),
        None => talk_name.to_string(),
    };
    let known = app.map.names.values().find(|(n, _)| n.eq_ignore_ascii_case(&name)).map(|(_, k)| *k);
    // Only Claude Code sessions have Claude Code's messages.
    named(name, known.unwrap_or(if direct { Kind::Claude } else { Kind::Other }))
}

/// Makes the scene again when messages, sessions or what is chosen changed; new messages fly.
pub fn refresh(app: &mut App, cx: &mut Cx) {
    if app.map.side != Side::Map || cx.find::<Graph>(app.map.graph).is_none() {
        return;
    }
    if app.map.seek && !traffic::loading() {
        return widen(app, cx);
    }
    gallery::follow_map(app, cx);
    chat::follow(app, cx);
    let now = state::now_ms();
    // An arrow comes to rest on time, not with the next message.
    let rests = {
        let mut scene = app.map.scene.borrow_mut();
        let fresh = |scene: &Scene| scene.arrows.iter().filter(|a| scene.fresh(a)).count();
        let before = fresh(&scene);
        scene.now = now;
        fresh(&scene) != before
    };
    if rests {
        redraw(app, cx, Dirty::DRAW);
    }
    // The minute counts too: messages get older than the chosen time.
    let room = room(app);
    let key = (traffic::version(), app.seen, now / 60_000, app.map.hours, room, app.map.selected.as_ref().map(|s| s.0.clone()), traffic::loading());
    if key == app.map.seen {
        return;
    }
    // Another number of agents, another one in the middle: they take their places anew.
    let anew = room != app.map.seen.4 || key.5 != app.map.seen.5;
    app.map.seen = key;
    for s in &app.sessions {
        app.map.names.insert(s.transcript_id().to_string(), (s.name.clone(), if s.codex { Kind::Codex } else { Kind::Claude }));
    }
    for s in &app.inactive {
        app.map.names.entry(s.id.clone()).or_insert_with(|| (s.label.clone(), if s.codex { Kind::Codex } else { Kind::Claude }));
    }
    let talks = traffic::since(now.saturating_sub(app.map.hours * 3_600_000));
    for id in talks.iter().flat_map(|t| [&t.from, &t.to]).filter(|id| traffic::is_id(id)) {
        if !app.map.names.contains_key(&**id) && let Some((name, codex)) = traffic::forgotten(id) {
            app.map.names.insert(id.to_string(), (name, if codex { Kind::Codex } else { Kind::Claude }));
        }
    }
    let pretty: HashMap<String, String> = talks.iter().filter(|t| !traffic::is_id(&t.from)).map(|t| (mailbox_name(&t.from), t.from.to_string())).collect();
    let mut seen: HashMap<Arc<str>, (String, String, Kind)> = HashMap::new();
    let mut lines: Vec<Line> = Vec::with_capacity(talks.len());
    for talk in talks {
        let mut side = |name: &Arc<str>| seen.entry(name.clone()).or_insert_with(|| who(app, name, talk.direct, &pretty)).clone();
        let (from, to) = (side(&talk.from), side(&talk.to));
        // A message without a sender has nobody to draw it from.
        if !from.0.is_empty() {
            lines.push(Line { talk, from, to });
        }
    }
    let mut flights = Vec::new();
    for l in lines.iter().filter(|l| l.talk.at_ms > app.map.opened_at) {
        if app.map.flown.insert(l.talk.id.clone()) {
            let words: String = md::gist(&l.talk.text, 20);
            let words = if words.chars().count() > 44 { words.chars().take(43).collect::<String>() + "…" } else { words };
            flights.push(Flight { from: l.from.0.clone(), to: l.to.0.clone(), words, start: 0.0 });
        }
    }

    let selected = app.map.selected.clone();
    // With one in the middle: its own messages, and those its partners send each other as quiet arrows.
    let mut partners: HashSet<String> = HashSet::new();
    if let Some((key, ..)) = &selected {
        for l in lines.iter().filter(|l| l.from.0 == *key || l.to.0 == *key) {
            partners.extend([l.from.0.clone(), l.to.0.clone()]);
        }
        partners.insert(key.clone());
        lines.retain(|l| partners.contains(&l.from.0) && partners.contains(&l.to.0));
    }
    let own = |l: &Line| selected.as_ref().is_none_or(|(key, ..)| l.from.0 == *key || l.to.0 == *key);
    let (mut agents, arrows) = tally(&lines, own);
    if let Some((key, name, kind)) = &selected {
        match agents.iter().position(|a| a.key == *key) {
            Some(at) => agents[..=at].rotate_right(1),
            None => agents.insert(0, Agent { key: key.clone(), name: name.clone(), kind: *kind, state: None, works: false, sent: 0, received: 0, unread: 0 }),
        }
    }
    lines.retain(own);
    app.map.agents_total = agents.len();
    app.map.total = lines.len();
    app.map.ours = lines.iter().filter(|l| !l.talk.direct).count();
    let old: Vec<String> = if anew { Vec::new() } else { app.map.cards.iter().map(|c| c.0.clone()).collect() };
    let (mut agents, arrows) = ring(agents, arrows, &old, room);
    for a in &mut agents {
        let session = app.sessions.iter().find(|s| s.name.to_lowercase() == a.key);
        a.state = session.map(|s| status_color(&s.status));
        a.works = session.is_some_and(|s| s.status == "busy");
    }
    let skin = app.map.skin();
    // Only the chosen one stands in the middle: a busy one there would look chosen.
    let middle = selected.is_some();
    let cards: Vec<_> = agents.iter().enumerate().map(|(i, a)| (a.key.clone(), a.kind, i == 0 && middle)).collect();
    let moved = cards != app.map.cards;
    {
        let mut scene = app.map.scene.borrow_mut();
        scene.flights.append(&mut flights);
        // A burst: the last ones are enough to follow.
        let extra = scene.flights.len().saturating_sub(8);
        scene.flights.drain(..extra);
        scene.agents = agents;
        scene.arrows = arrows;
        scene.now = now;
        scene.hub = middle;
        if moved {
            scene.regroup();
        }
    }
    lines.reverse();
    lines.truncate(MAX_ROWS);
    let old = std::mem::replace(&mut app.map.lines, lines);
    news(app, cx, &old);
    if moved {
        // A removed card does not say that the mouse left it.
        app.map.hovered = None;
        cx.clear_children(app.map.graph);
        for (key, kind, middle) in &cards {
            cx.add_child(app.map.graph, card(key.clone(), *kind, *middle, skin));
        }
        app.map.cards = cards;
    }
    light(app, cx);
    animate(app, cx);
    // New arrows have their ways from the layout.
    redraw(app, cx, Dirty::MEASURE);
}

/// Shows the new lines. While a message is open they come above it, and nothing moves under the reader.
fn news(app: &mut App, cx: &mut Cx, old: &[Line]) {
    let (feed, lines) = (app.map.feed, &app.map.lines);
    let first = old.first().filter(|_| app.map.expanded.is_some()).and_then(|o| lines.iter().position(|l| l.talk.id == o.talk.id));
    let Some(first) = first.filter(|n| lines[*n..].iter().zip(old).all(|(l, o)| l.talk.id == o.talk.id)) else {
        return cx.items_reset(feed);
    };
    let kept = lines.len() - first;
    if kept > old.len() {
        return cx.items_reset(feed);
    }
    if kept < old.len() {
        cx.items_removed(feed, kept, old.len() - kept);
    }
    if first > 0 {
        cx.items_inserted(feed, 0, first);
    }
    for (i, (line, before)) in lines[first..].iter().zip(old).enumerate() {
        if line.talk.read != before.talk.read {
            cx.items_changed(feed, first + i);
        }
    }
}

/// Runs the frames while something moves: agents, messages, or a look that is never still.
fn animate(app: &mut App, cx: &mut Cx) {
    let moves = {
        let scene = app.map.scene.borrow();
        !scene.flights.is_empty() || scene.glide < 1.0 || scene.moves()
    };
    if moves {
        cx.stop_frame_loop(app.map.graph);
        cx.start_frame_loop(app.map.graph, fly);
    }
}

/// The room beside the list.
pub fn panel_width(app: &App) -> f32 {
    app.size.width - if app.size.width >= app.map.list_width + MIN_WIDTH { app.map.list_width } else { 0.0 }
}

/// How many agents fit the ring: two neighbours at its top must not touch. The busiest are shown.
fn room(app: &App) -> usize {
    let radius = (panel_width(app) - CARD_WIDTH - 28.0) / 2.0;
    (std::f32::consts::TAU / (CARD_WIDTH / radius.max(CARD_WIDTH)).asin()).clamp(4.0, 20.0) as usize
}

/// How a mailbox file spells an outside agent's name.
fn mailbox_name(name: &str) -> String {
    name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// The agents, busiest first, and the arrows between them. The agents count their `own` messages.
fn tally(lines: &[Line], own: impl Fn(&Line) -> bool) -> (Vec<Agent>, Vec<(String, String, usize, u64)>) {
    let mut agents: HashMap<&str, Agent> = HashMap::new();
    let mut arrows: HashMap<(&str, &str), (usize, u64)> = HashMap::new();
    for l in lines {
        for (side, sends) in [(&l.from, true), (&l.to, false)] {
            let a = agents.entry(&side.0).or_insert_with(|| Agent { key: side.0.clone(), name: side.1.clone(), kind: side.2, state: None, works: false, sent: 0, received: 0, unread: 0 });
            if !own(l) {
                // Counted for the one in the middle only.
            } else if sends {
                a.sent += 1;
            } else {
                a.received += 1;
                a.unread += !l.talk.read as usize;
            }
        }
        let arrow = arrows.entry((&l.from.0, &l.to.0)).or_default();
        arrow.0 += 1;
        arrow.1 = arrow.1.max(l.talk.at_ms);
    }
    let mut agents: Vec<Agent> = agents.into_values().collect();
    agents.sort_by(|a, b| (b.sent + b.received).cmp(&(a.sent + a.received)).then_with(|| a.key.cmp(&b.key)));
    let mut arrows: Vec<_> = arrows.into_iter().map(|((f, t), (n, at))| (f.to_string(), t.to_string(), n, at)).collect();
    arrows.sort();
    (agents, arrows)
}

/// The ring's order: agents that talk most stand side by side. Agents already on the ring keep
/// their order; a new one comes next to the one it talks to most.
fn ring(mut agents: Vec<Agent>, arrows: Vec<(String, String, usize, u64)>, old: &[String], room: usize) -> (Vec<Agent>, Vec<Arrow>) {
    agents.truncate(room);
    let bond = |a: &str, b: &str| arrows.iter().filter(|(f, t, ..)| (f == a && t == b) || (f == b && t == a)).map(|x| x.2).sum::<usize>();
    let mut order: Vec<Agent> = old.iter().filter_map(|k| agents.iter().position(|a| a.key == *k).map(|i| agents.remove(i))).collect();
    if order.is_empty() {
        while !agents.is_empty() {
            // The strongest bond with the last one placed; without any, the busiest one left.
            let next = order.last().map_or(0, |last: &Agent| (0..agents.len()).rev().max_by_key(|&i| bond(&last.key, &agents[i].key)).unwrap_or(0));
            order.push(agents.remove(next));
        }
    } else {
        for a in agents {
            let at = (0..order.len()).max_by_key(|&i| bond(&order[i].key, &a.key)).map_or(0, |i| i + 1);
            order.insert(at, a);
        }
    }
    let place = |key: &str| order.iter().position(|a| a.key == key);
    // A message to oneself has no arrow.
    let arrows = arrows.iter().filter_map(|(f, t, count, last_ms)| Some(Arrow { from: place(f)?, to: place(t)?, count: *count, last_ms: *last_ms })).filter(|a| a.from != a.to).collect();
    (order, arrows)
}

/// What is lit: the arrow of the message under the mouse, else the agent under it, else the
/// chosen agent.
fn redraw(app: &App, cx: &mut Cx, front: Dirty) {
    for (layer, dirty) in [(app.map.back, Dirty::DRAW), (app.map.web, Dirty::DRAW), (app.map.graph, front)] {
        if let Some(mut layer) = cx.get_mut(layer) {
            layer.mark(dirty);
        }
    }
}

fn light(app: &mut App, cx: &mut Cx) {
    {
        let mut scene = app.map.scene.borrow_mut();
        let place = |key: &str| scene.agents.iter().position(|a| a.key == key);
        let line = app.map.hovered_line.as_ref().and_then(|id| app.map.lines.iter().find(|l| *l.talk.id == **id));
        let pair = line.and_then(|l| Some((place(&l.from.0)?, place(&l.to.0)?)));
        let agent = app.map.hovered.as_deref().or(app.map.selected.as_ref().map(|s| s.0.as_str())).and_then(place);
        scene.lit_pair = pair;
        scene.lit = agent;
        scene.rests = pair.is_none() && app.map.hovered.is_none();
    }
    redraw(app, cx, Dirty::DRAW);
}

/// One frame. A look that only breathes takes about 30 frames a second, what flies or glides all.
fn fly(_id: ControlId, time: f64, state: &mut dyn std::any::Any, cx: &mut Cx<'_>) -> FrameTick {
    let app = downcast_state::<App>(state);
    let mut scene = app.map.scene.borrow_mut();
    let glides = scene.glide < 1.0;
    let (busy, alive) = (glides || !scene.flights.is_empty(), scene.moves());
    let since = time - scene.time;
    if busy || since > 30.0 {
        scene.time = time;
        if glides {
            // The first frame after a rest is a long one.
            scene.glide = (scene.glide + (since.clamp(0.0, 33.0) / GLIDE_MS) as f32).min(1.0);
        }
        for (i, f) in scene.flights.iter_mut().filter(|f| f.start == 0.0).enumerate() {
            // One after another, so each is seen.
            f.start = time + i as f64 * 350.0;
        }
        scene.flights.retain(|f| time - f.start < WORDS_MS);
        let layers = [(app.map.back, scene.skin.floats(), Dirty::DRAW), (app.map.web, glides, Dirty::DRAW), (app.map.graph, true, if glides { Dirty::MEASURE } else { Dirty::DRAW })];
        // An image made anew on every frame of a glide costs more than the arrows themselves.
        if let Some(mut web) = cx.get_mut(app.map.web) {
            web.set_use_cache(if glides { CacheType::None } else { CacheType::Image });
        }
        for (layer, _, dirty) in layers.into_iter().filter(|l| l.1) {
            if let Some(mut layer) = cx.get_mut(layer) {
                layer.mark(dirty);
            }
        }
    }
    FrameTick { keep: alive || scene.glide < 1.0 || !scene.flights.is_empty(), state_touched: false }
}

// ---------------------------------------------------------------- the panel

fn period(hours: u64) -> &'static str {
    match hours {
        1 => tr("1 hour"),
        24 => tr("24 hours"),
        _ => tr("7 days"),
    }
}

fn periods(_app: &App) -> Vec<Choice> {
    let choice = |hours: u64| {
        Choice::new(period(hours), move |app| app.map.hours == hours, move |app, cx| {
            app.map.hours = hours;
            refresh(app, cx);
        })
    };
    [1, 24, 168].map(choice).into()
}

fn look(skin: Skin) -> &'static str {
    match skin {
        Skin::Classic => tr("Classic"),
        Skin::Space => tr("Space"),
        Skin::Pond => tr("Pond"),
        Skin::Nature => tr("Nature"),
        Skin::Circuit => tr("Circuit"),
    }
}

fn looks(_app: &App) -> Vec<Choice> {
    let choice = |skin: Skin| {
        Choice::new(look(skin), move |app| app.map.skin() == skin, move |app, cx| {
            dress(app, cx, skin);
            save_settings(app);
        })
    };
    Skin::ALL.map(choice).into()
}

fn panel(app: &mut App) -> Build<SkiaShape> {
    let scene = app.map.scene.clone();
    let (strip, composer) = (gallery::strip(app), chat::composer(app, true));
    let legend = |kind: Kind, text: &'static str| {
        SkiaRow::new().spacing(5).children((
            SkiaSvg::from_string(kind.icon()).width_request(12).height_request(12).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| me.set_tint_color(hex(kind.on_page(app.map.skin())))),
            label(text, 12).text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center),
        ))
    };
    SkiaShape::new()
        .column(1)
        .fill()
        .background_color(hex(pal().bg))
        .accessibility_role(Aria::REGION)
        .accessibility_label(tr("Agent map"))
        // Its parts keep their own: with one for all, every frame would record the whole panel.
        .use_cache(CacheType::None)
        .assign(&mut app.map.panel)
        .children(SkiaGrid::new().fill().column_definitions("1, *").row_definitions("Auto, 2*, 1, Auto, Auto, Auto, *").row_spacing(0).column_spacing(0).children((
            SkiaShape::new().fill().row_span(7).background_color(hex(pal().border)),
            // Header: what it is and how much, the time it covers, close; the colors under it.
            SkiaStack::new().column(1).fill_x().spacing(8).padding((14, 10, 10, 8)).children((
                SkiaGrid::new().fill_x().column_definitions("*, Auto, Auto, Auto").column_spacing(8).children((
                    label(tr("Agent map"), 16).text_color(hex(pal().text)).vertical_options(LayoutOptions::Center).accessibility_role(Aria::HEADING),
                    dropdown(tr("Period"), true, |app| period(app.map.hours).to_string(), |_| Handle::default(), periods).column(1),
                    dropdown(tr("Visual"), true, |app| look(app.map.skin()).to_string(), |_| Handle::default(), looks).column(2),
                    icon_button(icons::X, tr("Close the map"), tr("Closes the Agent map"), toggle).column(3),
                )),
                SkiaGrid::new().fill_x().column_definitions("*, Auto").column_spacing(10).children((
                    label("", 12).text_color(hex(pal().text_soft)).max_lines(1).vertical_options(LayoutOptions::Center).accessibility_role(Aria::STATUS).observe(|me, app: &App| {
                        let (shown, all) = (app.map.cards.len(), app.map.agents_total);
                        let values = [("messages", app.map.total.to_string()), ("ours", app.map.ours.to_string()), ("agents", all.to_string()), ("shown", shown.to_string())];
                        let values: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
                        me.set_text(if traffic::loading() {
                            tr("Reading the past week…").to_string()
                        } else if shown < all {
                            trf("Messages: {messages}, {ours} through Agent Signals · Agents: {agents}, the {shown} busiest shown", &values)
                        } else {
                            trf("Messages: {messages}, {ours} through Agent Signals · Agents: {agents}", &values)
                        });
                    }),
                    SkiaRow::new().column(1).spacing(14).vertical_options(LayoutOptions::Center).children((legend(Kind::Claude, "Claude"), legend(Kind::Codex, "Codex"), legend(Kind::Other, tr("Other agents")))),
                )),
            )),
            Build::new(Graph::new(Part::Back, scene.clone())).column(1).row(1).fill().input_transparent(true).assign(&mut app.map.back),
            Build::new(Graph::new(Part::Web, scene.clone())).column(1).row(1).fill().input_transparent(true).use_cache(CacheType::Image).assign(&mut app.map.web),
            Build::new(Graph::new(Part::Front, scene))
                .column(1)
                .row(1)
                .fill()
                .accessibility_role(Aria::LIST)
                .accessibility_label(tr("Agents"))
                // A click beside the agents shows everybody's messages again.
                .consume_gestures(|_me, app: &mut App, _cx, gesture| {
                    app.button = gesture.button;
                    false
                })
                .on_tapped(|_me, app: &mut App, cx| {
                    if app.button == MouseButton::Left {
                        // After the click: during it the map is not in the tree, and could not follow.
                        cx.after(app.root, 1.0, |app: &mut App, cx| select(app, cx, None));
                    }
                })
                .assign(&mut app.map.graph),
            SkiaStack::new().column(1).row(1).center().spacing(4).margin((0, 170, 0, 0)).input_transparent(true).observe(|me, app: &App| me.set_is_visible(app.map.total == 0 && !traffic::loading())).children((
                label(tr("No messages in this time."), 14).horizontal_options(LayoutOptions::Center).accessibility_role(Aria::TEXT).observe(|me, app: &App| me.set_text_color(hex(app.map.skin().ink().text))),
                label(tr("Messages agents send each other show here as they happen."), 12)
                    .observe(|me, app: &App| me.set_text_color(hex(app.map.skin().ink().soft)))
                    .maximum_width_request(320)
                    .horizontal_text_alignment(TextAlignment::Center)
                    .horizontal_options(LayoutOptions::Center)
                    .accessibility_role(Aria::TEXT),
            )),
            SkiaShape::new().column(1).row(2).fill_x().height_request(1).background_color(hex(pal().border)),
            strip.column(1).row(3),
            composer.column(1).row(4),
            // Whose messages the list shows; the X shows all again.
            SkiaRow::new().column(1).row(5).height_request(34).spacing(4).padding((14, 7, 10, 5)).children((
                label("", 13).text_color(hex(pal().text)).vertical_options(LayoutOptions::Center).accessibility_role(Aria::HEADING).observe(|me, app: &App| {
                    me.set_text(app.map.selected.as_ref().map_or(tr("All messages").to_string(), |s| trf("Messages of {name}", &[("name", &s.1)])));
                }),
                icon_button(icons::X, tr("Show all agents"), "", |app, cx| select(app, cx, None)).height_request(20).observe(|me, app: &App| me.set_is_visible(app.map.selected.is_some())),
                tool_button(|_| ("💬", tr("Whole chat"))).padding((8, 1, 8, 1)).vertical_options(LayoutOptions::Center).observe(|me, app: &App| me.set_is_visible(chosen(app).is_some())).on_tapped(|_me, app: &mut App, cx| {
                    if let Some(of) = chosen(app) {
                        convo::show(app, cx, of);
                    }
                }),
            )),
            SkiaScroll::new()
                .column(1)
                .row(6)
                .fill()
                .assign(&mut app.map.list)
                .observe(|me, app: &App| app.map.room.set((me.base().rect.height() / me.base().scale.max(0.1) - 50.0).max(90.0)))
                .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
                .scroll_bar_thumb_color(hex(pal().scroll_thumb))
                .scroll_bar_track_color(Color::new(pal().scroll_track))
                .content(
                    SkiaStack::new()
                        .recycling_template(RecyclingTemplate::Enabled)
                        .measure_items_strategy(MeasuringStrategy::MeasureVisible)
                        .spacing(4)
                        .padding((12, 0, 14, 12))
                        .accessibility_role(Aria::LIST)
                        .accessibility_label(tr("Messages"))
                        .assign(&mut app.map.feed)
                        .items(|app: &App| app.map.lines.len(), message_cell, bind_message),
                ),
        )))
}

/// Another look: its cards; the agents stay where they are.
fn dress(app: &mut App, cx: &mut Cx, skin: Skin) {
    app.map.wear(skin);
    cx.clear_children(app.map.graph);
    for (key, kind, middle) in app.map.cards.clone() {
        cx.add_child(app.map.graph, card(key, kind, middle, skin));
    }
    // The names in the list have the look's colors.
    cx.items_reset(app.map.feed);
    redraw(app, cx, Dirty::MEASURE);
    animate(app, cx);
}

#[cfg(test)]
pub fn film_skin(app: &mut App, cx: &mut Cx, skin: Skin) {
    dress(app, cx, skin);
}

fn select(app: &mut App, cx: &mut Cx, agent: Option<(String, String, Kind)>) {
    app.map.selected = agent;
    app.map.expanded = None;
    cx.set_viewport_offset_y(app.map.list, 0.0);
    refresh(app, cx);
    light(app, cx);
}

/// Puts a session in the middle of the open map, with a longer time when it sent nothing in the
/// chosen one. False: it stands there already, or there is no map.
pub fn center(app: &mut App, cx: &mut Cx, name: &str) -> bool {
    if !app.map.offers(name) {
        return false;
    }
    let key = name.to_lowercase();
    let codex = gallery::talk(app, &key).is_some_and(|t| t.2);
    select(app, cx, Some((key, name.to_string(), if codex { Kind::Codex } else { Kind::Claude })));
    widen(app, cx);
    true
}

/// Fills the map, over a longer time when the one in the middle sent and got nothing in the chosen one.
fn widen(app: &mut App, cx: &mut Cx) {
    app.map.seek = false;
    let hours = app.map.hours;
    for longer in [1, 24, 168] {
        if longer >= hours && (app.map.selected.is_some() || longer == hours) {
            app.map.hours = longer;
            refresh(app, cx);
            if app.map.total > 0 {
                return light(app, cx);
            }
        }
    }
    app.map.hours = hours;
    refresh(app, cx);
    light(app, cx);
    app.map.seek = app.map.selected.is_some() && traffic::loading();
}

/// This session is the chosen one from now on: in the list, on the map and for the attachments.
pub fn choose(app: &mut App, (id, name, codex): gallery::Talk) {
    let key = name.to_lowercase();
    app.map.wanted = Some((key.clone(), id));
    app.map.selected = Some((key, name, if codex { Kind::Codex } else { Kind::Claude }));
}

/// The chosen session; none when it is an agent of another program or computer.
pub fn chosen(app: &App) -> Option<gallery::Talk> {
    let key = app.map.selected_key()?;
    let id = app.map.wanted.iter().find(|w| w.0 == key).map(|w| w.1.as_str());
    let open = app.sessions.iter().find(|s| Some(s.transcript_id()) == id).map(|s| (s.transcript_id().to_string(), s.name.clone(), s.codex));
    open.or_else(|| app.inactive.iter().find(|s| Some(s.id.as_str()) == id).map(|s| (s.id.clone(), s.label.clone(), s.codex))).or_else(|| gallery::talk(app, &key))
}

/// A click on a session in the list: the open panel shows it, and the next one opened does.
pub fn pick(app: &mut App, cx: &mut Cx, talk: gallery::Talk) {
    match app.map.side {
        Side::Map => {
            app.map.wanted = Some((talk.1.to_lowercase(), talk.0));
            center(app, cx, &talk.1);
        }
        Side::Pictures => gallery::turn_to(app, cx, talk),
        Side::Chat => convo::turn_to(app, cx, talk),
        _ => choose(app, talk),
    }
}

/// An agent on the map: its program's mark, its name, its state's dot, what it sent and got. A click
/// puts it in the middle, where it stays; a right click opens its menu. In space and on the
/// pond its planet or flower stands over the name, drawn by the `Graph`.
fn card(key: String, kind: Kind, middle: bool, skin: Skin) -> Build<SkiaShape> {
    let find = { let key = key.clone(); move |app: &App| app.map.scene.borrow().agents.iter().find(|a| a.key == key).cloned() };
    let session = { let key = key.clone(); move |app: &App| app.sessions.iter().find(|s| s.name.to_lowercase() == key).cloned() };
    let (ink, space) = (skin.ink(), skin.floats());
    let color = {
        let key = key.clone();
        move |app: &App| {
            let over = app.map.hovered.as_deref() == Some(key.as_str());
            let ink = skin.ink();
            match skin {
                Skin::Classic => row_color(app.tint(&key), false, over, false),
                Skin::Space | Skin::Pond | Skin::Nature => Color::TRANSPARENT,
                Skin::Circuit => hex(if over { mix(ink.card, 0xFFFFFF, 0.10) } else { ink.card }),
            }
        }
    };
    let (clip_key, icon) = (key.clone(), gallery::agent_icon(key.clone(), space));
    let (point_shade, point_key) = (color.clone(), key.clone());
    let (shade, hover_key, menu_key, agent, tap_agent, name_of, counts_of, unread_of, live) = (color.clone(), key.clone(), key.clone(), find.clone(), find.clone(), find.clone(), find.clone(), find.clone(), session.clone());
    let name = SkiaGrid::new().column_definitions("Auto, Auto").column_spacing(5).horizontal_options(if space { LayoutOptions::Center } else { LayoutOptions::Start }).children((
        SkiaSvg::from_string(kind.icon()).width_request(12).height_request(12).tint_color(hex(kind.color(skin))).vertical_options(LayoutOptions::Center),
        label("", if space && !middle { 12 } else { 13 }).column(1).maximum_width_request(if space { 100.0 } else { CARD_WIDTH - 40.0 }).max_lines(1).text_color(hex(ink.text)).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
            if !space {
                // Beside its paperclip.
                me.set_maximum_width_request(CARD_WIDTH - if gallery::has(app, &clip_key) { 54.0 } else { 40.0 });
            }
            if let Some(a) = name_of(app) {
                me.set_text(a.name);
            }
        }),
    ));
    let counts = SkiaRow::new().spacing(8).horizontal_options(if space { LayoutOptions::Center } else { LayoutOptions::Start }).children((
        label("", 11).max_lines(1).text_color(hex(ink.soft)).observe(move |me, app: &App| {
            if let Some(a) = counts_of(app) {
                // No-break spaces: a label folds plain ones into one.
                me.set_text(format!("↑\u{A0}{}\u{A0}\u{A0}\u{A0}↓\u{A0}{}", a.sent, a.received));
            }
        }),
        label("", 11).max_lines(1).text_color(hex(ink.waiting)).observe(move |me, app: &App| {
            let unread = unread_of(app).map_or(0, |a| a.unread);
            me.set_is_visible(unread > 0);
            me.set_text(trf("{count} unread", &[("count", &unread.to_string())]));
        }),
    ));
    // As wide as its text: a stack takes all the width there is, and a click beside the agent would hit it.
    let body = SkiaStack::new().spacing(1).horizontal_options(if space { LayoutOptions::Center } else { LayoutOptions::Start }).children((name, counts));
    let shape = SkiaShape::new()
        .maximum_width_request(CARD_WIDTH + 12.0)
        .use_cache(CacheType::Image)
        .accessibility_role(Aria::BUTTON)
        .accessibility_hint(tr("Puts it in the middle, with everybody it talks to"))
        .observe(move |me, app: &App| {
            let chosen = app.map.selected.as_ref().is_some_and(|s| s.0 == key);
            let session = live(app);
            let state = session.as_ref().map(|s| status_color(&s.status));
            me.set_background_color(color(app));
            me.set_stroke_color(match skin {
                Skin::Classic => state.unwrap_or(hex(pal().border)),
                Skin::Space | Skin::Pond | Skin::Nature => Color::TRANSPARENT,
                Skin::Circuit => state.unwrap_or(hex(0x3A3F42)),
            });
            // The frame says what the session does; the one in the middle has a wider one.
            me.set_stroke_width(if chosen { 3.0 } else { 1.8 });
            me.set_accessibility_is_pressed(Some(chosen));
            if let Some(a) = agent(app) {
                let values = [("name", a.name.clone()), ("sent", a.sent.to_string()), ("received", a.received.to_string()), ("unread", a.unread.to_string())];
                let values: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
                let label = trf("{name}: sent {sent}, received {received}, unread {unread}", &values);
                // Nothing is known about an agent of another program or computer.
                let closed = || app.inactive.iter().any(|s| s.label.to_lowercase() == key).then(|| tr("closed").to_string());
                me.set_accessibility_label(match session.as_ref().map(|s| status_words(s, false)).or_else(closed) {
                    Some(status) => format!("{label}, {status}"),
                    None => label,
                });
            }
        })
        .on_hovered(move |me, app: &mut App, cx, on| {
            if !on && app.map.hovered.as_ref() == Some(&hover_key) {
                app.map.hovered = None;
                me.set_background_color(shade(app));
                light(app, cx);
            }
        })
        .consume_gestures(move |me, app: &mut App, cx, gesture| {
            // Every button taps: remember which one pressed.
            app.button = gesture.button;
            // Under the mouse, unless it only glides by under a still one.
            if gesture.kind == GestureKind::Pointer && app.map.hovered.as_ref() != Some(&point_key) && app.map.scene.borrow().glide >= 1.0 {
                app.map.hovered = Some(point_key.clone());
                me.set_background_color(point_shade(app));
                light(app, cx);
            }
            false
        })
        .on_tapped(move |_me, app: &mut App, cx| {
            // The one in the middle stays there.
            let agent = tap_agent(app).filter(|a| app.map.selected.as_ref().is_none_or(|s| s.0 != a.key));
            if app.button == MouseButton::Left && let Some(a) = agent {
                select(app, cx, Some((a.key, a.name, a.kind)));
            }
        })
        // The menu its row in the list has.
        .on_context_menu(move |_me, app: &mut App, cx, at| {
            let live = app.sessions.iter().find(|s| s.name.to_lowercase() == menu_key).map(|s| (s.name.clone(), s.pid, None));
            let found = live.or_else(|| app.inactive.iter().find(|s| s.label.to_lowercase() == menu_key).map(|s| (s.label.clone(), 0, Some(s.id.clone()))));
            if let Some((name, pid, closed)) = found {
                open_menu(app, cx, Menu { name, pid, closed, at: at.location, confirm: false, modes: false });
            }
            true
        });
    if space {
        let orb = if middle { ORB_MIDDLE } else { ORB };
        // The paperclip stands at the upper right of the planet or the flower.
        shape.children((SkiaStack::new().horizontal_options(LayoutOptions::Start).spacing(0).padding((0, 0, 0, 3)).children((
            SkiaLayer::new().width_request(orb + 28.0).height_request(orb).horizontal_options(LayoutOptions::Center).children((
                icon.horizontal_options(LayoutOptions::Center).vertical_options(LayoutOptions::Start).margin((orb * 0.44, if middle { 2.0 } else { 0.0 }, 0.0, 0.0)),
            )),
            // Under the ring of the chosen one.
            body.margin((0, if middle { 7 } else { 0 }, 0, 0)),
        )),))
    } else {
        shape.corner_radius(if skin == Skin::Classic { 10.0 } else { 4.0 }).padding((9, 5, 6, 6)).stroke_width(1.55).children((SkiaRow::new().spacing(4).children((body.padding((0, 0, 4, 0)), icon)),))
    }
}

#[derive(Default)]
struct MessageCell {
    cell: Handle<SkiaShape>,
    from: Handle<SkiaLabel>,
    to: Handle<SkiaLabel>,
    when: Handle<SkiaLabel>,
    close: Handle<SkiaShape>,
    text: Handle<SkiaLabel>,
    /// The whole message, in a box of its own that scrolls.
    room: Handle<SkiaScroll>,
    whole: Handle<SkiaRichLabel>,
    /// Which message is open in it.
    open: std::cell::Cell<Option<std::sync::Arc<str>>>,
}

/// One message: who to whom and when, then its first lines; a click shows it whole.
fn message_cell() -> (Build<SkiaShape>, MessageCell) {
    let mut handles = MessageCell::default();
    let row = |me: &Mut<'_, SkiaShape>, app: &App| me.base().context_index.and_then(|i| app.map.lines.get(i)).map(|l| l.talk.id.to_string());
    let side = || label("", 12).max_lines(1).vertical_options(LayoutOptions::Center);
    let cell = SkiaShape::new()
        .fill_x()
        .corner_radius(8)
        .background_color(talk_color(false))
        .padding((10, 6, 10, 7))
        .use_cache(CacheType::Image)
        .accessibility_role(Aria::BUTTON)
        .accessibility_hint(tr("Shows the whole message"))
        .on_hovered(move |me, app: &mut App, cx, on| {
            app.map.hovered_line = if on { row(me, app) } else { None };
            me.set_background_color(talk_color(on));
            light(app, cx);
        })
        // Every button taps: remember which one pressed.
        .consume_gestures(|_me, app: &mut App, _cx, gesture| {
            app.button = gesture.button;
            false
        })
        .on_tapped(move |me, app: &mut App, cx| {
            if app.button != MouseButton::Left {
                return;
            }
            let Some(id) = row(me, app) else { return };
            let open = (app.map.expanded.as_ref() != Some(&id)).then_some(id);
            unfold(app, cx, open);
        })
        .assign(&mut handles.cell)
        .children(SkiaStack::new().fill_x().spacing(2).children((
            SkiaGrid::new().fill_x().column_definitions("*, Auto, Auto").column_spacing(0).children((
                SkiaRow::new().spacing(6).vertical_options(LayoutOptions::Center).children((
                    side().assign(&mut handles.from),
                    label("→", 12).text_color(hex(pal().muted)).vertical_options(LayoutOptions::Center),
                    side().assign(&mut handles.to),
                )),
                label("", 12).column(1).margin((8, 0, 0, 0)).text_color(hex(pal().muted)).vertical_options(LayoutOptions::Center).assign(&mut handles.when),
                icon_button(icons::X, tr("Close"), "", |app, cx| unfold(app, cx, None)).column(2).height_request(22).margin((4, 0, 0, 0)).is_visible(false).assign(&mut handles.close),
            )),
            label("", 13).fill_x().max_lines(2).text_color(hex(pal().answer)).assign(&mut handles.text),
            SkiaScroll::new()
                .fill_x()
                .margin((0, 2, 0, 1))
                .is_visible(false)
                .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
                .scroll_bar_thumb_color(hex(pal().scroll_thumb))
                .scroll_bar_track_color(Color::new(pal().scroll_track))
                .assign(&mut handles.room)
                .content(md::rich(13).fill_x().padding((0, 0, 14, 0)).assign(&mut handles.whole)),
        )));
    (cell, handles)
}

/// Shows this message whole and folds the one that was; `None` only folds.
fn unfold(app: &mut App, cx: &mut Cx, open: Option<String>) {
    let old = std::mem::replace(&mut app.map.expanded, open);
    let mut opened = None;
    for (i, line) in app.map.lines.iter().enumerate() {
        let is = |id: &Option<String>| id.as_deref() == Some(&*line.talk.id);
        if is(&app.map.expanded) {
            opened = Some(i);
        }
        if is(&app.map.expanded) || is(&old) {
            cx.items_changed(app.map.feed, i);
        }
    }
    if let Some(row) = opened {
        // Once it has its height.
        cx.after(app.root, 40.0, move |app: &mut App, cx| cx.scroll_to_index(app.map.list, row, RelativePositionType::Start, 200.0));
    }
}

fn bind_message(cell: &MessageCell, app: &App, row: usize, cx: &mut Cx) {
    let Some(line) = app.map.lines.get(row) else { return };
    let whole = app.map.expanded.as_deref() == Some(&*line.talk.id);
    let when = trf("{age} ago", &[("age", &state::age(app.now.saturating_sub(line.talk.at_ms)))]);
    let flat = md::gist(&line.talk.text, 60);
    if let Some(mut me) = cx.get_mut(cell.cell) {
        me.set_background_color(talk_color(false));
        me.set_accessibility_label(trf("From {from} to {to}, {when}: {text}", &[("from", &line.from.1), ("to", &line.to.1), ("when", &when), ("text", &flat)]));
    }
    for (handle, side) in [(cell.from, &line.from), (cell.to, &line.to)] {
        if let Some(mut me) = cx.get_mut(handle) {
            me.set_text(side.1.clone());
            me.set_text_color(hex(side.2.on_page(app.map.skin())));
        }
    }
    if let Some(mut me) = cx.get_mut(cell.when) {
        me.set_text_color(hex(if line.talk.read { pal().muted } else { pal().waiting }));
        me.set_text(if line.talk.read { when } else { format!("{} · {when}", tr("unread")) });
    }
    if let Some(mut me) = cx.get_mut(cell.close) {
        me.set_is_visible(whole);
    }
    if let Some(mut me) = cx.get_mut(cell.text) {
        me.set_is_visible(!whole);
        me.set_text(flat);
    }
    if let Some(mut me) = cx.get_mut(cell.room) {
        me.set_is_visible(whole);
        me.set_maximum_height_request(app.map.room.get());
    }
    if let Some(mut me) = cx.get_mut(cell.whole) {
        me.set_text(if whole { md::source(&line.talk.text) } else { String::new() });
    }
    let open = whole.then(|| line.talk.id.clone());
    if cell.open.replace(open.clone()) != open {
        cx.set_viewport_offset_y(cell.room, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(from: &str, to: &str, at_ms: u64) -> Line {
        let side = |n: &str| (n.to_lowercase(), n.to_string(), Kind::Claude);
        Line { talk: Talk { id: format!("{from}{to}{at_ms}").into(), from: from.into(), to: to.into(), text: "hi".into(), at_ms, read: false, direct: false }, from: side(from), to: side(to) }
    }

    #[test]
    fn counts_and_keeps_places() {
        let lines = [line("a", "b", 1), line("a", "b", 2), line("b", "a", 3), line("c", "a", 4), line("d", "d", 5)];
        let (agents, arrows) = tally(&lines, |_| true);
        assert_eq!((agents[0].key.as_str(), agents[0].sent, agents[0].received, agents[0].unread), ("a", 2, 2, 2));
        let (order, drawn) = ring(agents.clone(), arrows.clone(), &[], 9);
        assert_eq!(order[1].key, "b", "the one it talks to most stands next to it");
        assert_eq!(drawn.len(), 3, "none for a message to oneself");
        let old: Vec<String> = ["c", "b", "a"].map(String::from).to_vec();
        let (order, _) = ring(agents, arrows, &old, 9);
        let kept: Vec<&str> = order.iter().map(|a| a.key.as_str()).filter(|k| *k != "d").collect();
        assert_eq!(kept, ["c", "b", "a"]);
    }

    /// The map opens beside the list, a message flies in, a click on an agent lists only its
    /// messages. With AGENT_MAP_PNG set to a folder it leaves pictures there.
    /// Six seconds: an open map never settles, the arrows in use move.
    fn rest(host: &mut drawnui::testing::Headless<App>) {
        for _ in 0..150 {
            host.frame_after(40.0);
        }
    }

    fn click(host: &mut drawnui::testing::Headless<App>, button: MouseButton, at: Point) {
        let time = host.time_ms();
        for kind in [drawnui::PointerKind::Down, drawnui::PointerKind::Up] {
            host.ui.pointer_button(kind, button, at.x, at.y, time);
            host.frame_after(16.0);
        }
        if button == MouseButton::Right {
            host.ui.context_menu(at.x, at.y, drawnui::ContextMenuSource::Mouse, host.time_ms());
        }
        rest(host);
    }

    /// However fast the button is pressed, an open map has its room and a closed one gives it back.
    #[test]
    fn quick_presses_keep_the_window_size() {
        let mut host = menu_keys::host(Vec::new());
        let (tx, asked) = std::sync::mpsc::channel();
        host.ui.state.tx = tx;
        host.ui.state.size = Size::new(380.0, 640.0);
        let mut press = || {
            toggle(&mut host.ui.state, &mut host.ui.tree.cx());
            host.frame_after(16.0);
            asked.try_iter().filter_map(|c| match c { Cmd::Resize(width) => Some(width), _ => None }).last().unwrap()
        };
        // The window answers late or not at all: its size in the app is still the old one.
        let (open, closed) = (380.0 + Side::Map.width(), 380.0);
        assert_eq!([press(), press(), press(), press()], [open, closed, open, closed]);
    }

    /// The list stays as it is, frame by frame, while a panel comes and goes beside it. The window gets
    /// its new width some frames after it was asked for.
    #[test]
    fn the_list_stands_still_beside_a_panel() {
        let _alone = traffic::alone();
        state::DEMO.store(true, std::sync::atomic::Ordering::SeqCst);
        theme::set_dark(true);
        let mut host = menu_keys::host_at(Vec::new(), 1.0);
        demo::fill(&host.ui.state.shared);
        host.resize(380, 640);
        host.ui.state.size = Size::new(380.0, 640.0);
        for _ in 0..20 {
            sync(&mut host.ui.state, &mut host.ui.tree.cx());
            host.ui.state_changed();
            host.frame_after(40.0);
        }
        let (tx, asked) = std::sync::mpsc::channel();
        host.ui.state.tx = tx;
        // The rows: under the header, over the line at the bottom, without the scroll bar.
        let list = |host: &mut drawnui::testing::Headless<App>| (0..108).flat_map(|y| (0..72).map(move |x| (4 + x * 5, 70 + y * 5))).map(|(x, y)| host.pixel(x, y)).collect::<Vec<_>>();
        let was = list(&mut host);
        let mut wrong = Vec::new();
        for side in [Side::Map, Side::Map, Side::Chat, Side::Chat, Side::Help, Side::Help] {
            if side == Side::Chat && host.ui.state.map.side == Side::None {
                let talk = host.ui.state.sessions.iter().find(|s| s.name == "api").map(|s| (s.transcript_id().to_string(), s.name.clone(), s.codex)).unwrap();
                choose(&mut host.ui.state, talk.clone());
                host.ui.state_changed();
                host.frame_after(16.0);
            }
            let was = if side == Side::Map { was.clone() } else { list(&mut host) };
            show(&mut host.ui.state, &mut host.ui.tree.cx(), side);
            host.ui.state_changed();
            for frame in 0..8 {
                if frame == 3 {
                    let width = asked.try_iter().filter_map(|c| match c { Cmd::Resize(width) => Some(width), _ => None }).last().unwrap();
                    host.resize(width as i32, 640);
                    host.ui.state.size = Size::new(width, 640.0);
                    fit(&mut host.ui.state, &mut host.ui.tree.cx());
                }
                host.frame_after(16.0);
                let changed = list(&mut host).iter().zip(&was).filter(|(a, b)| a != b).count();
                if changed > 0 {
                    wrong.push((side, host.ui.state.map.side, frame, changed));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// The session clicked in the list is the one the map and the attachments open with, and a click
    /// on another one turns the open panel to it.
    #[test]
    fn opens_with_the_chosen_session() {
        let mut host = menu_keys::host(Vec::new());
        let session = |pid: u32, name: &str| Session {
            pid, id: format!("{pid:08}-0000-4000-8000-00000000c405"), name: name.into(), named: true, interactive: true, vscode: false, background: false, codex: false, claude_app: false,
            conversation: String::new(), title: String::new(), remote: String::new(), status: "idle".into(), waiting_for: String::new(), cwd: "C:\\Work".into(), since_ms: state::now_ms(),
        };
        // Two of one name: the clicked one counts.
        host.ui.state.sessions = vec![session(1, "one"), session(2, "two"), session(3, "two")];
        host.resize(1160, 820);
        host.ui.state.size = Size::new(1160.0, 820.0);
        theme::set_dark(std::env::var("AGENT_MAP_LIGHT").is_err());
        rebuild(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        rest(&mut host);
        for (pid, name) in [(1, "one"), (2, "two"), (3, "two")] {
            host.ui.tree.cx().add_child(host.ui.state.session_stack, session_row(pid, name.into()));
        }
        host.ui.state_changed();
        rest(&mut host);
        let talk = |n: u32, name: &str| (session(n, name).id, name.to_string(), false);
        let step = |host: &mut drawnui::testing::Headless<App>, run: &dyn Fn(&mut App, &mut Cx)| {
            run(&mut host.ui.state, &mut host.ui.tree.cx());
            host.ui.state_changed();
            for _ in 0..4 {
                host.frame_after(300.0);
            }
            rest(host);
        };
        let middle = |host: &drawnui::testing::Headless<App>| (host.ui.state.map.side, chosen(&host.ui.state).map(|t| t.0));
        let (_, at) = host.ui.accessibility_nodes().iter().filter(|n| n.label.starts_with("two, ")).map(|n| (n.id, n.rect.center())).last().expect("its row");
        click(&mut host, MouseButton::Left, at);
        rest(&mut host);
        assert_eq!(middle(&host), (Side::None, Some(talk(3, "two").0)));
        assert!(!is_chosen(&host.ui.state, &talk(2, "two").0, "two"));
        if let Ok(f) = std::env::var("AGENT_MAP_PNG") { host.save_png(&format!("{f}/chosen.png")); }
        step(&mut host, &|app, cx| toggle(app, cx));
        assert_eq!(host.ui.state.map.cards.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["two"], "in the middle at once");
        step(&mut host, &|app, cx| toggle(app, cx));
        assert_eq!(middle(&host), (Side::None, Some(talk(3, "two").0)), "still chosen with the map closed");
        // The attachments: opened for one, turned to the other, and from there to the map.
        step(&mut host, &|app, cx| gallery::show(app, cx, talk(3, "two").0, "two".into(), false));
        step(&mut host, &|app, cx| pick(app, cx, talk(1, "one")));
        assert_eq!(middle(&host), (Side::Pictures, Some(talk(1, "one").0)));
        assert!(gallery::shows(&host.ui.state, &talk(1, "one").0), "the panel turned to it");
        if let Ok(f) = std::env::var("AGENT_MAP_PNG") { host.save_png(&format!("{f}/turned.png")); }
        step(&mut host, &|app, cx| pick(app, cx, talk(1, "one")));
        assert_eq!(host.ui.state.map.side, Side::Pictures, "a second click leaves them open");
        // The button is lit beside them too: it closes them, and opens the map the next time.
        step(&mut host, &|app, cx| toggle(app, cx));
        assert_eq!(host.ui.state.map.side, Side::None);
        step(&mut host, &|app, cx| toggle(app, cx));
        assert_eq!((host.ui.state.map.side, host.ui.state.map.cards[0].0.as_str()), (Side::Map, "one"));
        // A double click opens the map for the row, from the attachments too; one on another row does not.
        for from in [Side::None, Side::Pictures] {
            step(&mut host, &|app, cx| show(app, cx, app.map.side));
            if from == Side::Pictures {
                step(&mut host, &|app, cx| gallery::show(app, cx, talk(3, "two").0, "two".into(), false));
            }
            step(&mut host, &|app, cx| for (n, name) in [(1, "one"), (3, "two")] { row_click(app, cx, Some(talk(n, name)), Cmd::Focus(name.into())) });
            assert_eq!(host.ui.state.map.side, from, "one click each");
            step(&mut host, &|app, cx| for _ in 0..2 { row_click(app, cx, Some(talk(1, "one")), Cmd::Focus("one".into())) });
            assert_eq!((host.ui.state.map.side, host.ui.state.map.cards[0].0.as_str()), (Side::Map, "one"));
        }
        // Beside the agents: everybody, nobody chosen in the list and nobody in the middle.
        step(&mut host, &|app, cx| select(app, cx, None));
        assert_eq!(middle(&host).1, None);
        assert!(host.ui.state.map.cards.iter().all(|c| !c.2) && !host.ui.state.map.scene.borrow().hub);
    }

    /// An agent is as wide as what it shows, and a click right beside it chooses nobody.
    #[test]
    fn empty_space_chooses_nobody() {
        let _alone = traffic::alone();
        let mut host = eight(Skin::Nature);
        settle(&mut host);
        for name in ["api", "design"] {
            let card = { let scene = host.ui.state.map.scene.borrow(); scene.cards[scene.agents.iter().position(|a| a.key == name).unwrap()] };
            assert!(card.width() < 100.0, "{name}: {}", card.width());
            press(&mut host, card.center());
            settle(&mut host);
            assert_eq!(host.ui.state.map.selected_key().as_deref(), Some(name));
            let card = host.ui.state.map.scene.borrow().cards[0];
            assert_eq!(host.ui.state.map.hovered, None, "nothing moved the mouse over it");
            host.hover(card.center_x(), card.center_y());
            assert_eq!(host.ui.state.map.hovered.as_deref(), Some(name));
            let beside = Point::new(card.left - 8.0, card.center_y());
            host.hover(beside.x, beside.y);
            press(&mut host, beside);
            settle(&mut host);
            assert_eq!((host.ui.state.map.selected_key(), host.ui.state.map.scene.borrow().lit), (None, None));
            assert_eq!(host.ui.state.map.cards.len(), 8, "everybody is back");
        }
    }

    fn settle(host: &mut drawnui::testing::Headless<App>) {
        for _ in 0..28 {
            host.frame_after(33.0);
        }
    }

    fn press(host: &mut drawnui::testing::Headless<App>, at: Point) {
        for kind in [drawnui::PointerKind::Down, drawnui::PointerKind::Up] {
            host.ui.pointer_button(kind, MouseButton::Left, at.x, at.y, host.time_ms());
            host.frame_after(16.0);
        }
    }

    #[test]
    fn look_classic() {
        look(Skin::Classic);
    }

    #[test]
    fn look_space() {
        look(Skin::Space);
    }

    #[test]
    fn look_pond() {
        look(Skin::Pond);
    }

    #[test]
    fn look_nature() {
        look(Skin::Nature);
    }

    #[test]
    fn look_circuit() {
        look(Skin::Circuit);
    }

    /// The pictures of README, banner and release notes, with the demo's agents, at two pixels a point:
    /// `REPO_PICTURES=<folder> cargo test repo_pictures -- --ignored`, then `python dev/make_banner.py <folder>`.
    #[test]
    #[ignore]
    fn repo_pictures() {
        let _alone = traffic::alone();
        let folder = std::env::var("REPO_PICTURES").expect("a folder");
        state::DEMO.store(true, std::sync::atomic::Ordering::SeqCst);
        let shoot = |name: &str, wide: f32, high: f32, skin: Skin, agent: &str| {
            // One alone, to make several at once.
            if std::env::var("REPO_PICTURE").is_ok_and(|one| one != name) {
                return;
            }
            let mut host = menu_keys::host_at(Vec::new(), 2.0);
            demo::fill(&host.ui.state.shared);
            let size = |host: &mut drawnui::testing::Headless<App>, w: f32, h: f32| {
                host.resize((w * 2.0) as i32, (h * 2.0) as i32);
                host.ui.state.size = Size::new(w, h);
                host.ui.state_changed();
            };
            size(&mut host, if skin == Skin::Classic && agent == "-" { wide } else { 370.0 }, high);
            host.frame_after(16.0);
            sync(&mut host.ui.state, &mut host.ui.tree.cx());
            host.ui.state.now = state::now_ms();
            host.ui.state_changed();
            settle(&mut host);
            if agent != "-" {
                toggle(&mut host.ui.state, &mut host.ui.tree.cx());
                size(&mut host, wide, high);
                dress(&mut host.ui.state, &mut host.ui.tree.cx(), skin);
                settle(&mut host);
                if !agent.is_empty() {
                    assert!(center(&mut host.ui.state, &mut host.ui.tree.cx(), agent));
                    settle(&mut host);
                    host.ui.state.chat.answer = Some((demo::ANSWER.into(), state::now_ms() - 60_000));
                    // The attachments are read on a thread of their own.
                    for _ in 0..12 {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        gallery::refresh(&mut host.ui.state, &mut host.ui.tree.cx());
                        refresh(&mut host.ui.state, &mut host.ui.tree.cx());
                        host.ui.state_changed();
                        host.frame_after(16.0);
                    }
                } else if !name.starts_with("look") {
                    demo::say(16, state::now_ms() + 5, false);
                    refresh(&mut host.ui.state, &mut host.ui.tree.cx());
                    host.ui.state_changed();
                }
                for _ in 0..24 {
                    host.frame_after(40.0);
                }
            }
            host.save_png(&format!("{folder}/{name}.png"));
        };
        shoot("list", 400.0, 720.0, Skin::Classic, "-");
        shoot("map", 1240.0, 800.0, Skin::Space, "");
        shoot("banner", 940.0, 760.0, Skin::Space, "");
        shoot("agent", 1240.0, 800.0, Skin::Pond, "api");
        for skin in Skin::ALL {
            shoot(&format!("look-{}", skin.name()), 1080.0, 640.0, skin, "");
        }
    }

    /// The open map with eight agents.
    fn eight(skin: Skin) -> drawnui::testing::Headless<App> {
        let mut host = menu_keys::host(Vec::new());
        let session = |pid: u32, name: &str, codex: bool, status: &str| Session {
            pid, id: format!("{pid:08}-0000-4000-8000-00000000100c"), name: name.into(), named: true, interactive: true, vscode: false, background: false, codex, claude_app: false,
            conversation: String::new(), title: String::new(), remote: String::new(), status: status.into(), waiting_for: String::new(), cwd: "C:\\Work".into(), since_ms: state::now_ms(),
        };
        host.ui.state.sessions = vec![session(1, "api", false, "busy"), session(2, "web", false, "idle"), session(3, "docs", true, "busy"), session(4, "release", false, "waiting"), session(5, "tests", true, "idle"), session(6, "design", false, "idle"), session(7, "store", true, "waiting")];
        let id = |pid: u32| session(pid, "", false, "").id;
        for (n, (from, to)) in [("api", id(2)), ("web", id(1)), ("docs", id(1)), ("api", id(3)), ("release", id(5)), ("tests", id(4)), ("Grok", id(1)), ("api", "agent-grok".into()), ("design", id(2)), ("release", id(1)), ("store", id(4)), ("docs", id(7))].into_iter().enumerate() {
            traffic::sent(&to, &format!("look{n}"), from, "The build is green", state::now_ms() - 9_000 * n as u64, true);
        }
        if std::env::var("AGENT_MAP_LIGHT").is_ok() {
            theme::set_dark(false);
            rebuild(&mut host.ui.state, &mut host.ui.tree.cx());
        }
        host.resize(1440, 900);
        host.ui.state.size = Size::new(1440.0, 900.0);
        rest(&mut host);
        toggle(&mut host.ui.state, &mut host.ui.tree.cx());
        dress(&mut host.ui.state, &mut host.ui.tree.cx(), skin);
        host
    }

    /// One look with a message on its way; AGENT_MAP_PNG (a folder) keeps pictures of some seconds of it.
    fn look(skin: Skin) {
        let _alone = traffic::alone();
        let folder = std::env::var("AGENT_MAP_PNG").ok();
        let id = |pid: u32| format!("{pid:08}-0000-4000-8000-00000000100c");
        let mut host = eight(skin);
        for shot in 0..if folder.is_some() { 4 } else { 1 } {
            for _ in 0..if shot == 0 { 3 } else { 16 } {
                host.frame_after(200.0);
            }
            traffic::sent(&id(3), &format!("look-new{shot}"), "api", "Docs page is live, please review the second part", state::now_ms() + 9 + shot, false);
            refresh(&mut host.ui.state, &mut host.ui.tree.cx());
            host.ui.state_changed();
            for _ in 0..8 {
                host.frame_after(100.0);
            }
            assert!(!host.ui.state.map.scene.borrow().flights.is_empty());
            assert!(host.ui.accessibility_nodes().iter().any(|n| n.label.starts_with("docs: ")));
            if let Some(f) = &folder { host.save_png(&format!("{f}/look-{}-{shot}.png", skin.name())); }
        }
    }

    #[test]
    fn opens_and_follows_messages() {
        let _alone = traffic::alone();
        let mut host = menu_keys::host(Vec::new());
        let folder = std::env::var("AGENT_MAP_PNG").ok();
        let light_theme = std::env::var("AGENT_MAP_LIGHT").is_ok();
        let now = state::now_ms();
        let session = |pid: u32, name: &str, codex: bool, status: &str| Session {
            pid, id: format!("{pid:08}-0000-4000-8000-000000000000"), name: name.into(), named: true, interactive: true, vscode: false, background: false, codex, claude_app: false,
            conversation: String::new(), title: "Working on it".into(), remote: String::new(), status: status.into(), waiting_for: String::new(), cwd: "C:\\Work".into(), since_ms: now,
        };
        host.ui.state.sessions = vec![session(1, "api", false, "busy"), session(2, "web", false, "idle"), session(3, "docs", true, "busy"), session(4, "release", false, "waiting"), session(5, "tests", true, "idle"), session(6, "design", false, "idle")];
        let id = |pid: u32| format!("{pid:08}-0000-4000-8000-000000000000");
        let mut n = 0;
        let mut send = |from: &str, to: String, times: usize, ago: u64, read: bool| for i in 0..times {
            n += 1;
            traffic::sent(&to, &format!("m{n}"), from, &format!("Message {i}: the build is green, please check the page and tell me what is left before the release goes out."), now - ago - i as u64 * 1000, read);
        };
        send("api", id(2), 14, 4_000_000, true);
        send("web", id(1), 9, 3_000_000, true);
        send("docs", id(1), 40, 200_000, true);
        send("api", id(3), 31, 100_000, true);
        send("release", id(5), 3, 900_000, false);
        send("tests", id(4), 5, 800_000, true);
        send("Grok", id(1), 4, 700_000, true);
        send("api", "agent-grok".into(), 6, 650_000, false);
        send("design", id(2), 2, 5_000_000, true);
        send("release", id(1), 7, 60_000, true);
        send("Agent Signals", id(1), 7, 60_000, true);
        if light_theme {
            theme::set_dark(false);
            rebuild(&mut host.ui.state, &mut host.ui.tree.cx());
        }
        host.resize(1160, 820);
        host.ui.state.size = Size::new(1160.0, 820.0);
        rest(&mut host);
        toggle(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state.map.list_width = 380.0;
        host.ui.state_changed();
        for _ in 0..4 {
            host.frame_after(300.0);
        }
        rest(&mut host);
        let has = |host: &drawnui::testing::Headless<App>, label: &str| host.ui.accessibility_nodes().iter().any(|n| n.label.starts_with(label));
        assert_eq!((host.ui.state.map.agents_total, host.ui.state.map.total), (7, 121), "the app's own reports are left out");
        assert!(has(&host, "Grok: sent 4, received 6, unread 6"));
        if let Some(f) = &folder { host.save_png(&format!("{f}/map.png")); }

        traffic::sent(&id(3), "new", "api", "Docs page is live, please review the second part", state::now_ms() + 5, false);
        refresh(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        host.frame_after(16.0);
        for _ in 0..40 {
            host.frame_after(20.0);
        }
        assert_eq!(host.ui.state.map.scene.borrow().flights.len(), 1);
        if let Some(f) = &folder { host.save_png(&format!("{f}/flight.png")); }
        rest(&mut host);
        assert!(host.ui.state.map.scene.borrow().flights.is_empty(), "the frames stop with the last message");

        {
            // Two minutes later the arrow stands still, also with one of its agents picked out.
            let mut scene = host.ui.state.map.scene.borrow_mut();
            let (last, now) = (scene.arrows.iter().map(|a| a.last_ms).max().unwrap(), scene.now);
            let mut moving = |now: u64| { scene.now = now; scene.arrows.iter().filter(|a| scene.fresh(a)).count() };
            assert!(moving(last + 119_000) > 0 && moving(last + 121_000) == 0);
            scene.now = now;
        }
        // What a tap on its card does; the host's own tap waits until nothing moves.
        select(&mut host.ui.state, &mut host.ui.tree.cx(), Some(("release".into(), "release".into(), Kind::Claude)));
        host.ui.state_changed();
        rest(&mut host);
        assert_eq!(host.ui.state.map.lines.len(), 15);
        if let Some(f) = &folder { host.save_png(&format!("{f}/selected.png")); }
        // Its attachments stand under the map; opened, they lead back to the map as it was.
        pictures::hold(&id(4));
        let shot = |n: u64, origin, source| Rc::new(pictures::Shot { at_ms: now - n * 1000, origin, title: format!("Shot {n}"), source });
        let pages = [shot(9, pictures::Origin::Page, pictures::Source::Page("https://claude.ai/artifact/x".into(), 1, None))];
        host.ui.state.gallery.all = (1..9).map(|n| shot(n, pictures::Origin::Seen, pictures::Source::File(format!("assets/map/{}.jpg", if n % 2 == 0 { "pond" } else { "meadow" }).into()))).chain(pages).collect();
        gallery::sift(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        rest(&mut host);
        if let Some(f) = &folder { host.save_png(&format!("{f}/strip.png")); }
        let find = |host: &drawnui::testing::Headless<App>, label: &str| host.ui.accessibility_nodes().iter().find(|n| n.label.starts_with(label)).map(|n| n.id);
        assert!(find(&host, "Attachments of web").is_none(), "none on an agent without any");
        for (what, back) in [("Shot 9", "← Agent map"), ("Shot 1,", "Escape"), ("Attachments of release", "Agent map")] {
            let at = find(&host, what).unwrap_or_else(|| panic!("{what} under the map"));
            host.ui.accessibility_activate(at);
            rest(&mut host);
            assert_eq!((host.ui.state.map.side, host.ui.state.gallery.all.len()), (Side::Pictures, 9), "{what}");
            if let Some(f) = &folder { host.save_png(&format!("{f}/opened.png")); }
            if back == "Escape" {
                assert!(escape(&mut host.ui.state, &mut host.ui.tree.cx()));
            } else {
                gallery::leave(&mut host.ui.state, &mut host.ui.tree.cx());
            }
            host.ui.state_changed();
            for _ in 0..4 {
                host.frame_after(300.0);
            }
            rest(&mut host);
            assert_eq!((host.ui.state.map.side, host.ui.state.map.cards[0].0.as_str(), host.ui.state.gallery.all.len()), (Side::Map, "release", 9), "back by {back}");
        }
        // A right click on a picture opens its menu, and no picture.
        let place = |host: &drawnui::testing::Headless<App>, label: &str| host.ui.accessibility_nodes().iter().find(|n| n.label.starts_with(label)).map(|n| (n.id, n.rect.center())).unwrap_or_else(|| panic!("{label}"));
        let (_, at) = place(&host, "Shot 1,");
        click(&mut host, MouseButton::Right, at);
        assert_eq!((host.ui.state.map.side, host.ui.state.gallery.menu.as_ref().map(|s| s.title.as_str())), (Side::Map, Some("Shot 1")));
        assert!(has(&host, "Open in its app") && has(&host, "Show in folder") && has(&host, "Copy"));
        if let Some(f) = &folder { host.save_png(&format!("{f}/picture-menu.png")); }
        close_popup(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        rest(&mut host);
        // A message typed to the one in the middle; it is the user's, in the list too.
        let typed = |host: &drawnui::testing::Headless<App>| chat::draft(&host.ui.state).to_string();
        let (_, at) = place(&host, "Message to release");
        click(&mut host, MouseButton::Left, at);
        host.type_text("Ship it");
        rest(&mut host);
        assert_eq!(typed(&host), "Ship it");
        if let Some(f) = &folder { host.save_png(&format!("{f}/typing.png")); }
        host.press_key("Enter");
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            host.frame_after(50.0);
        }
        assert_eq!(typed(&host), "");
        let line = &host.ui.state.map.lines[0];
        assert_eq!((line.from.2, line.to.1.as_str(), &*line.talk.text), (Kind::You, "release", "Ship it"));
        assert!(has(&host, "Sent. It wakes up"));
        if let Some(f) = &folder { host.save_png(&format!("{f}/sent.png")); }
        // What is typed stays with its agent; the list's menu leads to the field.
        let (_, at) = place(&host, "Message to release");
        click(&mut host, MouseButton::Left, at);
        host.type_text("Later");
        for (pid, name, text) in [(5, "tests", ""), (4, "release", "Later")] {
            host.ui.state.menu = Some(Menu { name: name.into(), pid, closed: None, at: Point::default(), confirm: false, modes: false });
            chat::open(&mut host.ui.state, &mut host.ui.tree.cx());
            host.ui.state_changed();
            rest(&mut host);
            let typed = typed(&host);
            assert_eq!((host.ui.state.map.cards[0].0.as_str(), typed.as_str()), (name, text));
            assert!(host.ui.tree.cx().get_mut(host.ui.state.chat.field).unwrap().is_focused());
        }
        host.type_text("!");
        assert_eq!(typed(&host), "Later!", "the draft stands in the field again");
        // A long message opens in a box that scrolls, and stays where it is read when others come.
        let long: String = (0..400).map(|n| format!("Line {n} of a long report.\n")).collect();
        traffic::sent(&id(4), "long", "tests", &long, state::now_ms() + 5, true);
        refresh(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        rest(&mut host);
        let (_, at) = place(&host, "From tests to release, <1m ago: Line 0");
        click(&mut host, MouseButton::Left, at);
        rest(&mut host);
        assert_eq!(host.ui.state.map.expanded.as_deref(), Some("long"));
        if let Some(f) = &folder { host.save_png(&format!("{f}/message.png")); }
        let (_, at) = place(&host, "From tests to release, <1m ago: Line 0");
        let before = host.ui.accessibility_nodes().len();
        assert!(before > 0);
        for _ in 0..10 {
            host.wheel(at.x, at.y, -3.0);
        }
        rest(&mut host);
        assert_eq!(host.ui.tree.cx().get_mut(host.ui.state.map.list).unwrap().viewport_offset_y(), 0.0, "the box scrolls, not the list");
        if let Some(f) = &folder { host.save_png(&format!("{f}/message-read.png")); }
        traffic::sent(&id(4), "after", "tests", "One more", state::now_ms() + 9, true);
        refresh(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        rest(&mut host);
        if let Some(f) = &folder { host.save_png(&format!("{f}/message-news.png")); }
        let (_, now_at) = place(&host, "From tests to release, <1m ago: Line 0");
        assert!((now_at.y - at.y).abs() < 2.0, "{} {}", now_at.y, at.y);
        // Each opened text has an X at its top right.
        let closes = |host: &drawnui::testing::Headless<App>| host.ui.accessibility_nodes().iter().filter(|n| n.label == tr("Close")).map(|n| n.rect.center()).collect::<Vec<_>>();
        assert_eq!(closes(&host).len(), 1);
        let x = closes(&host)[0];
        assert!(x.x > now_at.x && x.y < now_at.y, "top right of the message");
        click(&mut host, MouseButton::Left, x);
        rest(&mut host);
        assert_eq!(host.ui.state.map.expanded, None);
        let (_, at) = place(&host, "From tests to release, <1m ago: Line 0");
        click(&mut host, MouseButton::Left, at);
        rest(&mut host);
        assert_eq!(host.ui.state.map.expanded.as_deref(), Some("long"));
        let (_, at) = place(&host, "From tests to release, <1m ago: Line 0");
        click(&mut host, MouseButton::Left, at);
        rest(&mut host);
        assert_eq!(host.ui.state.map.expanded, None, "a second click folds it as well");
        // The last answer under the field opens the same way.
        let rich = "## Result\n\nThe **new build** is in `C:\\Users\\x_y_z`, see [the page](https://example.com).\n\n1. First, C:\\Users\\.claude\\save_page_1.jpg\n\n2. Second\n   - inner *point*\n\n**Open question:** ship it?\n- **A:** yes\n- **B:** no\n\n```\ncargo run --release\ncargo test\n```\n\nLast words.";
        host.ui.state.chat.answer = Some((rich.into(), state::now_ms()));
        host.ui.state.chat.whole = true;
        host.ui.state_changed();
        rest(&mut host);
        if let Some(f) = &folder { host.save_png(&format!("{f}/rich.png")); }
        host.ui.state.chat.whole = false;
        host.ui.state.chat.answer = Some((long.clone(), state::now_ms()));
        host.ui.state_changed();
        rest(&mut host);
        for scrolled in [true, false] {
            let (_, at) = place(&host, "Last answer: Line 0");
            let at = if scrolled { at } else { closes(&host)[0] };
            click(&mut host, MouseButton::Left, at);
            rest(&mut host);
            assert_eq!((host.ui.state.chat.whole, closes(&host).len()), (scrolled, scrolled as usize));
            if scrolled {
                let (_, at) = place(&host, "Last answer: Line 0");
                assert!(host.wheel(at.x, at.y, -3.0));
                rest(&mut host);
                assert!(host.ui.tree.cx().get_mut(host.ui.state.chat.room).unwrap().viewport_offset_y() < -100.0);
                if let Some(f) = &folder { host.save_png(&format!("{f}/answer.png")); }
            }
        }
        // "release" in the middle: the agents it talks to, and no other.
        assert_eq!(host.ui.state.map.cards.iter().map(|c| c.0.as_str()).collect::<Vec<_>>()[0], "release");
        assert!(has(&host, "tests: ") && !has(&host, "Grok: "));
        // The one in the middle stays there when it is clicked; a right click opens a menu and moves nobody.
        let (_, at) = place(&host, "release: ");
        for button in [MouseButton::Left, MouseButton::Right] {
            click(&mut host, button, at);
            assert_eq!(host.ui.state.map.cards[0].0, "release");
        }
        let (tests, at) = place(&host, "tests: ");
        click(&mut host, MouseButton::Right, at);
        assert_eq!((host.ui.state.map.cards[0].0.as_str(), host.ui.state.menu.as_ref().map(|m| (m.name.as_str(), m.pid))), ("release", Some(("tests", 5))));
        // Enter or a screen reader, after a right click.
        host.ui.accessibility_activate(tests);
        rest(&mut host);
        assert_eq!(host.ui.state.map.cards[0].0, "tests");
        // From the list: an agent with nothing in the chosen time gets a longer one.
        assert!(center(&mut host.ui.state, &mut host.ui.tree.cx(), "api"));
        assert!(!center(&mut host.ui.state, &mut host.ui.tree.cx(), "api"), "the second click is the list's own");
        host.ui.state_changed();
        rest(&mut host);
        assert_eq!(host.ui.state.map.cards[0].0, "api");

        // The help takes the map's place, and Escape closes it.
        show(&mut host.ui.state, &mut host.ui.tree.cx(), Side::Help);
        host.ui.state_changed();
        rest(&mut host);
        assert!(!has(&host, "docs: ") && has(&host, "Close the help"));
        if let Some(f) = &folder { host.save_png(&format!("{f}/help.png")); }
        assert!(escape(&mut host.ui.state, &mut host.ui.tree.cx()) && host.ui.state.map.side == Side::None);
        show(&mut host.ui.state, &mut host.ui.tree.cx(), Side::Map);
        toggle(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        rest(&mut host);
        assert!(!has(&host, "release: "), "closed: nothing of it is left");
    }
}
