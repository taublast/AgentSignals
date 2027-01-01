//! A message typed to an agent: the field under the Agent map for the one in its middle, what becomes
//! of the message, and the end of the agent's last answer.

use super::*;
use crate::gallery::Talk;

#[derive(Default)]
pub struct Chat {
    /// Whom the field writes to.
    to: Option<Talk>,
    /// What was typed and not sent yet, by session id: it never goes to another agent.
    drafts: HashMap<String, String>,
    pub field: Handle<SkiaEditor>,
    sent: Option<Sent>,
    /// The agent's last answer and when it came.
    pub answer: Option<(String, u64)>,
    pub whole: bool,
    /// The box the whole answer scrolls in.
    pub room: Handle<SkiaScroll>,
}

/// What became of the last message: its id once it is in the mailbox, and that in words.
struct Sent {
    id: String,
    words: String,
}

/// What the threads found: whose turn it is, the answer, and the messages handed over (to whom, the
/// text, its id and what happens next).
type Handed = (String, String, Result<(String, &'static str), String>);
static NEWS: Mutex<(u64, Option<(String, u64)>, Vec<Handed>)> = Mutex::new((0, None, Vec::new()));

/// The field follows the agent in the middle of the map.
pub fn follow(app: &mut App, cx: &mut Cx) {
    let to = map::chosen(app);
    if to.as_ref().map(|t| &t.0) != app.chat.to.as_ref().map(|t| &t.0) {
        read(to.as_ref());
        let draft = to.as_ref().and_then(|t| app.chat.drafts.get(&t.0)).cloned().unwrap_or_default();
        if let Some(mut field) = cx.get_mut(app.chat.field) {
            put(&mut field, draft);
        }
        app.chat = Chat { to, drafts: std::mem::take(&mut app.chat.drafts), field: app.chat.field, room: app.chat.room, ..Default::default() };
    }
    let (answer, handed) = {
        let mut news = NEWS.lock().unwrap();
        (news.1.take(), std::mem::take(&mut news.2))
    };
    if answer.is_some() {
        app.chat.answer = answer;
    }
    for (id, text, result) in handed {
        let here = app.chat.to.as_ref().is_some_and(|t| t.0 == id);
        let sent = match result {
            Ok((message, words)) => {
                convo::handed(app, &id, &text, Some(&message));
                Sent { id: message, words: words.to_string() }
            }
            Err(why) => {
                convo::handed(app, &id, &text, None);
                // Not lost: it stands in the field again, unless something new was typed.
                let draft = app.chat.drafts.entry(id).or_insert(text).clone();
                if here && let Some(mut field) = cx.get_mut(app.chat.field) {
                    put(&mut field, draft);
                }
                Sent { id: String::new(), words: trf("Not sent: {why}", &[("why", &why)]) }
            }
        };
        if here {
            app.chat.sent = Some(sent);
        }
    }
}

/// A draft back in the field, the caret after it.
fn put(field: &mut Mut<'_, SkiaEditor>, draft: String) {
    let end = draft.chars().count();
    field.set_text(draft);
    field.set_cursor_position(end);
}

/// The map is gone; what was typed stays.
pub fn left(app: &mut App) {
    read(None);
    app.chat = Chat { drafts: std::mem::take(&mut app.chat.drafts), ..Default::default() };
}

/// Follows the last answer in a session's conversation, until another one is followed.
fn read(to: Option<&Talk>) {
    let turn = {
        let mut news = NEWS.lock().unwrap();
        news.0 += 1;
        news.1 = None;
        news.0
    };
    let Some((id, _, codex)) = to.cloned() else { return };
    // Tests never read the conversations of whoever runs them.
    if cfg!(test) || state::DEMO.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let (mut path, mut known) = (None, None);
        while NEWS.lock().unwrap().0 == turn {
            if path.is_none() {
                path = pictures::conversation(&id, codex);
            }
            let long = path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len());
            if long != known {
                known = long;
                let answer = path.as_ref().and_then(|p| hub::last_answer(p, codex));
                let mut news = NEWS.lock().unwrap();
                if news.0 == turn && answer.is_some() {
                    news.1 = answer;
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
}

/// "Send a message" in a session's menu: the map with it in the middle, and the caret in the field.
pub fn open(app: &mut App, cx: &mut Cx) {
    let Some(m) = app.menu.take() else { return };
    let id = m.closed.clone().or_else(|| app.session(m.pid).map(|s| s.transcript_id().to_string()));
    let there = app.map.side == map::Side::Map;
    app.map.wanted = id.map(|id| (m.name.to_lowercase(), id));
    if !there {
        map::show(app, cx, map::Side::Map);
    }
    let name = m.name;
    // A map that just opened is filled a moment later.
    cx.after(app.root, if there { 1.0 } else { 60.0 }, move |app: &mut App, cx| {
        map::center(app, cx, &name);
        map::refresh(app, cx);
        cx.after(app.root, 60.0, |app: &mut App, cx| cx.focus(Some(app.chat.field)));
    });
}

/// What stands in the field.
pub fn draft(app: &App) -> &str {
    app.chat.to.as_ref().and_then(|t| app.chat.drafts.get(&t.0)).map_or("", |d| d)
}

/// Hands the text over; false when there is nothing to send.
fn send(app: &mut App, cx: &mut Cx, text: &str) -> bool {
    let text = text.trim().to_string();
    let Some((id, name, _)) = app.chat.to.clone().filter(|_| !text.is_empty()) else { return false };
    app.chat.drafts.remove(&id);
    if state::DEMO.load(std::sync::atomic::Ordering::Relaxed) && app.map.side == map::Side::Chat {
        convo::put(app, cx, convo::By::You, &text);
        cx.after(app.root, 1200.0, |app: &mut App, cx| convo::put(app, cx, convo::By::Agent, "Got it, I'm on it."));
        return true;
    }
    app.chat.sent = Some(Sent { id: String::new(), words: tr("Sending…").to_string() });
    convo::wrote(app, cx, &id, &text);
    let shared = app.shared.clone();
    std::thread::spawn(move || {
        // Tests write to nobody's mailbox.
        let result = if cfg!(test) {
            traffic::sent(&id, "typed", hub::USER, &text, state::now_ms(), false);
            Ok(("typed".to_string(), hub::fate("waking it now")))
        } else {
            hub::send_from_user(&shared, &id, &text).map_err(|e| format!("{name}: {}", e.message))
        };
        NEWS.lock().unwrap().2.push((id, text, result));
    });
    // Sooner than the next tick: the message flies and the line under the field says what happens.
    for wait in [120.0, 400.0] {
        cx.after(app.root, wait, |app: &mut App, cx| map::refresh(app, cx));
    }
    true
}

/// The field, what became of the last message, and the agent's last answer.
pub fn composer(app: &mut App, last: bool) -> Build<SkiaLayout> {
    let mut icon = Handle::<SkiaSvg>::default();
    let field = SkiaEditor::new()
        .fill_x()
        .font_size(13)
        .max_lines(5)
        .auto_height(true)
        .return_type(ReturnType::Send)
        .background_color(talk_color(false))
        .corner_radius(8)
        .stroke_color(hex(pal().border))
        .stroke_width(1.55)
        // The button stands in it, at the right.
        .padding((10, 9, 40, 9))
        .text_color(hex(pal().text))
        .placeholder_color(hex(pal().muted))
        .cursor_color(hex(pal().accent))
        .text(draft(app).to_string())
        .observe(|me, app: &App| {
            if let Some((_, name, _)) = &app.chat.to {
                me.set_placeholder_text(trf("Message {name}…", &[("name", name)]));
                me.set_accessibility_label(trf("Message to {name}", &[("name", name)]));
            }
        })
        .accessibility_hint(tr("Enter sends it, Shift+Enter starts a new line"))
        .on_text_changed(|_me, app: &mut App, _cx, text| {
            if let Some((id, ..)) = app.chat.to.clone() {
                if text.is_empty() { app.chat.drafts.remove(&id) } else { app.chat.drafts.insert(id, text.to_string()) };
            }
        })
        .on_text_submitted(|me, app: &mut App, cx, text| {
            if send(app, cx, text) {
                me.set_text("");
            }
        })
        .assign(&mut app.chat.field);
    let button = SkiaShape::new()
        .corner_radius(6)
        .width_request(28)
        .height_request(28)
        .margin((0, 0, 5, 0))
        .horizontal_options(LayoutOptions::End)
        .vertical_options(LayoutOptions::Center)
        .accessibility_role(Aria::BUTTON)
        .accessibility_label(tr("Send"))
        .tooltip(tr("Send"))
        .on_hovered(|me, _app: &mut App, _cx, on| me.set_background_color(if on { hex(mix(pal().talk, pal().hover_toward, pal().hover_control)) } else { Color::TRANSPARENT }))
        .on_tapped(|_me, app: &mut App, cx| {
            let text = draft(app).to_string();
            if send(app, cx, &text) && let Some(mut field) = cx.get_mut(app.chat.field) {
                field.set_text("");
            }
        })
        .children((SkiaSvg::from_string(icons::SEND).width_request(16).height_request(16).center().tint_color(hex(pal().muted)).assign(&mut icon).observe(|me, app: &App| {
            me.set_tint_color(hex(if draft(app).trim().is_empty() { pal().muted } else { pal().accent }));
        }),));
    let answer = SkiaShape::new()
        .fill_x()
        .corner_radius(8)
        .background_color(talk_color(false))
        .padding((10, 6, 10, 7))
        .accessibility_role(Aria::BUTTON)
        .accessibility_hint(tr("Shows the whole message"))
        .on_hovered(|me, _app: &mut App, _cx, on| me.set_background_color(talk_color(on)))
        .on_tapped(|_me, app: &mut App, cx| {
            app.chat.whole = !app.chat.whole;
            cx.set_viewport_offset_y(app.chat.room, 0.0);
        })
        .observe(move |me, app: &App| {
            me.set_is_visible(last && app.chat.answer.is_some());
            if let Some((text, _)) = &app.chat.answer {
                let flat = md::gist(text, 60);
                me.set_accessibility_label(format!("{}: {flat}", tr("Last answer")));
            }
        })
        .children((SkiaStack::new().fill_x().spacing(1).children((
            SkiaGrid::new().fill_x().column_definitions("*, Auto").children((
                label("", 12).text_color(hex(pal().text_soft)).max_lines(1).vertical_options(LayoutOptions::Center).observe(|me, app: &App| {
                    if let Some((_, at)) = &app.chat.answer {
                        me.set_text(format!("{} · {}", tr("Last answer"), trf("{time} ago", &[("time", &state::age(app.now.saturating_sub(*at)))])));
                    }
                }),
                icon_button(icons::X, tr("Close"), "", |app, _cx| app.chat.whole = false).column(1).height_request(22).observe(|me, app: &App| me.set_is_visible(app.chat.whole)),
            )),
            label("", 13).fill_x().max_lines(2).text_color(hex(pal().answer)).observe(|me, app: &App| {
                me.set_is_visible(!app.chat.whole);
                if let Some((text, _)) = &app.chat.answer {
                    me.set_text(md::gist(text, 80));
                }
            }),
            SkiaScroll::new()
                .fill_x()
                .is_visible(false)
                .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
                .scroll_bar_thumb_color(hex(pal().scroll_thumb))
                .scroll_bar_track_color(Color::new(pal().scroll_track))
                .assign(&mut app.chat.room)
                .observe(|me, app: &App| {
                    me.set_is_visible(app.chat.whole);
                    // The map and the messages keep their share of the window.
                    me.set_maximum_height_request((app.size.height * 0.28).clamp(110.0, 340.0));
                })
                .content(md::rich(13).fill_x().padding((0, 0, 14, 0)).observe(|me, app: &App| {
                    if let Some((text, _)) = &app.chat.answer
                        && app.chat.whole
                    {
                        me.set_text(md::source(text));
                    }
                })),
        )),));
    SkiaStack::new().fill_x().spacing(3).padding((12, 8, 14, 0)).observe(|me, app: &App| me.set_is_visible(app.chat.to.is_some())).children((
        SkiaLayer::new().fill_x().children((field, button)),
        label("", 12).text_color(hex(pal().text_soft)).padding((8, 2, 8, 0)).accessibility_role(Aria::STATUS).accessibility_live(Aria::LIVE_POLITE).observe(|me, app: &App| {
            me.set_is_visible(app.chat.sent.is_some());
            if let Some(sent) = &app.chat.sent {
                let read = !sent.id.is_empty() && app.map.has_read(&sent.id);
                me.set_text(if read { tr("It has read your message.").to_string() } else { sent.words.clone() });
            }
        }),
        answer,
    ))
}
