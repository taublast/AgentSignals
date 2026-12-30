//! A session's attachments (pictures and artifacts) at the right of the list: small ones, newest first;
//! a click shows one large.

use super::*;
use crate::pictures::{self, Origin, Shot, Source};
use drawnui::{Control, LayoutCx, PaintCx, Waker};
use std::cell::Cell;

const COLUMNS: i32 = 3;

#[derive(Default)]
pub struct Gallery {
    /// The session: its conversation's id and its name.
    id: String,
    name: String,
    shots: Vec<Rc<Shot>>,
    /// The first look through the conversation is done.
    ready: bool,
    /// The one shown large.
    open: Option<usize>,
    list: Handle<SkiaLayout>,
    large: Handle<Picture>,
    /// An artifact shown large: as wide as there is room, scrolled.
    page: Handle<Picture>,
    scroll: Handle<SkiaScroll>,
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

/// Opens a session's pictures, or closes them when they are open.
pub fn show(app: &mut App, cx: &mut Cx, id: String, name: String, codex: bool) {
    let there = app.map.side == map::Side::Pictures;
    if there && app.gallery.id == id {
        close(app, cx);
        return;
    }
    left(app);
    pictures::follow(id.clone(), codex);
    app.gallery = Gallery { id, name, ..Default::default() };
    if there {
        // Another session's were shown: the panel keeps its place.
        cx.remove(app.map.panel);
        let panel = panel(app);
        cx.add_child(app.map.grid, panel);
    } else {
        map::show(app, cx, map::Side::Pictures);
    }
}

fn close(app: &mut App, cx: &mut Cx) {
    map::show(app, cx, map::Side::Pictures);
}

/// The panel is gone.
pub fn left(app: &mut App) {
    pictures::stop();
    pictures::clear();
    app.gallery = Gallery::default();
}

/// A session row's icon: it has pictures, and a click shows them.
pub fn row_icon(pid: u32) -> Build<SkiaShape> {
    let mut icon = Handle::<SkiaSvg>::default();
    let picture = SkiaSvg::from_string(icons::PAPERCLIP).width_request(15).height_request(15).tint_color(hex(pal().text_soft)).center().assign(&mut icon);
    SkiaShape::new()
        .corner_radius(6)
        .width_request(26)
        .height_request(26)
        .vertical_options(LayoutOptions::Center)
        .accessibility_role(Aria::BUTTON)
        .tooltip(tr("Attachments"))
        .observe(move |me, app: &App| {
            let Some(s) = app.session(pid) else { return };
            me.set_is_visible(pictures::holds(s.transcript_id()));
            me.set_accessibility_label(trf("Attachments of {name}", &[("name", &s.name)]));
        })
        .on_hovered(move |me, _app: &mut App, cx, on| {
            me.set_background_color(if on { hex(mix(pal().row_active, pal().hover_toward, pal().hover_control)) } else { Color::TRANSPARENT });
            if let Some(mut icon) = cx.get_mut(icon) {
                icon.set_tint_color(hex(if on { pal().text } else { pal().text_soft }));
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
            let Some(s) = app.session(pid) else { return };
            let (id, name, codex) = (s.transcript_id().to_string(), s.name.clone(), s.codex);
            show(app, cx, id, name, codex);
        })
        .children((picture,))
}

/// Escape: from the large picture to all of them, then the panel closes.
pub fn escape(app: &mut App, cx: &mut Cx) {
    if app.gallery.open.is_some() { open(app, cx, None) } else { close(app, cx) }
}

/// Takes the pictures that came since the last call.
pub fn refresh(app: &mut App, cx: &mut Cx) {
    if app.map.side != map::Side::Pictures {
        return;
    }
    for (all, shots) in pictures::news() {
        app.gallery.ready = true;
        if all {
            app.gallery.shots.clear();
        } else {
            app.gallery.open = app.gallery.open.map(|i| i + shots.len());
        }
        app.gallery.shots.splice(0..0, shots.into_iter().map(Rc::new));
        cx.items_reset(app.gallery.list);
    }
}

fn open(app: &mut App, cx: &mut Cx, index: Option<usize>) {
    app.gallery.open = index;
    let shot = index.and_then(|i| app.gallery.shots.get(i)).cloned();
    let (page, picture) = (shot.as_deref().filter(|s| s.origin == Origin::Page), shot.as_deref().filter(|s| s.origin != Origin::Page));
    put(cx, app.gallery.large, picture, false);
    put(cx, app.gallery.page, page, true);
    cx.set_viewport_offset_y(app.gallery.scroll, 0.0);
}

/// To the next one (older) or the one before. Whether one is open.
pub fn step(app: &mut App, cx: &mut Cx, by: isize) -> bool {
    let Some(i) = app.gallery.open else { return false };
    if let Some(next) = i.checked_add_signed(by).filter(|&n| n < app.gallery.shots.len()) {
        open(app, cx, Some(next));
    }
    true
}

fn is_page(app: &App) -> bool {
    shown(app).is_some_and(|s| s.origin == Origin::Page)
}

fn shown(app: &App) -> Option<&Shot> {
    app.gallery.shots.get(app.gallery.open?).map(|s| &**s)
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
    let age = state::age(app.now.max(shot.at_ms) - shot.at_ms);
    format!("{} · {}", origin(shot), trf("{time} ago", &[("time", &age)]))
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
            SkiaGrid::new().column(1).fill_x().column_definitions("*, Auto").padding((16, 12, 10, 10)).children((
                SkiaStack::new().spacing(1).children((
                    label(tr("Attachments"), 16).text_color(hex(pal().text)).accessibility_role(Aria::HEADING),
                    label("", 12).text_color(hex(pal().text_soft)).max_lines(1).observe(|me, app: &App| {
                        let (g, count) = (&app.gallery, app.gallery.shots.len());
                        me.set_text(if g.ready { format!("{} · {count}", g.name) } else { g.name.clone() });
                    }),
                )),
                icon_button(icons::X, tr("Close the attachments"), "", close).column(1),
            )),
            // All of them, small.
            SkiaLayer::new().fill().column(1).row(1).padding((16, 0, 4, 0)).observe(move |me, app: &App| me.set_is_visible(all(app))).children((
                label("", 13).text_color(hex(pal().text_soft)).accessibility_role(Aria::TEXT).observe(|me, app: &App| {
                    let g = &app.gallery;
                    me.set_is_visible(g.shots.is_empty());
                    me.set_text(if g.ready { tr("No attachments yet.") } else { tr("Reading the conversation…") });
                }),
                SkiaScroll::new()
                    .fill()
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
                    tool_button(|_| ("‹", tr("Newer"))).on_tapped(|_me, app: &mut App, cx| {
                        step(app, cx, -1);
                    }),
                    tool_button(|_| ("›", tr("Older"))).on_tapped(|_me, app: &mut App, cx| {
                        step(app, cx, 1);
                    }),
                    tool_button(|app| ("↗", if is_page(app) { tr("Open in the browser") } else { tr("Open in its app") })).on_tapped(|_me, app: &mut App, _cx| {
                        if let Some(Source::Page(url, ..)) = shown(app).map(|s| &s.source) {
                            platform::open_url(url);
                        } else if let Some(source) = shown(app).map(|s| s.source.clone()) {
                            std::thread::spawn(move || {
                                if let Some(file) = pictures::file(&source) {
                                    platform::open_url(&file.to_string_lossy());
                                }
                            });
                        }
                    }),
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
                    .content(picture(true, true).fill_x().assign(&mut app.gallery.page).accessibility_role(Aria::IMG).observe(|me, app: &App| {
                        if let Some(shot) = shown(app) {
                            me.set_accessibility_label(title(shot));
                        }
                    })),
                picture(true, false).fill().row(1).assign(&mut app.gallery.large).accessibility_role(Aria::IMG).observe(|me, app: &App| {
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
    title: Handle<SkiaLabel>,
    when: Handle<SkiaLabel>,
    index: Rc<Cell<usize>>,
}

fn cell() -> (Build<SkiaShape>, Small) {
    let index = Rc::new(Cell::new(0));
    let tapped = index.clone();
    let mut small = Small { shape: Handle::default(), picture: Handle::default(), name: Handle::default(), badge: Handle::default(), title: Handle::default(), when: Handle::default(), index };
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
            open(app, cx, Some(tapped.get()));
        })
        .children((SkiaStack::new().spacing(0).children((
            SkiaLayer::new().fill_x().height_request(180).background_color(hex(mix(pal().bg, 0x000000, 0.18))).children((
                label("", 16).text_color(hex(pal().text)).max_lines(3).center().margin(16).is_visible(false).assign(&mut small.name),
                picture(false, false).fill().assign(&mut small.picture),
            )),
            SkiaGrid::new().fill_x().column_definitions("*, Auto").padding((9, 6, 9, 8)).children((
                SkiaStack::new().spacing(1).children((
                    label("", 12).text_color(hex(pal().text)).max_lines(1).assign(&mut small.title),
                    label("", 11).text_color(hex(pal().text_soft)).max_lines(1).assign(&mut small.when),
                )),
                SkiaShape::new().column(1).corner_radius(6).background_color(hex(0x1D4ED8)).padding((8, 3, 8, 4)).margin((8, 0, 0, 0)).vertical_options(LayoutOptions::Center).is_visible(false).assign(&mut small.badge).children((
                    label(tr("Artifact"), 11).text_color(Color::WHITE),
                )),
            )),
        )),))
        .assign(&mut small.shape);
    (shape, small)
}

fn bind(small: &Small, app: &App, index: usize, cx: &mut Cx) {
    small.index.set(index);
    let Some(shot) = app.gallery.shots.get(index) else { return };
    let page = shot.origin == Origin::Page;
    put(cx, small.picture, Some(&**shot), page);
    if let Some(mut name) = cx.get_mut(small.name) {
        name.set_is_visible(page);
        name.set_text(title(shot));
    }
    if let Some(mut badge) = cx.get_mut(small.badge) {
        badge.set_is_visible(page);
    }
    if let Some(mut l) = cx.get_mut(small.title) {
        l.set_text(title(shot));
    }
    if let Some(mut l) = cx.get_mut(small.when) {
        l.set_text(when(app, shot));
    }
    if let Some(mut shape) = cx.get_mut(small.shape) {
        shape.set_accessibility_label(format!("{}, {}", title(shot), when(app, shot)));
        shape.set_accessibility_hint(tr("Shows it large"));
    }
}
