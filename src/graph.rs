//! The Agent map's picture: agents on a ring (or around one in the middle), arrows between them and
//! messages running along the arrows, in one of several looks (`Skin`). What it shows is a `Scene`,
//! made by `map.rs`; the agents' cards are its children, in the scene's order.

use super::*;
use drawnui::skia::{BlendMode, BlurStyle, Font, Image, MaskFilter, Paint, PaintStyle, PathBuilder, RRect, Shader, TileMode, gradient, shaders, surfaces};
use drawnui::{Container, LayoutCx, PaintCx};
use std::cell::RefCell;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::rc::Rc;

pub const CARD_WIDTH: f32 = 150.0;
/// A planet or a flower: the space it takes above its name; the one in the middle.
pub const ORB: f32 = 46.0;
pub const ORB_MIDDLE: f32 = 74.0;
/// A message runs along its arrow, its words stay readable, then it is gone.
const FLIGHT_MS: f64 = 1600.0;
pub const WORDS_MS: f64 = 5200.0;
const RING_MS: f64 = 800.0;
/// Where on its arrow the number of messages stands.
const NUMBER_AT: f32 = 0.42;
/// An arrow used this recently is drawn at full strength.
const FRESH_MS: u64 = 2 * 60_000;

/// How the map looks. All but `Classic` are dark in every theme, and always move a little.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Skin {
    #[default]
    Classic,
    Space,
    /// Water lilies on a pond.
    Pond,
    /// Flowers of a meadow under a blue sky.
    Nature,
    Circuit,
}

impl Skin {
    pub const ALL: [Skin; 5] = [Skin::Classic, Skin::Space, Skin::Pond, Skin::Nature, Skin::Circuit];

    /// Its name in settings.json.
    pub fn name(self) -> &'static str {
        match self {
            Skin::Classic => "classic",
            Skin::Space => "space",
            Skin::Pond => "pond",
            Skin::Nature => "nature",
            Skin::Circuit => "circuit",
        }
    }

    pub fn of(name: &str) -> Skin {
        Self::ALL.into_iter().find(|s| s.name() == name).unwrap_or_default()
    }

    /// Agents are bodies with their name under them, not cards.
    pub fn floats(self) -> bool {
        matches!(self, Skin::Space | Skin::Pond | Skin::Nature)
    }

    /// The colors of its cards and labels.
    pub fn ink(self) -> Ink {
        let ink = |ground, card, text, soft| Ink { ground, card, text, soft, waiting: theme::DARK.waiting, dark: true };
        match self {
            Skin::Classic => Ink { ground: pal().bg, card: pal().row, text: pal().text, soft: pal().text_soft, waiting: pal().waiting, dark: theme::is_dark() },
            Skin::Space => ink(0x05070F, 0x05070F, 0xEAF6FF, 0x9FB6CC),
            Skin::Circuit => ink(0x07140F, 0x14171A, 0xF3EBD2, 0xA9A58F),
            Skin::Pond => ink(0x06201F, 0x0A2B29, 0xF8FFF4, 0xC4DCCB),
            Skin::Nature => ink(0x2E6B1E, 0x173A14, 0xFFFFFF, 0xDDEBD0),
        }
    }
}

pub struct Ink {
    pub ground: u32,
    pub card: u32,
    pub text: u32,
    pub soft: u32,
    pub waiting: u32,
    dark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Claude,
    Codex,
    Other,
    /// The user, who wrote from this window.
    You,
}

impl Kind {
    pub fn color(self, skin: Skin) -> u32 {
        match (self, skin, skin.ink().dark) {
            (Kind::You, ..) => skin.ink().text,
            (Kind::Claude, Skin::Space, _) => 0x8FD6FF,
            (Kind::Codex, Skin::Space, _) => 0xFFC861,
            (Kind::Other, Skin::Space, _) => 0xD58CFF,
            (Kind::Claude, Skin::Circuit, _) => 0x5CFF7E,
            (Kind::Codex, Skin::Circuit, _) => 0xFFB347,
            (Kind::Other, Skin::Circuit, _) => 0x6FD2FF,
            (Kind::Claude, Skin::Pond, _) => 0xFFA9CB,
            (Kind::Codex, Skin::Pond, _) => 0x8DF2E2,
            (Kind::Other, Skin::Pond, _) => 0xB396FF,
            (Kind::Claude, Skin::Nature, _) => 0xFFE03D,
            (Kind::Codex, Skin::Nature, _) => 0x3BD8F5,
            (Kind::Other, Skin::Nature, _) => 0xD79BFF,
            (Kind::Claude, _, true) => 0xE58A68,
            (Kind::Claude, ..) => 0xC2572F,
            (Kind::Codex, _, true) => 0x2DD4BF,
            (Kind::Codex, ..) => 0x0F8F83,
            (Kind::Other, _, true) => 0xB59CFB,
            (Kind::Other, ..) => 0x7C3AED,
        }
    }

    /// The same on the app's own page, beside the map: darker where that is light.
    pub fn on_page(self, skin: Skin) -> u32 {
        match (self, skin) {
            (Kind::You, _) => pal().text,
            (_, Skin::Classic) => self.color(skin),
            _ if theme::is_dark() => self.color(skin),
            _ => crate::mix(self.color(skin), 0x000000, 0.5),
        }
    }

    /// The light its planet gives.
    fn glow(self) -> u32 {
        match self {
            Kind::Claude => 0xE58A68,
            Kind::Codex => 0x2DD4BF,
            Kind::Other | Kind::You => 0xB59CFB,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Kind::You => icons::USER,
            Kind::Claude => icons::ASTERISK,
            Kind::Codex => icons::CODEX,
            Kind::Other => icons::BOT,
        }
    }
}

/// An agent on the map.
#[derive(Clone, Debug)]
pub struct Agent {
    /// Its name in lower case: sessions of one name, one after another, are one agent.
    pub key: String,
    pub name: String,
    pub kind: Kind,
    /// The color of what its session does now; none when it is closed.
    pub state: Option<Color>,
    pub works: bool,
    pub sent: usize,
    pub received: usize,
    pub unread: usize,
}

/// The messages from one agent to another.
#[derive(Clone, Debug)]
pub struct Arrow {
    pub from: usize,
    pub to: usize,
    pub count: usize,
    pub last_ms: u64,
}

/// A message on its way.
pub struct Flight {
    pub from: String,
    pub to: String,
    pub words: String,
    /// The frame time it started at; 0: at the next frame.
    pub start: f64,
}

/// What the map draws.
#[derive(Default)]
pub struct Scene {
    pub skin: Skin,
    pub agents: Vec<Agent>,
    pub arrows: Vec<Arrow>,
    pub flights: Vec<Flight>,
    /// The frame time.
    pub time: f64,
    pub now: u64,
    /// The first agent stands in the middle.
    pub hub: bool,
    /// Only this agent's arrows are lit, or only this one arrow.
    pub lit: Option<usize>,
    /// It is the one in the middle, with nothing under the mouse: its arrows rest.
    pub rests: bool,
    pub lit_pair: Option<(usize, usize)>,
    /// Where each agent stands, and where it stood before the last change, as parts of the room.
    placed: HashMap<String, Point>,
    /// What the last layout made: the cards, what arrows go to, and each arrow's way.
    cards: Vec<Rect>,
    spots: Vec<Spot>,
    routes: Vec<Option<Route>>,
    left: HashMap<String, Point>,
    /// How far the agents have come from there to their new places, 0 to 1.
    pub glide: f32,
}

impl Scene {
    /// Whether a message went over it just now: only such an arrow moves, picked out or not.
    pub fn fresh(&self, a: &Arrow) -> bool {
        self.now.saturating_sub(a.last_ms) < FRESH_MS
    }

    /// Whether frames are needed while nobody writes: the look lives, or arrows in use march.
    pub fn moves(&self) -> bool {
        self.skin.floats() || self.arrows.iter().any(|a| self.fresh(a)) || self.agents.iter().any(|a| a.works)
    }

    /// The agents go from where they stand now to their new places; new ones come out of the middle.
    pub fn regroup(&mut self) {
        self.left = std::mem::take(&mut self.placed);
        self.glide = 0.0;
    }
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn grown(r: Rect, by: f32) -> Rect {
    Rect::new(r.left - by, r.top - by, r.right + by, r.bottom + by)
}

fn inside(r: &Rect, p: Point) -> bool {
    p.x > r.left && p.x < r.right && p.y > r.top && p.y < r.bottom
}

fn toward(a: Point, b: Point, t: f32) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn round(r: Rect, radius: f32) -> RRect {
    RRect::new_rect_xy(r, radius, radius)
}

// ---------------------------------------------------------------- the ways between agents

/// What an arrow goes to and leaves: an agent's card, or in space its star or planet and the name
/// under it.
#[derive(Clone, Copy)]
struct Spot {
    body: Rect,
    name: Rect,
}

impl Spot {
    fn holds(&self, p: Point, gap: f32) -> bool {
        inside(&grown(self.body, gap), p) || inside(&self.name, p)
    }
}

impl From<Rect> for Spot {
    fn from(card: Rect) -> Spot {
        Spot { body: card, name: card }
    }
}

/// The way from one card's edge to another's, as a line of points.
struct Route {
    points: Vec<Point>,
    /// The way's length up to each point.
    run: Vec<f32>,
}

impl Route {
    /// The part of `points` between two agents; none when they leave no room.
    fn between(points: &[Point], from: &Spot, to: &Spot, scale: f32) -> Option<Route> {
        let start = points.iter().position(|&p| !from.holds(p, 3.0 * scale))?;
        let end = start + points[start..].iter().position(|&p| to.holds(p, 5.0 * scale))?;
        if end <= start + 1 {
            return None;
        }
        let points = points[start..=end].to_vec();
        let mut run = vec![0.0; points.len()];
        for i in 1..points.len() {
            run[i] = run[i - 1] + (points[i].x - points[i - 1].x).hypot(points[i].y - points[i - 1].y);
        }
        Some(Route { points, run })
    }

    fn length(&self) -> f32 {
        self.run[self.run.len() - 1]
    }

    /// The point at a length from the start, and the way's direction there.
    fn at(&self, run: f32) -> (Point, Point) {
        let i = self.run.partition_point(|&r| r < run).clamp(1, self.points.len() - 1);
        let (a, b) = (self.points[i - 1], self.points[i]);
        let step = (self.run[i] - self.run[i - 1]).max(0.001);
        (toward(a, b, ((run - self.run[i - 1]) / step).clamp(0.0, 1.0)), Point::new((b.x - a.x) / step, (b.y - a.y) / step))
    }

    /// The points of a part of it.
    fn part(&self, from: f32, to: f32) -> Vec<Point> {
        let inner = self.points.iter().zip(&self.run).filter(|(_, r)| **r > from && **r < to).map(|(p, _)| *p);
        std::iter::once(self.at(from).0).chain(inner).chain([self.at(to).0]).collect()
    }
}

/// Lines drawn as triangles, so edges and glows are soft. Skia makes a mask as large as the whole
/// curve for a stroked path, new ones on every frame in which the agents move, and OpenGL drivers
/// keep their memory.
#[derive(Default)]
struct Strips {
    at: Vec<Point>,
    colors: Vec<Color>,
    order: Vec<u16>,
}

impl Strips {
    /// `profile` gives the line's strength at each distance from its middle.
    fn add(&mut self, points: &[Point], profile: &[(f32, f32)], color: Color) {
        let (count, across, first) = (points.len(), profile.len(), self.at.len());
        // An index has 16 bits.
        if count < 2 || first + count * across > u16::MAX as usize {
            return;
        }
        let way = |a: Point, b: Point| {
            let long = (b.x - a.x).hypot(b.y - a.y).max(0.001);
            Point::new((b.x - a.x) / long, (b.y - a.y) / long)
        };
        for (i, p) in points.iter().enumerate() {
            let k = i.max(1);
            let (before, after) = (way(points[k - 1], points[k]), way(points[i.min(count - 2)], points[i.min(count - 2) + 1]));
            let (nx, ny) = (-(before.y + after.y), before.x + after.x);
            // Wider at a corner, so both straight parts keep their width.
            let corner = 2.0 / (nx * nx + ny * ny).max(1.0);
            for (out, part) in profile {
                self.at.push(Point::new(p.x + nx * corner * out, p.y + ny * corner * out));
                self.colors.push(color.with_a((color.a() as f32 * part.clamp(0.0, 1.0) + 0.5) as u8));
            }
            if i > 0 {
                for k in 1..across {
                    let (a, b) = ((first + i * across + k) as u16, (first + (i - 1) * across + k) as u16);
                    self.order.extend([b - 1, b, a - 1, a - 1, b, a]);
                }
            }
        }
    }

    fn draw(&self, canvas: &drawnui::skia::Canvas, blend: BlendMode) {
        if self.order.is_empty() {
            return;
        }
        let vertices = drawnui::skia::Vertices::new_copy(drawnui::skia::vertices::VertexMode::Triangles, &self.at, &self.at, &self.colors, Some(&self.order));
        let mut paint = Paint::default();
        paint.set_color(Color::WHITE).set_blend_mode(blend);
        canvas.draw_vertices(&vertices, BlendMode::Modulate, &paint);
    }
}

fn ribbon(canvas: &drawnui::skia::Canvas, points: &[Point], profile: &[(f32, f32)], color: Color, blend: BlendMode) {
    let mut strips = Strips::default();
    strips.add(points, profile, color);
    strips.draw(canvas, blend);
}

/// A plain line's profile, its edge one pixel soft.
fn line(width: f32) -> [(f32, f32); 4] {
    let (half, part) = (width.max(1.0) / 2.0, width.min(1.0));
    [(-half - 0.5, 0.0), (0.5 - half, part), (half - 0.5, part), (half + 0.5, 0.0)]
}

/// A glow's profile: strongest in the middle.
fn glow(width: f32) -> [(f32, f32); 5] {
    let half = width / 2.0;
    [(-half, 0.0), (-half * 0.45, 0.35), (0.0, 1.0), (half * 0.45, 0.35), (half, 0.0)]
}

/// The curve from one card to another: bent toward the middle of the ring, or around an agent that
/// stands there, each direction on its own side.
fn curve(from: &Spot, to: &Spot, middle: Point, around: bool, scale: f32) -> Option<Route> {
    let (a, b) = (from.body.center(), to.body.center());
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = dx.hypot(dy);
    if length < 1.0 {
        return None;
    }
    let half = toward(a, b, 0.5);
    let (tx, ty) = (half.x - middle.x, half.y - middle.y);
    let far = tx.hypot(ty);
    let (px, py) = if around {
        // An agent stands in the middle: the arrow passes it at a distance. Its own middle is half
        // way between `half` and the control point.
        let (ux, uy) = if far > 1.0 { (tx / far, ty / far) } else { (-dy / length, dx / length) };
        let push = ((105.0 * scale - far) * 2.0).max(0.0);
        (ux * push, uy * push)
    } else {
        (-tx * 0.35, -ty * 0.35)
    };
    let mut found = None;
    // Cards close to each other leave no room between them: the arrow bows out until it shows.
    for side in [20.0, 45.0, 75.0, 110.0] {
        let side = side * scale;
        let c = Point::new(half.x + px - dy / length * side, half.y + py + dx / length * side);
        let points: Vec<Point> = (0..=96).map(|i| i as f32 / 96.0).map(|t| toward(toward(a, c, t), toward(c, b, t), t)).collect();
        let Some(route) = Route::between(&points, from, to, scale) else { continue };
        let long = route.length() > 40.0 * scale;
        found = Some(route);
        if long {
            break;
        }
    }
    found
}

/// A circuit board's trace from one chip to another: straight, a 45° part, straight. `lane` keeps
/// the traces of one chip apart.
fn trace(from: Rect, to: Rect, lane: f32, scale: f32) -> Option<Route> {
    let (mut a, mut b) = (from.center(), to.center());
    let flat = (b.x - a.x).abs() > (b.y - a.y).abs();
    let room = if flat { from.height().min(to.height()) } else { from.width().min(to.width()) } / 2.0 - 4.0 * scale;
    let lane = (lane * scale).clamp(-room, room);
    if flat {
        (a.y, b.y) = (a.y + lane, b.y + lane);
    } else {
        (a.x, b.x) = (a.x + lane, b.x + lane);
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let slope = dx.abs().min(dy.abs());
    // The slope starts where the two straight parts are equal, moved by the lane.
    let first = (((if flat { dx } else { dy }).abs() - slope) / 2.0 + lane).max(0.0);
    let (c, d) = if flat {
        let c = Point::new(a.x + first * dx.signum(), a.y);
        (c, Point::new(c.x + slope * dx.signum(), b.y))
    } else {
        let c = Point::new(a.x, a.y + first * dy.signum());
        (c, Point::new(b.x, c.y + slope * dy.signum()))
    };
    let mut points = Vec::new();
    for (p, q) in [(a, c), (c, d), (d, b)] {
        let steps = ((q.x - p.x).hypot(q.y - p.y) / (3.0 * scale)).ceil().max(1.0) as usize;
        points.extend((0..steps).map(|i| toward(p, q, i as f32 / steps as f32)));
    }
    points.push(b);
    Route::between(&points, &from.into(), &to.into(), scale)
}

// ---------------------------------------------------------------- made once

/// A fixed number between 0 and 1 for a place on a grid.
fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8DA6_B343) ^ (y as u32).wrapping_mul(0xD816_3841) ^ (z as u32).wrapping_mul(0xCB1A_B31F);
    h = (h ^ (h >> 13)).wrapping_mul(0x5BD1_E995);
    h = (h ^ (h >> 15)).wrapping_mul(0x2545_F491);
    ((h ^ (h >> 16)) & 0xFF_FFFF) as f32 / 16_777_215.0
}

fn step(from: f32, to: f32, x: f32) -> f32 {
    ease(((x - from) / (to - from)).clamp(0.0, 1.0))
}

/// A green board: copper under the lacquer, quiet traces, holes and pads.
fn board(width: i32, height: i32, scale: f32) -> Option<Image> {
    let mut surface = surfaces::raster_n32_premul((width, height))?;
    let canvas = surface.canvas();
    canvas.clear(hex(0x07140F));
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    let (w, h) = (width as f32, height as f32);
    let center = Point::new(w / 2.0, h / 2.0);
    paint.set_shader(radial(center, w.max(h) * 0.65, &[hex(0x0E3527), hex(0x06130E)]));
    canvas.draw_paint(&paint);
    paint.set_shader(None);
    let grid = 14.0 * scale;
    let (columns, rows) = ((w / grid) as i32 + 1, (h / grid) as i32 + 1);
    let mut line = Paint::default();
    line.set_anti_alias(true).set_style(PaintStyle::Stroke).set_stroke_cap(PaintCap::Round).set_stroke_join(drawnui::skia::PaintJoin::Round);
    // Buses: some traces side by side, straight with 45° bends.
    for bus in 0..(columns * rows / 34) {
        let pick = |n: i32| hash(bus, n, 77);
        let (mut x, mut y) = ((pick(0) * columns as f32).floor(), (pick(1) * rows as f32).floor());
        let mut way = (pick(2) * 8.0) as i32;
        let lines = 1 + (pick(3) * 4.0) as i32;
        let mut spots = vec![(x, y)];
        for leg in 0..4 {
            let far = 2.0 + (pick(10 + leg) * 9.0).floor();
            let (sx, sy) = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)][way.rem_euclid(8) as usize];
            (x, y) = (x + sx as f32 * far, y + sy as f32 * far);
            spots.push((x, y));
            way += if pick(20 + leg) > 0.5 { 1 } else { -1 };
        }
        for n in 0..lines {
            let off = n as f32 * 4.5 * scale;
            let mut path = path();
            for (i, (x, y)) in spots.iter().enumerate() {
                let p = Point::new(x * grid + off, y * grid + off * 0.4);
                if i == 0 { path.move_to(p) } else { path.line_to(p) };
            }
            line.set_color(hex(0x1B5A41)).set_alpha_f(0.55).set_stroke_width(1.6 * scale);
            canvas.draw_path(&path.detach(), &line);
            for (x, y) in [spots[0], spots[spots.len() - 1]] {
                let p = Point::new(x * grid + off, y * grid + off * 0.4);
                paint.set_color(hex(0x8C7434)).set_alpha_f(0.55);
                canvas.draw_circle(p, 2.6 * scale, &paint);
                paint.set_color(hex(0x040B08)).set_alpha_f(1.0);
                canvas.draw_circle(p, 1.2 * scale, &paint);
            }
        }
    }
    // Small parts: two pads and a body.
    for part in 0..(columns * rows / 60) {
        let pick = |n: i32| hash(part, n, 91);
        let (x, y) = ((pick(0) * columns as f32).floor() * grid, (pick(1) * rows as f32).floor() * grid);
        let (long, wide) = (11.0 * scale, 5.0 * scale);
        let body = if pick(2) > 0.5 { Rect::from_xywh(x, y, long, wide) } else { Rect::from_xywh(x, y, wide, long) };
        paint.set_color(hex(0x9FA6A0)).set_alpha_f(0.5);
        canvas.draw_rect(body, &paint);
        let inner = if pick(2) > 0.5 { Rect::new(body.left + 2.5 * scale, body.top, body.right - 2.5 * scale, body.bottom) } else { Rect::new(body.left, body.top + 2.5 * scale, body.right, body.bottom - 2.5 * scale) };
        paint.set_color(hex(if pick(3) > 0.6 { 0x6B4A2B } else { 0x101312 })).set_alpha_f(0.95);
        canvas.draw_rect(inner, &paint);
    }
    Some(surface.image_snapshot())
}

fn colors(all: &[Color]) -> Vec<drawnui::skia::Color4f> {
    all.iter().map(|&c| c.into()).collect()
}

/// A path of this frame only: Skia keeps no picture of its shape for the next ones, which on OpenGL
/// would fill the driver's memory.
fn path() -> PathBuilder {
    let mut path = PathBuilder::new();
    path.set_is_volatile(true);
    path
}

fn radial(middle: Point, radius: f32, all: &[Color]) -> Option<Shader> {
    let colors = colors(all);
    shaders::radial_gradient((middle, radius), &gradient::Gradient::new(gradient::Colors::new_evenly_spaced(&colors, TileMode::Clamp, None), gradient::Interpolation::default()), None)
}

/// An effect with its values and pictures, to paint with.
fn shade<const N: usize>(effect: &drawnui::skia::RuntimeEffect, uniforms: &[(&str, &[f32])], children: [Shader; N]) -> Option<Shader> {
    let mut data = vec![0_u8; effect.uniform_size()];
    for (name, values) in uniforms {
        let at = effect.find_uniform(name)?.offset();
        for (n, value) in values.iter().enumerate() {
            data[at + n * 4..at + n * 4 + 4].copy_from_slice(&value.to_ne_bytes());
        }
    }
    effect.make_shader(drawnui::skia::Data::new_copy(&data), &children.map(Into::into), None)
}

/// The pictures made so far.
#[derive(Default)]
struct Art {
    /// The board of Circuit.
    sky: Option<Image>,
    soft: Option<Option<Image>>,
    /// By where their bytes are in the program.
    photos: HashMap<*const u8, Option<Image>>,
    /// The same ones, made smaller, by their width.
    small: HashMap<(*const u8, i32), Option<Image>>,
    effects: HashMap<*const u8, Option<drawnui::skia::RuntimeEffect>>,
}

impl Art {
    fn photo(&mut self, bytes: &'static [u8]) -> Option<&Image> {
        self.photos.entry(bytes.as_ptr()).or_insert_with(|| Image::from_encoded(drawnui::skia::Data::new_copy(bytes))?.make_raster_image(None, None)?.with_default_mipmaps()).as_ref()
    }

    /// A photo halved until it is at most `width` wide.
    fn small(&mut self, bytes: &'static [u8], width: i32) -> Option<&Image> {
        if !self.small.contains_key(&(bytes.as_ptr(), width)) {
            let mut image = self.photo(bytes).cloned();
            while let Some(large) = image.take_if(|i| i.width() > width) {
                let half = (large.width() / 2, large.height() / 2);
                image = surfaces::raster_n32_premul(half).map(|mut surface| {
                    let linear = drawnui::skia::SamplingOptions::new(drawnui::skia::FilterMode::Linear, drawnui::skia::MipmapMode::None);
                    surface.canvas().draw_image_rect_with_sampling_options(&large, None, Rect::from_iwh(half.0, half.1), linear, &Paint::default());
                    surface.image_snapshot()
                });
            }
            self.small.insert((bytes.as_ptr(), width), image);
        }
        self.small.get(&(bytes.as_ptr(), width))?.as_ref()
    }

    fn effect(&mut self, code: &'static str) -> Option<drawnui::skia::RuntimeEffect> {
        self.effects.entry(code.as_ptr()).or_insert_with(|| drawnui::skia::RuntimeEffect::make_for_shader(code, None).inspect_err(|e| eprintln!("effect: {e}")).ok()).clone()
    }
}

fn smooth() -> drawnui::skia::SamplingOptions {
    drawnui::skia::SamplingOptions::new(drawnui::skia::FilterMode::Linear, drawnui::skia::MipmapMode::Linear)
}

/// Where the meadow's grass begins, as a part of its picture's height.
const HORIZON: f32 = 0.457;

// ---------------------------------------------------------------- the control

/// The picture is three layers, each a `Graph`: only the ones that change are drawn anew.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// What lies behind: always moving, but for the classic look and the board.
    Back,
    /// The arrows and the agents' bodies: kept as one image until something in them changes.
    Web,
    /// The cards (its children) and all that moves over the arrows.
    Front,
}

pub struct Graph {
    layout: SkiaLayout,
    part: Part,
    scene: Rc<RefCell<Scene>>,
    art: RefCell<Art>,
}

impl Container for Graph {}

impl Graph {
    pub fn new(part: Part, scene: Rc<RefCell<Scene>>) -> Graph {
        Graph { layout: SkiaLayout::default(), part, scene, art: Default::default() }
    }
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
        if self.part != Part::Front {
            return;
        }
        let (rect, count, pad) = (cx.base().rect, cx.child_count(), 14.0 * cx.scale);
        let sizes: Vec<Size> = (0..count).map(|i| cx.child_base(cx.child(i)).measured).collect();
        let mut scene = self.scene.borrow_mut();
        let hub = scene.hub as usize;
        let widest = sizes.iter().skip(hub).map(|s| s.width).fold(0.0, f32::max);
        let highest = sizes.iter().skip(hub).map(|s| s.height).fold(0.0, f32::max);
        let (rx, ry) = (((rect.width() - widest) / 2.0 - pad).max(0.0), ((rect.height() - highest) / 2.0 - pad).max(0.0));
        let first = match (hub, count) {
            (1, _) => 0.0,
            (_, 2) => PI,
            _ => -FRAC_PI_2,
        };
        let glide = 1.0 - (1.0 - scene.glide.clamp(0.0, 1.0)).powi(3);
        let mut cards = Vec::with_capacity(count);
        for (i, size) in sizes.iter().enumerate() {
            let angle = first + (i as f32 - hub as f32) / (count - hub).max(1) as f32 * TAU;
            let out = if i < hub { 0.0 } else { 0.5 };
            let part = |r: f32, all: f32| if all > 0.0 { 2.0 * r / all } else { 0.0 };
            let mut at = Point::new(0.5 + out * part(rx, rect.width()) * angle.cos(), 0.5 + out * part(ry, rect.height()) * angle.sin());
            if let Some(key) = scene.agents.get(i).map(|a| a.key.clone()) {
                let left = scene.left.get(&key).copied().unwrap_or(Point::new(0.5, 0.5));
                at = toward(left, at, glide);
                scene.placed.insert(key, at);
            }
            let (x, y) = (rect.left + at.x * rect.width() - size.width / 2.0, rect.top + at.y * rect.height() - size.height / 2.0);
            let card = Rect::from_xywh(x.round(), y.round(), size.width, size.height);
            let child = cx.child(i);
            cx.arrange_child(child, card);
            cards.push(card);
        }
        scene.lay(cards, rect, cx.scale);
    }

    fn paint(&self, cx: &mut PaintCx) {
        let scene = self.scene.borrow();
        let font = cx.fonts.font("Default", 11.0 * cx.scale);
        let (canvas, rect, scale) = (cx.canvas, cx.rect, cx.scale);
        let pen = || {
            let mut pen = Pen { canvas, rect, scale, scene: &scene, font: font.as_ref(), fill: Paint::default(), stroke: Paint::default() };
            pen.fill.set_anti_alias(true);
            pen.stroke.set_anti_alias(true).set_style(PaintStyle::Stroke).set_stroke_cap(PaintCap::Round).set_stroke_join(drawnui::skia::PaintJoin::Round);
            pen
        };
        // The cards follow the scene at the next layout.
        let ready = scene.cards.len() == scene.agents.len() && scene.routes.len() == scene.arrows.len();
        cx.canvas.save();
        cx.canvas.clip_rect(cx.rect, None, true);
        match self.part {
            Part::Back => pen().sky(&mut self.art.borrow_mut(), ready),
            Part::Web if ready => {
                if scene.skin == Skin::Pond {
                    pen().pads(&mut self.art.borrow_mut());
                }
                pen().arrows();
                pen().bodies(&mut self.art.borrow_mut());
            }
            Part::Web => {}
            Part::Front => {
                if ready {
                    if scene.skin == Skin::Space {
                        pen().globes(&mut self.art.borrow_mut());
                    }
                    pen().march();
                    pen().life(&mut self.art.borrow_mut());
                }
                // Around a planet or a flower, under its paperclip; on a card, over its frame.
                let floats = scene.skin.floats();
                if ready && floats {
                    pen().work();
                }
                cx.paint_children();
                if ready {
                    if !floats {
                        pen().work();
                    }
                    pen().flights(&mut self.art.borrow_mut());
                }
            }
        }
        cx.canvas.restore();
    }
}

impl Scene {
    /// Keeps where the cards are, and finds the arrows' ways between them.
    fn lay(&mut self, cards: Vec<Rect>, room: Rect, scale: f32) {
        let skin = self.skin;
        let spot = |(i, c): (usize, &Rect)| {
            if !skin.floats() {
                return (*c).into();
            }
            // What arrows go to is the planet or the flower; they keep clear of its name.
            let size = if i == 0 && self.hub { ORB_MIDDLE } else { ORB } * scale;
            let half = 46.0 * scale;
            Spot { body: Rect::from_xywh(c.center_x() - size / 2.0, c.top, size, size), name: Rect::new(c.center_x() - half, c.top + size, c.center_x() + half, c.bottom) }
        };
        self.spots = cards.iter().enumerate().map(spot).collect();
        let way = |(i, a): (usize, &Arrow)| {
            let (from, to) = (self.spots.get(a.from)?, self.spots.get(a.to)?);
            if skin == Skin::Circuit {
                let side = if a.from < a.to { 1.0 } else { -1.0 };
                trace(from.body, to.body, side * (6.0 + (i as f32 * 0.618).fract() * 7.0), scale)
            } else {
                curve(from, to, room.center(), self.hub && a.from != 0 && a.to != 0, scale)
            }
        };
        self.routes = self.arrows.iter().enumerate().map(way).collect();
        self.cards = cards;
    }
}

/// Colors around a point, turned by degrees.
fn around(middle: Point, turn: f32, colors: &[Color]) -> Option<Shader> {
    let colors: Vec<drawnui::skia::Color4f> = colors.iter().map(|&c| c.into()).collect();
    let gradient = gradient::Gradient::new(gradient::Colors::new_evenly_spaced(&colors, TileMode::Repeat, None), gradient::Interpolation::default());
    shaders::sweep_gradient(middle, (0.0, 360.0), &gradient, &drawnui::skia::Matrix::rotate_deg_pivot(turn, middle))
}

fn mix_color(a: Color, b: Color, part: f32) -> Color {
    let at = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * part) as u8;
    Color::from_rgb(at(a.r(), b.r()), at(a.g(), b.g()), at(a.b(), b.b()))
}

/// The status ring's radius around a planet or a flower as wide as `body`.
fn ring(skin: Skin, body: f32) -> f32 {
    body / 2.0 * match skin {
        Skin::Space => 1.02,
        Skin::Pond => 1.06,
        _ => 1.0,
    }
}

/// An arrow's width in points: more messages, a wider one.
fn arrow_width(a: &Arrow, skin: Skin) -> f32 {
    (1.2 + (a.count as f32).ln() * 0.75).min(5.5) * if skin == Skin::Space { 0.6 } else { 1.0 }
}

/// One frame's drawing.
struct Pen<'a> {
    canvas: &'a drawnui::skia::Canvas,
    rect: Rect,
    scale: f32,
    scene: &'a Scene,
    font: Option<&'a Font>,
    fill: Paint,
    stroke: Paint,
}

impl Pen<'_> {
    fn seconds(&self) -> f32 {
        (self.scene.time / 1000.0 % 36_000.0) as f32
    }

    /// Whether an arrow is one of those picked out; none are when nothing is.
    fn lit(&self, a: &Arrow) -> Option<bool> {
        match (self.scene.lit_pair, self.scene.lit) {
            (Some(pair), _) => Some(pair == (a.from, a.to)),
            (None, Some(agent)) => Some(agent == a.from || agent == a.to),
            _ => None,
        }
    }

    /// How much of an arrow shows: they rest behind the agents until one is picked out.
    fn strength(&self, a: &Arrow) -> f32 {
        // The meadow is bright and full of blades: less than this is lost in it.
        let more = if self.scene.skin == Skin::Nature { 0.12 } else { 0.0 };
        match self.lit(a) {
            Some(true) if !self.scene.rests => 1.0,
            Some(false) => 0.10,
            _ if self.scene.fresh(a) => 0.60 + more,
            // Those of the one in the middle are few.
            Some(true) => 0.42 + more,
            None => 0.28 + more,
        }
    }

    /// What lies behind everything.
    fn sky(&mut self, art: &mut Art, ready: bool) {
        let (canvas, rect, skin, scale) = (self.canvas, self.rect, self.scene.skin, self.scale);
        match skin {
            Skin::Classic => return,
            Skin::Space => return self.space(art),
            Skin::Pond => return self.pond(art),
            Skin::Nature => return self.meadow(art, ready),
            _ => {}
        }
        let made = art.sky.as_ref().is_some_and(|image| image.width() as f32 >= rect.width() * 0.8 && image.height() as f32 >= rect.height() * 0.8);
        if !made {
            // A little larger, so a window that grows does not make it again at every step.
            art.sky = board((rect.width() * 1.15) as i32 + 1, (rect.height() * 1.15) as i32 + 1, scale);
        }
        if let Some(image) = &art.sky {
            let (w, h) = (image.width() as f32, image.height() as f32);
            let zoom = (rect.width() / w).max(rect.height() / h).max(1.0);
            let (sw, sh) = (rect.width() / zoom, rect.height() / zoom);
            let source = Rect::from_xywh((w - sw) / 2.0, (h - sh) / 2.0, sw, sh);
            let smooth = drawnui::skia::SamplingOptions::new(drawnui::skia::FilterMode::Linear, drawnui::skia::MipmapMode::None);
            canvas.draw_image_rect_with_sampling_options(image, Some((&source, drawnui::skia::canvas::SrcRectConstraint::Fast)), rect, smooth, &self.fill);
        }
    }

    /// Gas on the move in front of far stars, and what drifts by: rocks, a probe, an astronaut.
    fn space(&mut self, art: &mut Art) {
        let (rect, scale, time) = (self.rect, self.scale, self.seconds());
        let photo = include_bytes!("../assets/map/nebula.jpg");
        let gas = art.effect(include_str!("../assets/map/nebula.sksl")).and_then(|effect| {
            let children = [self.spread(art.photo(photo)?)?, self.spread(art.photo(include_bytes!("../assets/map/nebula-depth.png"))?)?];
            shade(&effect, &[("iTime", &[time]), ("iResolution", &[rect.width(), rect.height()]), ("iOffset", &[rect.left, rect.top]), ("iScale", &[scale])], children)
        });
        match gas {
            Some(gas) => {
                let mut paint = Paint::default();
                paint.set_shader(gas);
                self.canvas.draw_rect(rect, &paint);
            }
            None => self.cover(art.photo(photo)),
        }
        self.stars(300);
        self.falling_star();
        let rock = include_bytes!("../assets/map/asteroid.png").as_slice();
        // What, its size, how far down it goes by, its speed (points a second; from the right when
        // negative), where it starts, how much light it gets.
        for (i, (photo, size, down, speed, start, light)) in [
            (rock, 13.0, 0.17, 1.6, 0.35, 0.45), (rock, 18.0, 0.62, -2.2, 0.70, 0.5), (rock, 11.0, 0.43, 1.9, 0.92, 0.4), (rock, 27.0, 0.86, 3.4, 0.12, 0.65), (rock, 44.0, 0.08, -4.6, 0.55, 0.8),
            (include_bytes!("../assets/map/satellite.png"), 62.0, 0.26, 5.2, 0.16, 0.9),
            (include_bytes!("../assets/map/astronaut.png"), 60.0, 0.70, -4.0, 0.30, 0.95),
        ].into_iter().enumerate() {
            let (n, size) = (i as f32, size * scale);
            let way = rect.width() + size * 2.0;
            let at = Point::new(
                rect.left - size + (start * way + time * speed * scale).rem_euclid(way),
                rect.top + rect.height() * down + (time * 0.11 + n * 2.0).sin() * 16.0 * scale,
            );
            let mut paint = Paint::default();
            paint.set_color_filter(drawnui::skia::color_filters::lighting(hex(mix(0x000000, 0xF4F8FF, light)), Color::BLACK));
            // It rocks and does not turn over: the sun stays on its side.
            let at = self.around(at, size / scale * 0.5);
            self.put(art.photo(photo), at, size, (time * 0.13 + n * 1.3).sin() * 22.0, 1.0, &paint);
        }
    }

    /// The way past the agents and their names, not over them, with `room` points between.
    fn around(&self, mut p: Point, room: f32) -> Point {
        for spot in &self.scene.spots {
            let middle = Point::new(spot.body.center_x(), (spot.body.top + spot.name.bottom) / 2.0);
            let (dx, dy) = (p.x - middle.x, p.y - middle.y);
            let (far, clear) = (dx.hypot(dy).max(0.1), (spot.name.bottom - spot.body.top) * 0.5 + room * self.scale);
            if far < clear * 2.0 {
                let out = (clear + far / 2.0) / far;
                p = Point::new(middle.x + dx * out, middle.y + dy * out);
            }
        }
        p
    }

    /// Now and then a falling star.
    fn falling_star(&mut self) {
        let beat = self.seconds() / 11.0;
        let (round, age) = (beat.floor() as i32, beat.fract() * 11.0);
        if age > 1.1 {
            return;
        }
        let (rect, scale) = (self.rect, self.scale);
        let go = ease(age / 1.1);
        let way = Point::new(0.87, 0.36 + hash(round, 3, 17) * 0.25);
        let from = Point::new(rect.left + rect.width() * (0.05 + 0.55 * hash(round, 1, 17)), rect.top + rect.height() * 0.32 * hash(round, 2, 17));
        let far = go * 260.0 * scale;
        let tip = Point::new(from.x + way.x * far, from.y + way.y * far);
        let long = 90.0 * scale * (go * PI).sin();
        let end = Point::new(tip.x - way.x * long, tip.y - way.y * long);
        let colors = colors(&[Color::from_argb(0, 190, 225, 255), Color::from_argb(((go * PI).sin() * 230.0) as u8, 235, 246, 255)]);
        self.stroke.set_color(Color::WHITE).set_stroke_width(1.6 * scale);
        self.stroke.set_shader(shaders::linear_gradient((end, tip), &gradient::Gradient::new(gradient::Colors::new_evenly_spaced(&colors, TileMode::Clamp, None), gradient::Interpolation::default()), None));
        self.canvas.draw_line(end, tip, &self.stroke);
        self.stroke.set_shader(None);
    }

    /// The agents of Space: suns (Claude), ocean worlds (Codex), giants with a ring (others).
    fn globes(&mut self, art: &mut Art) {
        let Some(effect) = art.effect(include_str!("../assets/map/planet.sksl")) else { return };
        let (scene, time) = (self.scene, self.seconds());
        for (agent, spot) in scene.agents.iter().zip(&scene.spots) {
            let seed = agent.key.bytes().fold(7_i32, |h, b| h.wrapping_mul(31).wrapping_add(b as i32));
            let kind = match agent.kind {
                Kind::Claude => 0.0,
                Kind::Codex => 1.0,
                Kind::Other | Kind::You => 2.0,
            };
            // The ball leaves room for its air or its ring.
            let (middle, radius) = (spot.body.center(), spot.body.width() * 0.42);
            // The shader takes a map about as fine as the globe; mipmaps would show a seam.
            let width = if radius > 48.0 { 512 } else if radius > 24.0 { 256 } else { 128 };
            let Some(map) = art.small(if kind == 1.0 { include_bytes!("../assets/map/ocean.jpg").as_slice() } else { include_bytes!("../assets/map/giant.jpg") }, width) else { continue };
            let size = [map.width() as f32, map.height() as f32];
            let linear = drawnui::skia::SamplingOptions::new(drawnui::skia::FilterMode::Linear, drawnui::skia::MipmapMode::None);
            let Some(map) = map.to_shader((TileMode::Repeat, TileMode::Clamp), linear, None) else { continue };
            let turn = hash(seed, 1, 1) + time * (0.010 + 0.006 * hash(seed, 2, 1));
            let uniforms: [(&str, &[f32]); 8] = [
                ("iTime", &[time]), ("iCenter", &[middle.x, middle.y]), ("iRadius", &[radius]), ("iMapSize", &size),
                ("iTurn", &[turn.fract()]), ("iTilt", &[0.5 * hash(seed, 3, 1) - 0.1]), ("iKind", &[kind]), ("iSeed", &[1.0 + hash(seed, 4, 1) * 48.0]),
            ];
            let Some(globe) = shade(&effect, &uniforms, [map]) else { continue };
            let mut paint = Paint::default();
            paint.set_shader(globe);
            self.canvas.draw_rect(Rect::from_xywh(middle.x - radius * 2.0, middle.y - radius * 2.0, radius * 4.0, radius * 4.0), &paint);
        }
    }

    /// The pond's ground and its koi, seen through moving water.
    fn pond(&mut self, art: &mut Art) {
        let (rect, time) = (self.rect, self.seconds());
        // Rings where something touches the surface.
        let rings: Vec<[f32; 4]> = (0..6).map(|i| {
            let beat = time / 6.6 + i as f32 / 6.0;
            let (round, age) = (beat.floor() as i32, beat.fract());
            [rect.left + hash(round, i, 61) * rect.width(), rect.top + hash(round, i, 62) * rect.height(), age, 0.5 + 0.5 * hash(round, i, 63)]
        }).collect();
        let names = ["iRing0", "iRing1", "iRing2", "iRing3", "iRing4", "iRing5"];
        let uniforms: Vec<(&str, &[f32])> = names.into_iter().zip(&rings).map(|(name, ring)| (name, ring.as_slice())).collect();
        let water = art.effect(include_str!("../assets/map/pond.sksl"));
        self.through(water, &uniforms, |pen| {
            pen.cover(art.photo(include_bytes!("../assets/map/pond.jpg")));
            for i in 0..6 {
                pen.koi(i);
            }
        });
    }

    /// A meadow in the wind, and the stems the flowers stand on.
    fn meadow(&mut self, art: &mut Art, ready: bool) {
        let (canvas, rect, scale, time, scene) = (self.canvas, self.rect, self.scale, self.seconds(), self.scene);
        let wind = art.effect(include_str!("../assets/map/meadow.sksl"));
        // The photo covers the view: the horizon moves with what is cut off above it.
        let zoom = (rect.width() / 1440.0).max(rect.height() / 960.0);
        let horizon = 0.5 + (HORIZON - 0.5) / (rect.height() / zoom / 960.0);
        // The sky stands still behind its clouds; the wind is in the grass.
        self.cover(art.photo(include_bytes!("../assets/map/meadow.jpg")));
        self.clouds(art, rect.top + rect.height() * horizon, zoom);
        canvas.save();
        canvas.clip_rect(Rect::new(rect.left, rect.top + (rect.height() * horizon).round(), rect.right, rect.bottom), None, false);
        self.through(wind, &[("iHorizon", &[horizon])], |pen| pen.cover(art.photo(include_bytes!("../assets/map/meadow.jpg"))));
        canvas.restore();
        if !ready {
            return;
        }
        for (i, spot) in scene.spots.iter().enumerate() {
            let top = spot.body.center();
            let sway = (time * 0.9 + i as f32 * 1.3).sin() * 9.0 * scale;
            let foot = Point::new(top.x + (hash(i as i32, 5, 5) - 0.5) * 70.0 * scale, rect.bottom + 20.0 * scale);
            let points: Vec<Point> = (0..=28).map(|n| {
                let t = n as f32 / 28.0;
                let bend = (t * PI).sin();
                Point::new(top.x + (foot.x - top.x) * t * t + sway * bend, top.y + (foot.y - top.y) * t)
            }).collect();
            ribbon(canvas, &points, &line(4.6 * scale), hex(0x2F6A22), BlendMode::SrcOver);
            let lit: Vec<Point> = points.iter().map(|p| Point::new(p.x - 0.9 * scale, p.y)).collect();
            ribbon(canvas, &lit, &line(1.5 * scale), hex(0x9AD25A).with_a(190), BlendMode::SrcOver);
        }
    }

    /// Clouds on their way with the wind: high ones are near, large and fast, those over the hills
    /// small and slow. Each comes back from the left once it is out on the right.
    fn clouds(&self, art: &mut Art, horizon: f32, zoom: f32) {
        let photos = [
            include_bytes!("../assets/map/cloud-a.png").as_slice(),
            include_bytes!("../assets/map/cloud-b.png"),
            include_bytes!("../assets/map/cloud-c.png"),
            include_bytes!("../assets/map/cloud-d.png"),
            include_bytes!("../assets/map/cloud-e.png"),
        ];
        let (rect, scale, time) = (self.rect, self.scale, self.seconds());
        // Which one, where it starts, how high its middle stands over the hills (points of the
        // photo), its size, and whether it is seen from the other side.
        for (which, start, high, size, turned) in [
            (3, 0.72, 34.0, 0.5, false), (1, 0.30, 38.0, 0.45, true), (2, 0.05, 52.0, 0.55, false),
            (4, 0.55, 82.0, 0.8, true), (3, 0.86, 104.0, 1.0, false), (2, 0.18, 128.0, 1.0, true), (1, 0.42, 186.0, 1.25, false),
            (4, 0.94, 236.0, 1.35, false), (0, 0.10, 262.0, 0.92, false), (0, 0.66, 330.0, 1.2, true),
        ] {
            let Some(photo) = art.photo(photos[which]) else { continue };
            let (w, h) = (photo.width() as f32 * size * zoom, photo.height() as f32 * size * zoom);
            let way = rect.width() + w;
            let x = rect.left - w + (start * way + time * (2.0 + high * 0.055) * scale).rem_euclid(way);
            // Breathes a little, so no two passes are the same.
            let swell = 1.0 + 0.05 * (time * 0.09 + start * 20.0).sin();
            self.canvas.save();
            self.canvas.translate((x + w / 2.0, horizon - (high + 14.0) * zoom)).scale((if turned { -swell } else { swell }, 2.0 - swell));
            self.canvas.draw_image_rect_with_sampling_options(photo, None, Rect::from_xywh(-w / 2.0, -h / 2.0, w, h), smooth(), &Paint::default());
            self.canvas.restore();
        }
    }

    /// Draws `under`, then shows it through an effect; plainly when the effect cannot be made.
    fn through(&mut self, effect: Option<drawnui::skia::RuntimeEffect>, uniforms: &[(&str, &[f32])], under: impl FnOnce(&mut Self)) {
        let filter = effect.and_then(|effect| {
            let mut builder = drawnui::skia::runtime_effect::RuntimeShaderBuilder::new(effect);
            let rect = self.rect;
            let common: [(&str, &[f32]); 4] = [("iTime", &[self.seconds()]), ("iResolution", &[rect.width(), rect.height()]), ("iOffset", &[rect.left, rect.top]), ("iScale", &[self.scale])];
            for (name, values) in common.iter().chain(uniforms) {
                let _ = builder.set_uniform_float(name, values);
            }
            drawnui::skia::image_filters::runtime_shader_with_options(&builder, 40.0 * self.scale, "iImage1", None, false)
        });
        let mut paint = Paint::default();
        paint.set_image_filter(filter);
        self.canvas.save_layer(&drawnui::skia::canvas::SaveLayerRec::default().bounds(&self.rect).paint(&paint));
        under(self);
        self.canvas.restore();
    }

    /// A photo over the whole view, for an effect.
    fn spread(&self, photo: &Image) -> Option<Shader> {
        let (w, h, rect) = (photo.width() as f32, photo.height() as f32, self.rect);
        let zoom = (rect.width() / w).max(rect.height() / h);
        let mut matrix = drawnui::skia::Matrix::scale((zoom, zoom));
        matrix.post_translate((rect.center_x() - w * zoom / 2.0, rect.center_y() - h * zoom / 2.0));
        photo.to_shader((TileMode::Clamp, TileMode::Clamp), smooth(), &matrix)
    }

    /// The same, drawn.
    fn cover(&mut self, photo: Option<&Image>) {
        let Some(photo) = photo else { return };
        let (w, h, rect) = (photo.width() as f32, photo.height() as f32, self.rect);
        let zoom = (rect.width() / w).max(rect.height() / h);
        let (sw, sh) = (rect.width() / zoom, rect.height() / zoom);
        let source = Rect::from_xywh((w - sw) / 2.0, (h - sh) / 2.0, sw, sh);
        self.canvas.draw_image_rect_with_sampling_options(photo, Some((&source, drawnui::skia::canvas::SrcRectConstraint::Fast)), rect, smooth(), &Paint::default());
    }

    /// A cut-out photo around a point, turned by degrees.
    fn put(&self, photo: Option<&Image>, at: Point, size: f32, turn: f32, flat: f32, paint: &Paint) {
        let Some(photo) = photo else { return };
        self.canvas.save();
        self.canvas.translate(at).rotate(turn, None).scale((flat, 1.0));
        self.canvas.draw_image_rect_with_sampling_options(photo, None, Rect::from_xywh(-size / 2.0, -size / 2.0, size, size), smooth(), paint);
        self.canvas.restore();
    }

    /// The same with its shadow below it.
    fn put_down(&self, photo: Option<&Image>, at: Point, size: f32, turn: f32, height: f32) {
        let mut shadow = Paint::default();
        shadow.set_color_filter(drawnui::skia::color_filters::blend(Color::from_argb(105, 0, 10, 8), BlendMode::SrcIn));
        for (out, more) in [(0.7, 0.98), (1.0, 1.03), (1.3, 1.08)] {
            shadow.set_alpha_f(0.5);
            self.put(photo, Point::new(at.x + height * 0.6 * out, at.y + height * out), size * more, turn, 1.0, &shadow);
        }
        self.put(photo, at, size, turn, 1.0, &Paint::default());
    }

    /// Lily pads in groups at the edges: the middle is the agents'.
    fn pads(&self, art: &mut Art) {
        let (rect, scale) = (self.rect, self.scale);
        let (w, h) = (rect.width(), rect.height());
        let photo = art.photo(include_bytes!("../assets/map/pad.png"));
        for group in 0..11 {
            let pick = |n: i32| hash(group, n, 41);
            let along = (group as f32 + pick(0) * 0.7) / 11.0 * 2.0 * (w + h);
            let middle = if along < w {
                Point::new(along, h * 0.03)
            } else if along < w + h {
                Point::new(w * 0.98, along - w)
            } else if along < 2.0 * w + h {
                Point::new(2.0 * w + h - along, h * 0.97)
            } else {
                Point::new(w * 0.02, 2.0 * (w + h) - along)
            };
            for n in 0..2 + (pick(1) * 3.0) as i32 {
                let part = |k: i32| hash(group * 16 + n, k, 43);
                let at = Point::new(rect.left + middle.x + (part(1) - 0.5) * 100.0 * scale, rect.top + middle.y + (part(2) - 0.5) * 70.0 * scale);
                self.put_down(photo, at, (24.0 + part(0) * 46.0) * scale, part(3) * 360.0, 5.0 * scale);
            }
        }
    }

    /// One fish: it follows a slow closed way of its own, its body bending behind its head.
    fn koi(&mut self, i: i32) {
        const WIDE: [f32; 15] = [0.30, 0.66, 0.86, 0.96, 1.0, 0.98, 0.92, 0.83, 0.72, 0.60, 0.48, 0.37, 0.27, 0.19, 0.13];
        let (canvas, rect, scale) = (self.canvas, self.rect, self.scale);
        let pick = |n: i32| hash(i, n, 71);
        let time = self.seconds() * (0.055 + pick(0) * 0.035) * if i % 2 == 0 { 1.0 } else { -1.0 } + i as f32 * 1.7;
        let (a, b) = [(1.0, 2.0), (2.0, 1.0), (1.0, 1.0), (2.0, 3.0), (3.0, 2.0), (1.0, 3.0)][i as usize % 6];
        let place = |t: f32| Point::new(rect.center_x() + rect.width() * 0.52 * (a * t + pick(1) * TAU).sin(), rect.center_y() + rect.height() * 0.50 * (b * t).sin());
        let ahead = if i % 2 == 0 { 0.01 } else { -0.01 };
        let heading = |t: f32| { let (p, q) = (place(t), place(t + ahead)); (q.y - p.y).atan2(q.x - p.x) };
        let long = (58.0 + pick(2) * 30.0) * scale;
        let part = long / (WIDE.len() - 1) as f32;
        let swim = self.seconds() * (3.4 + pick(3));
        let mut spine = vec![(place(time), heading(time))];
        let mut turn = spine[0].1;
        for k in 1..WIDE.len() {
            let bend = (swim - k as f32 * 0.55).sin() * 0.030 * k as f32;
            // The way behind the head, a little of it at each joint, without jumps at ±180°.
            let want = heading(time - ahead * k as f32 * 0.9) + bend - turn;
            turn += want.sin().atan2(want.cos());
            let last = spine[k - 1].0;
            spine.push((Point::new(last.x - turn.cos() * part, last.y - turn.sin() * part), turn));
        }
        let side = |k: usize, out: f32| {
            let (p, angle) = spine[k];
            let w = WIDE[k] * long * 0.125 * out;
            Point::new(p.x - angle.sin() * w, p.y + angle.cos() * w)
        };
        let slab = |from: usize, to: usize, left: f32, right: f32| {
            let mut path = path();
            path.move_to(side(from, left));
            for k in from + 1..=to {
                path.line_to(side(k, left));
            }
            for k in (from..=to).rev() {
                path.line_to(side(k, right));
            }
            path.close().detach()
        };
        let (nose, angle) = spine[0];
        let (end, tail) = spine[WIDE.len() - 1];
        let off = |p: Point, angle: f32, long: f32| Point::new(p.x + angle.cos() * long, p.y + angle.sin() * long);
        let mut fins = path();
        let sway = (swim - 8.5).sin() * 0.35;
        fins.move_to(end).quad_to(off(end, tail + PI - 0.5 + sway, long * 0.16), off(end, tail + PI - 0.42 + sway, long * 0.32));
        fins.quad_to(off(end, tail + PI + sway, long * 0.17), off(end, tail + PI + 0.42 + sway, long * 0.32));
        fins.quad_to(off(end, tail + PI + 0.5 + sway, long * 0.16), end);
        for out in [1.0, -1.0] {
            let (root, dir) = (side(4, out * 0.8), spine[4].1 + PI - out * (0.95 + (swim * 0.7).sin() * 0.15));
            fins.move_to(root).quad_to(off(root, dir - out * 0.35, long * 0.15), off(root, dir, long * 0.20)).quad_to(off(root, dir + out * 0.4, long * 0.10), side(6, out * 0.8));
        }
        let fins = fins.detach();
        let body = slab(0, WIDE.len() - 1, 1.0, -1.0);
        self.fill.set_color(Color::from_argb(70, 0, 14, 14));
        canvas.save();
        canvas.translate((9.0 * scale, 14.0 * scale));
        canvas.draw_path(&body, &self.fill);
        canvas.restore();
        // The water takes some of their color.
        let under = |color: u32| hex(mix(color, 0x0F5550, 0.24));
        let (skin, patch) = [(0xFBF3E8, 0xEE5A24), (0xF07A2A, 0xFFD9A0), (0xFBF3E8, 0x20262B), (0xFBF3E8, 0xEE5A24), (0xF4B63E, 0xFBF3E8), (0xFBF3E8, 0xD93F22)][i as usize % 6];
        self.fill.set_color(under(skin)).set_alpha_f(0.55);
        canvas.draw_path(&fins, &self.fill);
        self.fill.set_alpha_f(1.0);
        canvas.draw_path(&body, &self.fill);
        canvas.draw_circle(off(nose, angle, -0.2 * part), WIDE[0] * long * 0.125, &self.fill);
        self.fill.set_color(under(patch));
        for (from, to, left, right) in [(1, 3, 0.75, -0.9), (5, 8, 1.0, -0.35), (10, 12, 0.6, -1.0)] {
            canvas.draw_path(&slab(from, to, left, right), &self.fill);
        }
        // Light along the back, and the eyes.
        self.stroke.set_color(Color::WHITE).set_alpha_f(0.28).set_stroke_width(1.3 * scale);
        let mut back = path();
        back.move_to(spine[2].0);
        for (p, _) in &spine[3..11] {
            back.line_to(*p);
        }
        canvas.draw_path(&back.detach(), &self.stroke);
        self.fill.set_color(hex(0x10201F));
        for out in [0.75, -0.75] {
            canvas.draw_circle(side(1, out), 1.1 * scale, &self.fill);
        }
    }

    /// Stars at three distances: the near ones are larger and drift faster. Some twinkle.
    fn stars(&mut self, count: i32) {
        let (canvas, rect, scale, time) = (self.canvas, self.rect, self.scale, self.seconds());
        // The top of the dust in the picture, and how much of the picture the view shows.
        const DUST: [(f32, f32); 9] = [(0.0, 0.97), (0.2, 0.89), (0.43, 0.82), (0.56, 0.75), (0.70, 0.72), (0.76, 0.55), (0.87, 0.45), (0.96, 0.33), (1.0, 0.33)];
        let zoom = (rect.width() / 1440.0).max(rect.height() / 960.0);
        let seen = (rect.width() / zoom / 1440.0, rect.height() / zoom / 960.0);
        let mut layers: [Vec<Point>; 3] = Default::default();
        for i in 0..count {
            let depth = if i % 9 == 0 { 2 } else { (i % 3 != 0) as usize ^ 1 };
            let (x, y) = (hash(i, 1, 5), hash(i, 2, 5));
            let p = Point::new(rect.left + x * rect.width(), rect.top + y * rect.height());
            // None in front of the dust.
            let (u, v) = (0.5 + (x - 0.5) * seen.0, 0.5 + (y - 0.5) * seen.1);
            let over = DUST.windows(2).find(|w| u <= w[1].0).map_or(0.3, |w| w[0].1 + (w[1].1 - w[0].1) * (u - w[0].0) / (w[1].0 - w[0].0));
            if v > over - 0.03 {
                continue;
            }
            if i % 11 != 0 {
                layers[depth].push(p);
                continue;
            }
            let tint = [0xCFE4FF, 0xFFFFFF, 0xFFE2C0, 0xBFD0FF][(hash(i, 3, 5) * 3.99) as usize];
            let shine = 0.55 + 0.45 * (time * (0.8 + hash(i, 4, 5) * 1.7) + i as f32).sin();
            let size = (0.9 + hash(i, 6, 5) * 0.8) * scale;
            self.fill.set_color(hex(tint));
            for (wide, alpha) in [(3.4, 0.05), (2.5, 0.09), (1.7, 0.18), (1.0, 0.6)] {
                self.fill.set_alpha_f(alpha + alpha * 0.6 * shine);
                canvas.draw_circle(p, size * wide, &self.fill);
            }
            // A cross of light on the brightest.
            if hash(i, 7, 5) > 0.6 {
                self.stroke.set_color(hex(tint)).set_alpha_f(0.35 * shine).set_stroke_width(0.7 * scale);
                let long = size * (3.0 + 4.0 * shine);
                canvas.draw_line((p.x - long, p.y), (p.x + long, p.y), &self.stroke);
                canvas.draw_line((p.x, p.y - long), (p.x, p.y + long), &self.stroke);
            }
        }
        for (depth, points) in layers.iter().enumerate() {
            self.stroke.set_color(hex(0xDCE9FF)).set_alpha_f([0.38, 0.6, 0.85][depth]).set_stroke_width([0.9, 1.2, 1.7][depth] * scale);
            canvas.draw_points(drawnui::skia::canvas::PointMode::Points, points, &self.stroke);
        }
    }

    fn arrows(&mut self) {
        let (canvas, scale, scene, skin) = (self.canvas, self.scale, self.scene, self.scene.skin);
        // Quiet arrows first, so the lit ones lie on top.
        let mut order: Vec<usize> = (0..scene.arrows.len()).collect();
        order.sort_by_key(|&i| (self.lit(&scene.arrows[i]) == Some(true), scene.arrows[i].last_ms));
        let mut numbers: Vec<(Point, usize, u32)> = Vec::new();
        for i in order {
            let (a, Some(route)) = (&scene.arrows[i], &scene.routes[i]) else { continue };
            let color = scene.agents[a.from].kind.color(skin);
            let alpha = self.strength(a);
            let width = arrow_width(a, skin) * scale;
            let head = 6.0 * scale + width * 1.6;
            // The line ends inside the head.
            let length = route.length();
            let back = (length - head * 0.8).max(length * 0.2);
            let way = route.part(0.0, back);
            let strong = |color: u32, alpha: f32| hex(color).with_a((alpha * 255.0) as u8);
            if matches!(skin, Skin::Pond | Skin::Nature) {
                // Its shadow, then light around it.
                ribbon(canvas, &way, &glow(width + 9.0 * scale), strong(0x021008, alpha * 0.55), BlendMode::SrcOver);
                ribbon(canvas, &way, &glow(width + 5.0 * scale), strong(color, alpha * 0.55), BlendMode::SrcOver);
            } else if skin != Skin::Classic {
                // Light around it, added to what is behind.
                ribbon(canvas, &way, &glow(width + 14.0 * scale), strong(color, alpha * 0.34), BlendMode::Plus);
            }
            let core = if skin == Skin::Classic { color } else { mix(color, 0xFFFFFF, 0.25) };
            // On an arrow in use the dashes over this line march (`march`).
            ribbon(canvas, &way, &line(width), strong(core, alpha * if self.marches(a) { 0.30 } else { 1.0 }), BlendMode::SrcOver);
            let (tip, _) = route.at(length);
            let (base, _) = route.at(length - head);
            let (ux, uy) = ((tip.x - base.x) / head, (tip.y - base.y) / head);
            self.fill.set_color(hex(core)).set_alpha_f(alpha);
            if skin == Skin::Circuit {
                // A solder pad.
                canvas.draw_circle(tip, 3.4 * scale, &self.fill);
                self.fill.set_color(hex(0x07140F)).set_alpha_f(1.0);
                canvas.draw_circle(tip, 1.4 * scale, &self.fill);
            }
            let wing = head * 0.5;
            let mut arrow = path();
            let tip = if skin == Skin::Circuit { route.at(length - 5.0 * scale).0 } else { tip };
            let base = Point::new(tip.x - ux * head, tip.y - uy * head);
            arrow.move_to(tip).line_to((base.x - uy * wing, base.y + ux * wing)).line_to((base.x + uy * wing, base.y - ux * wing)).close();
            self.fill.set_color(hex(core)).set_alpha_f(alpha);
            canvas.draw_path(&arrow.detach(), &self.fill);
            // How many: on the lit arrows, or on all while there are few.
            if self.numbered(a) {
                numbers.push((route.at(length * NUMBER_AT).0, a.count, color));
            }
        }
        let Some(font) = self.font else { return };
        for (at, count, color) in numbers {
            let text = count.to_string();
            let (w, h) = (font.measure_str(&text, None).0 + 10.0 * scale, 16.0 * scale);
            self.fill.set_color(hex(skin.ink().ground)).set_alpha_f(if skin == Skin::Classic { 1.0 } else { 0.8 });
            canvas.draw_rrect(round(Rect::from_xywh(at.x - w / 2.0, at.y - h / 2.0, w, h), h / 2.0), &self.fill);
            self.fill.set_color(hex(color));
            canvas.draw_str(&text, (at.x - w / 2.0 + 5.0 * scale, at.y + 4.0 * scale), font, &self.fill);
        }
    }

    /// Whether an arrow shows how many messages it carried.
    fn numbered(&self, a: &Arrow) -> bool {
        self.lit(a).unwrap_or(self.scene.arrows.len() <= 20)
    }

    /// A message went over it just now, and it is not a quiet one beside the agent picked out.
    fn marches(&self, a: &Arrow) -> bool {
        self.scene.fresh(a) && self.lit(a) != Some(false)
    }

    /// Arrows with a message just now are dashed from end to end, and all their dashes go from sender to receiver.
    fn march(&self) {
        let (scale, scene, skin) = (self.scale, self.scene, self.scene.skin);
        let (dash, step) = (11.0 * scale, 19.0 * scale);
        let start = self.seconds() * 34.0 * scale % step;
        let mut strips = Strips::default();
        for (arrow, route) in scene.arrows.iter().zip(&scene.routes).filter(|(a, _)| self.marches(a)) {
            let Some(route) = route else { continue };
            let color = scene.agents[arrow.from].kind.color(skin);
            let color = hex(if skin == Skin::Classic { color } else { mix(color, 0xFFFFFF, 0.25) }).with_a((self.strength(arrow) * 255.0) as u8);
            let width = arrow_width(arrow, skin) * scale;
            let end = route.length() - (6.0 * scale + width * 1.6) * 0.8;
            let number = if self.numbered(arrow) { route.length() * NUMBER_AT } else { f32::MIN };
            let mut from = start - step;
            while from < end {
                let (a, b) = (from.max(0.0), (from + dash).min(end));
                if b - a > 0.5 && ((a + b) / 2.0 - number).abs() > 15.0 * scale {
                    strips.add(&route.part(a, b), &line(width), color);
                }
                from += step;
            }
        }
        strips.draw(self.canvas, BlendMode::SrcOver);
    }

    /// What lives over the arrows while nothing is sent.
    fn life(&mut self, art: &mut Art) {
        if self.scene.skin == Skin::Nature {
            self.butterflies(art);
        }
    }

    /// What the agents are in this look, under their cards.
    fn bodies(&mut self, art: &mut Art) {
        let (canvas, scale, scene) = (self.canvas, self.scale, self.scene);
        match scene.skin {
            Skin::Classic => {}
            Skin::Space => {
                for (i, agent) in scene.agents.iter().enumerate() {
                    let Spot { body, name } = scene.spots[i];
                    // Its light in the gas around it; the globe itself turns, see `globes`.
                    let glow = body.width() * if agent.kind == Kind::Claude { 1.25 } else { 0.85 };
                    let c = hex(agent.kind.glow());
                    let strong = if agent.kind == Kind::Claude { 95 } else { 45 };
                    self.fill.set_blend_mode(BlendMode::Plus).set_alpha_f(1.0);
                    self.fill.set_shader(radial(body.center(), glow, &[Color::from_argb(strong, c.r(), c.g(), c.b()), Color::from_argb(strong / 4, c.r(), c.g(), c.b()), Color::from_argb(0, c.r(), c.g(), c.b())]));
                    canvas.draw_circle(body.center(), glow, &self.fill);
                    self.fill.set_shader(None).set_blend_mode(BlendMode::SrcOver);
                    self.shade(art, name, Color::from_argb(165, 3, 7, 16));
                    self.state(agent, body.center(), ring(Skin::Space, body.width()), scene.lit == Some(i));
                }
            }
            Skin::Pond | Skin::Nature => {
                let pond = scene.skin == Skin::Pond;
                for (i, agent) in scene.agents.iter().enumerate() {
                    let Spot { body, name } = scene.spots[i];
                    let (middle, radius) = (body.center(), body.width() / 2.0);
                    let seed = agent.key.bytes().fold(7_i32, |h, b| h.wrapping_mul(31).wrapping_add(b as i32));
                    self.shade(art, name, if pond {
                        Color::from_argb(165, 2, 22, 21)
                    } else if name.center_y() < self.rect.top + self.rect.height() * 0.44 {
                        Color::from_argb(150, 8, 44, 104)
                    } else {
                        Color::from_argb(150, 8, 40, 10)
                    });
                    let photo = art.photo(match (pond, agent.kind) {
                        (true, Kind::Claude) => include_bytes!("../assets/map/lily-coral.png").as_slice(),
                        (true, Kind::Codex) => include_bytes!("../assets/map/lily-white.png"),
                        (true, Kind::Other | Kind::You) => include_bytes!("../assets/map/lily-violet.png"),
                        (false, Kind::Claude) => include_bytes!("../assets/map/poppy.png"),
                        (false, Kind::Codex) => include_bytes!("../assets/map/cornflower.png"),
                        (false, Kind::Other | Kind::You) => include_bytes!("../assets/map/cosmos.png"),
                    });
                    self.put_down(photo, middle, radius * if pond { 2.0 } else { 1.84 }, hash(seed, 2, 2) * 360.0, if pond { 5.0 } else { 2.5 } * scale);
                    self.state(agent, middle, ring(scene.skin, body.width()), scene.lit == Some(i));
                }
            }
            Skin::Circuit => {
                for card in &scene.cards {
                    // Gold legs on all four sides, then the body's shadow.
                    self.fill.set_color(hex(0xC9A54A));
                    let (pitch, leg, wide) = (9.0 * scale, 5.0 * scale, 3.6 * scale);
                    let mut x = card.left + pitch;
                    while x < card.right - pitch * 0.6 {
                        canvas.draw_rect(Rect::from_xywh(x - wide / 2.0, card.top - leg, wide, card.height() + leg * 2.0), &self.fill);
                        x += pitch;
                    }
                    let mut y = card.top + pitch;
                    while y < card.bottom - pitch * 0.6 {
                        canvas.draw_rect(Rect::from_xywh(card.left - leg, y - wide / 2.0, card.width() + leg * 2.0, wide), &self.fill);
                        y += pitch;
                    }
                    self.fill.set_color(hex(0x000000)).set_alpha_f(0.35);
                    canvas.draw_rrect(round(card.with_offset((0.0, 2.5 * scale)), 3.0 * scale), &self.fill);
                }
            }
        }
    }

    /// An arrow's head.
    fn head(&mut self, tip: Point, way: Point, long: f32, half: f32, color: Color) {
        let base = Point::new(tip.x - way.x * long, tip.y - way.y * long);
        let mut path = path();
        path.move_to(tip).line_to((base.x - way.y * half, base.y + way.x * half)).line_to((base.x + way.y * half, base.y - way.x * half)).close();
        self.fill.set_color(color);
        self.canvas.draw_path(&path.detach(), &self.fill);
    }

    /// A ring around an agent in the color of what it does; closed ones have none.
    fn state(&mut self, agent: &Agent, middle: Point, radius: f32, lit: bool) {
        let scale = self.scale;
        if let Some(color) = agent.state {
            self.stroke.set_color(Color::from_argb(130, 0, 8, 6)).set_stroke_width(4.2 * scale);
            self.canvas.draw_circle(middle, radius, &self.stroke);
            self.stroke.set_color(color).set_stroke_width(2.2 * scale);
            self.canvas.draw_circle(middle, radius, &self.stroke);
        }
        if lit {
            self.stroke.set_color(Color::WHITE).set_alpha_f(0.8).set_stroke_width(1.3 * scale);
            self.canvas.draw_circle(middle, radius + 4.0 * scale, &self.stroke);
        }
    }

    /// Light goes around the frame of everybody who works.
    fn work(&mut self) {
        let (canvas, scale, scene) = (self.canvas, self.scale, self.scene);
        for (i, agent) in scene.agents.iter().enumerate().filter(|(_, a)| a.works) {
            let Some(color) = agent.state else { continue };
            let (card, body) = (scene.cards[i], scene.spots[i].body);
            let middle = if scene.skin.floats() { body.center() } else { card.center() };
            let (deep, bright) = (mix_color(color, Color::BLACK, 0.55), mix_color(color, Color::WHITE, 0.65));
            let turn = (self.seconds() * 0.45 + i as f32 * 0.17).fract() * 360.0;
            self.stroke.set_color(Color::WHITE).set_shader(around(middle, turn, &[deep, color, bright, color, deep, color, bright, color, deep]));
            self.stroke.set_stroke_width(2.6 * scale);
            if scene.skin.floats() {
                canvas.draw_circle(middle, ring(scene.skin, body.width()), &self.stroke);
            } else {
                canvas.draw_rrect(round(grown(card, -0.9 * scale), if scene.skin == Skin::Classic { 9.0 } else { 3.4 } * scale), &self.stroke);
            }
            self.stroke.set_shader(None);
        }
    }

    /// Darker behind a name, with no edge. One soft picture for all: Skia keeps a mask of its own for
    /// every place a blurred shape is drawn at.
    fn shade(&mut self, art: &mut Art, name: Rect, color: Color) {
        let soft = art.soft.get_or_insert_with(|| {
            let mut surface = surfaces::raster_n32_premul((128, 64))?;
            let mut paint = Paint::default();
            paint.set_anti_alias(true).set_color(Color::WHITE).set_mask_filter(MaskFilter::blur(BlurStyle::Normal, 7.0, None));
            surface.canvas().draw_rrect(round(Rect::new(20.0, 20.0, 108.0, 44.0), 8.0), &paint);
            Some(surface.image_snapshot())
        });
        if let Some(soft) = soft {
            let mut paint = Paint::default();
            paint.set_color_filter(drawnui::skia::color_filters::blend(color, BlendMode::SrcIn));
            let to = Rect::new(name.left - 16.0 * self.scale, name.top - 15.0 * self.scale, name.right + 16.0 * self.scale, name.bottom + 15.0 * self.scale);
            self.canvas.draw_image_rect_with_sampling_options(&*soft, None, to, smooth(), &paint);
        }
    }

    /// The messages under way, over everything: what flies, a ring where it arrives, its words.
    fn flights(&mut self, art: &mut Art) {
        let (canvas, scale, scene, skin) = (self.canvas, self.scale, self.scene, self.scene.skin);
        let ink = skin.ink();
        let place = |key: &str| scene.agents.iter().position(|a| a.key == key);
        for f in scene.flights.iter().filter(|f| f.start > 0.0 && scene.time >= f.start) {
            let (Some(from), Some(to)) = (place(&f.from), place(&f.to)) else { continue };
            let Some(route) = scene.arrows.iter().position(|a| (a.from, a.to) == (from, to)).and_then(|i| scene.routes[i].as_ref()) else { continue };
            let (age, color, length) = (scene.time - f.start, scene.agents[from].kind.color(skin), route.length());
            let words = self.font.filter(|_| !f.words.is_empty());
            if let Some(font) = words {
                let alpha = ((age / 200.0).min((WORDS_MS - age) / 500.0) as f32).clamp(0.0, 1.0);
                let size = Size::new(font.measure_str(&f.words, None).0 + 18.0 * scale, 24.0 * scale);
                let place = words_place(route, size, &scene.cards, self.rect, scale);
                let bubble = round(place, if skin == Skin::Classic { 8.0 } else { 3.0 } * scale);
                self.fill.set_color(hex(if skin == Skin::Classic { pal().panel } else { ink.card })).set_alpha_f(alpha * if skin == Skin::Classic { 1.0 } else { 0.9 });
                canvas.draw_rrect(bubble, &self.fill);
                self.stroke.set_color(hex(color)).set_alpha_f(alpha).set_stroke_width(1.2 * scale);
                canvas.draw_rrect(bubble, &self.stroke);
                self.fill.set_color(hex(ink.text)).set_alpha_f(alpha);
                canvas.draw_str(&f.words, (place.left + 9.0 * scale, place.center_y() + 4.0 * scale), font, &self.fill);
            }
            let go = (age / FLIGHT_MS) as f32;
            // The arrow draws itself anew from sender to receiver, then fades into the one at rest.
            let fade = 1.0 - ((age - FLIGHT_MS) / RING_MS).clamp(0.0, 1.0) as f32;
            if fade > 0.0 {
                let front = ease(go.min(1.0)) * length;
                let head = (9.0 * scale).min(front);
                let (tip, _) = route.at(front);
                let (base, _) = route.at(front - head);
                let bright = hex(if ink.dark { mix(color, 0xFFFFFF, 0.25) } else { color }).with_a((fade * 255.0) as u8);
                ribbon(canvas, &route.part(0.0, front - head * 0.8), &line(2.6 * scale), bright, BlendMode::SrcOver);
                let long = (tip.x - base.x).hypot(tip.y - base.y).max(0.001);
                self.head(tip, Point::new((tip.x - base.x) / long, (tip.y - base.y) / long), head * 1.2, head * 0.62, bright);
            }
            if go < 1.0 {
                let (p, way) = route.at(ease(go) * length);
                if skin == Skin::Nature {
                    self.butterfly(art, p, way, 46.0 * scale, scene.agents[from].kind, 0.0);
                }
            } else if age < FLIGHT_MS + RING_MS {
                let k = ((age - FLIGHT_MS) / RING_MS) as f32;
                if skin.floats() {
                    let middle = scene.spots[to].body.center();
                    for (late, wide) in [(0.0, 3.0), (0.18, 1.5)] {
                        let k = (k - late).max(0.0);
                        self.stroke.set_color(hex(mix(color, 0xFFFFFF, 0.4))).set_alpha_f((1.0 - k) * 0.9).set_stroke_width(wide * scale);
                        canvas.draw_circle(middle, (16.0 + ease(k) * 34.0) * scale, &self.stroke);
                    }
                } else {
                    let by = k * 12.0 * scale;
                    self.stroke.set_color(hex(color)).set_alpha_f(1.0 - k).set_stroke_width(2.5 * scale);
                    canvas.draw_rrect(round(grown(scene.cards[to], by), 10.0 * scale + by), &self.stroke);
                }
            }
        }
    }
}

impl Pen<'_> {
    /// Seen from above, its wings opening and closing.
    fn butterfly(&self, art: &mut Art, at: Point, way: Point, size: f32, kind: Kind, beat: f32) {
        let photo = art.photo(match kind {
            Kind::Claude => include_bytes!("../assets/map/butterfly-orange.png").as_slice(),
            Kind::Codex => include_bytes!("../assets/map/butterfly-blue.png"),
            Kind::Other | Kind::You => include_bytes!("../assets/map/butterfly-violet.png"),
        });
        // Some beats, then it sails with open wings.
        let time = self.seconds() + beat;
        let sails = step(0.35, 0.8, (time * 0.9).sin());
        let flap = 1.0 - (0.5 - 0.5 * (time * 15.0).cos()) * 0.62 * (1.0 - sails);
        let turn = way.y.atan2(way.x).to_degrees() + 90.0;
        // Its shadow is on the grass, and there is none in the sky.
        let grass = step(0.44, 0.60, (at.y - self.rect.top) / self.rect.height());
        if grass > 0.0 {
            let mut shadow = Paint::default();
            shadow.set_color_filter(drawnui::skia::color_filters::blend(Color::from_argb((70.0 * grass) as u8, 0, 16, 4), BlendMode::SrcIn));
            self.put(photo, Point::new(at.x + size * 0.22, at.y + size * 0.42), size, turn, flap, &shadow);
        }
        self.put(photo, at, size, turn, flap, &Paint::default());
    }

    /// Butterflies on their own ways over the meadow.
    fn butterflies(&self, art: &mut Art) {
        let (rect, scale, time) = (self.rect, self.scale, self.seconds());
        for (i, kind) in [Kind::Claude, Kind::Codex, Kind::Claude, Kind::Other, Kind::Claude, Kind::Codex, Kind::Other].into_iter().enumerate() {
            let pick = |n: i32| hash(i as i32, n, 91);
            let place = |t: f32| {
                let t = t * (0.10 + pick(0) * 0.07) + pick(1) * 40.0;
                let p = Point::new(
                    rect.left + rect.width() * (0.5 + 0.40 * (t * 1.3).sin() + 0.12 * (t * 3.7 + 1.0).sin()),
                    rect.top + rect.height() * (0.52 + 0.33 * (t * 1.7 + pick(2) * 6.0).sin() + 0.08 * (t * 5.3).sin()),
                );
                self.around(p, 30.0)
            };
            let (at, next) = (place(time), place(time + 0.12));
            let long = (next.x - at.x).hypot(next.y - at.y).max(0.001);
            self.butterfly(art, at, Point::new((next.x - at.x) / long, (next.y - at.y) / long), (30.0 + pick(3) * 16.0) * scale, kind, i as f32 * 1.7);
        }
    }
}

/// Where a message's words go: beside the middle of its arrow, off the arrow and off the cards.
fn words_place(route: &Route, size: Size, cards: &[Rect], room: Rect, scale: f32) -> Rect {
    let edge = 4.0 * scale;
    let hits = |a: &Rect, b: &Rect| a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
    let mut best = (usize::MAX, Rect::default());
    for away in [24.0, 48.0, 76.0, 110.0, 150.0] {
        for (t, up) in [(0.5, 1.0), (0.5, -1.0), (0.3, 1.0), (0.3, -1.0), (0.7, 1.0), (0.7, -1.0)] {
            let at = route.at(route.length() * t).0;
            let x = (at.x - size.width / 2.0).clamp(room.left + edge, (room.right - size.width - edge).max(room.left + edge));
            let y = (at.y + up * away * scale - size.height / 2.0).clamp(room.top + edge, (room.bottom - size.height - edge).max(room.top + edge));
            let place = Rect::from_xywh(x, y, size.width, size.height);
            let on_arrow = route.points.iter().filter(|p| inside(&grown(place, edge), **p)).count();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ways_run_from_card_to_card() {
        let (a, b, middle) = (Rect::from_xywh(0.0, 0.0, 100.0, 40.0), Rect::from_xywh(400.0, 300.0, 100.0, 40.0), Point::new(250.0, 170.0));
        let half = |r: &Route| r.at(r.length() / 2.0).0;
        let (there, back) = (curve(&a.into(), &b.into(), middle, false, 1.0).unwrap(), curve(&b.into(), &a.into(), middle, false, 1.0).unwrap());
        assert!(!inside(&a, there.points[0]) && inside(&grown(b, 5.0), there.points[there.points.len() - 1]));
        assert!((half(&there).x - half(&back).x).abs() > 5.0, "each direction has its own side");
        let around = half(&curve(&a.into(), &b.into(), middle, true, 1.0).unwrap());
        assert!((around.x - middle.x).hypot(around.y - middle.y) > 80.0, "it passes the agent in the middle");
        let trace = trace(a, b, 5.0, 1.0).unwrap();
        let straight = |w: &[Point]| { let (x, y) = ((w[1].x - w[0].x).abs(), (w[1].y - w[0].y).abs()); x < 0.01 || y < 0.01 || (x - y).abs() < 0.01 };
        assert!(trace.points.windows(2).all(straight), "a trace runs straight or at 45°");
    }
}
