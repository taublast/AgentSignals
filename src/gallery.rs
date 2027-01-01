//! A session's attachments (pictures and artifacts) at the right of the list: small ones, newest first;
//! a click shows one large.

use super::*;
use crate::pictures::{self, Kind, Origin, Shot, Source};
use drawnui::{Control, LayoutCx, PaintCx, Waker};
use std::cell::Cell;

const COLUMNS: i32 = 3;
/// An artifact's badge.
const ARTIFACT: u32 = 0x7C3AED;

#[derive(Default)]
pub struct Gallery {
    /// The session: its conversation's id and its name.
    id: String,
    name: String,
    pub all: Vec<Rc<Shot>>,
    /// Those the filter lets through.
    shots: Vec<Rc<Shot>>,
    /// One of `FILTERS`; the same for every session, and kept.
    pub filter: &'static str,
    /// The newest first; otherwise by type, the newest first in each. Kept like the filter.
    pub by_date: bool,
    small: Handle<SkiaScroll>,
    /// The first look through the conversation is done.
    ready: bool,
    /// The one shown large.
    open: Option<usize>,
    /// It was opened from the map.
    direct: bool,
    /// Whose right-click menu is open.
    pub menu: Option<Rc<Shot>>,
    /// What the strip under the map shows.
    first: Vec<Rc<Shot>>,
    /// The strip was built anew and shows nothing yet.
    blank: bool,
    list: Handle<SkiaLayout>,
    large: Handle<Picture>,
    /// An artifact shown large: as wide as there is room, scrolled.
    page: Handle<Picture>,
    scroll: Handle<SkiaScroll>,
}

/// The kinds first, then who it came from.
const FILTERS: [&str; 8] = ["", "artifacts", "images", "videos", "sounds", "files", "sent", "you"];

pub fn filter(name: &str) -> &'static str {
    FILTERS.into_iter().find(|f| *f == name).unwrap_or("")
}

fn filter_name(filter: &str) -> &'static str {
    match filter {
        "artifacts" => tr("Artifacts"),
        "images" => tr("Images"),
        "videos" => tr("Videos"),
        "sounds" => tr("Sounds"),
        "files" => tr("Other files"),
        "sent" => tr("Sent to you"),
        "you" => tr("From you"),
        _ => tr("All"),
    }
}

fn passes(filter: &str, shot: &Shot) -> bool {
    match filter {
        "artifacts" => shot.kind() == Kind::Artifact,
        "images" => shot.kind() == Kind::Image,
        "videos" => shot.kind() == Kind::Video,
        "sounds" => shot.kind() == Kind::Sound,
        "files" => shot.kind() == Kind::File,
        "sent" => matches!(shot.origin, Origin::Sent | Origin::Page),
        "you" => shot.origin == Origin::You,
        _ => true,
    }
}

fn filters(app: &App) -> Vec<Choice> {
    let choice = |filter: &'static str| {
        let count = app.gallery.all.iter().filter(|s| passes(filter, s)).count();
        Choice::new(format!("{} ({count})", filter_name(filter)), move |app| app.gallery.filter == filter, move |app, cx| {
            app.gallery.filter = filter;
            save_settings(app);
            open(app, cx, None);
            sift(app, cx);
            cx.set_viewport_offset_y(app.gallery.small, 0.0);
        })
    };
    FILTERS.map(choice).into()
}

/// What the filter lets through of `all` (the newest first), in the order asked for.
fn ordered(all: &[Rc<Shot>], filter: &str, by_date: bool) -> Vec<Rc<Shot>> {
    let mut shots: Vec<_> = all.iter().filter(|s| passes(filter, s)).cloned().collect();
    if !by_date {
        shots.sort_by_key(|s| s.kind());
    }
    shots
}

fn order_name(by_date: bool) -> &'static str {
    if by_date { tr("Newest first") } else { tr("By type") }
}

fn orders(_app: &App) -> Vec<Choice> {
    let choice = |by_date: bool| {
        Choice::new(order_name(by_date), move |app| app.gallery.by_date == by_date, move |app, cx| {
            app.gallery.by_date = by_date;
            save_settings(app);
            open(app, cx, None);
            sift(app, cx);
            cx.set_viewport_offset_y(app.gallery.small, 0.0);
        })
    };
    [false, true].map(choice).into()
}

/// Puts what the filter lets through in the list; the one shown large stays.
pub fn sift(app: &mut App, cx: &mut Cx) {
    let g = &mut app.gallery;
    let large = g.open.and_then(|i| g.shots.get(i)).map(|s| s.source.clone());
    g.shots = ordered(&g.all, g.filter, g.by_date);
    g.open = large.and_then(|source| g.shots.iter().position(|s| s.source == source));
    cx.items_reset(g.list);
    fill_strip(app, cx);
}

/// Draws one picture of a session once it is decoded.
struct Picture {
    layout: SkiaLayout,
    source: Option<Source>,
    /// Decoded at its full size.
    large: bool,
    /// An artifact: from its top, as wide as its place.
    page: bool,
    waker: Option<Waker>,
}

impl Control for Picture {
    fn inner(&self) -> Option<&dyn Control> {
        Some(&self.layout)
    }

    fn inner_mut(&mut self) -> Option<&mut dyn Control> {
        Some(&mut self.layout)
    }

    fn measure(&mut self, cx: &mut LayoutCx, width: f32, height: f32) -> Size {
        let width = if width.is_finite() { width } else { 0.0 };
        if height.is_finite() {
            return Size::new(width, height);
        }
        // Scrolled: as high as its picture.
        let (Some(source), Some(waker)) = (&self.source, &self.waker) else { return Size::new(width, 0.0) };
        let image = pictures::picture(source, self.large, waker, cx.id).flatten();
        Size::new(width, image.map_or(0.0, |i| (width * i.height() as f32 / i.width() as f32).round()))
    }

    fn paint(&self, cx: &mut PaintCx) {
        use drawnui::skia::{FilterMode, MipmapMode, Paint, SamplingOptions};
        let (Some(source), Some(waker)) = (&self.source, &self.waker) else { return };
        let Some(Some(image)) = pictures::picture(source, self.large, waker, cx.id) else { return };
        let (w, h, room) = (image.width() as f32, image.height() as f32, cx.rect);
        let smooth = SamplingOptions::new(FilterMode::Linear, MipmapMode::Linear);
        if !self.large {
            // Over the name that stood there.
            let mut back = Paint::default();
            back.set_color(hex(mix(pal().bg, 0x000000, 0.18)));
            cx.canvas.draw_rect(room, &back);
        }
        // A picture is always whole and never larger than it is.
        let zoom = if self.page { room.width() / w } else { (room.width() / w).min(room.height() / h).min(cx.scale) };
        let (w, h) = (w * zoom, h * zoom);
        let top = if self.page { room.top } else { (room.center_y() - h / 2.0).round() };
        let to = drawnui::skia::Rect::from_xywh((room.center_x() - w / 2.0).round(), top, w, h);
        cx.canvas.draw_image_rect_with_sampling_options(&image, None, to, smooth, &Paint::default());
    }
}

fn picture(large: bool, page: bool) -> Build<Picture> {
    Build::new(Picture { layout: SkiaLayout::default(), source: None, large, page, waker: None })
}

fn put(cx: &mut Cx, at: Handle<Picture>, shot: Option<&Shot>, page: bool) {
    let waker = cx.waker();
    if let Some(mut picture) = cx.get_mut(at) {
        let on = picture.control_mut();
        on.source = shot.map(|s| s.source.clone());
        on.waker = Some(waker);
        on.page = page;
        let scrolled = page && on.large;
        picture.mark(if scrolled { Dirty::MEASURE } else { Dirty::DRAW });
    }
}

/// A session's conversation: its id, the session's name, and whether it is Codex.
pub type Talk = (String, String, bool);

/// The session of an agent on the map (its name in lower case), open or closed.
pub fn talk(app: &App, key: &str) -> Option<Talk> {
    let open = app.sessions.iter().find(|s| s.name.to_lowercase() == key).map(|s| (s.transcript_id().to_string(), s.name.clone(), s.codex));
    open.or_else(|| app.inactive.iter().find(|s| s.label.to_lowercase() == key).map(|s| (s.id.clone(), s.label.clone(), s.codex)))
}

/// Whether an agent on the map has attachments.
pub fn has(app: &App, key: &str) -> bool {
    talk(app, key).is_some_and(|t| pictures::holds(&t.0))
}

/// Reads a session's attachments, unless they are the ones already here.
fn read(app: &mut App, (id, name, codex): Talk) {
    if app.gallery.id != id {
        left(app);
        pictures::follow(id.clone(), codex);
        app.gallery = Gallery { id, name, filter: app.gallery.filter, by_date: app.gallery.by_date, ..Default::default() };
    }
}

/// The map shows under it what the agent in its middle has.
pub fn follow_map(app: &mut App, cx: &mut Cx) {
    let id = app.gallery.id.clone();
    match map::chosen(app) {
        Some(talk) => read(app, talk),
        None if !id.is_empty() => left(app),
        None => {}
    }
    if app.gallery.id != id || app.gallery.blank {
        fill_strip(app, cx);
    }
}

/// Opens a session's pictures, or closes them when they are open.
pub fn show(app: &mut App, cx: &mut Cx, id: String, name: String, codex: bool) {
    let there = app.map.side == map::Side::Pictures;
    if there && app.gallery.id == id {
        leave(app, cx);
        return;
    }
    map::choose(app, (id.clone(), name.clone(), codex));
    read(app, (id, name, codex));
    if there {
        // Another session's were shown: the panel keeps its place.
        cx.remove(app.map.panel);
        let panel = panel(app);
        cx.add_child(app.map.grid, panel);
    } else {
        map::show(app, cx, map::Side::Pictures);
    }
}

#[cfg(test)]
pub fn shows(app: &App, id: &str) -> bool {
    app.gallery.id == id
}

/// The open panel shows this session's.
pub fn turn_to(app: &mut App, cx: &mut Cx, talk: Talk) {
    if app.gallery.id == talk.0 {
        return map::choose(app, talk);
    }
    show(app, cx, talk.0, talk.1, talk.2);
}

fn close(app: &mut App, cx: &mut Cx) {
    map::show(app, cx, map::Side::Pictures);
}

/// Back to where they were opened: the map as it was, or the list alone.
pub fn leave(app: &mut App, cx: &mut Cx) {
    if app.map.waits() { map::show(app, cx, map::Side::Map) } else { close(app, cx) }
}

/// The panel is gone.
pub fn left(app: &mut App) {
    pictures::stop();
    pictures::clear();
    app.gallery = Gallery { filter: app.gallery.filter, by_date: app.gallery.by_date, ..Default::default() };
}

/// The panel is gone, and the map that comes back shows the same ones small.
pub fn shrink(app: &mut App) {
    app.gallery.open = None;
    app.gallery.direct = false;
}

/// A session row's icon: it has pictures, and a click shows them.
pub fn row_icon(pid: u32) -> Build<SkiaShape> {
    clip(26.0, false, false, move |app| app.session(pid).map(|s| (s.transcript_id().to_string(), s.name.clone(), s.codex)))
}

/// Beside it: a click opens the session's chat, a second one closes it.
pub fn chat_icon(pid: u32) -> Build<SkiaShape> {
    clip(26.0, false, true, move |app| app.session(pid).map(|s| (s.transcript_id().to_string(), s.name.clone(), s.codex)))
}

/// The same on an agent of the map; `bright` on a planet or a flower.
pub fn agent_icon(key: String, bright: bool) -> Build<SkiaShape> {
    clip(22.0, bright, false, move |app| talk(app, &key))
}

fn clip(size: f32, bright: bool, chat: bool, session: impl Fn(&App) -> Option<Talk> + Clone + 'static) -> Build<SkiaShape> {
    let mut icon = Handle::<SkiaSvg>::default();
    // The square and the icon, at rest and under the mouse.
    let look = move |on: bool| match (bright, on) {
        // The map shows through: the icon is there without drawing the eye.
        (true, false) => (Color::from_argb(110, 0xF8, 0xFA, 0xFC), hex(0x111827)),
        (true, true) => (hex(pal().accent), Color::WHITE),
        (false, false) => (Color::TRANSPARENT, hex(pal().text_soft)),
        (false, true) => (hex(mix(pal().row_active, pal().hover_toward, pal().hover_control)), hex(pal().text)),
    };
    let picture = SkiaSvg::from_string(if chat { icons::MESSAGE_CIRCLE } else { icons::PAPERCLIP }).width_request(size * 0.58).height_request(size * 0.58).tint_color(look(false).1).center().assign(&mut icon);
    let of = session.clone();
    SkiaShape::new()
        .corner_radius(if bright { size / 2.0 } else { 6.0 })
        .width_request(size)
        .height_request(size)
        .background_color(look(false).0)
        .vertical_options(LayoutOptions::Center)
        .accessibility_role(Aria::BUTTON)
        .tooltip(if chat { tr("Chat") } else { tr("Attachments") })
        .observe(move |me, app: &App| {
            let Some((id, name, _)) = of(app) else {
                me.set_is_visible(false);
                return;
            };
            me.set_is_visible(chat || pictures::holds(&id));
            me.set_accessibility_label(if chat { trf("Chat with {name}", &[("name", &name)]) } else { trf("Attachments of {name}", &[("name", &name)]) });
        })
        .on_hovered(move |me, _app: &mut App, cx, on| {
            me.set_background_color(look(on).0);
            if let Some(mut icon) = cx.get_mut(icon) {
                icon.set_tint_color(look(on).1);
            }
        })
        // Every button taps: remember which one pressed.
        .consume_gestures(|_me, app: &mut App, _cx, gesture| {
            app.button = gesture.button;
            false
        })
        .on_tapped(move |_me, app: &mut App, cx| {
            if app.button != MouseButton::Left {
                return;
            }
            let Some(of) = session(app) else { return };
            if !chat {
                show(app, cx, of.0, of.1, of.2);
            } else if app.map.side == map::Side::Chat && app.convo.of.as_ref().is_some_and(|t| t.0 == of.0) {
                convo::leave(app, cx);
            } else {
                convo::show(app, cx, of);
            }
        })
        .children((picture,))
}

// ---------------------------------------------------------------- under the map

/// The most the strip under the map shows, and a picture's size and its distance to the next.
const STRIP: usize = 16;
const THUMB: Size = Size::new(112.0, 74.0);
const GAP: f32 = 8.0;

/// One picture of the strip.
pub struct Thumb {
    shape: Handle<SkiaShape>,
    picture: Handle<Picture>,
    name: Handle<SkiaLabel>,
    play: Handle<SkiaShape>,
}

/// How many pictures fit beside the strip's first tile.
fn fit(app: &App) -> usize {
    (((map::panel_width(app) - 28.0 + GAP) / (THUMB.width + GAP)) as usize).saturating_sub(1)
}

/// The attachments of the agent in the map's middle: a tile that opens them all, then the first ones.
pub fn strip(app: &mut App) -> Build<SkiaLayout> {
    let tile = || SkiaShape::new().corner_radius(8).width_request(THUMB.width).height_request(THUMB.height).background_color(hex(pal().row)).stroke_color(hex(pal().border)).stroke_width(1.2).accessibility_role(Aria::BUTTON).animation_tapped(SkiaTouchAnimation::Ripple).consume_gestures(|_me, app: &mut App, _cx, gesture| {
        // Every button taps: remember which one pressed.
        app.button = gesture.button;
        false
    });
    // A button, not one of the attachments: no card and no frame, its icon in a disc of the app's color,
    // a line between it and them. Together as wide as a picture.
    let all = tile()
        .width_request(THUMB.width - GAP - 2.0)
        .background_color(Color::TRANSPARENT)
        .stroke_width(0)
        .accessibility_hint(tr("Shows all of them"))
        .on_hovered(|me, _app: &mut App, _cx, on| me.set_background_color(if on { hex(mix(pal().bg, pal().accent, 0.22)) } else { Color::TRANSPARENT }))
        .observe(|me, app: &App| me.set_accessibility_label(trf("Attachments of {name}", &[("name", &app.gallery.name)])))
        .on_tapped(|_me, app: &mut App, cx| {
            if app.button == MouseButton::Left {
                map::show(app, cx, map::Side::Pictures);
            }
        })
        .children((SkiaStack::new().spacing(2).center().children((
            SkiaShape::new().corner_radius(15).width_request(30).height_request(30).background_color(hex(pal().accent)).horizontal_options(LayoutOptions::Center).children((
                SkiaSvg::from_string(icons::PAPERCLIP).width_request(16).height_request(16).tint_color(Color::WHITE).center(),
            )),
            label(tr("Attachments"), 12).text_color(hex(pal().text)).max_lines(1).horizontal_options(LayoutOptions::Center),
            label("", 11).text_color(hex(pal().text_soft)).max_lines(1).horizontal_options(LayoutOptions::Center).observe(|me, app: &App| {
                me.set_text(if app.gallery.ready { format!("({})", app.gallery.all.len()) } else { "…".into() });
            }),
        )),));
    let mut thumbs = Vec::new();
    let shapes: Vec<_> = (0..STRIP)
        .map(|i| {
            let mut t = Thumb { shape: Handle::default(), picture: Handle::default(), name: Handle::default(), play: Handle::default() };
            let shape = tile()
                .assign(&mut t.shape)
                .observe(move |me, app: &App| me.set_is_visible(i < app.gallery.first.len().min(fit(app))))
                .on_hovered(move |me, app: &mut App, _cx, on| me.set_stroke_color(frame(app, i, on)))
                .on_tapped(move |_me, app: &mut App, cx| {
                    if app.button == MouseButton::Left {
                        open_first(app, cx, i);
                    }
                })
                .on_context_menu(move |_me, app: &mut App, cx, at| {
                    let shot = app.gallery.first.get(i).cloned();
                    open_picture_menu(app, cx, shot, at.location)
                })
                .children((
                    label("", 11).text_color(hex(pal().text)).max_lines(3).center().margin(8).is_visible(false).assign(&mut t.name),
                    picture(false, false).fill().margin(2).assign(&mut t.picture),
                    SkiaShape::new().corner_radius(13).width_request(26).height_request(26).background_color(Color::new(0x99000000)).center().is_visible(false).assign(&mut t.play).children((
                        SkiaSvg::from_string(icons::PLAY).width_request(14).height_request(14).tint_color(Color::WHITE).center(),
                    )),
                ));
            thumbs.push(t);
            shape
        })
        .collect();
    app.map.thumbs = thumbs;
    app.gallery.blank = true;
    let has_some = |app: &App| !app.gallery.id.is_empty() && (pictures::holds(&app.gallery.id) || !app.gallery.all.is_empty());
    SkiaRow::new()
        .spacing(GAP)
        .padding((14, 10, 14, 2))
        .accessibility_role(Aria::LIST)
        .accessibility_label(tr("Attachments"))
        .observe(move |me, app: &App| me.set_is_visible(has_some(app)))
        .children((all, SkiaShape::new().width_request(1).height_request(THUMB.height - 16.0).vertical_options(LayoutOptions::Center).background_color(hex(pal().border)), SkiaRow::new().spacing(GAP).children(shapes)))
}

/// A picture's frame in the strip: an artifact's has the color of its badge.
fn frame(app: &App, i: usize, hovered: bool) -> Color {
    let artifact = app.gallery.first.get(i).is_some_and(|s| s.kind() == Kind::Artifact);
    hex(if hovered { pal().accent } else if artifact { ARTIFACT } else { pal().border })
}

fn fill_strip(app: &mut App, cx: &mut Cx) {
    let g = &mut app.gallery;
    g.first = ordered(&g.all, "", g.by_date);
    g.first.truncate(STRIP);
    g.blank = false;
    for (i, t) in app.map.thumbs.iter().enumerate() {
        let shot = app.gallery.first.get(i);
        let kind = shot.map(|s| s.kind());
        put(cx, t.picture, shot.map(|s| &**s).filter(|_| kind != Some(Kind::Sound)), kind == Some(Kind::Artifact));
        if let Some(mut name) = cx.get_mut(t.name) {
            name.set_is_visible(kind != Some(Kind::Image));
            name.set_text(shot.map_or(String::new(), |s| title(s)));
        }
        if let Some(mut play) = cx.get_mut(t.play) {
            play.set_is_visible(kind == Some(Kind::Video));
        }
        if let (Some(mut shape), Some(shot)) = (cx.get_mut(t.shape), shot) {
            shape.set_stroke_color(frame(app, i, false));
            shape.set_accessibility_label(format!("{}, {}", title(shot), when(app, shot)));
            shape.set_accessibility_hint(hint(shot));
        }
    }
}

/// A click on a picture under the map: large, in place of the map; Escape brings the map back.
fn open_first(app: &mut App, cx: &mut Cx, i: usize) {
    let Some(shot) = app.gallery.first.get(i).cloned() else { return };
    match &shot.source {
        Source::File(path) if !is_seen_here(&shot) => return pictures::open(path),
        _ => {}
    }
    map::show(app, cx, map::Side::Pictures);
    if !passes(app.gallery.filter, &shot) {
        app.gallery.filter = "";
        sift(app, cx);
    }
    let at = app.gallery.shots.iter().position(|s| s.source == shot.source);
    open(app, cx, at);
    app.gallery.direct = true;
}

/// The right-click menu of a picture, wherever it is shown.
fn open_picture_menu(app: &mut App, cx: &mut Cx, shot: Option<Rc<Shot>>, at: Point) -> bool {
    let Some(shot) = shot else { return false };
    app.menu = None;
    app.gallery.menu = Some(shot.clone());
    show_popup(app, cx, picture_menu(&shot), at);
    true
}

fn picture_menu(shot: &Shot) -> Build<SkiaShape> {
    let mut items = Vec::new();
    match &shot.source {
        Source::Page(_, _, made_from) => {
            items.push(menu_item("↗", tr("Open in the browser"), |app, _cx| launch(app.gallery.menu.take())));
            if made_from.is_some() {
                items.push(menu_item("📂", tr("Show in folder"), |app, _cx| show_in_folder(app.gallery.menu.take())));
            }
            items.push(menu_item("🔗", tr("Copy link"), |app, cx| {
                if let Some(Source::Page(url, ..)) = app.gallery.menu.take().map(|s| s.source.clone()) {
                    cx.set_clipboard(url);
                }
            }));
        }
        source => {
            if !matches!(source, Source::File(path) if !pictures::opens(path)) {
                items.push(menu_item("↗", tr("Open in its app"), |app, _cx| launch(app.gallery.menu.take())));
            }
            items.push(menu_item("📂", tr("Show in folder"), |app, _cx| show_in_folder(app.gallery.menu.take())));
            items.push(menu_item("📋", tr("Copy"), |app, _cx| {
                if let Some(shot) = app.gallery.menu.take() {
                    pictures::copy(shot.source.clone());
                }
            }));
        }
    }
    SkiaShape::new().corner_radius(8).background_color(hex(pal().panel)).stroke_color(hex(pal().border)).stroke_width(1.55).width_request(MENU_WIDTH).padding((4, 4, 4, 4)).children(SkiaStack::new().children((
        label(&title(shot), 12).text_color(hex(pal().text_soft)).max_lines(1).padding((12, 4, 12, 4)),
        SkiaShape::new().fill_x().height_request(1).margin((4, 0, 4, 4)).background_color(hex(pal().border)),
        SkiaStack::new().accessibility_role(Aria::MENU).accessibility_label(trf("Menu of {name}", &[("name", &title(shot))])).children(items),
    )))
}

/// Opens it outside: a page in the browser, a file in its app.
fn launch(shot: Option<Rc<Shot>>) {
    match shot.map(|s| s.source.clone()) {
        Some(Source::Page(url, ..)) => platform::open_url(&url),
        // One inside a conversation is written to a file first.
        Some(source) => drop(std::thread::spawn(move || {
            if let Some(file) = pictures::file(&source) {
                pictures::open(&file);
            }
        })),
        None => {}
    }
}

fn show_in_folder(shot: Option<Rc<Shot>>) {
    let Some(source) = shot.map(|s| s.source.clone()) else { return };
    std::thread::spawn(move || {
        let path = if let Source::Page(_, _, made_from) = source { made_from } else { pictures::file(&source) };
        if let Some(path) = path {
            platform::reveal(&path);
        }
    });
}

/// Escape: from the large picture to all of them (or to the map it was opened from), then back.
pub fn escape(app: &mut App, cx: &mut Cx) {
    if app.gallery.open.is_some() && !app.gallery.direct { open(app, cx, None) } else { leave(app, cx) }
}

/// Takes the pictures that came since the last call.
pub fn refresh(app: &mut App, cx: &mut Cx) {
    if app.gallery.id.is_empty() {
        return;
    }
    for (all, shots) in pictures::news() {
        app.gallery.ready = true;
        if all {
            app.gallery.all.clear();
        }
        app.gallery.all.splice(0..0, shots.into_iter().map(Rc::new));
        sift(app, cx);
    }
}

fn open(app: &mut App, cx: &mut Cx, index: Option<usize>) {
    app.gallery.open = index;
    app.gallery.direct &= index.is_some();
    let shot = index.and_then(|i| app.gallery.shots.get(i)).cloned();
    let (page, picture) = (shot.as_deref().filter(|s| s.origin == Origin::Page), shot.as_deref().filter(|s| s.origin != Origin::Page));
    put(cx, app.gallery.large, picture, false);
    put(cx, app.gallery.page, page, true);
    cx.set_viewport_offset_y(app.gallery.scroll, 0.0);
}

/// To the next one (older) or the one before; videos, sounds and files are passed over. Whether one is
/// open.
pub fn step(app: &mut App, cx: &mut Cx, by: isize) -> bool {
    let Some(mut i) = app.gallery.open else { return false };
    while let Some(next) = i.checked_add_signed(by).filter(|&n| n < app.gallery.shots.len()) {
        i = next;
        if is_seen_here(&app.gallery.shots[i]) {
            open(app, cx, Some(i));
            break;
        }
    }
    true
}

/// Shown large in the app; the others open in theirs.
fn is_seen_here(shot: &Shot) -> bool {
    matches!(shot.kind(), Kind::Image | Kind::Artifact)
}

fn hint(shot: &Shot) -> &'static str {
    if is_seen_here(shot) { tr("Shows it large") } else { tr("Opens it in its app") }
}

fn is_page(app: &App) -> bool {
    shown(app).is_some_and(|s| s.origin == Origin::Page)
}

fn shown(app: &App) -> Option<&Rc<Shot>> {
    app.gallery.shots.get(app.gallery.open?)
}

fn large_menu(app: &mut App, cx: &mut Cx, at: Point) -> bool {
    let shot = shown(app).cloned();
    open_picture_menu(app, cx, shot, at)
}

fn title(shot: &Shot) -> String {
    if shot.title.is_empty() { tr("Picture").to_string() } else { shot.title.clone() }
}

fn origin(shot: &Shot) -> &'static str {
    match shot.origin {
        Origin::Seen => tr("Seen"),
        Origin::You => tr("From you"),
        Origin::Sent => tr("Sent to you"),
        Origin::Made => tr("Made"),
        Origin::Page => tr("Artifact"),
    }
}

fn when(app: &App, shot: &Shot) -> String {
    format!("{} · {}", origin(shot), ago(app, shot))
}

fn ago(app: &App, shot: &Shot) -> String {
    trf("{time} ago", &[("time", &state::age(app.now.max(shot.at_ms) - shot.at_ms))])
}

pub fn panel(app: &mut App) -> Build<SkiaShape> {
    let all = |app: &App| app.gallery.open.is_none();
    SkiaShape::new()
        .column(1)
        .fill()
        .background_color(hex(pal().bg))
        .accessibility_role(Aria::REGION)
        .accessibility_label(trf("Attachments of {name}", &[("name", &app.gallery.name)]))
        .assign(&mut app.map.panel)
        .children(SkiaGrid::new().fill().column_definitions("1, *").row_definitions("Auto, *").row_spacing(0).column_spacing(0).children((
            SkiaShape::new().fill().row_span(2).background_color(hex(pal().border)),
            SkiaGrid::new().column(1).fill_x().column_definitions("Auto, *, Auto, Auto, Auto").column_spacing(8).padding((16, 12, 10, 10)).children((
                // Opened from the map: the way back to it, as it was.
                tool_button(|_| ("←", tr("Agent map")))
                    .stroke_color(hex(pal().border))
                    .stroke_width(1.55)
                    .margin((0, 0, 4, 0))
                    .vertical_options(LayoutOptions::Center)
                    .accessibility_hint(tr("Back to the map as it was"))
                    .is_visible(app.map.waits())
                    .on_tapped(|_me, app: &mut App, cx| leave(app, cx)),
                // Without that way back the title starts where the rest does.
                SkiaStack::new().column(1).margin((if app.map.waits() { 0.0 } else { -8.0 }, 0.0, 0.0, 0.0)).spacing(1).children((
                    label(tr("Attachments"), 16).text_color(hex(pal().text)).accessibility_role(Aria::HEADING),
                    label("", 12).text_color(hex(pal().text_soft)).max_lines(1).observe(|me, app: &App| {
                        let g = &app.gallery;
                        let count = if g.filter.is_empty() { g.all.len().to_string() } else { format!("{} / {}", g.shots.len(), g.all.len()) };
                        me.set_text(if g.ready { format!("{} · {count}", g.name) } else { g.name.clone() });
                    }),
                )),
                dropdown(tr("Show"), true, |app| filter_name(app.gallery.filter).to_string(), |_| Handle::default(), filters).column(2),
                dropdown(tr("Order"), true, |app| order_name(app.gallery.by_date).to_string(), |_| Handle::default(), orders).column(3),
                icon_button(icons::X, tr("Close the attachments"), "", close).column(4),
            )),
            // All of them, small.
            SkiaLayer::new().fill().column(1).row(1).padding((16, 0, 4, 0)).observe(move |me, app: &App| me.set_is_visible(all(app))).children((
                label("", 13).text_color(hex(pal().text_soft)).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                    let g = &app.gallery;
                    me.set_is_visible(g.shots.is_empty());
                    me.set_text(match (g.ready, g.all.is_empty()) {
                        (false, _) => tr("Reading the conversation…"),
                        (true, true) => tr("No attachments yet."),
                        (true, false) => tr("Nothing of this kind in this session."),
                    });
                }),
                SkiaScroll::new()
                    .fill()
                    .assign(&mut app.gallery.small)
                    .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
                    .scroll_bar_thumb_color(hex(pal().scroll_thumb))
                    .scroll_bar_track_color(Color::new(pal().scroll_track))
                    .content(
                        SkiaStack::new()
                            .split(COLUMNS)
                            .recycling_template(RecyclingTemplate::Enabled)
                            .measure_items_strategy(MeasuringStrategy::MeasureFirst)
                            .spacing(10)
                            .padding((0, 0, 12, 12))
                            .accessibility_role(Aria::LIST)
                            .accessibility_label(tr("Attachments"))
                            .assign(&mut app.gallery.list)
                            .items(|app: &App| app.gallery.shots.len(), cell, bind),
                    ),
            )),
            // One of them, large.
            SkiaGrid::new().fill().column(1).row(1).row_definitions("Auto, *, Auto").column_definitions("*").row_spacing(10).padding((16, 0, 16, 14)).observe(move |me, app: &App| me.set_is_visible(!all(app))).children((
                SkiaRow::new().spacing(4).accessibility_role(Aria::TOOLBAR).accessibility_label(tr("Picture")).children((
                    tool_button(|_| ("←", tr("All attachments"))).on_tapped(|_me, app: &mut App, cx| open(app, cx, None)),
                    tool_button(|_| ("‹", tr("Previous"))).on_tapped(|_me, app: &mut App, cx| {
                        step(app, cx, -1);
                    }),
                    tool_button(|_| ("›", tr("Next"))).on_tapped(|_me, app: &mut App, cx| {
                        step(app, cx, 1);
                    }),
                    tool_button(|app| ("↗", if is_page(app) { tr("Open in the browser") } else { tr("Open in its app") })).on_tapped(|_me, app: &mut App, _cx| launch(shown(app).cloned())),
                )),
                label("", 13).row(1).center().text_color(hex(pal().text_soft)).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                    me.set_is_visible(is_page(app));
                    me.set_text(match shown(app).map(|s| &s.source) {
                        Some(source @ Source::Page(_, _, Some(_))) if !pictures::failed(source) => tr("Drawing the page…"),
                        _ => tr("No preview: its file is not on this computer."),
                    });
                }),
                SkiaScroll::new()
                    .fill()
                    .row(1)
                    .scroll_bar(SkiaScrollBar::new().is_draggable(true).thickness(6))
                    .scroll_bar_thumb_color(hex(pal().scroll_thumb))
                    .scroll_bar_track_color(Color::new(pal().scroll_track))
                    .assign(&mut app.gallery.scroll)
                    .observe(|me, app: &App| me.set_is_visible(is_page(app)))
                    .content(picture(true, true).fill_x().assign(&mut app.gallery.page).accessibility_role(Aria::IMG).on_context_menu(|_me, app: &mut App, cx, at| large_menu(app, cx, at.location)).observe(|me, app: &App| {
                        if let Some(shot) = shown(app) {
                            me.set_accessibility_label(title(shot));
                        }
                    })),
                picture(true, false).fill().row(1).assign(&mut app.gallery.large).accessibility_role(Aria::IMG).on_context_menu(|_me, app: &mut App, cx, at| large_menu(app, cx, at.location)).observe(|me, app: &App| {
                    me.set_is_visible(!is_page(app));
                    if let Some(shot) = shown(app) {
                        me.set_accessibility_label(title(shot));
                    }
                }),
                SkiaStack::new().row(2).spacing(2).children((
                    label("", 14).text_color(hex(pal().text)).max_lines(3).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                        if let Some(shot) = shown(app) {
                            me.set_text(title(shot));
                        }
                    }),
                    label("", 12).text_color(hex(pal().text_soft)).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                        if let Some(shot) = shown(app) {
                            let at = app.gallery.open.unwrap_or(0) + 1;
                            me.set_text(format!("{} · {at} / {}", when(app, shot), app.gallery.shots.len()));
                        }
                    }),
                )),
            )),
        )))
}

struct Small {
    shape: Handle<SkiaShape>,
    picture: Handle<Picture>,
    /// What an artifact shows until its picture is there: its name.
    name: Handle<SkiaLabel>,
    badge: Handle<SkiaShape>,
    kind: Handle<SkiaLabel>,
    play: Handle<SkiaShape>,
    title: Handle<SkiaLabel>,
    when: Handle<SkiaLabel>,
    index: Rc<Cell<usize>>,
}

fn cell() -> (Build<SkiaShape>, Small) {
    let index = Rc::new(Cell::new(0));
    let (tapped, asked) = (index.clone(), index.clone());
    let mut small = Small { shape: Handle::default(), picture: Handle::default(), name: Handle::default(), badge: Handle::default(), kind: Handle::default(), play: Handle::default(), title: Handle::default(), when: Handle::default(), index };
    let shape = SkiaShape::new()
        .fill_x()
        .corner_radius(8)
        .background_color(hex(pal().row))
        .stroke_color(hex(pal().border))
        .stroke_width(1.2)
        .accessibility_role(Aria::BUTTON)
        .animation_tapped(SkiaTouchAnimation::Ripple)
        .on_hovered(|me, _app: &mut App, _cx, on| {
            me.set_stroke_color(hex(if on { pal().accent } else { pal().border }));
            me.set_background_color(hex(if on { mix(pal().row, pal().hover_toward, pal().hover_control) } else { pal().row }));
        })
        // Every button taps: remember which one pressed.
        .consume_gestures(|_me, app: &mut App, _cx, gesture| {
            app.button = gesture.button;
            false
        })
        .on_tapped(move |_me, app: &mut App, cx| {
            if app.button != MouseButton::Left {
                return;
            }
            let Some(shot) = app.gallery.shots.get(tapped.get()).cloned() else { return };
            match &shot.source {
                Source::File(path) if !is_seen_here(&shot) => pictures::open(path),
                _ => open(app, cx, Some(tapped.get())),
            }
        })
        .on_context_menu(move |_me, app: &mut App, cx, at| {
            let shot = app.gallery.shots.get(asked.get()).cloned();
            open_picture_menu(app, cx, shot, at.location)
        })
        .children((SkiaStack::new().spacing(0).children((
            SkiaLayer::new().fill_x().height_request(180).background_color(hex(mix(pal().bg, 0x000000, 0.18))).children((
                label("", 16).text_color(hex(pal().text)).max_lines(3).center().margin(16).is_visible(false).assign(&mut small.name),
                picture(false, false).fill().assign(&mut small.picture),
                SkiaShape::new().corner_radius(22).width_request(44).height_request(44).background_color(Color::new(0x99000000)).center().is_visible(false).assign(&mut small.play).children((
                    SkiaSvg::from_string(icons::PLAY).width_request(24).height_request(24).tint_color(Color::WHITE).center(),
                )),
            )),
            SkiaGrid::new().fill_x().column_definitions("*, Auto").padding((9, 6, 9, 8)).children((
                SkiaStack::new().spacing(1).children((
                    label("", 12).text_color(hex(pal().text)).max_lines(1).assign(&mut small.title),
                    label("", 11).text_color(hex(pal().text_soft)).max_lines(1).assign(&mut small.when),
                )),
                SkiaShape::new().column(1).corner_radius(6).background_color(hex(0x1D4ED8)).padding((8, 3, 8, 4)).margin((8, 0, 0, 0)).vertical_options(LayoutOptions::Center).is_visible(false).assign(&mut small.badge).children((
                    label("", 11).text_color(Color::WHITE).assign(&mut small.kind),
                )),
            )),
        )),))
        .assign(&mut small.shape);
    (shape, small)
}

fn bind(small: &Small, app: &App, index: usize, cx: &mut Cx) {
    small.index.set(index);
    let Some(shot) = app.gallery.shots.get(index) else { return };
    let kind = shot.kind();
    let badge = match (kind, &shot.source) {
        (Kind::Image, _) => String::new(),
        (Kind::Artifact, _) => tr("Artifact").to_string(),
        (Kind::Video, _) => tr("Video").to_string(),
        (Kind::Sound, _) => tr("Sound").to_string(),
        (Kind::File, Source::File(path)) => pictures::extension(path).to_uppercase(),
        (Kind::File, _) => String::new(),
    };
    put(cx, small.picture, Some(&**shot).filter(|_| kind != Kind::Sound), kind == Kind::Artifact);
    // Under its picture, and all there is until that comes.
    if let Some(mut name) = cx.get_mut(small.name) {
        name.set_is_visible(kind != Kind::Image);
        name.set_text(title(shot));
    }
    if let Some(mut play) = cx.get_mut(small.play) {
        play.set_is_visible(kind == Kind::Video);
    }
    if let Some(mut on) = cx.get_mut(small.badge) {
        on.set_is_visible(!badge.is_empty());
        on.set_background_color(hex(if kind == Kind::Artifact { ARTIFACT } else { 0x475569 }));
    }
    if let Some(mut l) = cx.get_mut(small.kind) {
        l.set_text(badge);
    }
    if let Some(mut l) = cx.get_mut(small.title) {
        l.set_text(title(shot));
        // An artifact's name has the color of its badge.
        l.set_text_color(hex(if kind == Kind::Artifact { mix(0x8B5CF6, pal().text, 0.35) } else { pal().text }));
    }
    if let Some(mut l) = cx.get_mut(small.when) {
        l.set_text(if kind == Kind::Artifact { ago(app, shot) } else { when(app, shot) });
    }
    if let Some(mut shape) = cx.get_mut(small.shape) {
        shape.set_accessibility_label(format!("{}, {}", title(shot), when(app, shot)));
        shape.set_accessibility_hint(hint(shot));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_by_kind_and_sender() {
        let shot = |origin, source| Shot { at_ms: 1, origin, title: String::new(), source };
        let file = |name: &str| Source::File(name.into());
        let shots = [
            shot(Origin::Page, Source::Page("https://claude.ai/artifact/a".into(), 1, None)),
            shot(Origin::Seen, file("a.PNG")),
            shot(Origin::You, Source::Inside("chat.jsonl".into(), 1, 2)),
            shot(Origin::Sent, file("a.mp4")),
            shot(Origin::Sent, file("a.wav")),
            shot(Origin::Sent, file("a.pdf")),
        ];
        let through = |name: &str| shots.iter().enumerate().filter(|(_, s)| passes(name, s)).map(|(i, _)| i).collect::<Vec<_>>();
        let expected: [&[usize]; 8] = [&[0, 1, 2, 3, 4, 5], &[0], &[1, 2], &[3], &[4], &[5], &[0, 3, 4, 5], &[2]];
        for (name, expected) in FILTERS.into_iter().zip(expected) {
            assert_eq!(through(name), expected, "{name}");
        }
        assert_eq!(filter("videos"), "videos");

        // By type, and in each type as they came: the newest first.
        let mut all: Vec<_> = shots.into_iter().rev().map(Rc::new).collect();
        for (i, shot) in all.iter_mut().enumerate() {
            Rc::get_mut(shot).unwrap().at_ms = 100 - i as u64;
        }
        let kinds = |by_date| ordered(&all, "", by_date).iter().map(|s| (s.kind(), s.at_ms)).collect::<Vec<_>>();
        assert_eq!(kinds(false), [(Kind::Artifact, 95), (Kind::Image, 97), (Kind::Image, 96), (Kind::Video, 98), (Kind::Sound, 99), (Kind::File, 100)]);
        assert!(kinds(true).is_sorted_by_key(|(_, at)| std::cmp::Reverse(*at)));
        assert_eq!(filter("gone in a newer version"), "");
    }
}
