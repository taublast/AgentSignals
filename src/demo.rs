//! `agentsignals demo`: the window with invented agents that write to each other all the time, to
//! show the Agent map or film it. Nothing of this computer's sessions is read, no port is opened,
//! and its settings go to a folder of their own.

use crate::ask::Request;
use crate::convo::{By, Piece, Tool};
use crate::pictures::{Origin, Shot, Source};
use crate::restore::Saved;
use crate::state::{Action, Rule, Session, Shared, now_ms};
use crate::traffic;

/// Name, Codex, status, its row's second line; in the list's order.
const AGENTS: [(&str, bool, &str, &str); 11] = [
    ("lead", false, "busy", "Release 2.4: plan and review"),
    ("release", false, "waiting", "Permission to tag 2.4"),
    ("api", false, "busy", "Orders endpoint, version 3"),
    ("web", true, "busy", "Checkout page"),
    ("mobile", false, "busy", "Offline basket"),
    ("tests", true, "busy", "Nightly run"),
    ("docs", true, "busy", "Getting started guide"),
    ("design", false, "question", "Rounded or square cards?"),
    ("search", false, "idle", "Index rebuild"),
    ("security", false, "idle", "Dependency audit"),
    ("support", true, "idle", "Answers to open tickets"),
];

/// Who writes to whom, and what.
const TALK: [(&str, &str, &str); 34] = [
    ("lead", "api", "Please add paging to the orders endpoint, 50 per page"),
    ("api", "lead", "Paging is in, version 3 of the endpoint is on the branch"),
    ("api", "web", "Orders now come in pages, field next holds the link"),
    ("web", "api", "Works here. Can you send the total count too?"),
    ("api", "web", "Added: total, in the same answer"),
    ("web", "design", "Checkout is ready to look at, desktop and phone"),
    ("design", "web", "Looks good. More space above the button, please"),
    ("web", "tests", "Checkout page changed, please run its tests"),
    ("tests", "web", "All 142 checkout tests pass"),
    ("mobile", "api", "The basket syncs after a flight now, one call per item"),
    ("api", "mobile", "Use the batch call, one request for the whole basket"),
    ("mobile", "tests", "Batch sync is in, can you try it on a slow network?"),
    ("tests", "mobile", "Passed at 3G speed, 0.8 seconds for 40 items"),
    ("lead", "docs", "Version 3 needs a page about paging"),
    ("docs", "api", "Is next empty or missing on the last page?"),
    ("api", "docs", "Missing. An example is in the test folder"),
    ("docs", "lead", "Paging page is written, please review"),
    ("lead", "security", "Can you check the new endpoint before the release?"),
    ("security", "api", "Limit page size on the server, 500 at most"),
    ("api", "security", "Limited to 200, with a clear error above it"),
    ("security", "lead", "The endpoint is fine now"),
    ("lead", "release", "Everything for 2.4 is on main, you can prepare it"),
    ("release", "tests", "Full run on the release branch, please"),
    ("tests", "release", "Full run is green: 2 318 tests"),
    ("release", "lead", "2.4 is ready, waiting for the go"),
    ("search", "api", "I need changed products since yesterday, is there a call?"),
    ("api", "search", "Yes: products with the since parameter"),
    ("search", "web", "Results come in 40 ms now, you can drop the spinner"),
    ("support", "docs", "Three people asked how to export orders"),
    ("docs", "support", "Export guide is live, here is the short version"),
    ("support", "mobile", "A user reports the basket badge shows an old number"),
    ("mobile", "support", "Fixed, it goes out with 2.4"),
    ("design", "mobile", "New icons for the tab bar are in the shared folder"),
    ("mobile", "design", "They are in, the active one could be bolder"),
];

fn id(name: &str) -> String {
    let n = AGENTS.iter().position(|a| a.0 == name).unwrap_or(0);
    format!("00000000-0000-4000-8000-{n:012}")
}

pub fn say(n: usize, at_ms: u64, read: bool) {
    let (from, to, text) = TALK[n % TALK.len()];
    traffic::sent(&id(to), &format!("demo-{n}-{at_ms}"), from, text, at_ms, read);
}

/// The last answer of a chosen one.
#[cfg(test)]
pub const ANSWER: &str = "**Paging is in**, version 3 of the endpoint is on the branch: 50 orders per page, `next` holds the link, `total` comes in the same answer.";

pub fn start(shared: &Shared) {
    fill(shared);
    std::thread::spawn(|| {
        for n in 0.. {
            // Sometimes two in quick succession, then a pause.
            std::thread::sleep(std::time::Duration::from_millis([900, 1700, 2600, 1300, 2100][n % 5]));
            go_on(n);
        }
    });
}

/// One more message, and somebody reads theirs.
pub fn go_on(n: usize) {
    say(n, now_ms(), false);
    traffic::read(&id(TALK[(n + 29) % TALK.len()].1));
}

/// The sessions and a day of their messages.
pub fn fill(shared: &Shared) {
    let now = now_ms();
    let mut st = shared.lock().unwrap();
    st.sessions = AGENTS
        .iter()
        .enumerate()
        .map(|(n, &(name, codex, status, line))| {
            let asks = matches!(status, "question" | "waiting");
            Session {
                pid: n as u32 + 1,
                id: id(name),
                name: name.into(),
                named: true,
                interactive: true,
                codex,
                status: status.into(),
                waiting_for: if asks { line.into() } else { String::new() },
                title: line.into(),
                cwd: line.into(),
                since_ms: now - (n as u64 * 7 + 1) * 47_000,
                ..Default::default()
            }
        })
        .collect();
    st.inactive = [("billing", "Invoices as PDF", 25), ("prototype", "Dark start page", 190)]
        .iter()
        .enumerate()
        .map(|(n, &(name, line, minutes))| Saved { id: format!("00000000-0000-4000-9000-{n:012}"), name: name.into(), label: name.into(), cwd: line.into(), closed_at: now - minutes * 60_000, ..Default::default() })
        .collect();
    st.unseen = [id("search")].into();
    st.connect_seen = true;
    st.pinned = ["lead".to_string()].into();
    st.tints = [("design".to_string(), 0x8B5CF6), ("tests".to_string(), 0x14B8A6)].into();
    let group = |id: u32, name: &str, color: u32, of: &[&str]| crate::groups::Group { id, name: name.into(), color, sessions: of.iter().map(|s| s.to_string()).collect() };
    st.groups = vec![
        group(1, "Shop", 0x3B82F6, &["lead", "release", "api", "web", "mobile", "tests", "design", "search", "billing"]),
        group(2, "Website", 0xF97316, &["support", "prototype"]),
        group(3, "Docs", 0x22C55E, &["docs"]),
    ];
    st.group = 1;
    let when = |session: &str, on: &str, action: Action| Rule { session: session.into(), on: on.into(), action, id: 0, once: false, min_busy_s: 0.0 };
    st.rules = vec![
        when("lead", "finished", Action { say: Some("{name} finished".into()), ..Default::default() }),
        when("api", "finished", Action { sound: Some("tada".into()), ..Default::default() }),
        when("release", "waiting", Action { say: Some("{name} waits".into()), ..Default::default() }),
    ];
    st.version += 1;
    drop(st);
    // A day of work behind them; the last hours busier.
    for n in 0..260_usize {
        let back = (n * n) as u64 * 1_250;
        say(n * 13 % TALK.len(), now - 60_000 - back, true);
    }
}

/// The demo's pictures: the map's own art, in the demo's folder.
pub fn pictures(id: &str) -> Vec<Shot> {
    let folder = crate::state::data_dir();
    let _ = std::fs::create_dir_all(&folder);
    let seed = id.bytes().last().unwrap_or(0) as usize;
    let all: [(&str, &[u8], Origin); 9] = [
        ("meadow.jpg", include_bytes!("../assets/map/meadow.jpg"), Origin::Sent),
        ("poppy.png", include_bytes!("../assets/map/poppy.png"), Origin::Seen),
        ("pond.jpg", include_bytes!("../assets/map/pond.jpg"), Origin::You),
        ("water lily.png", include_bytes!("../assets/map/lily-coral.png"), Origin::Seen),
        ("cornflower.png", include_bytes!("../assets/map/cornflower.png"), Origin::Made),
        ("butterfly.png", include_bytes!("../assets/map/butterfly-orange.png"), Origin::Seen),
        ("violet lily.png", include_bytes!("../assets/map/lily-violet.png"), Origin::Sent),
        ("cosmos.png", include_bytes!("../assets/map/cosmos.png"), Origin::Seen),
        ("leaf.png", include_bytes!("../assets/map/pad.png"), Origin::Seen),
    ];
    let page = folder.join("release.html");
    let _ = std::fs::write(&page, include_str!("../assets/map/release.html"));
    let mut shots = vec![Shot { at_ms: now_ms() - 40_000, origin: Origin::Page, title: "Release 2.4 status".into(), source: Source::Page("https://claude.ai/demo".into(), 1, Some(page)) }];
    // A film brings pictures of its own.
    #[cfg(test)]
    if let Ok(film) = std::env::var("FILM_PICTURES") {
        for (n, (name, origin)) in [("checkout.png", Origin::Made), ("phone.png", Origin::Made), ("orders.png", Origin::Sent), ("home.png", Origin::Made), ("poppy.png", Origin::You), ("water lily.png", Origin::Seen), ("cosmos.png", Origin::Seen), ("meadow.jpg", Origin::You), ("cornflower.png", Origin::Seen)].into_iter().enumerate() {
            shots.push(Shot { at_ms: now_ms() - (n as u64 + 1) * 200_000, origin, title: name.into(), source: Source::File(std::path::Path::new(&film).join(name)) });
        }
        return shots;
    }
    for n in 0..26 {
        let (name, bytes, origin) = all[(n + seed) % all.len()];
        let path = folder.join(name);
        if !path.is_file() {
            let _ = std::fs::write(&path, bytes);
        }
        shots.push(Shot { at_ms: now_ms() - (n as u64 + 1) * 200_000, origin, title: name.into(), source: Source::File(path) });
    }
    shots
}

/// Your last message to an agent, how many minutes ago, its answer (empty: none yet) and what it said later.
type Asked = (&'static str, u64, &'static str, &'static [&'static str]);

fn asked(name: &str) -> Option<Asked> {
    Some(match name {
        "mobile" => ("the basket badge still shows the old number on my phone", 2, "", &[]),
        "search" => ("can we show results while I type?", 24, "**Yes, results now come while you type.** The first ones show after 40 ms, and an empty field shows your last five searches.", &["Index is rebuilt, products from yesterday are in."]),
        "design" => ("try the cards with less rounding pls", 41, "Done: 6 px corners on all cards, pictures of both versions are attached.", &["New icons for the tab bar are in the shared folder.", "Checkout has more space above the button now.", "Rounded or square cards?"]),
        "api" => ("add paging, 50 per page", 130, "**Paging is in**, on the branch for version 3: 50 orders per page, `next` holds the link, `total` comes in the same answer.", &["Page size is limited to 200 now.", "The batch call takes a whole basket.", "Products have a since parameter.", "An example is in the test folder.", "`next` is missing on the last page, as docs asked.", "All tests of the orders endpoint pass."]),
        "web" => ("checkout in one page instead of three", 75, "**Checkout is one page now**: address, delivery and payment under each other, works on a phone too.", &["Total count is in, from the new answer of api."]),
        "security" => ("any old packages left?", 420, "None with known problems. Two have newer versions, both are safe to take.", &["The new endpoint is fine now."]),
        "support" => ("what do people ask most this week?", 260, "How to export orders: three tickets. All three have an answer now.", &[]),
        "tests" => ("run everything again on a slow network", 300, "All 142 tests pass at 3G speed.", &[]),
        "docs" => ("we need a page about paging", 1500, "The page is written, with an example for the last page.", &["Export guide is live."]),
        "lead" => ("plan 2.4 with everybody", 190, "Plan is out: release by tonight, everyone knows their part.", &["Everything for 2.4 is on main."]),
        _ => return None,
    })
}

/// What an agent of the demo said and did so far.
pub fn conversation(id: &str) -> Vec<Piece> {
    // The same times at every call.
    static BEGUN: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let now = *BEGUN.get_or_init(now_ms);
    let at = |minutes: u64| now - minutes * 60_000;
    let piece = |by: By, text: &str, minutes: u64| Piece { by, text: text.into(), at_ms: at(minutes) };
    let work = |steps: &[(Tool, &str)], minutes: u64| Piece { by: By::Work(steps.iter().map(|(t, s)| (*t, s.to_string())).collect()), text: String::new(), at_ms: at(minutes) };
    if id == self::id("release") {
        return vec![
            piece(By::You, "prepare 2.4, the full test run first", 38),
            piece(By::Agent, "I'll cut the release branch from main and start the full run on it.", 38),
            work(&[(Tool::Ran, "Create branch release/2.4"), (Tool::Ran, "Build all packages"), (Tool::Edited, "version.json"), (Tool::Edited, "CHANGELOG.md"), (Tool::Other, "Wrote to tests")], 36),
            piece(By::Peer("tests".into()), "Full run is green: 2 318 tests, 11 minutes. Two of them are new, both for paging.", 21),
            piece(By::Agent, "**All 2 318 tests pass on the release branch.**\n\nWhat goes out with 2.4:\n\n- Orders in pages of 50, with `next` and `total`\n- Basket syncs in one call after a flight\n- New icons in the tab bar\n\nDo you want the export guide in this release, or in 2.5?", 20),
            piece(By::You, "in this one, it is ready", 9),
            work(&[(Tool::Read, "export-orders.md"), (Tool::Edited, "CHANGELOG.md"), (Tool::Ran, "Build the documentation")], 8),
            piece(By::Agent, "Export guide is in. Everything is ready, only the tag is left:\n\n```\ngit tag v2.4\ngit push origin v2.4\n```", 6),
            piece(By::Peer("tests".into()), "Ran it once more with the export guide in: green.", 5),
            piece(By::Agent, "Thanks to tests, the release branch is checked again. Nothing changed for you.", 5),
            work(&[(Tool::Ran, "Read the last commits"), (Tool::Ran, "Write the release notes"), (Tool::Ran, "Check the links")], 4),
            piece(By::Agent, "Release notes now list the export guide too.", 4),
        ];
    }
    let name = AGENTS.iter().find(|a| self::id(a.0) == id).map_or("", |a| a.0);
    let mut said: Vec<Piece> = TALK.iter().filter(|t| t.1 == name).map(|t| piece(By::Peer(t.0.into()), t.2, 30)).collect();
    if let Some((text, minutes, answer, later)) = asked(name) {
        said.iter_mut().for_each(|p| p.at_ms = at(minutes + 20));
        said.push(piece(By::You, text, minutes));
        said.push(work(&[(Tool::Read, "README.md"), (Tool::Ran, "Run the tests")], minutes * 19 / 20));
        for (n, text) in std::iter::once(&answer).chain(later).filter(|t| !t.is_empty()).enumerate() {
            said.push(Piece { at_ms: at(minutes * 9 / 10) + n as u64 * 1000, ..piece(By::Agent, text, 0) });
        }
        return said;
    }
    said.insert(0, piece(By::You, "go on with your part, tell me when it is done", 45));
    said.push(work(&[(Tool::Read, "README.md"), (Tool::Ran, "Run the tests")], 12));
    said.push(piece(By::Agent, "**Done.** All tests pass.", 11));
    said
}

/// What the demo's release agent may not do without a yes.
pub fn request(id: &str) -> Option<Request> {
    (id == self::id("release")).then(|| Request {
        id: 0,
        tool: "Bash".into(),
        detail: "git tag v2.4 && git push origin v2.4".into(),
        why: "Tag 2.4 and push it".into(),
        always: "Bash(git push:*)".into(),
    })
}
