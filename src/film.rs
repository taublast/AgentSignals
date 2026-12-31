//! Films the demo for posts: the real window, drawn frame by frame with a mouse that moves, hovers, clicks
//! and types, on a clock of its own. `dev/make_film.py` runs the scenes, adds the pointer and the captions
//! and makes the video:
//!
//!     FILM=<folder> FILM_SCENE=<name> cargo test film:: -- --ignored
//!
//! Drawing without a GPU takes long: `FILM_FROM` and `FILM_TO` draw a part of the frames, so several
//! processes share a scene. Each plays all of it.

use super::*;
use drawnui::PointerKind;
use drawnui::testing::Headless;
use std::sync::atomic::Ordering::SeqCst;

/// The window, in points, its scale, and frames a second.
const WINDOW: (f32, f32) = (1280.0, 720.0);

fn env(name: &str, or: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or)
}

struct Film {
    host: Headless<App>,
    folder: String,
    scale: f32,
    fps: f32,
    frames: usize,
    /// Milliseconds filmed or let pass so far, and when the next message and the next look at the news are due.
    at: f64,
    next: (f64, f64),
    talk: usize,
    pause: f64,
    mouse: Point,
    down: bool,
    log: String,
    marks: String,
    filming: bool,
    part: std::ops::Range<usize>,
    gpu: drawnui::Gpu,
}

impl Film {
    fn new(skin: graph::Skin, agent: &str, mouse: (f32, f32)) -> Film {
        state::DEMO.store(true, SeqCst);
        state::CLOCK.store(state::now_ms(), SeqCst);
        let scale = env("FILM_SCALE", 1.5);
        let host = menu_keys::host_at(Vec::new(), scale);
        demo::fill(&host.ui.state.shared);
        let mut film = Film {
            host, folder: std::env::var("FILM").expect("a folder"), scale, fps: env("FILM_FPS", 60.0), frames: 0, at: 0.0, next: (0.0, 0.0), talk: 14, pause: 1900.0,
            mouse: Point::new(mouse.0, mouse.1), down: false, log: String::new(), marks: String::new(), filming: false,
            part: env("FILM_FROM", 0.0) as usize..env("FILM_TO", 1e6) as usize, gpu: drawnui::Gpu::raster(),
        };
        film.size(370.0, WINDOW.1);
        film.draw(16.0, false);
        sync(&mut film.host.ui.state, &mut film.host.ui.tree.cx());
        film.pass(600.0);
        map::toggle(&mut film.host.ui.state, &mut film.host.ui.tree.cx());
        film.size(WINDOW.0, WINDOW.1);
        film.pass(1000.0);
        map::film_skin(&mut film.host.ui.state, &mut film.host.ui.tree.cx(), skin);
        if !agent.is_empty() {
            assert!(map::center(&mut film.host.ui.state, &mut film.host.ui.tree.cx(), agent));
        }
        film.pass(2500.0);
        film.load();
        film.pass(400.0);
        film.filming = true;
        film
    }

    fn size(&mut self, w: f32, h: f32) {
        self.host.resize((w * self.scale) as i32, (h * self.scale) as i32);
        self.host.ui.state.size = Size::new(w, h);
        self.host.ui.state_changed();
    }

    /// Pictures and pages are read on threads of their own: real time, which the film does not see.
    fn load(&mut self) {
        for _ in 0..15 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            self.look();
            self.draw(0.01, false);
        }
    }

    fn look(&mut self) {
        let (app, cx) = (&mut self.host.ui.state, &mut self.host.ui.tree.cx());
        app.now = state::now_ms();
        sync(app, cx);
        map::refresh(app, cx);
        gallery::refresh(app, cx);
        self.host.ui.state_changed();
    }

    fn frame(&mut self) {
        // Without a picture to keep, larger steps do.
        let step = if self.filming { 1000.0 / self.fps as f64 } else { 33.0 };
        self.at += step;
        state::CLOCK.fetch_add(step.round() as u64, SeqCst);
        if self.at >= self.next.0 {
            demo::go_on(self.talk);
            self.talk += 1;
            self.next.0 = self.at + self.pause * [0.7, 1.2, 1.0, 0.5, 1.4][self.talk % 5];
            self.look();
        } else if self.at >= self.next.1 {
            self.look();
            self.next.1 = self.at + 400.0;
        }
        let mine = self.filming && self.part.contains(&self.frames);
        // The first one drawn after a while without may miss something: a few before a part begins.
        self.draw(step, mine || self.filming && self.part.contains(&(self.frames + 6)));
        if mine {
            self.host.save_png(&format!("{}/{:05}.png", self.folder, self.frames));
        }
        if self.filming {
            self.log += &format!("{:.4} {:.4} {}\n", self.mouse.x / WINDOW.0, self.mouse.y / WINDOW.1, self.down as u8);
            self.frames += 1;
        }
    }

    /// A frame that nobody sees goes to a canvas without pixels.
    fn draw(&mut self, step: f64, seen: bool) {
        if seen {
            return self.host.frame_after(step);
        }
        let time = self.host.time_ms() + step;
        self.host.set_time_ms(time);
        let size = self.host.ui.state.size;
        let mut nowhere = drawnui::skia::utils::new_null_canvas();
        self.host.ui.draw(&mut nowhere, &mut self.gpu, size.width * self.scale, size.height * self.scale, self.scale, time);
        self.host.deliver_bakes();
    }

    fn pass(&mut self, ms: f64) {
        let end = self.at + ms;
        while self.at < end {
            self.frame();
        }
    }

    /// Where a control of the panel with this name is, points: the first one whose name starts so.
    fn find(&mut self, name: &str) -> Point {
        let nodes = self.host.ui.accessibility_nodes();
        let Some(node) = nodes.iter().find(|n| n.can_interact && n.rect.left > 372.0 && n.label.starts_with(name)) else {
            panic!("no {name:?} among {:#?}", nodes.iter().map(|n| n.label.as_str()).filter(|l| !l.is_empty()).collect::<Vec<_>>());
        };
        node.rect.center()
    }

    /// The mouse goes there as a hand moves it: off slowly, quick, and slowly to its place.
    fn go(&mut self, to: Point, ms: f64) {
        let (from, start) = (self.mouse, self.at);
        while self.at < start + ms {
            let t = (((self.at - start) / ms) as f32).clamp(0.0, 1.0);
            let k = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
            let bow = (k * std::f32::consts::PI).sin() * 0.06;
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            self.mouse = Point::new(from.x + dx * k - dy * bow, from.y + dy * k + dx * bow);
            self.point(PointerKind::Hover);
            self.frame();
        }
        self.mouse = to;
        self.point(PointerKind::Hover);
    }

    fn point(&mut self, kind: PointerKind) {
        let at = (self.mouse.x * self.scale, self.mouse.y * self.scale);
        match kind {
            PointerKind::Hover => self.host.ui.pointer(kind, at.0, at.1, self.host.time_ms()),
            _ => self.host.ui.pointer_button(kind, MouseButton::Left, at.0, at.1, self.host.time_ms()),
        };
    }

    fn go_to(&mut self, name: &str, ms: f64) {
        let at = self.find(name);
        self.go(at, ms);
    }

    fn click(&mut self) {
        self.down = true;
        self.point(PointerKind::Down);
        self.pass(90.0);
        self.point(PointerKind::Up);
        self.down = false;
        self.frame();
        self.load();
    }

    fn write(&mut self, text: &str, ms: f64) {
        for c in text.chars() {
            self.host.type_text(&c.to_string());
            self.pass(ms);
        }
    }

    /// A moment for the camera and the captions.
    fn mark(&mut self, name: &str) {
        self.marks += &format!("{} {name}\n", self.frames);
    }

    fn names(&mut self) {
        for n in self.host.ui.accessibility_nodes() {
            println!("{} | {} | {:?}", n.role, n.label.chars().take(60).collect::<String>(), n.rect);
        }
    }

    fn done(self) {
        std::fs::write(format!("{}/mouse.txt", self.folder), self.log).unwrap();
        std::fs::write(format!("{}/marks.txt", self.folder), self.marks).unwrap();
        println!("{} frames, {:.1} s", self.frames, self.frames as f32 / self.fps);
    }
}

#[test]
#[ignore]
fn film() {
    let _alone = traffic::alone();
    use graph::Skin;
    let begun = std::time::Instant::now();
    match std::env::var("FILM_SCENE").unwrap().as_str() {
        // One picture of each state, to judge the shot.
        "still" => {
            let skin = Skin::ALL[env("FILM_SKIN", 1.0) as usize];
            let mut f = Film::new(skin, &std::env::var("FILM_AGENT").unwrap_or_default(), (900.0, 600.0));
            println!("ready {:?}", begun.elapsed());
            f.pass(500.0);
            f.names();
            f.done();
        }
        "map" => {
            let mut f = Film::new(Skin::Space, "", (1120.0, 690.0));
            f.pass(1300.0);
            f.go_to("mobile: sent", 1000.0);
            f.pass(600.0);
            f.click();
            f.mark("chosen");
            f.pass(1500.0);
            f.go_to("checkout.png", 900.0);
            f.pass(250.0);
            f.click();
            f.mark("picture");
            f.pass(1300.0);
            f.go_to("Next", 700.0);
            f.click();
            f.pass(1200.0);
            f.go_to("All attachments", 600.0);
            f.click();
            f.mark("all");
            f.pass(1000.0);
            f.go_to("Agent map", 700.0);
            f.click();
            f.mark("back");
            f.pass(500.0);
            f.go_to("Message to mobile", 700.0);
            f.click();
            f.write("Looks great, ship it!", 50.0);
            f.pass(200.0);
            f.host.press_key("Enter");
            f.load();
            f.mark("sent");
            f.pass(2300.0);
            f.done();
        }
        "looks" => {
            let mut f = Film::new(Skin::Space, "", (1000.0, 420.0));
            f.pass(200.0);
            for skin in ["Pond", "Nature"] {
                f.go_to("Visual", 600.0);
                f.click();
                f.pass(200.0);
                f.go_to(skin, 450.0);
                f.click();
                f.mark(skin);
                f.go(Point::new(1010.0, 640.0), 900.0);
                f.pass(1400.0);
            }
            f.done();
        }
        _ => panic!("no such scene"),
    }
    println!("{:?}", begun.elapsed());
}
