//! The Agent map: who sends messages to whom through Agent Signals, live. It opens at the right of
//! the list and makes the window wider for it. Agents stand on a ring; an arrow per direction gets
//! thicker with the messages it carried, in the color of the sender's program. A message on its way
//! runs along its arrow with its first words; below, the messages themselves, newest first.

use super::*;
use crate::traffic::{self, Talk};
use drawnui::skia::{Font, MaskFilter, BlurStyle, Paint, PaintStyle, Path, PathBuilder, RRect};
use drawnui::{Container, FrameTick, LayoutCx, PaintCx, downcast_state};
use std::cell::RefCell;
use std::rc::Rc;

/// What the window gets wider by, and the height it gets at least.
const WIDTH: f32 = 780.0;
const HEIGHT: f32 = 820.0;
/// Under this the map has no room beside the list and takes the whole window.
const MIN_WIDTH: f32 = 320.0;
/// Messages the list under the map shows at most.
const MAX_ROWS: usize = 300;
const CARD_WIDTH: f32 = 150.0;
/// A message runs along its arrow, its words stay readable, then it is gone.
const FLIGHT_MS: f64 = 1300.0;
const WORDS_MS: f64 = 5000.0;
const RING_MS: f64 = 700.0;
/// An arrow used this recently is drawn at full strength.
const FRESH_MS: u64 = 10 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Claude,
    Codex,
    Other,
}

impl Kind {
    fn color(self) -> u32 {
        let dark = theme::is_dark();
        match self {
            Kind::Claude if dark => 0xE58A68,
            Kind::Claude => 0xC2572F,
            Kind::Codex if dark => 0x2DD4BF,
            Kind::Codex => 0x0F8F83,
            Kind::Other if dark => 0xB59CFB,
            Kind::Other => 0x7C3AED,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Kind::Claude => icons::ASTERISK,
            Kind::Codex => icons::CODEX,
            Kind::Other => icons::BOT,
        }
    }
}

/// An agent on the ring.
#[derive(Clone, Debug)]
struct Agent {
    /// Its name in lower case: sessions of one name, one after another, are one agent.
    key: String,
    name: String,
    kind: Kind,
    sent: usize,
    received: usize,
    unread: usize,
}

/// The messages from one agent to another.
#[derive(Clone, Debug)]
struct Arrow {
    from: usize,
    to: usize,
    count: usize,
    last_ms: u64,
}

/// A message on its way.
struct Flight {
    from: String,
    to: String,
    words: String,
    /// The frame time it started at; 0: at the next frame.
    start: f64,
}

/// A message of the list, its sides named.
#[derive(Clone, Debug)]
struct Line {
    talk: Talk,
    from: (String, String, Kind),
    to: (String, String, Kind),
}

/// What the map draws.
#[derive(Default)]
struct Scene {
    agents: Vec<Agent>,
    arrows: Vec<Arrow>,
    flights: Vec<Flight>,
    /// The frame time.
    time: f64,
    now: u64,
    /// The first agent stands in the middle: most of the others talk to it.
    hub: bool,
    /// Only this agent's arrows are lit, or only this one arrow.
    lit: Option<usize>,
    lit_pair: Option<(usize, usize)>,
}

pub struct MapState {
    open: bool,
    /// The list's width while the map is beside it.
    list_width: f32,
    /// The window's height before the map made it higher.
    grew: f32,
    opened_at: u64,
    hours: u64,
    /// The agent whose messages are listed, the agent and the message under the mouse, and the
    /// message shown in full.
    selected: Option<String>,
    hovered: Option<String>,
    hovered_line: Option<String>,
    expanded: Option<String>,
    /// Messages up to this time were there before: newer ones fly.
    flown_ms: u64,
    /// What the scene was made from.
    seen: (u64, u64, u64, u64, usize, Option<String>),
    total: usize,
    agents_total: usize,
    lines: Vec<Line>,
    /// Session ids and what they were called, kept when a session leaves the list.
    names: HashMap<String, (String, Kind)>,
    scene: Rc<RefCell<Scene>>,
    grid: Handle<SkiaLayout>,
    shell: Handle<SkiaShell>,
    panel: Handle<SkiaShape>,
    graph: Handle<Graph>,
    feed: Handle<SkiaLayout>,
    /// The agents the ring's cards were built for.
    cards: Vec<(String, Kind)>,
}

impl Default for MapState {
    fn default() -> Self {
        Self {
            open: false,
            list_width: 380.0,
            grew: 0.0,
            opened_at: 0,
            hours: 24,
            selected: None,
            hovered: None,
            hovered_line: None,
            expanded: None,
            flown_ms: 0,
            seen: Default::default(),
            total: 0,
            agents_total: 0,
            lines: Vec::new(),
            names: HashMap::new(),
            scene: Default::default(),
            grid: Handle::default(),
            shell: Handle::default(),
            panel: Handle::default(),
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
    if app.map.open {
        let list = app.map.list_width;
        let panel = panel(app);
        built.column_definitions(vec![GridLength::Absolute(list), GridLength::STAR]).children((shell, panel))
    } else {
        built.children((shell,))
    }
}

pub fn toggle(app: &mut App, cx: &mut Cx) {
    app.map.open = !app.map.open;
    if app.map.open {
        app.map.list_width = app.size.width.clamp(300.0, 520.0);
        app.map.grew = (HEIGHT - app.size.height).max(0.0);
        app.map.opened_at = state::now_ms();
        app.map.flown_ms = app.map.opened_at;
        let _ = app.tx.send(Cmd::Grow(WIDTH, app.map.grew));
        let panel = panel(app);
        cx.add_child(app.map.grid, panel);
        // The cards and the list are filled once the panel is in the window; a window that could
        // not grow gives the map all its room.
        cx.after(app.root, 30.0, |app: &mut App, cx| refresh(app, cx));
        cx.after(app.root, 900.0, |app: &mut App, cx| fit(app, cx));
    } else {
        let _ = app.tx.send(Cmd::Grow(app.map.list_width - app.size.width, -app.map.grew));
        cx.remove(app.map.panel);
        app.map.cards.clear();
        app.map.seen = Default::default();
        app.map.lines.clear();
        app.map.scene.take();
    }
    fit(app, cx);
}

/// Shares the window between the list and the map.
pub fn fit(app: &mut App, cx: &mut Cx) {
    let map = &app.map;
    let opening = state::now_ms().saturating_sub(map.opened_at) < 800;
    let list = !map.open || opening || app.size.width >= map.list_width + MIN_WIDTH;
    if let Some(mut grid) = cx.get_mut(map.grid) {
        grid.set_column_definitions(match (map.open, list) {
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
fn who(app: &App, talk_name: &str, pretty: &HashMap<String, String>) -> (String, String, Kind) {
    let named = |name: String, kind: Kind| (name.to_lowercase(), name, kind);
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
    named(name, known.unwrap_or(Kind::Other))
}

/// Makes the scene again when messages, sessions or what is chosen changed; new messages fly.
pub fn refresh(app: &mut App, cx: &mut Cx) {
    if !app.map.open || cx.find::<Graph>(app.map.graph).is_none() {
        return;
    }
    let now = state::now_ms();
    // The minute counts too: messages get older than the chosen time.
    let room = room(app);
    let key = (traffic::version(), app.seen, now / 60_000, app.map.hours, room, app.map.selected.clone());
    if key == app.map.seen {
        return;
    }
    if room != app.map.seen.4 {
        // Another number of agents fits: they take their places anew.
        app.map.cards.clear();
        cx.clear_children(app.map.graph);
    }
    app.map.seen = key;
    for s in &app.sessions {
        app.map.names.insert(s.transcript_id().to_string(), (s.name.clone(), if s.codex { Kind::Codex } else { Kind::Claude }));
    }
    for s in &app.inactive {
        app.map.names.entry(s.id.clone()).or_insert_with(|| (s.label.clone(), if s.codex { Kind::Codex } else { Kind::Claude }));
    }
    let talks = traffic::since(now.saturating_sub(app.map.hours * 3_600_000));
    for id in talks.iter().flat_map(|t| [&t.from, &t.to]).filter(|id| traffic::is_id(id)) {
        if !app.map.names.contains_key(id) && let Some((name, codex)) = traffic::forgotten(id) {
            app.map.names.insert(id.clone(), (name, if codex { Kind::Codex } else { Kind::Claude }));
        }
    }
    let pretty: HashMap<String, String> = talks.iter().filter(|t| !traffic::is_id(&t.from)).map(|t| (mailbox_name(&t.from), t.from.clone())).collect();
    let mut seen: HashMap<String, (String, String, Kind)> = HashMap::new();
    let mut lines: Vec<Line> = Vec::with_capacity(talks.len());
    for talk in talks {
        let mut side = |name: &str| seen.entry(name.to_string()).or_insert_with(|| who(app, name, &pretty)).clone();
        let (from, to) = (side(&talk.from), side(&talk.to));
        // A message without a sender has nobody to draw it from.
        if !from.0.is_empty() {
            lines.push(Line { talk, from, to });
        }
    }

    let (agents, arrows) = tally(&lines);
    app.map.agents_total = agents.len();
    app.map.total = lines.len();
    let old: Vec<String> = app.map.cards.iter().map(|(k, _)| k.clone()).collect();
    let (agents, arrows) = ring(agents, arrows, &old, room);
    if app.map.selected.as_ref().is_some_and(|s| !lines.iter().any(|l| l.from.0 == *s || l.to.0 == *s)) {
        app.map.selected = None;
    }
    {
        let mut scene = app.map.scene.borrow_mut();
        for l in lines.iter().filter(|l| l.talk.at_ms > app.map.flown_ms) {
            let words: String = l.talk.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let words = if words.chars().count() > 44 { words.chars().take(43).collect::<String>() + "…" } else { words };
            scene.flights.push(Flight { from: l.from.0.clone(), to: l.to.0.clone(), words, start: 0.0 });
        }
        // A burst: the last ones are enough to follow.
        let extra = scene.flights.len().saturating_sub(8);
        scene.flights.drain(..extra);
        let middle = hub(agents.len(), &arrows);
        if scene.hub != middle && let Some(mut graph) = cx.get_mut(app.map.graph) {
            graph.mark(Dirty::MEASURE);
        }
        scene.hub = middle;
        scene.agents = agents;
        scene.arrows = arrows;
        scene.now = now;
    }
    app.map.flown_ms = lines.last().map_or(app.map.flown_ms, |l| l.talk.at_ms.max(app.map.flown_ms));
    let selected = app.map.selected.clone();
    lines.retain(|l| selected.as_ref().is_none_or(|s| l.from.0 == *s || l.to.0 == *s));
    lines.reverse();
    lines.truncate(MAX_ROWS);
    app.map.lines = lines;
    cx.items_reset(app.map.feed);

    let cards: Vec<(String, Kind)> = app.map.scene.borrow().agents.iter().map(|a| (a.key.clone(), a.kind)).collect();
    if cards != app.map.cards {
        cx.clear_children(app.map.graph);
        for (key, kind) in &cards {
            cx.add_child(app.map.graph, card(key.clone(), *kind));
        }
        app.map.cards = cards;
    }
    light(app, cx);
    if !app.map.scene.borrow().flights.is_empty() {
        cx.stop_frame_loop(app.map.graph);
        cx.start_frame_loop(app.map.graph, fly);
    }
}

/// How many agents fit the ring: two neighbours at its top must not touch. The busiest are shown.
fn room(app: &App) -> usize {
    let list = if app.size.width >= app.map.list_width + MIN_WIDTH { app.map.list_width } else { 0.0 };
    let radius = (app.size.width - list - CARD_WIDTH - 28.0) / 2.0;
    (std::f32::consts::TAU / (CARD_WIDTH / radius.max(CARD_WIDTH)).asin()).clamp(4.0, 20.0) as usize
}

/// How a mailbox file spells an outside agent's name.
fn mailbox_name(name: &str) -> String {
    name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// The agents, busiest first, and the arrows between them.
fn tally(lines: &[Line]) -> (Vec<Agent>, Vec<(String, String, usize, u64)>) {
    let mut agents: HashMap<&str, Agent> = HashMap::new();
    let mut arrows: HashMap<(&str, &str), (usize, u64)> = HashMap::new();
    for l in lines {
        for (side, sends) in [(&l.from, true), (&l.to, false)] {
            let a = agents.entry(&side.0).or_insert_with(|| Agent { key: side.0.clone(), name: side.1.clone(), kind: side.2, sent: 0, received: 0, unread: 0 });
            if sends {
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

/// Whether the first agent goes to the middle: it talks to at least three, and half of all.
fn hub(agents: usize, arrows: &[Arrow]) -> bool {
    let friends = (1..agents).filter(|&i| arrows.iter().any(|a| (a.from, a.to) == (0, i) || (a.from, a.to) == (i, 0))).count();
    friends >= 3 && friends * 2 >= agents - 1
}

/// What is lit: the arrow of the message under the mouse, else the agent under it, else the
/// chosen agent.
fn light(app: &mut App, cx: &mut Cx) {
    {
        let mut scene = app.map.scene.borrow_mut();
        let place = |key: &str| scene.agents.iter().position(|a| a.key == key);
        let line = app.map.hovered_line.as_ref().and_then(|id| app.map.lines.iter().find(|l| l.talk.id == *id));
        let pair = line.and_then(|l| Some((place(&l.from.0)?, place(&l.to.0)?)));
        let agent = app.map.hovered.as_deref().or(app.map.selected.as_deref()).and_then(place);
        scene.lit_pair = pair;
        scene.lit = agent;
    }
    if let Some(mut graph) = cx.get_mut(app.map.graph) {
        graph.mark(Dirty::DRAW);
    }
}

/// One frame of the messages under way; the frames stop with the last one.
fn fly(id: ControlId, time: f64, state: &mut dyn std::any::Any, cx: &mut Cx<'_>) -> FrameTick {
    let app = downcast_state::<App>(state);
    let mut scene = app.map.scene.borrow_mut();
    scene.time = time;
    for (i, f) in scene.flights.iter_mut().filter(|f| f.start == 0.0).enumerate() {
        // One after another, so each is seen.
        f.start = time + i as f64 * 350.0;
    }
    scene.flights.retain(|f| time - f.start < WORDS_MS);
    if let Some(mut graph) = cx.find_mut::<Graph>(id) {
        graph.mark(Dirty::DRAW);
    }
    FrameTick { keep: !scene.flights.is_empty(), state_touched: false }
}

// ---------------------------------------------------------------- the panel

fn panel(app: &mut App) -> Build<SkiaShape> {
    let scene = app.map.scene.clone();
    let hours = |text: &'static str, hours: u64| {
        chip(text, move |app: &App| app.map.hours == hours, move |app: &mut App, cx| {
            app.map.hours = hours;
            // Another time, another set of agents: they take their places anew.
            app.map.cards.clear();
            cx.clear_children(app.map.graph);
            refresh(app, cx);
        })
    };
    let legend = |kind: Kind, text: &'static str| {
        SkiaRow::new().spacing(5).children((
            SkiaSvg::from_string(kind.icon()).width_request(12).height_request(12).tint_color(hex(kind.color())).vertical_options(LayoutOptions::Center),
            label(text, 12).text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center),
        ))
    };
    SkiaShape::new()
        .column(1)
        .fill()
        .background_color(hex(pal().bg))
        .accessibility_role(Aria::REGION)
        .accessibility_label(tr("Agent map"))
        .assign(&mut app.map.panel)
        .children(SkiaGrid::new().fill().column_definitions("1, *").row_definitions("Auto, 3*, 1, Auto, 2*").row_spacing(0).column_spacing(0).children((
            SkiaShape::new().fill().row_span(5).background_color(hex(pal().border)),
            // Header: what it is and how much, the time it covers, close; the colors under it.
            SkiaStack::new().column(1).fill_x().spacing(8).padding((14, 10, 10, 8)).children((
                SkiaGrid::new().fill_x().column_definitions("*, Auto, Auto").column_spacing(10).children((
                    SkiaStack::new().spacing(0).vertical_options(LayoutOptions::Center).children((
                        label(tr("Agent map"), 16).text_color(hex(pal().text)).accessibility_role(Aria::HEADING),
                        label("", 12).text_color(hex(pal().text_soft)).max_lines(1).accessibility_role(Aria::STATUS).observe(|me, app: &App| {
                            let (shown, all) = (app.map.cards.len(), app.map.agents_total);
                            let values = [("messages", app.map.total.to_string()), ("agents", all.to_string()), ("shown", shown.to_string())];
                            let values: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
                            me.set_text(if shown < all { trf("Messages: {messages} · Agents: {agents}, the {shown} busiest shown", &values) } else { trf("Messages: {messages} · Agents: {agents}", &values) });
                        }),
                    )),
                    SkiaRow::new().column(1).spacing(6).vertical_options(LayoutOptions::Center).accessibility_role(Aria::RADIO_GROUP).accessibility_label(tr("Time shown")).children((
                        hours(tr("1 hour"), 1),
                        hours(tr("24 hours"), 24),
                        hours(tr("7 days"), 168),
                    )),
                    icon_button(icons::X, tr("Close the map"), tr("Closes the Agent map"), toggle).column(2),
                )),
                SkiaRow::new().spacing(14).children((legend(Kind::Claude, "Claude"), legend(Kind::Codex, "Codex"), legend(Kind::Other, tr("Other agents")))),
            )),
            Build::new(Graph { layout: SkiaLayout::default(), scene })
                .column(1)
                .row(1)
                .fill()
                .accessibility_role(Aria::LIST)
                .accessibility_label(tr("Agents"))
                // A click beside the agents shows everybody's messages again.
                .on_tapped(|_me, app: &mut App, cx| select(app, cx, None))
                .assign(&mut app.map.graph),
            SkiaStack::new().column(1).row(1).center().spacing(4).input_transparent(true).observe(|me, app: &App| me.set_is_visible(app.map.total == 0)).children((
                label(tr("No messages in this time."), 14).text_color(hex(pal().text)).horizontal_options(LayoutOptions::Center).accessibility_role(Aria::TEXT),
                label(tr("Messages agents send each other through Agent Signals show here as they happen."), 12)
                    .text_color(hex(pal().text_soft))
                    .maximum_width_request(320)
                    .horizontal_text_alignment(TextAlignment::Center)
                    .horizontal_options(LayoutOptions::Center)
                    .accessibility_role(Aria::TEXT),
            )),
            SkiaShape::new().column(1).row(2).fill_x().height_request(1).background_color(hex(pal().border)),
            // Whose messages the list shows; the X shows all again.
            SkiaRow::new().column(1).row(3).height_request(34).spacing(4).padding((14, 7, 10, 5)).children((
                label("", 13).text_color(hex(pal().text)).vertical_options(LayoutOptions::Center).accessibility_role(Aria::HEADING).observe(|me, app: &App| {
                    let name = app.map.selected.as_ref().and_then(|k| app.map.scene.borrow().agents.iter().find(|a| a.key == *k).map(|a| a.name.clone()));
                    me.set_text(name.map_or(tr("All messages").to_string(), |name| trf("Messages of {name}", &[("name", &name)])));
                }),
                icon_button(icons::X, tr("Show all messages"), "", |app, cx| select(app, cx, None)).height_request(20).observe(|me, app: &App| me.set_is_visible(app.map.selected.is_some())),
            )),
            SkiaScroll::new()
                .column(1)
                .row(4)
                .fill()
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

fn select(app: &mut App, cx: &mut Cx, key: Option<String>) {
    app.map.selected = key;
    app.map.expanded = None;
    refresh(app, cx);
    light(app, cx);
}

/// An agent on the ring: its program's mark, its name, its state's dot, what it sent and got. A
/// click lists its messages, a second one everybody's.
fn card(key: String, kind: Kind) -> Build<SkiaShape> {
    let find = { let key = key.clone(); move |app: &App| app.map.scene.borrow().agents.iter().find(|a| a.key == key).cloned() };
    let session = { let key = key.clone(); move |app: &App| app.sessions.iter().find(|s| s.name.to_lowercase() == key).cloned() };
    let color = {
        let key = key.clone();
        move |app: &App| row_color(app.tint(&key), false, app.map.hovered.as_deref() == Some(key.as_str()))
    };
    let (shade, hover_key, tap_key, agent, name_of, counts_of, unread_of, live) = (color.clone(), key.clone(), key.clone(), find.clone(), find.clone(), find.clone(), find.clone(), session.clone());
    SkiaShape::new()
        .maximum_width_request(CARD_WIDTH)
        .corner_radius(10)
        .padding((9, 5, 10, 6))
        .stroke_width(1.55)
        .use_cache(CacheType::Image)
        .accessibility_role(Aria::BUTTON)
        .accessibility_hint(tr("Shows only its messages"))
        .observe(move |me, app: &App| {
            let chosen = app.map.selected.as_deref() == Some(key.as_str());
            me.set_background_color(color(app));
            me.set_stroke_color(hex(if chosen { pal().accent } else { mix(pal().border, kind.color(), 0.45) }));
            me.set_accessibility_is_pressed(Some(chosen));
            if let Some(a) = agent(app) {
                let values = [("name", a.name.clone()), ("sent", a.sent.to_string()), ("received", a.received.to_string()), ("unread", a.unread.to_string())];
                let values: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
                me.set_accessibility_label(trf("{name}: sent {sent}, received {received}, unread {unread}", &values));
            }
        })
        .on_hovered(move |me, app: &mut App, cx, on| {
            app.map.hovered = on.then(|| hover_key.clone());
            me.set_background_color(shade(app));
            light(app, cx);
        })
        .on_tapped(move |_me, app: &mut App, cx| {
            let key = (app.map.selected.as_ref() != Some(&tap_key)).then(|| tap_key.clone());
            select(app, cx, key);
        })
        .children(SkiaStack::new().spacing(1).children((
            SkiaGrid::new().column_definitions("Auto, Auto, Auto").column_spacing(5).children((
                SkiaSvg::from_string(kind.icon()).width_request(12).height_request(12).tint_color(hex(kind.color())).vertical_options(LayoutOptions::Center),
                label("", 13).column(1).maximum_width_request(CARD_WIDTH - 52.0).max_lines(1).text_color(hex(pal().text)).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
                    if let Some(a) = name_of(app) {
                        me.set_text(a.name);
                    }
                }),
                SkiaShape::new().column(2).corner_radius(3.5).width_request(7).height_request(7).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
                    let s = live(app);
                    me.set_is_visible(s.is_some());
                    if let Some(s) = s {
                        me.set_background_color(status_color(&s.status));
                    }
                }),
            )),
            SkiaRow::new().spacing(8).children((
                label("", 11).max_lines(1).text_color(hex(pal().text_soft)).observe(move |me, app: &App| {
                    if let Some(a) = counts_of(app) {
                        // No-break spaces: a label folds plain ones into one.
                        me.set_text(format!("↑\u{A0}{}\u{A0}\u{A0}\u{A0}↓\u{A0}{}", a.sent, a.received));
                    }
                }),
                label("", 11).max_lines(1).text_color(hex(pal().waiting)).observe(move |me, app: &App| {
                    let unread = unread_of(app).map_or(0, |a| a.unread);
                    me.set_is_visible(unread > 0);
                    me.set_text(trf("{count} unread", &[("count", &unread.to_string())]));
                }),
            )),
        )))
}

#[derive(Default)]
struct MessageCell {
    cell: Handle<SkiaShape>,
    from: Handle<SkiaLabel>,
    to: Handle<SkiaLabel>,
    when: Handle<SkiaLabel>,
    text: Handle<SkiaLabel>,
}

/// One message: who to whom and when, then its first lines; a click shows it whole.
fn message_cell() -> (Build<SkiaShape>, MessageCell) {
    let mut handles = MessageCell::default();
    let row = |me: &Mut<'_, SkiaShape>, app: &App| me.base().context_index.and_then(|i| app.map.lines.get(i)).map(|l| l.talk.id.clone());
    let side = || label("", 12).max_lines(1).vertical_options(LayoutOptions::Center);
    let cell = SkiaShape::new()
        .fill_x()
        .corner_radius(8)
        .background_color(hex(pal().row))
        .padding((10, 6, 10, 7))
        .use_cache(CacheType::Image)
        .accessibility_role(Aria::BUTTON)
        .accessibility_hint(tr("Shows the whole message"))
        .on_hovered(move |me, app: &mut App, cx, on| {
            app.map.hovered_line = if on { row(me, app) } else { None };
            me.set_background_color(row_color(None, false, on));
            light(app, cx);
        })
        .on_tapped(move |me, app: &mut App, cx| {
            let Some(id) = row(me, app) else { return };
            let old = app.map.expanded.take();
            if old.as_ref() != Some(&id) {
                app.map.expanded = Some(id.clone());
            }
            for (i, line) in app.map.lines.iter().enumerate() {
                if line.talk.id == id || old.as_ref() == Some(&line.talk.id) {
                    cx.items_changed(app.map.feed, i);
                }
            }
        })
        .assign(&mut handles.cell)
        .children(SkiaStack::new().fill_x().spacing(2).children((
            SkiaGrid::new().fill_x().column_definitions("*, Auto").column_spacing(8).children((
                SkiaRow::new().spacing(6).children((
                    side().assign(&mut handles.from),
                    label("→", 12).text_color(hex(pal().muted)).vertical_options(LayoutOptions::Center),
                    side().assign(&mut handles.to),
                )),
                label("", 12).column(1).text_color(hex(pal().muted)).assign(&mut handles.when),
            )),
            label("", 13).fill_x().text_color(hex(pal().answer)).assign(&mut handles.text),
        )));
    (cell, handles)
}

fn bind_message(cell: &MessageCell, app: &App, row: usize, cx: &mut Cx) {
    let Some(line) = app.map.lines.get(row) else { return };
    let whole = app.map.expanded.as_ref() == Some(&line.talk.id);
    let when = trf("{age} ago", &[("age", &state::age(app.now.saturating_sub(line.talk.at_ms)))]);
    let flat = line.talk.text.split_whitespace().take(60).collect::<Vec<_>>().join(" ");
    if let Some(mut me) = cx.get_mut(cell.cell) {
        me.set_background_color(row_color(None, false, false));
        me.set_accessibility_label(trf("From {from} to {to}, {when}: {text}", &[("from", &line.from.1), ("to", &line.to.1), ("when", &when), ("text", &flat)]));
    }
    for (handle, side) in [(cell.from, &line.from), (cell.to, &line.to)] {
        if let Some(mut me) = cx.get_mut(handle) {
            me.set_text(side.1.clone());
            me.set_text_color(hex(side.2.color()));
        }
    }
    if let Some(mut me) = cx.get_mut(cell.when) {
        me.set_text_color(hex(if line.talk.read { pal().muted } else { pal().waiting }));
        me.set_text(if line.talk.read { when } else { format!("{} · {when}", tr("unread")) });
    }
    if let Some(mut me) = cx.get_mut(cell.text) {
        me.set_max_lines(if whole { -1 } else { 2 });
        me.set_text(if whole { line.talk.text.clone() } else { flat });
    }
}

// ---------------------------------------------------------------- the drawing

/// The ring of agents (its children, in the scene's order) and the arrows between them.
struct Graph {
    layout: SkiaLayout,
    scene: Rc<RefCell<Scene>>,
}

impl Container for Graph {}

/// A curved arrow, already cut at the two cards.
struct Curve {
    a: Point,
    c: Point,
    b: Point,
}

impl Curve {
    fn at(&self, t: f32) -> Point {
        let u = 1.0 - t;
        Point::new(u * u * self.a.x + 2.0 * u * t * self.c.x + t * t * self.b.x, u * u * self.a.y + 2.0 * u * t * self.c.y + t * t * self.b.y)
    }

    /// The part from `s` to `t`.
    fn part(&self, s: f32, t: f32) -> Curve {
        let mix = |p: Point, q: Point, k: f32| Point::new(p.x + (q.x - p.x) * k, p.y + (q.y - p.y) * k);
        let (a, b) = (self.at(s), self.at(t));
        // The blossom of the quadratic at (s, t) is the middle point of its part.
        let c = mix(mix(self.a, self.c, s), mix(self.c, self.b, s), t);
        Curve { a, c, b }
    }

    fn path(&self) -> Path {
        PathBuilder::new().move_to(self.a).quad_to(self.c, self.b).detach()
    }
}

/// The arrow from one card to another: bent toward the middle of the ring, or around an agent that
/// stands there, each direction on its own side, from edge to edge of the cards.
fn curve(from: Rect, to: Rect, middle: Point, around: bool, scale: f32) -> Option<Curve> {
    let (a, b) = (from.center(), to.center());
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = dx.hypot(dy);
    if length < 1.0 {
        return None;
    }
    let half = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let (tx, ty) = (half.x - middle.x, half.y - middle.y);
    let far = tx.hypot(ty);
    let (px, py) = if around {
        // An agent stands in the middle: the arrow passes it at a distance. Its own middle is half
        // way between `half` and `c`.
        let (ux, uy) = if far > 1.0 { (tx / far, ty / far) } else { (-dy / length, dx / length) };
        let push = ((105.0 * scale - far) * 2.0).max(0.0);
        (ux * push, uy * push)
    } else {
        (-tx * 0.35, -ty * 0.35)
    };
    let gap = |r: Rect, by: f32| Rect::new(r.left - by, r.top - by, r.right + by, r.bottom + by);
    let (from, to) = (gap(from, 3.0 * scale), gap(to, 5.0 * scale));
    let inside = |r: &Rect, p: Point| p.x > r.left && p.x < r.right && p.y > r.top && p.y < r.bottom;
    let steps = 96;
    let t = |i: i32| i as f32 / steps as f32;
    let mut found = None;
    // Cards close to each other leave no room between them: the arrow bows out until it shows.
    for side in [20.0, 45.0, 75.0, 110.0] {
        let side = side * scale;
        let whole = Curve { a, c: Point::new(half.x + px - dy / length * side, half.y + py + dx / length * side), b };
        let start = (0..=steps).find(|&i| !inside(&from, whole.at(t(i))));
        let end = start.and_then(|start| (start..=steps).find(|&i| inside(&to, whole.at(t(i)))));
        let (Some(start), Some(end)) = (start, end) else { continue };
        if end <= start + 1 {
            continue;
        }
        let part = whole.part(t(start), t(end));
        let long = (part.b.x - part.a.x).hypot(part.b.y - part.a.y) > 40.0 * scale;
        found = Some(part);
        if long {
            break;
        }
    }
    found
}

/// Where a message's words go: beside the middle of its arrow, off the arrow and off the cards.
fn words_place(curve: &Curve, size: Size, cards: &[Rect], room: Rect, scale: f32) -> Rect {
    let edge = 4.0 * scale;
    let hits = |a: &Rect, b: &Rect| a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
    let mut best = (usize::MAX, Rect::default());
    for away in [24.0, 48.0, 76.0, 110.0, 150.0] {
        for (t, up) in [(0.5, 1.0), (0.5, -1.0), (0.3, 1.0), (0.3, -1.0), (0.7, 1.0), (0.7, -1.0)] {
            let at = curve.at(t);
            let x = (at.x - size.width / 2.0).clamp(room.left + edge, (room.right - size.width - edge).max(room.left + edge));
            let y = (at.y + up * away * scale - size.height / 2.0).clamp(room.top + edge, (room.bottom - size.height - edge).max(room.top + edge));
            let place = Rect::from_xywh(x, y, size.width, size.height);
            let on_arrow = (0..=24).map(|i| curve.at(i as f32 / 24.0)).filter(|p| p.x > place.left - edge && p.x < place.right + edge && p.y > place.top - edge && p.y < place.bottom + edge).count();
            let cost = cards.iter().filter(|c| hits(c, &place)).count() * 100 + on_arrow;
            if cost == 0 {
                return place;
            }
            if cost < best.0 {
                best = (cost, place);
            }
        }
    }
    best.1
}

impl Control for Graph {
    fn inner(&self) -> Option<&dyn Control> {
        Some(&self.layout)
    }

    fn inner_mut(&mut self) -> Option<&mut dyn Control> {
        Some(&mut self.layout)
    }

    fn measure(&mut self, cx: &mut LayoutCx, width: f32, height: f32) -> Size {
        for i in 0..cx.child_count() {
            let child = cx.child(i);
            cx.measure_child(child, width, height);
        }
        Size::new(if width.is_finite() { width } else { 0.0 }, if height.is_finite() { height } else { 0.0 })
    }

    /// Evenly around an ellipse as large as the cards leave room for, from the top; two agents stand
    /// left and right. With a hub, that one in the middle and its best partner right of it.
    fn arrange(&mut self, cx: &mut LayoutCx) {
        let (rect, count, pad) = (cx.base().rect, cx.child_count(), 14.0 * cx.scale);
        let sizes: Vec<Size> = (0..count).map(|i| cx.child_base(cx.child(i)).measured).collect();
        let widest = sizes.iter().map(|s| s.width).fold(0.0, f32::max);
        let highest = sizes.iter().map(|s| s.height).fold(0.0, f32::max);
        let (rx, ry) = (((rect.width() - widest) / 2.0 - pad).max(0.0), ((rect.height() - highest) / 2.0 - pad).max(0.0));
        let middle = rect.center();
        let hub = self.scene.borrow().hub as usize;
        let first = match (hub, count) {
            (1, _) => 0.0,
            (_, 2) => std::f32::consts::PI,
            _ => -std::f32::consts::FRAC_PI_2,
        };
        for (i, size) in sizes.iter().enumerate() {
            let angle = first + (i as f32 - hub as f32) / (count - hub).max(1) as f32 * std::f32::consts::TAU;
            let out = if i < hub { 0.0 } else { 1.0 };
            let (x, y) = (middle.x + out * rx * angle.cos() - size.width / 2.0, middle.y + out * ry * angle.sin() - size.height / 2.0);
            let child = cx.child(i);
            cx.arrange_child(child, Rect::from_xywh(x.round(), y.round(), size.width, size.height));
        }
    }

    fn paint(&self, cx: &mut PaintCx) {
        let scene = self.scene.borrow();
        let (scale, middle, canvas) = (cx.scale, cx.rect.center(), cx.canvas);
        let cards: Vec<Rect> = (0..cx.child_count()).map(|i| cx.child_base(cx.child(i)).rect).collect();
        // The cards follow the scene at the next layout.
        if cards.len() != scene.agents.len() {
            return cx.paint_children();
        }
        let mut stroke = Paint::default();
        stroke.set_anti_alias(true).set_style(PaintStyle::Stroke).set_stroke_cap(PaintCap::Round);
        let mut fill = Paint::default();
        fill.set_anti_alias(true);
        let font: Option<Font> = cx.fonts.font("Default", 11.0 * scale);
        let lit = |a: &Arrow| match (scene.lit_pair, scene.lit) {
            (Some(pair), _) => Some(pair == (a.from, a.to)),
            (None, Some(agent)) => Some(agent == a.from || agent == a.to),
            _ => None,
        };
        // Quiet arrows first, so the lit ones lie on top.
        let mut order: Vec<&Arrow> = scene.arrows.iter().collect();
        order.sort_by_key(|a| (lit(a) == Some(true), a.last_ms));
        let mut numbers: Vec<(Point, usize, u32)> = Vec::new();
        for a in order {
            let Some(curve) = curve(cards[a.from], cards[a.to], middle, scene.hub && a.from != 0 && a.to != 0, scale) else { continue };
            let color = scene.agents[a.from].kind.color();
            let alpha = match lit(a) {
                Some(true) => 1.0,
                Some(false) => 0.10,
                None if scene.now.saturating_sub(a.last_ms) < FRESH_MS => 0.95,
                None => 0.45,
            };
            let width = (1.2 + (a.count as f32).ln() * 0.75).min(5.5) * scale;
            let head = 6.0 * scale + width * 1.6;
            // The line ends inside the head.
            let tip = curve.b;
            let back = (0..=60).rev().map(|i| i as f32 / 60.0).find(|&t| (curve.at(t).x - tip.x).hypot(curve.at(t).y - tip.y) > head * 0.8).unwrap_or(0.0);
            let from = curve.at(back);
            stroke.set_color(hex(color)).set_alpha_f(alpha).set_stroke_width(width);
            canvas.draw_path(&curve.part(0.0, back.max(0.01)).path(), &stroke);
            let (dx, dy) = (tip.x - from.x, tip.y - from.y);
            let length = dx.hypot(dy).max(0.01);
            let (ux, uy) = (dx / length, dy / length);
            let (base, wing) = (Point::new(tip.x - ux * head, tip.y - uy * head), head * 0.5);
            let mut arrow = PathBuilder::new();
            arrow.move_to(tip).line_to((base.x - uy * wing, base.y + ux * wing)).line_to((base.x + uy * wing, base.y - ux * wing)).close();
            fill.set_color(hex(color)).set_alpha_f(alpha);
            canvas.draw_path(&arrow.detach(), &fill);
            // How many: on the lit arrows, or on all while there are few.
            if lit(a) == Some(true) || lit(a).is_none() && scene.arrows.len() <= 20 {
                numbers.push((curve.at(0.42), a.count, color));
            }
        }
        if let Some(font) = &font {
            for (at, count, color) in numbers {
                let text = count.to_string();
                let (w, h) = (font.measure_str(&text, None).0 + 10.0 * scale, 16.0 * scale);
                let pill = RRect::new_rect_xy(Rect::from_xywh(at.x - w / 2.0, at.y - h / 2.0, w, h), h / 2.0, h / 2.0);
                fill.set_color(hex(pal().bg));
                canvas.draw_rrect(pill, &fill);
                fill.set_color(hex(color));
                canvas.draw_str(&text, (at.x - w / 2.0 + 5.0 * scale, at.y + 4.0 * scale), font, &fill);
            }
        }
        cx.paint_children();

        // The messages under way, over everything: a comet, a ring where it arrives, its words.
        let place = |key: &str| scene.agents.iter().position(|a| a.key == key);
        for f in scene.flights.iter().filter(|f| f.start > 0.0 && scene.time >= f.start) {
            let (Some(from), Some(to)) = (place(&f.from), place(&f.to)) else { continue };
            let Some(curve) = curve(cards[from], cards[to], middle, scene.hub && from != 0 && to != 0, scale) else { continue };
            let (age, color) = (scene.time - f.start, scene.agents[from].kind.color());
            if let Some(font) = &font && !f.words.is_empty() {
                let alpha = ((age / 200.0).min((WORDS_MS - age) / 500.0) as f32).clamp(0.0, 1.0);
                let size = Size::new(font.measure_str(&f.words, None).0 + 18.0 * scale, 24.0 * scale);
                let place = words_place(&curve, size, &cards, cx.rect, scale);
                let bubble = RRect::new_rect_xy(place, 8.0 * scale, 8.0 * scale);
                fill.set_color(hex(pal().panel)).set_alpha_f(alpha);
                canvas.draw_rrect(bubble, &fill);
                stroke.set_color(hex(color)).set_alpha_f(alpha).set_stroke_width(1.2 * scale);
                canvas.draw_rrect(bubble, &stroke);
                fill.set_color(hex(pal().text)).set_alpha_f(alpha);
                canvas.draw_str(&f.words, (place.left + 9.0 * scale, place.center_y() + 4.0 * scale), font, &fill);
            }
            let go = (age / FLIGHT_MS) as f32;
            if go < 1.0 {
                let ease = |t: f32| t * t * (3.0 - 2.0 * t);
                for i in (0..14).rev() {
                    let t = ease((go - i as f32 * 0.014).max(0.0));
                    let k = 1.0 - i as f32 / 14.0;
                    fill.set_color(hex(mix(color, 0xFFFFFF, 0.35 * k))).set_alpha_f(k * k);
                    canvas.draw_circle(curve.at(t), (1.5 + 3.5 * k) * scale, &fill);
                }
                let mut glow = Paint::default();
                glow.set_anti_alias(true).set_color(hex(color)).set_alpha_f(0.55).set_mask_filter(MaskFilter::blur(BlurStyle::Normal, 6.0 * scale, None));
                canvas.draw_circle(curve.at(ease(go)), 8.0 * scale, &glow);
            } else if age < FLIGHT_MS + RING_MS {
                let k = ((age - FLIGHT_MS) / RING_MS) as f32;
                let (by, r) = (k * 12.0 * scale, cards[to]);
                stroke.set_color(hex(color)).set_alpha_f(1.0 - k).set_stroke_width(2.5 * scale);
                canvas.draw_rrect(RRect::new_rect_xy(Rect::new(r.left - by, r.top - by, r.right + by, r.bottom + by), 10.0 * scale + by, 10.0 * scale + by), &stroke);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drawnui::skia::Contains;

    fn line(from: &str, to: &str, at_ms: u64) -> Line {
        let side = |n: &str| (n.to_lowercase(), n.to_string(), Kind::Claude);
        Line { talk: Talk { id: format!("{from}{to}{at_ms}"), from: from.into(), to: to.into(), text: "hi".into(), at_ms, read: false }, from: side(from), to: side(to) }
    }

    #[test]
    fn counts_and_keeps_places() {
        let lines = [line("a", "b", 1), line("a", "b", 2), line("b", "a", 3), line("c", "a", 4), line("d", "d", 5)];
        let (agents, arrows) = tally(&lines);
        assert_eq!((agents[0].key.as_str(), agents[0].sent, agents[0].received, agents[0].unread), ("a", 2, 2, 2));
        let (order, drawn) = ring(agents.clone(), arrows.clone(), &[], 9);
        assert_eq!(order[1].key, "b", "the one it talks to most stands next to it");
        assert_eq!(drawn.len(), 3, "none for a message to oneself");
        let old: Vec<String> = ["c", "b", "a"].map(String::from).to_vec();
        let (order, _) = ring(agents, arrows, &old, 9);
        let kept: Vec<&str> = order.iter().map(|a| a.key.as_str()).filter(|k| *k != "d").collect();
        assert_eq!(kept, ["c", "b", "a"]);
    }

    #[test]
    fn arrows_run_from_card_to_card() {
        let (a, b) = (Rect::from_xywh(0.0, 0.0, 100.0, 40.0), Rect::from_xywh(400.0, 300.0, 100.0, 40.0));
        let there = curve(a, b, Point::new(250.0, 170.0), false, 1.0).unwrap();
        let back = curve(b, a, Point::new(250.0, 170.0), false, 1.0).unwrap();
        assert!(!a.contains(there.a) && !b.contains(there.b));
        assert!((there.at(0.5).x - back.at(0.5).x).abs() > 5.0, "each direction has its own side");
        let around = curve(a, b, Point::new(250.0, 170.0), true, 1.0).unwrap().at(0.5);
        assert!((around.x - 250.0).hypot(around.y - 170.0) > 80.0, "it passes the agent in the middle");
    }

    /// The map opens beside the list, a message flies in, a click on an agent lists only its
    /// messages. With AGENT_MAP_PNG set to a folder it leaves pictures there.
    #[test]
    fn opens_and_follows_messages() {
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
        host.settle();
        toggle(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state.map.list_width = 380.0;
        host.ui.state_changed();
        for _ in 0..4 {
            host.frame_after(300.0);
        }
        host.settle();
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
        host.settle();
        assert!(host.ui.state.map.scene.borrow().flights.is_empty(), "the frames stop with the last message");

        let at = host.ui.accessibility_nodes().iter().find(|n| n.label.starts_with("release: ")).map(|n| n.rect.center()).unwrap();
        host.tap(at.x, at.y);
        host.settle();
        assert_eq!(host.ui.state.map.lines.len(), 15);
        if let Some(f) = &folder { host.save_png(&format!("{f}/selected.png")); }
        toggle(&mut host.ui.state, &mut host.ui.tree.cx());
        host.ui.state_changed();
        host.settle();
        assert!(!has(&host, "release: "), "closed: nothing of it is left");
    }
}
