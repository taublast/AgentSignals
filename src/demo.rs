//! `agentsignals demo`: the window with invented agents that write to each other all the time, to
//! show the Agent map or film it. Nothing of this computer's sessions is read, no port is opened,
//! and its settings go to a folder of their own.

use crate::pictures::{Origin, Shot, Source};
use crate::state::{Session, Shared, now_ms};
use crate::traffic;

/// Name, Codex, status, its row's second line.
const AGENTS: [(&str, bool, &str, &str); 11] = [
    ("lead", false, "busy", "Release 2.4: plan and review"),
    ("api", false, "busy", "Orders endpoint, version 3"),
    ("web", true, "busy", "Checkout page"),
    ("mobile", false, "busy", "Offline basket"),
    ("tests", true, "background", "Nightly run"),
    ("design", false, "question", "Rounded or square cards on the start page?"),
    ("docs", true, "busy", "Getting started guide"),
    ("security", false, "idle", "Dependency audit"),
    ("release", false, "waiting", "Permission to tag 2.4"),
    ("search", false, "idle", "Index rebuild"),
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

fn say(n: usize, at_ms: u64, read: bool) {
    let (from, to, text) = TALK[n % TALK.len()];
    traffic::sent(&id(to), &format!("demo-{n}-{at_ms}"), from, text, at_ms, read);
}

pub fn start(shared: &Shared) {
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
    st.version += 1;
    drop(st);
    // A day of work behind them; the last hours busier.
    for n in 0..260_usize {
        let back = (n * n) as u64 * 1_250;
        say(n * 13 % TALK.len(), now - 60_000 - back, true);
    }
    std::thread::spawn(|| {
        for n in 0.. {
            // Sometimes two in quick succession, then a pause.
            std::thread::sleep(std::time::Duration::from_millis([900, 1700, 2600, 1300, 2100][n % 5]));
            say(n, now_ms(), false);
            let (.., to) = (0, TALK[(n + 29) % TALK.len()].1);
            traffic::read(&id(to));
        }
    });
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
