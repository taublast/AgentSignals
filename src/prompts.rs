//! "My prompts": the last thing you wrote to each session and the answer to it, however much was said
//! after that.

use super::*;
use crate::convo::{By, Piece};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::Ordering::Relaxed;

/// How much is read at a time, from the end back to your last message.
const STEP: u64 = 4 * 1024 * 1024;
/// How many of the later messages are kept for the card.
const LATER: usize = 5;

/// Your last message to a session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prompt {
    pub text: String,
    pub at_ms: u64,
    /// Where its line starts in the file.
    from: u64,
    /// What the agent said when it was done with it, and when.
    pub answer: Option<(String, u64)>,
    /// The last it said while it is not done.
    words: Option<(String, u64)>,
    /// How many texts came after the answer, and the last ones.
    pub count: usize,
    pub later: Vec<String>,
}

/// A conversation followed from your last message on.
#[derive(Default)]
struct Reader {
    path: PathBuf,
    /// Read up to here.
    at: Option<u64>,
    prompt: Option<Prompt>,
}

/// The agent's turn ends with this line. Claude Code marks each line of the last message, also the thinking
/// before its text: only the text counts, or the line that follows the whole turn.
fn over(line: &str) -> bool {
    let has = |s: &str| line.contains(s);
    if has(r#""isSidechain":true"#) {
        return false;
    }
    has(r#""type":"assistant""#) && has(r#""type":"text""#) && (has(r#""stop_reason":"end_turn""#) || has(r#""stop_reason":"stop_sequence""#))
        || has(r#""type":"system""#) && has(r#""subtype":"turn_duration""#)
        || has(r#""type":"event_msg""#) && has(r#""type":"task_complete""#)
}

/// You may have written in this line.
fn may_be_yours(line: &str) -> bool {
    if line.contains(r#""type":"tool_result""#) {
        return false;
    }
    [r#""type":"user""#, r#""type":"queued_command""#, r#""type":"user_message""#, r#""type":"UserMessage""#, r#""tool":"read_inbox""#].iter().any(|k| line.contains(k))
}

impl Prompt {
    fn add(mine: &mut Option<Prompt>, piece: Piece, from: u64) {
        let Piece { by, text, at_ms } = piece;
        match (by, mine) {
            // A card shows the start of it; a pasted log stays in the chat.
            (By::You, mine) => *mine = Some(Prompt { text: text.chars().take(600).collect(), at_ms, from, ..Default::default() }),
            (By::Agent, Some(p)) if p.answer.is_some() => {
                p.count += 1;
                p.later.push(md::lead(&text, 30));
                if p.later.len() > LATER {
                    p.later.remove(0);
                }
            }
            (By::Agent, Some(p)) => p.words = Some((md::lead(&text, 80), at_ms)),
            _ => {}
        }
    }

    fn done(&mut self) {
        if self.answer.is_none() {
            self.answer = self.words.take();
        }
    }
}

impl Reader {
    fn take(&mut self, line: &str, from: u64) {
        let mut pieces = Vec::new();
        convo::add(&mut pieces, line);
        for piece in pieces {
            Prompt::add(&mut self.prompt, piece, from);
        }
        if over(line) && let Some(p) = &mut self.prompt {
            p.done();
        }
    }

    /// Reads what is new; false when nothing is.
    fn follow(&mut self, path: &Path) -> std::io::Result<bool> {
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        // Another file, or one that was cut: from the start.
        if self.path != path || self.at.is_some_and(|at| at > len) {
            *self = Reader { path: path.into(), ..Default::default() };
        }
        let mut at = match self.at {
            Some(at) if at == len => return Ok(false),
            Some(at) => at,
            None => last_of_yours(&mut file, len)?.unwrap_or(len),
        };
        file.seek(SeekFrom::Start(at))?;
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? > 0 && line.last() == Some(&b'\n') {
            self.take(&String::from_utf8_lossy(&line), at);
            at += line.len() as u64;
            line.clear();
        }
        Ok(self.at.replace(at) != Some(at))
    }
}

/// Where the line of your last message starts, looked for from the end.
fn last_of_yours(file: &mut std::fs::File, len: u64) -> std::io::Result<Option<u64>> {
    let (mut end, mut step) = (len, STEP);
    let mut part = Vec::new();
    while end > 0 {
        let start = end.saturating_sub(step);
        part.resize((end - start) as usize, 0);
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut part)?;
        // Its first line may have begun before: the next part ends with it.
        let whole = if start == 0 { 0 } else { part.iter().position(|b| *b == b'\n').map_or(part.len(), |i| i + 1) };
        if whole >= part.len() {
            step *= 2;
            continue;
        }
        let mut at = part.len();
        for line in part[whole..].split_inclusive(|b| *b == b'\n').rev() {
            at -= line.len();
            let line = String::from_utf8_lossy(line);
            if may_be_yours(&line) {
                let mut pieces = Vec::new();
                convo::add(&mut pieces, &line);
                if pieces.iter().any(|p| p.by == By::You) {
                    return Ok(Some(start + at as u64));
                }
            }
        }
        (end, step) = (start + whole as u64, STEP);
    }
    Ok(None)
}

// ---------------------------------------------------------------- following all of them

#[derive(Default)]
struct News {
    /// The reader's turn: another number stops it.
    turn: u64,
    /// Grows with every change.
    version: u64,
    /// Every session was read once.
    ready: bool,
    read: HashMap<String, Prompt>,
}

static NEWS: LazyLock<Mutex<News>> = LazyLock::new(Default::default);
static READERS: LazyLock<Mutex<HashMap<String, Reader>>> = LazyLock::new(Default::default);
/// The answers you opened: by session, when they were given. And when the view was opened first: older
/// ones are not news.
static SEEN: LazyLock<Mutex<(u64, HashMap<String, u64>)>> = LazyLock::new(Default::default);

/// Follows every session's conversation while the view is open.
fn read(shared: Shared) {
    let turn = {
        let mut news = NEWS.lock().unwrap();
        news.turn += 1;
        news.turn
    };
    let live = move || -> Vec<(String, bool)> { shared.lock().unwrap().sessions.iter().map(|s| (s.transcript_id().to_string(), s.codex)).filter(|s| !s.0.is_empty()).collect() };
    if state::DEMO.load(Relaxed) {
        let mut news = NEWS.lock().unwrap();
        for (id, _) in live() {
            let mut mine = None;
            for piece in demo::conversation(&id) {
                let said = piece.by == By::Agent;
                Prompt::add(&mut mine, piece, 0);
                if let Some(p) = mine.as_mut().filter(|_| said) {
                    p.done();
                }
            }
            news.read.extend(mine.map(|p| (id, p)));
        }
        (news.ready, news.version) = (true, news.version + 1);
        return;
    }
    // Tests never read the conversations of whoever runs them.
    if cfg!(test) {
        return;
    }
    std::thread::spawn(move || {
        // The one before lets go of them once it sees the new turn.
        let mut readers = READERS.lock().unwrap();
        let mine = || NEWS.lock().unwrap().turn == turn;
        while mine() {
            let live = live();
            readers.retain(|id, _| live.iter().any(|l| l.0 == *id));
            for (id, codex) in &live {
                let reader = readers.entry(id.clone()).or_default();
                let path = Some(reader.path.clone()).filter(|p| p.is_file()).or_else(|| pictures::conversation(id, *codex));
                if path.is_some_and(|p| reader.follow(&p).unwrap_or(false)) && let Some(prompt) = &reader.prompt {
                    let mut news = NEWS.lock().unwrap();
                    news.version += 1;
                    news.read.insert(id.clone(), prompt.clone());
                }
                if !mine() {
                    return;
                }
            }
            {
                let mut news = NEWS.lock().unwrap();
                if !news.ready {
                    (news.ready, news.version) = (true, news.version + 1);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
    });
}

// ---------------------------------------------------------------- the view

#[derive(Default)]
pub struct Prompts {
    pub on: bool,
    list: HashMap<String, Prompt>,
    ready: bool,
    version: u64,
    /// The cards whose later messages show.
    open: HashSet<String>,
    /// The sessions the cards were built for, in their order.
    key: Vec<(u32, String)>,
    cards: Handle<SkiaLayout>,
    pub scroll: Handle<SkiaScroll>,
}

impl Prompts {
    /// The window is built again: so are the cards.
    pub fn rebuilt(&mut self) {
        self.key.clear();
    }
}

pub fn toggle(app: &mut App, cx: &mut Cx) {
    app.prompts.on = !app.prompts.on;
    if app.prompts.on {
        let mut seen = SEEN.lock().unwrap();
        if seen.0 == 0 {
            seen.0 = state::now_ms() - if state::DEMO.load(Relaxed) { 30 * 60_000 } else { 0 };
        }
        drop(seen);
        read(app.shared.clone());
        refresh(app, cx);
    } else {
        NEWS.lock().unwrap().turn += 1;
    }
    if let Some(mut field) = cx.get_mut(app.filter_editor) {
        field.set_placeholder_text(placeholder(app));
        field.set_accessibility_label(placeholder(app));
    }
    cx.set_viewport_offset_y(app.prompts.scroll, 0.0);
}

/// What the filter says it looks through.
pub fn placeholder(app: &App) -> &'static str {
    if app.prompts.on { tr("Filter my prompts") } else { tr("Filter sessions") }
}

/// Takes what was read and puts the cards in order, your newest message first.
pub fn refresh(app: &mut App, cx: &mut Cx) {
    if !app.prompts.on {
        return;
    }
    {
        let news = NEWS.lock().unwrap();
        if news.version != app.prompts.version {
            (app.prompts.version, app.prompts.ready, app.prompts.list) = (news.version, news.ready, news.read.clone());
        }
    }
    // Written here and not in the conversation yet.
    for s in &app.sessions {
        let id = s.transcript_id();
        if let Some(piece) = convo::on_its_way(app, id) && app.prompts.list.get(id).is_none_or(|p| p.at_ms + 2000 < piece.at_ms) {
            app.prompts.list.insert(id.into(), Prompt { text: piece.text.clone(), at_ms: piece.at_ms, ..Default::default() });
        }
    }
    // The open chat shows its answer.
    if app.map.side == map::Side::Chat && let Some(id) = app.convo.of.as_ref().map(|t| t.0.clone()) {
        saw(app, &id);
        if let Some(p) = app.prompts.list.get(&id) {
            app.convo.answered(p.at_ms, p.answer.as_ref().map(|a| a.1));
        }
    }
    let mut key: Vec<(u64, u32, String)> = app.sessions.iter().filter_map(|s| Some((app.prompts.list.get(s.transcript_id())?.at_ms, s.pid, s.name.clone()))).collect();
    key.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    let key: Vec<(u32, String)> = key.into_iter().map(|k| (k.1, k.2)).collect();
    if key != app.prompts.key && cx.find::<SkiaLayout>(app.prompts.cards).is_some() {
        cx.clear_children(app.prompts.cards);
        for (pid, name) in &key {
            cx.add_child(app.prompts.cards, card(*pid, name.clone()));
        }
        app.prompts.key = key;
    }
}

/// You saw this session's answer.
pub fn saw(app: &App, id: &str) {
    if let Some((_, at)) = app.prompts.list.get(id).and_then(|p| p.answer.as_ref()) {
        SEEN.lock().unwrap().1.insert(id.into(), *at);
    }
}

fn of(app: &App, pid: u32) -> Option<(&Session, &Prompt)> {
    let s = app.session(pid)?;
    Some((s, app.prompts.list.get(s.transcript_id())?))
}

fn works(s: &Session) -> bool {
    matches!(s.status.as_str(), "busy" | "background")
}

/// The answer; what it said last when it stopped without one.
fn answer<'a>(s: &Session, p: &'a Prompt) -> Option<&'a (String, u64)> {
    p.answer.as_ref().or_else(|| p.words.as_ref().filter(|_| !works(s) && s.status != "waiting"))
}

fn is_new(app: &App, s: &Session, p: &Prompt) -> bool {
    let Some((_, at)) = &p.answer else { return false };
    let seen = SEEN.lock().unwrap();
    match seen.1.get(s.transcript_id()) {
        Some(last) => at > last,
        None => *at > seen.0 || app.unseen.contains(&s.id),
    }
}

/// What the session needs from you now.
fn need(app: &App, s: &Session) -> Option<(String, u32)> {
    match s.status.as_str() {
        "waiting" if convo::request(app, s).is_some() || s.waiting_for.to_lowercase().contains("permission") => Some((format!("✋ {}", tr("Needs your permission now")), pal().waiting)),
        "waiting" => Some((format!("✋ {}", status_words(s, false)), pal().waiting)),
        "question" => Some((trf("Asks you: {what}", &[("what", &s.waiting_for)]), pal().question)),
        _ => None,
    }
}

fn shown(app: &App, s: &Session, p: &Prompt) -> bool {
    groups::holds(app, &s.name) && matches_filter(&app.filter, &[&s.name, &p.text, p.answer.as_ref().map_or("", |a| &a.0)])
}

fn later(n: usize) -> String {
    if n == 1 { tr("1 later message").into() } else { trf("{n} later messages", &[("n", &n.to_string())]) }
}

/// The line between the answer and what came after it, in the chat.
pub fn later_line(n: usize) -> String {
    later(n)
}

/// The cards, in the place of the session list.
pub fn list(app: &mut App) -> Build<SkiaLayout> {
    SkiaStack::new().fill_x().spacing(8).observe(|me, app: &App| me.set_is_visible(app.prompts.on)).children((
        SkiaStack::new().fill_x().spacing(7).accessibility_role(Aria::LIST).accessibility_label(tr("My prompts")).assign(&mut app.prompts.cards),
        label("", 13).fill_x().text_color(hex(pal().text_soft)).accessibility_role(Aria::STATUS).observe(|me, app: &App| {
            me.set_is_visible(!app.prompts.ready || !app.prompts.key.iter().any(|k| of(app, k.0).is_some_and(|(s, p)| shown(app, s, p))));
            me.set_text(match (app.prompts.ready, app.filter.trim().is_empty()) {
                (false, _) => tr("Reading your prompts…"),
                (true, true) => tr("No prompts of yours here yet."),
                (true, false) => tr("No prompt matches."),
            });
        }),
    ))
}

/// The counts at the bottom.
pub fn counts() -> Build<SkiaLabel> {
    label("", 12).text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center).accessibility_role(Aria::STATUS).observe(|me, app: &App| {
        me.set_is_visible(app.prompts.on);
        let all: Vec<_> = app.prompts.key.iter().filter_map(|k| of(app, k.0)).collect();
        let count = |is: &dyn Fn(&Session, &Prompt) -> bool| all.iter().filter(|(s, p)| is(s, p)).count();
        let words = |n: usize, one: fn() -> &'static str, more: fn(&str) -> String| match n {
            0 => None,
            1 => Some(one().to_string()),
            n => Some(more(&n.to_string())),
        };
        let parts = [
            words(count(&|s, p| is_new(app, s, p)), || tr("1 new answer"), |n| trf("{n} new answers", &[("n", n)])),
            words(count(&|s, p| answer(s, p).is_none()), || tr("1 without an answer yet"), |n| trf("{n} without an answer yet", &[("n", n)])),
            words(count(&|s, _| need(app, s).is_some()), || tr("1 needs you"), |n| trf("{n} need you", &[("n", n)])),
        ];
        me.set_text(parts.into_iter().flatten().collect::<Vec<_>>().join("    "));
    })
}

fn open_chat(app: &mut App, cx: &mut Cx, pid: u32) {
    let Some((s, p)) = of(app, pid) else { return };
    let talk = (s.transcript_id().to_string(), s.name.clone(), s.codex);
    let (id, mark) = (s.id.clone(), convo::Mark { at_ms: p.at_ms, answer_ms: p.answer.as_ref().map(|a| a.1), from: p.from });
    saw(app, &talk.0);
    {
        let mut st = app.shared.lock().unwrap();
        if st.unseen.remove(&id) {
            st.version += 1;
        }
    }
    convo::show_at(app, cx, talk, mark);
}

/// Your last message to a session, the answer, and what came later. A click opens the chat there.
fn card(pid: u32, name: String) -> Build<SkiaShape> {
    let (held, tint, menu) = (name.clone(), name.clone(), name.clone());
    let key = format!("q{pid}");
    let under = key.clone();
    let color = move |app: &App| {
        let active = of(app, pid).is_some_and(|(s, p)| answer(s, p).is_none() || is_new(app, s, p));
        row_color(app.tint(&tint), active, app.hovered.as_deref() == Some(key.as_str()), app.session(pid).is_some_and(|s| is_chosen(app, s.transcript_id(), &s.name)))
    };
    let soft = |text: &str| label(text, 12).text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center);
    SkiaShape::new()
        .fill_x()
        .corner_radius(8)
        .padding((2, 9, 2, 2))
        // On a light page a card with news has nearly the page's color.
        .stroke_color(hex(pal().border))
        .stroke_width(if theme::is_dark() { 0.0 } else { 1.0 })
        .accessibility_role(Aria::BUTTON)
        .accessibility_hint(tr("Opens the chat at your message"))
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .observe(move |me, app: &App| {
            me.set_background_color(color(app));
            let Some((s, p)) = of(app, pid) else { return me.set_is_visible(false) };
            me.set_is_visible(shown(app, s, p));
            me.set_opacity(if groups::carried(app, &s.name) { 0.45 } else { 1.0 });
            me.set_accessibility_is_pressed(Some(is_chosen(app, s.transcript_id(), &s.name)));
            let said = answer(s, p).map_or(tr("No answer yet"), |a| &a.0);
            let new = if is_new(app, s, p) { format!(", {}", tr("New answer")) } else { String::new() };
            me.set_accessibility_label(format!("{}{new}, {}. {}: {}. {said}", s.name, status_words(s, app.unseen.contains(&s.id)), tr("You"), p.text));
        })
        .on_hovered(move |_me, app: &mut App, _cx, on| app.hovered = on.then(|| format!("q{pid}")))
        .consume_gestures(move |_me, app: &mut App, _cx, gesture| {
            groups::press(app, &held, gesture);
            false
        })
        .on_tapped(move |_me, app: &mut App, cx| {
            if app.button == MouseButton::Left {
                open_chat(app, cx, pid);
            }
        })
        .on_context_menu(move |_me, app: &mut App, cx, at| {
            open_menu(app, cx, Menu { name: menu.clone(), pid, closed: None, at: at.location, confirm: false, modes: false });
            true
        })
        .children((SkiaStack::new().fill_x().spacing(8).children((
            SkiaGrid::new().fill_x().margin((10, 0, 10, 0)).column_definitions("Auto, *, Auto").column_spacing(12).children((
                SkiaShape::new().corner_radius(5).width_request(10).height_request(10).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
                    let Some(s) = app.session(pid) else { return };
                    let unseen = app.unseen.contains(&s.id) && s.status != "question";
                    me.set_background_color(if unseen { hex(pal().finished) } else { status_color(&s.status) });
                }),
                SkiaRow::new().column(1).spacing(6).children((
                    agent_mark(false).observe(move |me, app: &App| me.set_is_visible(app.session(pid).is_some_and(|s| !s.codex))),
                    agent_mark(true).observe(move |me, app: &App| me.set_is_visible(app.session(pid).is_some_and(|s| s.codex))),
                    label(&name, 15).text_color(hex(pal().text)).max_lines(1).vertical_options(LayoutOptions::Center),
                    SkiaShape::new()
                        .corner_radius(4)
                        .background_color(hex(0x2563EB))
                        .padding((6, 1, 6, 2))
                        .vertical_options(LayoutOptions::Center)
                        .observe(move |me, app: &App| me.set_is_visible(of(app, pid).is_some_and(|(s, p)| is_new(app, s, p))))
                        .children((label(tr("New answer"), 10).font_weight(600).text_color(Color::WHITE),)),
                )),
                soft("").column(2).observe(move |me, app: &App| {
                    if let Some((_, p)) = of(app, pid) {
                        me.set_text(trf("you, {time} ago", &[("time", &state::age(app.now.saturating_sub(p.at_ms)))]));
                    }
                }),
            )),
            // What was said, as in the chat.
            SkiaShape::new()
                .fill_x()
                .corner_radius(7)
                .padding((12, 10, 12, 10))
                .observe(move |me, app: &App| me.set_background_color(talk_color(app.hovered.as_deref() == Some(under.as_str()))))
                .children((SkiaStack::new().fill_x().spacing(8).children((
                    SkiaShape::new()
                        .horizontal_options(LayoutOptions::End)
                        .margin((40, 0, 0, 0))
                        .padding((13, 7, 13, 8))
                        .corner_radius(13)
                        .background_color(convo::yours())
                        .children((label("", 14).font_family(md::font()).max_lines(3).text_color(hex(pal().text)).observe(move |me, app: &App| {
                            if let Some((_, p)) = of(app, pid) {
                                me.set_text(p.text.clone());
                            }
                        }),)),
                    md::rich(14).fill_x().max_lines(3).observe(move |me, app: &App| {
                        let text = of(app, pid).and_then(|(s, p)| answer(s, p)).map(|a| a.0.clone());
                        me.set_is_visible(text.is_some());
                        me.set_text(text.unwrap_or_default());
                    }),
                    soft("").observe(move |me, app: &App| {
                        let Some((s, p)) = of(app, pid) else { return };
                        me.set_is_visible(answer(s, p).is_none());
                        me.set_text(if works(s) {
                            format!("⚙ {}", trf("No answer yet, working for {time}", &[("time", &state::age(app.now.saturating_sub(p.at_ms)))]))
                        } else {
                            tr("No answer yet").into()
                        });
                    }),
                    // Later messages at the left, what it needs from you at the right.
                    SkiaGrid::new().fill_x().margin((-4, 0, 0, 0)).column_definitions("Auto, *").column_spacing(10)
                        .observe(move |me, app: &App| me.set_is_visible(of(app, pid).is_some_and(|(s, p)| p.count > 0 || need(app, s).is_some())))
                        .children((more(pid), label("", 12).column(1).max_lines(1).horizontal_options(LayoutOptions::End).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
                            let need = app.session(pid).and_then(|s| need(app, s));
                            me.set_is_visible(need.is_some());
                            if let Some((text, color)) = need {
                                me.set_text_color(hex(color));
                                me.set_text(text);
                            }
                        }))),
                    md::rich(13).fill_x().margin((18, 0, 0, 2)).observe(move |me, app: &App| {
                        let open = of(app, pid).filter(|(s, p)| p.count > 0 && app.prompts.open.contains(s.transcript_id()));
                        me.set_is_visible(open.is_some());
                        if let Some((_, p)) = open {
                            let last = (p.count > p.later.len()).then(|| trf("The last {n}:", &[("n", &p.later.len().to_string())]));
                            me.set_text(last.into_iter().chain(p.later.iter().cloned()).collect::<Vec<_>>().join("\n\n"));
                        }
                    }),
                )),)),
        )),))
}

/// "5 later messages": a click shows them in the card.
fn more(pid: u32) -> Build<SkiaShape> {
    let open = move |app: &App| app.session(pid).is_some_and(|s| app.prompts.open.contains(s.transcript_id()));
    SkiaShape::new()
        .corner_radius(5)
        .padding((4, 2, 8, 3))
        .accessibility_role(Aria::BUTTON)
        .on_hovered(|me, _app: &mut App, _cx, on| me.set_background_color(if on { hex(mix(pal().talk, pal().hover_toward, pal().hover_control)) } else { Color::TRANSPARENT }))
        .observe(move |me, app: &App| {
            let n = of(app, pid).map_or(0, |(_, p)| p.count);
            me.set_is_visible(n > 0);
            me.set_accessibility_label(later(n));
            me.set_accessibility_is_expanded(Some(open(app)));
        })
        .on_tapped(move |_me, app: &mut App, _cx| {
            let Some(id) = app.session(pid).map(|s| s.transcript_id().to_string()) else { return };
            if !app.prompts.open.remove(&id) {
                app.prompts.open.insert(id);
            }
        })
        .children((SkiaRow::new().spacing(5).children((
            SkiaSvg::from_string(icons::CHEVRON_DOWN).width_request(13).height_request(13).vertical_options(LayoutOptions::Center).tint_color(hex(pal().text_soft)).observe(move |me, app: &App| me.set_rotation(if open(app) { 0.0 } else { -90.0 })),
            label("", 12).text_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| me.set_text(later(of(app, pid).map_or(0, |(_, p)| p.count)))),
        )),))
}

/// Your last message in a transcript: when, and where it stands.
#[cfg(test)]
pub fn last(path: &str) -> Option<(u64, u64)> {
    let mut r = Reader::default();
    r.follow(Path::new(path)).ok()?;
    r.prompt.map(|p| (p.at_ms, p.from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use drawnui::testing::Headless;

    fn you(text: &str) -> String {
        serde_json::json!({"type": "user", "origin": {"kind": "human"}, "message": {"content": text}, "timestamp": "2027-01-01T10:00:00.000Z"}).to_string() + "\n"
    }

    fn agent(kind: &str, text: &str, stop: &str) -> String {
        let part = if kind == "text" { serde_json::json!({"type": "text", "text": text}) } else { serde_json::json!({"type": "thinking", "thinking": text}) };
        serde_json::json!({"type": "assistant", "message": {"content": [part], "stop_reason": stop}, "timestamp": "2027-01-01T10:01:00.000Z"}).to_string() + "\n"
    }

    /// The answer is what it said at the end of the turn, whoever wrote after that.
    #[test]
    fn finds_your_last_message_and_its_answer() {
        let path = std::env::temp_dir().join(format!("agentsignals-prompts-{}.jsonl", std::process::id()));
        let peer = r#"{"type":"user","isMeta":true,"origin":{"kind":"peer","name":"docs","body":"hi"},"message":{"content":"x"}}"#.to_string() + "\n";
        let pad = format!("{{\"type\":\"progress\",\"x\":\"{}\"}}\n", "é".repeat(700_000));
        // Your message is further back than one read, and a line is longer than one.
        let long = format!("{{\"type\":\"progress\",\"x\":\"{}\"}}\n", "y".repeat(STEP as usize + 10));
        let mut text = you("first") + &agent("text", "one", "end_turn") + &you("<pasted_content id=\"a1\">\nlog\n</pasted_content>\nwhy?") + &agent("text", "I'll look", "tool_use");
        for _ in 0..4 {
            text += &pad;
        }
        text += &long;
        std::fs::write(&path, &text).unwrap();
        let mut r = Reader::default();
        assert!(r.follow(&path).unwrap());
        let p = r.prompt.clone().unwrap();
        assert_eq!((p.text.as_str(), p.answer.is_none(), p.words.unwrap().0.as_str()), ("log\n\nwhy?", true, "I'll look"));
        assert!(text[p.from as usize..].starts_with(r#"{"type":"user""#) || text[p.from as usize..].contains("pasted_content"));
        assert!(!r.follow(&path).unwrap(), "nothing new");
        let mut add = |r: &mut Reader, more: &str| {
            text += more;
            std::fs::write(&path, &text).unwrap();
            assert!(r.follow(&path).unwrap());
            r.prompt.clone().unwrap()
        };
        // The end of the turn is marked on the thinking before the text already.
        let p = add(&mut r, &agent("thinking", "so", "end_turn"));
        assert!(p.answer.is_none());
        let p = add(&mut r, &agent("text", "**It is** the cache", "end_turn"));
        assert_eq!((p.answer.unwrap().0.as_str(), p.count), ("**It is** the cache", 0));
        let p = add(&mut r, &(peer + &agent("text", "Told docs", "tool_use") + &agent("text", "Done", "end_turn")));
        assert_eq!((p.answer.unwrap().0.as_str(), p.count, p.later), ("**It is** the cache", 2, vec!["Told docs".to_string(), "Done".into()]));
        let p = add(&mut r, &you("thanks"));
        assert_eq!((p.text.as_str(), p.answer, p.count), ("thanks", None, 0));
        std::fs::remove_file(path).unwrap();
    }

    /// The button, a card, its later messages, the filter, a tab, the sessions again. PROMPTS_PNG set to a folder
    /// keeps pictures, PROMPTS_LIGHT draws them light.
    #[test]
    fn clicks_through_my_prompts() {
        let _alone = traffic::alone();
        state::DEMO.store(true, std::sync::atomic::Ordering::SeqCst);
        theme::set_dark(std::env::var("PROMPTS_LIGHT").is_err());
        let mut host = menu_keys::host_at(Vec::new(), 1.5);
        demo::fill(&host.ui.state.shared);
        host.resize(780, 1440);
        host.ui.state.size = Size::new(520.0, 960.0);
        let rest = |host: &mut Headless<App>, name: &str| {
            for _ in 0..40 {
                sync(&mut host.ui.state, &mut host.ui.tree.cx());
                host.ui.state.now = state::now_ms();
                refresh(&mut host.ui.state, &mut host.ui.tree.cx());
                convo::refresh(&mut host.ui.state, &mut host.ui.tree.cx());
                host.ui.state_changed();
                host.frame_after(30.0);
            }
            if let Ok(folder) = std::env::var("PROMPTS_PNG") {
                host.save_png(&format!("{folder}/{name}.png"));
            }
        };
        let find = |host: &Headless<App>, label: &str| host.ui.accessibility_nodes().iter().filter(|n| n.role == Aria::BUTTON && n.label.starts_with(label)).map(|n| n.rect.center()).next().map(|p| (p.x * 1.5, p.y * 1.5));
        let click = |host: &mut Headless<App>, label: &str| {
            let (x, y) = find(host, label).unwrap_or_else(|| panic!("no {label}"));
            for kind in [drawnui::PointerKind::Down, drawnui::PointerKind::Up] {
                host.ui.pointer(kind, x, y, host.time_ms());
                host.frame_after(60.0);
            }
        };
        rest(&mut host, "sessions");
        click(&mut host, "My prompts");
        rest(&mut host, "list");
        let names: Vec<&str> = host.ui.state.prompts.key.iter().map(|k| k.1.as_str()).collect();
        assert_eq!(names[..4], ["mobile", "release", "search", "design"], "your newest first");
        assert!(find(&host, "release, New answer").is_some() && find(&host, "design, New answer").is_none());
        assert!(find(&host, "docs").is_none(), "another group's");
        // Its later messages open in the card; that opens no chat.
        click(&mut host, "3 later messages");
        rest(&mut host, "later");
        assert_eq!((host.ui.state.prompts.open.len(), host.ui.state.map.side), (1, map::Side::None));
        // A card opens the chat at your message.
        host.resize(1680, 1140);
        host.ui.state.size = Size::new(1120.0, 760.0);
        click(&mut host, "release, New answer");
        rest(&mut host, "opened");
        let (at, later) = host.ui.state.convo.place();
        assert_eq!((host.ui.state.map.side, host.ui.state.convo.pieces[at.unwrap()].text.as_str(), later), (map::Side::Chat, "in this one, it is ready", 2));
        assert!(find(&host, "release, New answer").is_none(), "seen");
        // Another one, then the same again after scrolling away.
        click(&mut host, "search");
        rest(&mut host, "opened-search");
        let of = |host: &Headless<App>| host.ui.state.convo.of.as_ref().unwrap().1.clone();
        assert_eq!((of(&host).as_str(), host.ui.state.convo.place().1), ("search", 1));
        click(&mut host, "search");
        rest(&mut host, "opened-again");
        assert_eq!(of(&host), "search");
        // What you write now is the newest: first in the list, and it waits for its answer.
        let id = host.ui.state.convo.of.as_ref().unwrap().0.clone();
        convo::wrote(&mut host.ui.state, &mut host.ui.tree.cx(), &id, "and 100 per page?");
        rest(&mut host, "wrote");
        assert_eq!((host.ui.state.prompts.key[0].1.as_str(), host.ui.state.convo.place().0), ("search", None));
        host.ui.state.filter = "rounding".into();
        rest(&mut host, "filtered");
        assert!(find(&host, "design").is_some() && find(&host, "search").is_none());
        host.ui.state.filter.clear();
        click(&mut host, "My prompts");
        rest(&mut host, "sessions-again");
        assert!(!host.ui.state.prompts.on && find(&host, "billing").is_some());
        // The map's button is lit as long as something is at the right, however it came and went. Nothing but
        // the clicks tells the window.
        let lit = |host: &Headless<App>| {
            let id = host.ui.accessibility_nodes().iter().find(|n| n.role == Aria::BUTTON && n.label == "Agent map")?.control;
            Some(host.ui.tree.base(id)?.p.accessibility_is_pressed?)
        };
        let shows = |host: &mut Headless<App>, side: map::Side, by: &str| {
            for _ in 0..4 {
                host.frame_after(30.0);
            }
            assert_eq!((host.ui.state.map.side, lit(host)), (side, Some(side != map::Side::None)), "{by}");
        };
        let (none, map, chat) = (map::Side::None, map::Side::Map, map::Side::Chat);
        shows(&mut host, chat, "the chat is still there");
        for (button, side) in [("Agent map", none), ("Agent map", map), ("Close the map", none), ("Chat with api", chat), ("Close the chat", none), ("Chat with api", chat), ("Agent map", none)] {
            click(&mut host, button);
            shows(&mut host, side, button);
            rest(&mut host, "panel");
        }
        click(&mut host, "api, ");
        click(&mut host, "api, ");
        shows(&mut host, map, "double click");
        rest(&mut host, "map-on");
        // The window keeps its height: the map fits in a low one too.
        host.resize(1740, 800);
        host.ui.state.size = Size::new(1160.0, 533.0);
        rest(&mut host, "map-low");
        theme::set_dark(true);
    }

    /// PROMPTS_REAL set to Claude Code's projects folder: the last ones of its 20 newest, with the time each took.
    #[test]
    #[ignore]
    fn real() {
        let Ok(folder) = std::env::var("PROMPTS_REAL") else { return };
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(folder).unwrap().flatten().filter_map(|f| std::fs::read_dir(f.path()).ok()).flat_map(|f| f.flatten()).filter(|f| f.path().extension().is_some_and(|e| e == "jsonl")).map(|f| { let m = f.metadata().unwrap(); (m.modified().unwrap(), m.len(), f.path()) }).collect();
        files.sort();
        for (_, len, path) in files.iter().rev().take(20) {
            let begun = std::time::Instant::now();
            let mut r = Reader::default();
            r.follow(path).unwrap();
            let cut = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(110).collect::<String>();
            println!("{} {} MB, {:?}", &path.file_stem().unwrap().to_string_lossy()[..8], len / 1_000_000, begun.elapsed());
            match r.prompt {
                Some(p) => println!("  YOU {}\n  ANS {}\n  later {}", cut(&p.text), p.answer.map_or("-".into(), |a| cut(&a.0)), p.count),
                None => println!("  none"),
            }
        }
    }
}
