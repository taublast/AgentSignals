//! Groups of sessions, as the colored dividers of a paper organizer: tabs over the list, the open
//! one in front and joined to its page. "General" comes first, is always there and holds every
//! session that is in no group of the user's.

use super::*;
use drawnui::skia::{Paint, PaintStyle, PathBuilder, Rect};
use std::collections::BTreeSet;

/// A group: a name and a color the user may change, and the names of its sessions in lower case
/// (by name as tints and pins, so a reopened session is in its group again).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Group {
    pub id: u32,
    pub name: String,
    pub color: u32,
    #[serde(default)]
    pub sessions: BTreeSet<String>,
}

/// What the window keeps about the tabs.
#[derive(Default)]
pub struct Tabs {
    strip: Handle<Strip>,
    /// What the tabs were built for.
    built: Option<Built>,
    renaming: Option<u32>,
    field: Handle<SkiaEditor>,
    draft: String,
    clicked: Option<(u32, std::time::Instant)>,
    /// The open submenu of "Move to group" and the line it belongs to.
    submenu: Option<(PopupId, ControlId)>,
    /// The mouse is over that line or the submenu.
    over: bool,
}

type Built = (Vec<(u32, String)>, Option<u32>);

impl State {
    /// A new group with the first free number for a name and a color no other group has, if one is left.
    pub fn add_group(&mut self) -> u32 {
        let id = self.groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        let name = (1..).map(|n: u32| trf("Group{n}", &[("n", &n.to_string())])).find(|n| self.groups.iter().all(|g| g.name != *n)).unwrap();
        // Not Slate: next to General it reads as one more General.
        let all: Vec<u32> = TINTS.iter().filter(|t| t.0 != "Slate").filter_map(|t| t.1).collect();
        let free: Vec<u32> = all.iter().copied().filter(|c| self.groups.iter().all(|g| g.color != *c)).collect();
        let from = if free.is_empty() { all } else { free };
        // The clock's fine digits are random enough for a color.
        let dice = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.subsec_nanos() / 100);
        self.groups.push(Group { id, name, color: from[dice as usize % from.len()], sessions: BTreeSet::new() });
        self.settings_changed();
        id
    }

    /// A session goes to one group, or back to General (`None`).
    pub fn move_to_group(&mut self, session: &str, group: Option<u32>) {
        let session = session.to_lowercase();
        for g in &mut self.groups {
            g.sessions.remove(&session);
            if Some(g.id) == group {
                g.sessions.insert(session.clone());
            }
        }
        self.settings_changed();
    }

    pub fn change_group(&mut self, id: u32, change: impl FnOnce(&mut Group)) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == id) {
            change(g);
            self.settings_changed();
        }
    }

    /// The group goes, its sessions are in General again.
    pub fn remove_group(&mut self, id: u32) {
        self.groups.retain(|g| g.id != id);
        if self.group == id {
            self.group = 0;
        }
        self.settings_changed();
    }

    /// Opens a tab; 0 is General.
    pub fn open_group(&mut self, id: u32) {
        if self.group != id {
            self.group = id;
            self.settings_changed();
        }
    }

    /// A session got another name: it stays in its group.
    pub fn follow_names(&mut self, now: &[Session]) {
        let mut moved = false;
        for s in now {
            let (new, old) = (s.name.to_lowercase(), self.sessions.iter().find(|o| !o.id.is_empty() && o.id == s.id).map(|o| o.name.to_lowercase()));
            let Some(old) = old.filter(|old| *old != new) else { continue };
            if self.groups.iter().any(|g| g.sessions.contains(&new)) {
                continue;
            }
            if let Some(g) = self.groups.iter_mut().find(|g| g.sessions.contains(&old)) {
                // Another session may still have the old name.
                if now.iter().all(|s| s.name.to_lowercase() != old) {
                    g.sessions.remove(&old);
                }
                g.sessions.insert(new);
                moved = true;
            }
        }
        if moved {
            self.settings_changed();
        }
    }
}

/// The group a session is in, 0 for General.
fn of(app: &App, name: &str) -> u32 {
    let name = name.to_lowercase();
    app.groups.iter().find(|g| g.sessions.contains(&name)).map_or(0, |g| g.id)
}

/// The open tab's page shows this session; the filter looks through every group.
pub fn holds(app: &App, name: &str) -> bool {
    !app.filter.trim().is_empty() || of(app, name) == app.group
}

fn open(app: &App) -> Option<&Group> {
    app.groups.iter().find(|g| g.id == app.group)
}

/// The page under the open tab: the window's background with a breath of the group's color.
pub fn page_color(app: &App) -> Color {
    hex(open(app).map_or(pal().bg, |g| mix(pal().bg, g.color, 0.07)))
}

/// A tab's color and its text's. The open one is strong, the others stand behind it.
fn colors(color: Option<u32>, open: bool, over: bool) -> (u32, u32) {
    let (fill, text) = match (color, open) {
        (Some(c), true) => (c, 0x12141C),
        (Some(c), false) if theme::is_dark() => (mix(pal().bg, c, 0.58), 0xFFFFFF),
        (Some(c), false) => (mix(pal().bg, c, 0.5), 0x12141C),
        (None, true) => (if theme::is_dark() { 0x4A5268 } else { 0x5B6475 }, 0xFFFFFF),
        (None, false) => (mix(pal().bg, pal().border, 0.65), pal().text_soft),
    };
    (if over && !open { mix(fill, pal().hover_toward, 0.12) } else { fill }, text)
}

const SLOPE: f32 = 9.0;
const OVERLAP: f32 = 11.0;
const SIDE: f32 = 10.0;
/// The colored edge of the page, joined to the open tab.
const EDGE: f32 = 3.0;
/// How much lower the tabs behind stand.
const LOWER: f32 = 3.0;

/// The dividers. One child per tab: General, the groups, and the blank one that makes a new group.
#[derive(Default)]
struct Strip {
    layout: SkiaLayout,
    looks: Vec<Option<u32>>,
    open: usize,
    over: Option<usize>,
}

impl Container for Strip {}

/// Which tabs stand in which row, the open tab's row last: it is the one that touches the page.
fn rows(widths: &[f32], room: f32, overlap: f32, open: usize) -> Vec<std::ops::Range<usize>> {
    let (mut rows, mut from, mut used) = (Vec::new(), 0, 0.0);
    for (i, w) in widths.iter().enumerate() {
        if i > from && used + w - overlap > room {
            rows.push(from..i);
            (from, used) = (i, 0.0);
        }
        used += if i == from { *w } else { w - overlap };
    }
    rows.push(from..widths.len());
    if let Some(at) = rows.iter().position(|r| r.contains(&open)) {
        let front = rows.remove(at);
        rows.push(front);
    }
    rows
}

impl Control for Strip {
    fn inner(&self) -> Option<&dyn Control> {
        Some(&self.layout)
    }

    fn inner_mut(&mut self) -> Option<&mut dyn Control> {
        Some(&mut self.layout)
    }

    fn measure(&mut self, cx: &mut LayoutCx, width: f32, _height: f32) -> Size {
        let width = if width.is_finite() { width } else { 0.0 };
        let room = width - 2.0 * SIDE * cx.scale;
        let mut sizes = Vec::new();
        for i in 0..cx.child_count() {
            let child = cx.child(i);
            sizes.push(cx.measure_child(child, room, f32::INFINITY));
        }
        let widths: Vec<f32> = sizes.iter().map(|s| s.width).collect();
        let high = sizes.iter().map(|s| s.height).fold(0.0, f32::max);
        let count = rows(&widths, room, OVERLAP * cx.scale, self.open).len() as f32;
        Size::new(width, (count * (high - LOWER * cx.scale) + (LOWER + EDGE) * cx.scale).ceil())
    }

    fn arrange(&mut self, cx: &mut LayoutCx) {
        let (rect, scale) = (cx.base().rect, cx.scale);
        let sizes: Vec<Size> = (0..cx.child_count()).map(|i| cx.child_base(cx.child(i)).measured).collect();
        let widths: Vec<f32> = sizes.iter().map(|s| s.width).collect();
        let high = sizes.iter().map(|s| s.height).fold(0.0, f32::max);
        let mut top = rect.top;
        for row in rows(&widths, rect.width() - 2.0 * SIDE * scale, OVERLAP * scale, self.open) {
            let mut left = rect.left + SIDE * scale;
            for i in row {
                let child = cx.child(i);
                cx.arrange_child(child, Rect::from_xywh(left.round(), top.round(), widths[i], high));
                left += widths[i] - OVERLAP * scale;
            }
            top += high - LOWER * scale;
        }
    }

    fn paint(&self, cx: &mut PaintCx) {
        let (rect, s) = (cx.rect, cx.scale);
        // Back rows first; in a row each tab lies over the one right of it, and the open one over all.
        let mut order: Vec<usize> = (0..cx.child_count()).collect();
        order.sort_by_key(|&i| (i == self.open, cx.child_base(cx.child(i)).rect.top as i32, std::cmp::Reverse(i)));
        let mut fill = Paint::default();
        fill.set_anti_alias(true);
        let mut line = fill.clone();
        line.set_style(PaintStyle::Stroke).set_stroke_width(s);
        let edge = Rect::new(rect.left, rect.bottom - EDGE * s, rect.right, rect.bottom);
        for i in order {
            let (child, is_open) = (cx.child(i), i == self.open);
            let tab = cx.child_base(child).rect;
            let color = colors(self.looks.get(i).copied().flatten(), is_open, self.over == Some(i)).0;
            let top = tab.top + if is_open { 0.0 } else { LOWER * s } + 0.5 * s;
            // A back row's tabs go on behind the row in front of them.
            let bottom = if tab.bottom < edge.top - 1.0 { tab.bottom + 2.0 * LOWER * s } else { edge.top };
            let (slope, round) = (SLOPE * s, 3.5 * s);
            let mut path = PathBuilder::new();
            path.move_to((tab.left, bottom));
            path.line_to((tab.left + slope - round * 0.5, top + round));
            path.quad_to((tab.left + slope, top), (tab.left + slope + round, top));
            path.line_to((tab.right - slope - round, top));
            path.quad_to((tab.right - slope, top), (tab.right - slope + round * 0.5, top + round));
            path.line_to((tab.right, bottom));
            let path = path.detach();
            fill.set_color(hex(color));
            cx.canvas.draw_path(&path, &fill);
            // A dark rim parts it from its neighbor, a light one along the top lifts it.
            line.set_color(hex(mix(color, 0x000000, if theme::is_dark() { 0.45 } else { 0.25 })));
            cx.canvas.draw_path(&path, &line);
            line.set_color(hex(mix(color, 0xFFFFFF, if is_open { 0.35 } else { 0.18 })));
            cx.canvas.draw_line((tab.left + slope + round, top + s), (tab.right - slope - round, top + s), &line);
            if is_open {
                cx.canvas.draw_rect(Rect::new(tab.left + 0.5 * s, edge.top - s, tab.right - 0.5 * s, edge.bottom), &fill);
            }
            cx.paint_child(child);
        }
        fill.set_color(hex(colors(self.looks.get(self.open).copied().flatten(), true, false).0));
        cx.canvas.draw_rect(edge, &fill);
    }
}

fn kinds(app: &App) -> (Vec<Option<u32>>, usize) {
    let looks = std::iter::once(None).chain(app.groups.iter().map(|g| Some(g.color))).chain([None]).collect();
    (looks, app.groups.iter().position(|g| g.id == app.group).map_or(0, |at| at + 1))
}

/// The row of tabs under the filter.
pub fn tabs(app: &mut App) -> Build<impl Control + use<>> {
    app.tabs.built = Some(built(app));
    let tabs = all_tabs(app);
    Build::new(Strip::default())
        .fill_x()
        .accessibility_role(Aria::TAB_LIST)
        .accessibility_label(tr("Groups"))
        .observe(|me, app: &App| {
            let (looks, open) = kinds(app);
            if me.control_mut().looks != looks || me.control_mut().open != open {
                let strip = me.control_mut();
                (strip.looks, strip.open) = (looks, open);
                me.mark(Dirty::MEASURE);
            }
        })
        // Beside the tabs too, and on the blank one.
        .on_context_menu(|_me, app: &mut App, cx, at| {
            open_tab_menu(app, cx, 0, at.location);
            true
        })
        .assign(&mut app.tabs.strip)
        .children(tabs)
}

fn built(app: &App) -> Built {
    (app.groups.iter().map(|g| (g.id, g.name.clone())).collect(), app.tabs.renaming)
}

fn all_tabs(app: &mut App) -> Vec<Build<SkiaLayout>> {
    let groups: Vec<(u32, String)> = app.groups.iter().map(|g| (g.id, g.name.clone())).collect();
    let mut tabs = vec![tab(0, 0, tr("General"), app)];
    for (n, (id, name)) in groups.iter().enumerate() {
        tabs.push(tab(n + 1, *id, name, app));
    }
    tabs.push(blank(groups.len() + 1));
    tabs
}

/// New tabs when a group came, went or got another name. False while the window has no tabs yet.
pub fn follow(app: &mut App, cx: &mut Cx) -> bool {
    if app.tabs.built.as_ref() == Some(&built(app)) {
        return true;
    }
    if cx.find::<Strip>(app.tabs.strip).is_none() {
        return false;
    }
    cx.clear_children(app.tabs.strip);
    for tab in all_tabs(app) {
        cx.add_child(app.tabs.strip, tab);
    }
    app.tabs.built = Some(built(app));
    true
}

/// The tab lights up under the mouse.
fn over(app: &mut App, cx: &mut Cx, at: usize, on: bool) {
    if let Some(mut strip) = cx.get_mut(app.tabs.strip) {
        let now = on.then_some(at);
        if on || strip.control_mut().over == Some(at) {
            strip.control_mut().over = now;
            strip.mark(Dirty::DRAW);
        }
    }
}

const TAB_PADDING: (f32, f32, f32, f32) = (SLOPE + 7.0, 8.0, SLOPE + 7.0, 5.0);

fn tab(at: usize, id: u32, name: &str, app: &mut App) -> Build<SkiaLayout> {
    let name = name.to_string();
    let row = SkiaRow::new()
        .spacing(5)
        .padding(TAB_PADDING)
        .accessibility_role(Aria::TAB)
        .on_hovered(move |_me, app: &mut App, cx, on| over(app, cx, at, on));
    if app.tabs.renaming == Some(id) && id != 0 {
        app.tabs.draft = name.clone();
        return row.accessibility_label(name.clone()).children((SkiaEditor::new()
            .width_request(110)
            .padding((4, 0, 4, 0))
            .font_size(13)
            .max_length(40)
            .text(name)
            .corner_radius(3)
            .background_color(hex(pal().bg))
            .text_color(hex(pal().text))
            .cursor_color(hex(pal().accent))
            .stroke_width(0.0)
            .accessibility_label(tr("Name of the group"))
            .on_text_changed(|_me, app: &mut App, _cx, text| app.tabs.draft = text.to_string())
            .on_text_submitted(|_me, app: &mut App, cx, _text| later(app, cx))
            // A click elsewhere keeps the new name; Escape (`escape`) comes first and keeps the old one.
            .on_focus_changed(|_me, app: &mut App, cx, on| if !on { later(app, cx) })
            .assign(&mut app.tabs.field),));
    }
    let shown = name.clone();
    row.observe(move |me, app: &App| {
        let waits = waiting(app, id);
        me.set_accessibility_is_pressed(Some(app.group == id));
        me.set_accessibility_label(if waits { format!("{shown}, {}", tr("waiting")) } else { shown.clone() });
    })
    .consume_gestures(|_me, app: &mut App, _cx, gesture| {
        app.button = gesture.button;
        false
    })
    .on_tapped(move |_me, app: &mut App, cx| {
        if app.button != MouseButton::Left {
            return;
        }
        let twice = app.tabs.clicked.take().is_some_and(|(was, when)| was == id && when.elapsed() < std::time::Duration::from_millis(500));
        if twice && id != 0 {
            return rename(app, cx, id);
        }
        app.tabs.clicked = Some((id, std::time::Instant::now()));
        app.shared.lock().unwrap().open_group(id);
        sync(app, cx);
    })
    .on_context_menu(move |_me, app: &mut App, cx, at| {
        open_tab_menu(app, cx, id, at.location);
        true
    })
    .children((
        label(&name, 13).max_lines(1).maximum_width_request(150).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| {
            let color = app.groups.iter().find(|g| g.id == id).map(|g| g.color);
            me.set_text_color(hex(colors(color, app.group == id, false).1));
        }),
        // Somebody there waits for you, whichever tab is open.
        label("✋", 12).vertical_options(LayoutOptions::Center).observe(move |me, app: &App| me.set_is_visible(waiting(app, id))),
    ))
}

fn waiting(app: &App, id: u32) -> bool {
    app.sessions.iter().any(|s| s.status == "waiting" && of(app, &s.name) == id)
}

/// The blank divider at the end: a click writes the next group on it.
fn blank(at: usize) -> Build<SkiaLayout> {
    SkiaRow::new()
        .padding((SLOPE + 5.0, 9.0, SLOPE + 5.0, 6.0))
        .accessibility_role(Aria::BUTTON)
        .accessibility_label(tr("New group"))
        .tooltip(tr("New group"))
        .on_hovered(move |_me, app: &mut App, cx, on| over(app, cx, at, on))
        .on_tapped(|_me, app: &mut App, cx| {
            if app.button == MouseButton::Left {
                add(app, cx);
            }
        })
        .consume_gestures(|_me, app: &mut App, _cx, gesture| {
            app.button = gesture.button;
            false
        })
        .children((SkiaSvg::from_string(icons::PLUS).width_request(14).height_request(14).tint_color(hex(pal().text_soft)).vertical_options(LayoutOptions::Center),))
}

/// A new group, its tab open.
fn add(app: &mut App, cx: &mut Cx) {
    {
        let mut st = app.shared.lock().unwrap();
        let id = st.add_group();
        st.open_group(id);
    }
    sync(app, cx);
}

/// The tab's name becomes a field.
fn rename(app: &mut App, cx: &mut Cx, id: u32) {
    // In front first: the field must not jump to another row under the user's hands.
    app.shared.lock().unwrap().open_group(id);
    app.tabs.renaming = Some(id);
    sync(app, cx);
    follow(app, cx);
    cx.after(app.root, 60.0, |app: &mut App, cx| {
        if let Some(mut field) = cx.get_mut(app.tabs.field) {
            field.select_all();
        }
        cx.focus(Some(app.tabs.field));
    });
}

/// Takes the typed name, once the field is done with the key or the click.
fn later(app: &mut App, cx: &mut Cx) {
    cx.after(app.root, 1.0, |app: &mut App, cx| {
        let Some(id) = app.tabs.renaming.take() else { return };
        let name = app.tabs.draft.trim().to_string();
        if !name.is_empty() {
            app.shared.lock().unwrap().change_group(id, |g| g.name = name);
        }
        sync(app, cx);
        follow(app, cx);
    });
}

/// Escape while a tab is renamed: the old name stays.
pub fn escape(app: &mut App, cx: &mut Cx) -> bool {
    app.tabs.renaming.take().is_some() && follow(app, cx)
}

/// A menu's panel: whose it is, a line, and what it offers.
fn panel(title: &str, width: f32, body: Build<SkiaLayout>) -> Build<SkiaShape> {
    frame(width).children(SkiaStack::new().children((
        label(title, 12).text_color(hex(pal().text_soft)).max_lines(1).padding((12, 4, 12, 4)),
        SkiaShape::new().fill_x().height_request(1).margin((4, 0, 4, 4)).background_color(hex(pal().border)),
        body,
    )))
}

fn frame(width: f32) -> Build<SkiaShape> {
    SkiaShape::new().corner_radius(8).background_color(hex(pal().panel)).stroke_color(hex(pal().border)).stroke_width(1.55).width_request(width).padding((4, 4, 4, 4))
}

fn open_tab_menu(app: &mut App, cx: &mut Cx, id: u32, at: Point) {
    app.menu = None;
    let panel = tab_menu(app, id);
    show_popup(app, cx, panel, at);
}

/// The tabs' menu: a new group, and for a group of the user's its name, color and end.
fn tab_menu(app: &App, id: u32) -> Build<SkiaShape> {
    let Some(group) = app.groups.iter().find(|g| g.id == id) else {
        let items = SkiaStack::new().accessibility_role(Aria::MENU).accessibility_label(tr("Groups")).children((menu_item("➕", tr("New group"), add),));
        return panel(tr("Groups"), 200.0, items);
    };
    let name = &group.name;
    let swatches: Vec<_> = TINTS
        .iter()
        .filter(|t| t.1.is_some())
        .map(|&(name, color)| {
            let is = move |app: &App| app.groups.iter().any(|g| g.id == id && Some(g.color) == color);
            swatch(name, color, is, move |app| app.shared.lock().unwrap().change_group(id, |g| g.color = color.unwrap_or(g.color)))
        })
        .collect();
    panel(name, PALETTE_WIDTH, SkiaStack::new().accessibility_role(Aria::MENU).accessibility_label(trf("Menu of {name}", &[("name", name.as_str())])).children((
        menu_item("➕", tr("New group"), add),
        menu_item("✏", tr("Rename"), move |app, cx| rename(app, cx, id)),
        SkiaRow::new().spacing(6).padding((12, 6, 12, 10)).accessibility_role(Aria::MENU).accessibility_label(tr("Color")).children(swatches),
        menu_item("🗑", tr("Delete group"), move |app, cx| {
            app.shared.lock().unwrap().remove_group(id);
            sync(app, cx);
        }),
    )))
}

/// How long the mouse rests on the line before its submenu opens, and may be over other lines on
/// its way into the submenu before it closes.
const SUBMENU_MS: f32 = 200.0;

/// The session menu's "Move to group": the groups open beside it, as in any menu, by the mouse
/// resting on it, a click, Enter or the right arrow.
pub fn move_item() -> Build<SkiaLayout> {
    // The submenu opens below this point, the line's top right corner less the panel's own edge.
    let mut mark = Handle::<SkiaShape>::default();
    let corner = SkiaShape::new()
        .width_request(1)
        .height_request(1)
        .horizontal_options(LayoutOptions::End)
        .vertical_options(LayoutOptions::Start)
        .margin((0, -6, 0, 0))
        .input_transparent(true)
        .accessibility_role(Aria::PRESENTATION)
        .assign(&mut mark);
    let line = menu_item("🗂", tr("Move to group"), |_app, _cx| {})
        .on_tapped(move |me, app: &mut App, cx| open_submenu(app, cx, me.id(), mark))
        .on_key_down(move |me, app: &mut App, cx, event| {
            let right = event.key == "ArrowRight";
            if right {
                open_submenu(app, cx, me.id(), mark);
            }
            right
        })
        .on_hovered(move |me, app: &mut App, cx, on| {
            app.tabs.over = on;
            me.set_background_color(line_color(app, on));
            let line = me.id();
            if on {
                cx.after(line, SUBMENU_MS, move |app: &mut App, cx| {
                    if app.tabs.over {
                        open_submenu(app, cx, line, mark);
                    }
                });
            }
        })
        .observe(|me, app: &App| {
            me.set_background_color(line_color(app, app.tabs.over));
            me.set_accessibility_is_expanded(Some(app.tabs.submenu.is_some()));
        });
    let arrow = label("›", 16).text_color(hex(pal().text_soft)).horizontal_options(LayoutOptions::End).vertical_options(LayoutOptions::Center).margin((0, 0, 12, 2)).input_transparent(true).accessibility_role(Aria::PRESENTATION);
    SkiaLayer::new().fill_x().children((line, arrow, corner))
}

/// The line stays lit while its submenu is open.
fn line_color(app: &App, over: bool) -> Color {
    if over || app.tabs.submenu.is_some() { hex(pal().border) } else { Color::TRANSPARENT }
}

fn open_submenu(app: &mut App, cx: &mut Cx, line: ControlId, mark: Handle<SkiaShape>) {
    let Some(name) = app.menu.as_ref().map(|m| m.name.clone()).filter(|_| app.tabs.submenu.is_none()) else { return };
    let mine = of(app, &name);
    let mut items = vec![group_item(0, tr("General"), colors(None, true, false).0, mine == 0)];
    items.extend(app.groups.iter().map(|g| group_item(g.id, &g.name, g.color, mine == g.id)));
    items.push(menu_item("➕", tr("New group"), |app, cx| {
        let id = app.shared.lock().unwrap().add_group();
        put(app, cx, id);
    }));
    let items: Vec<_> = items.into_iter().map(|i| i.on_key_down(|_me, app: &mut App, cx, event| event.key == "ArrowLeft" && close_submenu(app, cx))).collect();
    let body = SkiaStack::new().accessibility_role(Aria::MENU).accessibility_label(tr("Move to group")).children(items);
    let panel = frame(230.0).on_hovered(|_me, app: &mut App, _cx, on| app.tabs.over = on).children((body,));
    app.tabs.submenu = Some((cx.open_popup_window(panel, mark, menu_window()), line));
}

pub fn close_submenu(app: &mut App, cx: &mut Cx) -> bool {
    app.tabs.over = false;
    let Some((popup, line)) = app.tabs.submenu.take() else { return false };
    cx.close_popup_window(popup);
    // The menu stays: the keyboard goes back to its line.
    if app.popup.is_some_and(|p| cx.is_popup_window_open(p)) {
        cx.set_accessibility_focus(line);
    }
    true
}

/// The submenu closed by itself (Escape, a press elsewhere).
pub fn submenu_closed(app: &mut App, id: PopupId, cx: &mut Cx) {
    if app.tabs.submenu.is_some_and(|s| s.0 == id) {
        close_submenu(app, cx);
    }
}

/// The mouse is on another line of the menu: the submenu closes, unless the mouse was only on its
/// way into it.
pub fn leave_submenu(app: &mut App, cx: &mut Cx, line: ControlId) {
    if app.tabs.submenu.is_some() {
        cx.after(line, SUBMENU_MS, |app: &mut App, cx| {
            if !app.tabs.over {
                close_submenu(app, cx);
            }
        });
    }
}

/// The menu's session goes to a group.
fn put(app: &mut App, cx: &mut Cx, group: u32) {
    if let Some(m) = app.menu.take() {
        app.shared.lock().unwrap().move_to_group(&m.name, Some(group));
        sync(app, cx);
    }
}

fn group_item(id: u32, name: &str, color: u32, mine: bool) -> Build<SkiaShape> {
    SkiaShape::new()
        .corner_radius(6)
        .fill_x()
        .padding((12, 9, 12, 9))
        .accessibility_role(Aria::MENU_ITEM_RADIO)
        .accessibility_label(name.to_string())
        .accessibility_is_pressed(Some(mine))
        .on_hovered(hover_item)
        .on_tapped(move |_me, app: &mut App, cx| {
            put(app, cx, id);
            menu_done(app, cx);
        })
        .children((SkiaRow::new().fill_x().spacing(6).children((
            SkiaShape::new().corner_radius(3).width_request(14).height_request(14).margin((0, 0, 6, 0)).background_color(hex(color)).vertical_options(LayoutOptions::Center),
            label(name, 14).max_lines(1).fill_x().vertical_options(LayoutOptions::Center),
            label(if mine { "✓" } else { "" }, 14).vertical_options(LayoutOptions::Center),
        )),))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traffic;
    use drawnui::testing::Headless;

    #[test]
    fn the_open_tab_s_row_stands_in_front() {
        let w = [50.0; 6];
        assert_eq!(rows(&w, 400.0, 10.0, 3), vec![0..6]);
        assert_eq!(rows(&w, 130.0, 10.0, 5), vec![0..3, 3..6]);
        assert_eq!(rows(&w, 130.0, 10.0, 1), vec![3..6, 0..3]);
        assert_eq!(rows(&[300.0, 50.0], 100.0, 10.0, 0), vec![1..2, 0..1], "one wider than the window has a row of its own");
    }

    #[test]
    fn a_session_is_in_one_group_and_keeps_it_with_a_new_name() {
        state::DEMO.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut st = State::default();
        let (a, b) = (st.add_group(), st.add_group());
        assert_eq!((st.groups[0].name.as_str(), st.groups[1].name.as_str()), ("Group1", "Group2"));
        assert_ne!(st.groups[0].color, st.groups[1].color);
        st.move_to_group("Api", Some(a));
        st.move_to_group("api", Some(b));
        assert!(st.groups[0].sessions.is_empty() && st.groups[1].sessions.contains("api"));
        let named = |name: &str| Session { id: "1".into(), name: name.into(), ..Default::default() };
        st.sessions = vec![named("api")];
        st.follow_names(&[named("Orders")]);
        assert_eq!(st.groups[1].sessions.iter().collect::<Vec<_>>(), ["orders"]);
        st.open_group(b);
        st.remove_group(b);
        assert_eq!((st.group, st.groups.len()), (0, 1));
        assert_eq!(st.add_group(), 2);
        assert_eq!(st.groups[1].name, "Group2", "the free number");
    }

    /// Tabs by clicks: open one, make one, fill it from the menu, rename it, color it, delete it.
    /// GROUPS_PNG set to a folder keeps pictures, GROUPS_LIGHT draws them light.
    #[test]
    fn clicks_through_the_tabs() {
        let _alone = traffic::alone();
        state::DEMO.store(true, std::sync::atomic::Ordering::SeqCst);
        theme::set_dark(std::env::var("GROUPS_LIGHT").is_err());
        let mut host = menu_keys::host_at(Vec::new(), 1.5);
        demo::fill(&host.ui.state.shared);
        host.ui.state.shared.lock().unwrap().group = 0;
        host.resize(600, 1000);
        host.ui.state.size = Size::new(400.0, 667.0);
        let rest = |host: &mut Headless<App>, name: &str| {
            for _ in 0..40 {
                sync(&mut host.ui.state, &mut host.ui.tree.cx());
                host.ui.state.now = state::now_ms();
                host.ui.state_changed();
                host.frame_after(30.0);
            }
            if let Ok(folder) = std::env::var("GROUPS_PNG") {
                host.save_png(&format!("{folder}/{name}.png"));
            }
        };
        let find = |host: &Headless<App>, role: &str, label: &str| {
            host.ui.accessibility_nodes().iter().filter(|n| n.role == role && n.label.starts_with(label)).map(|n| n.rect.center()).next_back().map(|p| (p.x * 1.5, p.y * 1.5))
        };
        let click = |host: &mut Headless<App>, (x, y): (f32, f32)| {
            for kind in [drawnui::PointerKind::Down, drawnui::PointerKind::Up] {
                host.ui.pointer(kind, x, y, host.time_ms());
                host.frame_after(60.0);
            }
        };
        let seen = |host: &Headless<App>| -> Vec<String> {
            host.ui.accessibility_nodes().iter().filter(|n| n.role == Aria::BUTTON && n.label.contains(", ")).map(|n| n.label.split(", ").next().unwrap().to_string()).collect()
        };
        rest(&mut host, "general");
        assert_eq!(seen(&host), ["search"]);
        // The filter finds a session in any group.
        host.ui.state.filter = "checkout".into();
        rest(&mut host, "filtered");
        assert_eq!(seen(&host), ["web"]);
        host.ui.state.filter.clear();
        let at = find(&host, Aria::TAB, "Shop").expect("the tab");
        click(&mut host, at);
        rest(&mut host, "shop");
        assert_eq!(seen(&host), ["api", "web", "mobile", "design", "billing"]);
        assert!(find(&host, Aria::TAB, "Release, waiting").is_some(), "who waits elsewhere is still told");
        let at = find(&host, Aria::BUTTON, "New group").expect("the blank tab");
        click(&mut host, at);
        rest(&mut host, "new");
        assert_eq!(host.ui.state.group, 4);
        assert!(seen(&host).is_empty());
        let at = find(&host, Aria::TAB, "General").unwrap();
        click(&mut host, at);
        rest(&mut host, "general-again");
        // The menu beside the tabs makes one too; it goes again by its own menu.
        host.right_click(590.0, at.1);
        rest(&mut host, "row-menu");
        let at = find(&host, Aria::MENU_ITEM, "New group").unwrap();
        click(&mut host, at);
        rest(&mut host, "row-new");
        assert_eq!((host.ui.state.group, host.ui.state.groups.len()), (5, 5));
        host.ui.state.shared.lock().unwrap().remove_group(5);
        rest(&mut host, "row-gone");
        let at = find(&host, Aria::BUTTON, "search, ").unwrap();
        host.resize(900, 1000);
        host.right_click(40.0, at.1);
        rest(&mut host, "menu");
        // The mouse rests on the line: the groups open beside it. Another line closes them.
        let line = find(&host, Aria::MENU_ITEM, "Move to group").unwrap();
        let other = find(&host, Aria::MENU_ITEM, "Chat").unwrap();
        host.hover(line.0, line.1);
        host.hover(other.0, other.1);
        rest(&mut host, "passed");
        assert!(host.ui.state.tabs.submenu.is_none(), "only passed over");
        host.hover(line.0, line.1);
        rest(&mut host, "move");
        let at = find(&host, Aria::MENU_ITEM_RADIO, "General").expect("the submenu");
        assert!(at.0 > line.0 + 150.0 && (at.1 - line.1).abs() < 3.0, "beside its line: {line:?} {at:?}");
        host.hover(other.0, other.1);
        rest(&mut host, "left");
        assert!(host.ui.state.tabs.submenu.is_none() && host.ui.state.popup.is_some());
        host.hover(line.0, line.1);
        rest(&mut host, "move");
        host.hover(other.0, other.1);
        host.hover(at.0, at.1);
        rest(&mut host, "move-over");
        assert!(host.ui.state.tabs.submenu.is_some(), "on its way into the submenu");
        let at = find(&host, Aria::MENU_ITEM_RADIO, "Group1").unwrap();
        click(&mut host, at);
        rest(&mut host, "moved");
        assert!(host.ui.state.groups[3].sessions.contains("search"));
        assert!(seen(&host).is_empty(), "moved out of General");
        assert!(host.ui.state.popup.is_none() && host.ui.state.tabs.submenu.is_none());
        host.resize(600, 1000);
        // Renamed by the menu, Enter takes it; Escape does not.
        for (typed, key, name) in [("Search", "Enter", "Search"), ("Other", "Escape", "Search")] {
            let at = host.ui.accessibility_nodes().iter().filter(|n| n.role == Aria::TAB).map(|n| n.rect.center()).next_back().unwrap();
            host.right_click(at.x * 1.5, at.y * 1.5);
            rest(&mut host, "tab-menu");
            let at = find(&host, Aria::MENU_ITEM, "Rename").unwrap();
            click(&mut host, at);
            rest(&mut host, "renaming");
            for c in typed.chars() {
                host.type_text(&c.to_string());
                host.frame_after(16.0);
            }
            host.press_key(key);
            rest(&mut host, "renamed");
            assert_eq!(host.ui.state.groups[3].name, name);
            assert!(find(&host, Aria::TAB, name).is_some());
        }
        let at = host.ui.accessibility_nodes().iter().filter(|n| n.role == Aria::TAB).map(|n| n.rect.center()).next_back().unwrap();
        host.right_click(at.x * 1.5, at.y * 1.5);
        rest(&mut host, "tab-menu");
        let at = find(&host, Aria::MENU_ITEM_RADIO, "Pink").unwrap();
        click(&mut host, at);
        rest(&mut host, "pink");
        assert_eq!(host.ui.state.groups[3].color, 0xEC4899);
        // Many: a second row, and the open tab's row in front.
        for name in ["Website", "Customers", "Experiments", "Videos"] {
            let mut st = host.ui.state.shared.lock().unwrap();
            let id = st.add_group();
            st.change_group(id, |g| g.name = name.into());
        }
        rest(&mut host, "many");
        let at = find(&host, Aria::TAB, "Experiments").unwrap();
        click(&mut host, at);
        rest(&mut host, "many-open");
        assert_eq!(host.ui.state.group, 7);
        host.right_click(at.0, find(&host, Aria::TAB, "Experiments").unwrap().1);
        rest(&mut host, "tab-menu");
        let at = find(&host, Aria::MENU_ITEM, "Delete group").unwrap();
        click(&mut host, at);
        rest(&mut host, "deleted");
        assert_eq!((host.ui.state.group, host.ui.state.groups.len()), (0, 7));
        theme::set_dark(true);
    }
}
