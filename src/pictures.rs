//! The attachments of a session: the pictures the agent read, those the user pasted, those it sent or
//! made, and the pages (artifacts) it published. They come from the session's conversation file, newest first; the
//! pictures inside it stay there and are decoded when they are shown.

use drawnui::skia::{Data, FilterMode, Image, MipmapMode, SamplingOptions, surfaces};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex};

/// How many are looked for at first, and then; after that the whole conversation is looked through.
const FIRST: usize = 16;
const MOST: usize = 240;
const BLOCK: u64 = 24_000_000;
/// The longer side of a small picture and of a large one, pixels.
const SMALL: i32 = 360;
const LARGE: i32 = 2400;

/// Where a picture came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The agent looked at it.
    Seen,
    /// The user pasted it.
    You,
    /// The agent sent it to the user.
    Sent,
    /// The agent made it (Codex).
    Made,
    /// A page the agent published (an artifact).
    Page,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    File(PathBuf),
    /// Base64 in the conversation file.
    Inside(PathBuf, u64, usize),
    /// A published page: its address, when it was published, and the file it was made from.
    Page(String, u64, Option<PathBuf>),
}

#[derive(Clone, Debug)]
pub struct Shot {
    pub at_ms: u64,
    pub origin: Origin,
    pub title: String,
    pub source: Source,
}

/// In the order the list shows them by type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Artifact,
    Image,
    Video,
    Sound,
    File,
}

impl Shot {
    pub fn kind(&self) -> Kind {
        let Source::File(path) = &self.source else {
            return if matches!(self.source, Source::Page(..)) { Kind::Artifact } else { Kind::Image };
        };
        match extension(path).as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "gif" => Kind::Image,
            "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" => Kind::Video,
            "wav" | "mp3" | "ogg" | "flac" | "m4a" | "aac" => Kind::Sound,
            _ => Kind::File,
        }
    }
}

pub fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// Opens a file in its app; one that could be a program is shown in its folder.
pub fn open(path: &Path) {
    if opens(path) {
        crate::platform::open_url(&path.to_string_lossy());
    } else {
        crate::platform::reveal(path);
    }
}

/// Whether a file opens in its app; the others are only shown in their folder.
pub fn opens(path: &Path) -> bool {
    const SAFE: [&str; 9] = ["pdf", "txt", "md", "csv", "json", "docx", "xlsx", "pptx", "log"];
    let shot = Shot { at_ms: 0, origin: Origin::Sent, title: String::new(), source: Source::File(path.into()) };
    shot.kind() != Kind::File || SAFE.contains(&extension(path).as_str())
}

/// Puts a picture or a file on the clipboard: a picture pastes as one, and as a file in a folder.
pub fn copy(source: Source) {
    std::thread::spawn(move || {
        let Some(path) = file(&source) else { return };
        let image = is_picture_file(&path.to_string_lossy()).then(|| std::fs::read(&path).ok().and_then(|b| Image::from_encoded(Data::new_copy(&b)))).flatten();
        if let Err(e) = crate::platform::copy_file(&path, image.as_ref()) {
            eprintln!("copy: {e}");
        }
    });
}

/// The conversation file of a session.
pub fn conversation(id: &str, codex: bool) -> Option<PathBuf> {
    if codex { crate::codex::rollout(id) } else { crate::restore::transcript(id) }
}

fn find(text: &[u8], what: &[u8]) -> Option<usize> {
    let first = *what.first()?;
    let mut from = 0;
    while let Some(i) = text[from..].iter().position(|&b| b == first) {
        if text[from + i..].starts_with(what) {
            return Some(from + i);
        }
        from += i + 1;
    }
    None
}

fn has(text: &[u8], what: &[u8]) -> bool {
    find(text, what).is_some()
}

/// The start of a picture's bytes in base64: PNG, JPEG, WebP or GIF.
fn is_picture(text: &[u8]) -> bool {
    [b"iVBOR".as_slice(), b"/9j/", b"UklGR", b"R0lGO"].iter().any(|m| text.starts_with(m))
}

fn is_picture_file(path: &str) -> bool {
    let path = path.to_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".gif"].iter().any(|e| path.ends_with(e))
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// The part of a conversation file from `from` to `to`, read from its end backward: the pictures in
/// it, newest first.
pub fn scan(path: &Path, from: u64, to: u64, most: usize) -> Vec<Shot> {
    let mut shots = Vec::new();
    // Pictures in tool results wait for the call's own line, which stands before them.
    let mut calls: HashMap<String, Vec<usize>> = HashMap::new();
    let mut known: HashSet<(usize, Vec<u8>)> = HashSet::new();
    let mut pages: HashSet<String> = HashSet::new();
    let Ok(mut file) = File::open(path) else { return shots };
    let (mut end, mut size) = (to, BLOCK);
    let floor = from;
    let mut block = Vec::new();
    let mut done = to;
    while end > floor && shots.len() < most {
        let start = end.saturating_sub(size).max(floor);
        block.resize((end - start) as usize, 0);
        if file.seek(SeekFrom::Start(start)).and_then(|_| file.read_exact(&mut block)).is_err() {
            break;
        }
        // A block begins inside a line: that one belongs to the block before.
        let skip = if start == 0 || start == from && is_start(&mut file, from) { 0 } else { block.iter().position(|&b| b == b'\n').map_or(block.len(), |i| i + 1) };
        if skip == block.len() {
            if start == floor {
                break;
            }
            size *= 2;
            continue;
        }
        let mut stop = block.len();
        while stop > skip && shots.len() < most {
            let begin = block[skip..stop - 1].iter().rposition(|&b| b == b'\n').map_or(skip, |i| skip + i + 1);
            line(path, start + begin as u64, &block[begin..stop], &mut shots, &mut calls, &mut known, &mut pages);
            stop = begin;
            done = start + begin as u64;
        }
        (end, size) = (start + skip as u64, BLOCK);
    }
    // Calls of the last ones found can stand a little before the part that was read.
    if !calls.is_empty() {
        let start = done.saturating_sub(4_000_000);
        block.resize((done - start) as usize, 0);
        if file.seek(SeekFrom::Start(start)).and_then(|_| file.read_exact(&mut block)).is_ok() {
            for text in block.split(|&b| b == b'\n').rev() {
                if calls.is_empty() {
                    break;
                }
                if has(text, b"\"type\":\"tool_use\"") && calls.keys().any(|id| has(text, id.as_bytes())) {
                    let count = shots.len();
                    line(path, start, text, &mut shots, &mut calls, &mut known, &mut pages);
                    shots.truncate(count);
                }
            }
        }
    }
    // One without a time of its own came with the one beside it.
    for i in 1..shots.len() {
        if shots[i].at_ms == 0 {
            shots[i].at_ms = shots[i - 1].at_ms;
        }
    }
    shots
}

/// What was found for the session whose pictures are shown: everything so far (`true`), or what came
/// after it.
static NEWS: Mutex<(u64, Vec<(bool, Vec<Shot>)>)> = Mutex::new((0, Vec::new()));

/// Conversations looked through already: how far, and what they hold.
static READ: LazyLock<Mutex<HashMap<String, (u64, Vec<Shot>)>>> = LazyLock::new(Default::default);

/// Follows a session's pictures until another one is followed (or `stop`); `news` hands them out.
pub fn follow(id: String, codex: bool) -> u64 {
    let turn = stop();
    std::thread::spawn(move || {
        let publish = |all: bool, shots: Vec<Shot>| {
            let mut news = NEWS.lock().unwrap();
            let ours = news.0 == turn;
            if ours {
                news.1.push((all, shots));
            }
            ours
        };
        if crate::state::DEMO.load(std::sync::atomic::Ordering::Relaxed) {
            publish(true, crate::demo::pictures(&id));
            return;
        }
        let path = conversation(&id, codex);
        let long = || path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
        let mut read = long();
        let mine = if codex { made(&id) } else { Vec::new() };
        let mut drawn = mine.len();
        let known = READ.lock().unwrap().get(&id).filter(|(to, _)| *to <= read).cloned();
        let mut goes_on = if let Some((to, before)) = known {
            let mut shots = path.as_ref().map(|p| scan(p, to, read, usize::MAX)).unwrap_or_default();
            shots.extend(before);
            READ.lock().unwrap().insert(id.clone(), (read, shots.clone()));
            shots.extend(mine);
            shots.sort_by_key(|s| std::cmp::Reverse(s.at_ms));
            publish(true, shots)
        } else {
            // The newest ones at once: a long conversation takes seconds to look through.
            let mut goes_on = true;
            for most in [FIRST, MOST, usize::MAX] {
                let mut shots = path.as_ref().map(|p| scan(p, 0, read, most)).unwrap_or_default();
                let more = shots.len() >= most;
                if !more {
                    READ.lock().unwrap().insert(id.clone(), (read, shots.clone()));
                }
                shots.extend(mine.iter().cloned());
                shots.sort_by_key(|s| std::cmp::Reverse(s.at_ms));
                goes_on = publish(true, shots);
                if !goes_on || !more {
                    break;
                }
            }
            goes_on
        };
        while goes_on {
            std::thread::sleep(std::time::Duration::from_secs(2));
            goes_on = NEWS.lock().unwrap().0 == turn;
            let now = long();
            let mut shots = Vec::new();
            if let Some(path) = path.as_ref().filter(|_| goes_on && now > read) {
                shots = scan(path, read, now, MOST);
                read = now;
            }
            if codex {
                let all = made(&id);
                shots.extend(all.iter().take(all.len().saturating_sub(drawn)).cloned());
                drawn = all.len();
            }
            if !shots.is_empty() {
                goes_on = publish(false, shots);
            }
        }
    });
    turn
}

pub fn stop() -> u64 {
    let mut news = NEWS.lock().unwrap();
    *news = (news.0 + 1, Vec::new());
    news.0
}

/// What came since the last call, each part newest first; `true`: in place of what was there.
pub fn news() -> Vec<(bool, Vec<Shot>)> {
    std::mem::take(&mut NEWS.lock().unwrap().1)
}

/// Sessions whose conversations hold pictures, and how far each was looked through.
static HOLDERS: LazyLock<Mutex<HashMap<String, (u64, bool)>>> = LazyLock::new(Default::default);
/// How much of a long conversation's end is looked through for that.
const END: u64 = 12_000_000;

#[cfg(test)]
pub fn hold(id: &str) {
    HOLDERS.lock().unwrap().insert(id.into(), (0, true));
}

pub fn holds(id: &str) -> bool {
    crate::state::DEMO.load(std::sync::atomic::Ordering::Relaxed) && id.bytes().last().is_some_and(|b| b % 3 != 0) || HOLDERS.lock().unwrap().get(id).is_some_and(|h| h.1)
}

/// Looks through what the sessions' conversations got since the last look. Whether one was found.
pub fn look(sessions: &[(String, bool)]) -> bool {
    let mut any = false;
    for (id, codex) in sessions {
        let (read, found) = HOLDERS.lock().unwrap().get(id).copied().unwrap_or_default();
        if found {
            continue;
        }
        let Some(path) = conversation(id, *codex) else { continue };
        let long = std::fs::metadata(&path).map_or(0, |m| m.len());
        if long > read {
            let found = !scan(&path, read.max(long.saturating_sub(END)), long, 1).is_empty() || *codex && !made(id).is_empty();
            HOLDERS.lock().unwrap().insert(id.clone(), (long, found));
            any |= found;
        }
    }
    any
}

/// Whether a line begins at a place of the file.
fn is_start(file: &mut File, at: u64) -> bool {
    let mut before = [0; 1];
    at == 0 || file.seek(SeekFrom::Start(at - 1)).and_then(|_| file.read_exact(&mut before)).is_ok() && before[0] == b'\n'
}

type Known = HashSet<(usize, Vec<u8>)>;

fn line(path: &Path, at: u64, text: &[u8], shots: &mut Vec<Shot>, calls: &mut HashMap<String, Vec<usize>>, known: &mut Known, pages: &mut HashSet<String>) {
    // Copies of what was sent to the model hold everything a second time.
    if has(&text[..text.len().min(400)], b"\"type\":\"api-request-blob\"") {
        return;
    }
    let stamp = |t: &[u8]| find(t, b"\"timestamp\":\"").and_then(|i| std::str::from_utf8(t.get(i + 13..i + 37)?).ok().and_then(crate::answers::epoch_ms));
    let when = || stamp(&text[..text.len().min(600)]).or_else(|| stamp(&text[text.len().saturating_sub(3000)..])).or_else(|| stamp(text)).unwrap_or(0);
    // Pictures in the line itself.
    let mut from = 0;
    let first = shots.len();
    while let Some(mark) = next_picture(text, from) {
        let long = text[mark..].iter().position(|&b| b == b'"' || b == b'\\').unwrap_or(text.len() - mark);
        from = mark + long;
        let sign = (long, text[mark + long / 2..mark + (long / 2 + 48).min(long)].to_vec());
        if long > 400 && known.insert(sign) {
            shots.push(Shot { at_ms: when(), origin: Origin::Seen, title: String::new(), source: Source::Inside(path.to_path_buf(), at + mark as u64, long) });
        }
    }
    if shots.len() > first {
        let call = find(text, b"\"tool_use_id\":\"").and_then(|i| text[i + 15..].split(|&b| b == b'"').next()).map(|t| String::from_utf8_lossy(t).into_owned());
        match call {
            Some(call) => calls.entry(call).or_default().extend(first..shots.len()),
            None if has(text, b"\"role\":\"user\"") => shots[first..].iter_mut().for_each(|s| s.origin = Origin::You),
            None => {}
        }
        // Several pictures of one line stand in its order.
        shots[first..].reverse();
        return;
    }
    if text.len() > 2_000_000 {
        return;
    }
    let calls_tool = has(text, b"\"type\":\"tool_use\"");
    let wanted = calls_tool && (has(text, b"SendUserFile") || !calls.is_empty())
        || has(text, b"\"ImageView\"")
        || has(text, b"/artifact/") && has(text, b"\"tool_result\"") && (has(text, b"\\\"slug\\\"") || has(text, b"\"Published "));
    if !wanted {
        return;
    }
    let Ok(v) = serde_json::from_slice::<Value>(text) else { return };
    let item = &v["payload"]["item"];
    if item["type"] == "ImageView"
        && let Some(file) = item["path"].as_str()
    {
        let file = file.strip_prefix("file:///").or(file.strip_prefix("file://")).unwrap_or(file);
        let file = if cfg!(windows) || file.starts_with('/') { file.to_string() } else { format!("/{file}") };
        // Its picture stands in the conversation too, without a name.
        if let Some(twin) = shots.iter_mut().rev().take(4).find(|s| s.title.is_empty() && s.at_ms.abs_diff(when()) < 5000) {
            twin.title = file_name(&file);
        } else {
            shots.push(Shot { at_ms: when(), origin: Origin::Seen, title: file_name(&file), source: Source::File(file.into()) });
        }
        return;
    }
    for part in v["message"]["content"].as_array().into_iter().flatten() {
        let input = &part["input"];
        match part["name"].as_str() {
            Some("SendUserFile") => {
                for file in input["files"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|f| is_picture_file(f) || Path::new(f).is_file()) {
                    let title = input["caption"].as_str().filter(|c| !c.is_empty()).map_or_else(|| file_name(file), str::to_string);
                    shots.push(Shot { at_ms: when(), origin: Origin::Sent, title, source: Source::File(file.into()) });
                }
            }
            Some(tool) => {
                for i in part["id"].as_str().and_then(|id| calls.remove(id)).into_iter().flatten() {
                    if let Source::Page(_, at, html) = &mut shots[i].source {
                        *html = page_file(input, *at);
                    } else {
                        shots[i].title = input["file_path"].as_str().map_or_else(|| tool.rsplit("__").next().unwrap_or(tool).replace('_', " "), file_name);
                    }
                }
            }
            None if part["type"] == "tool_result" => {
                let texts = part["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).chain(part["content"].as_str());
                for (title, url) in texts.filter_map(page) {
                    if pages.insert(url.clone()) {
                        // The file it was made from stands in the call.
                        if let Some(call) = part["tool_use_id"].as_str() {
                            calls.entry(call.to_string()).or_default().push(shots.len());
                        }
                        shots.push(Shot { at_ms: when(), origin: Origin::Page, title, source: Source::Page(url, when(), None) });
                    }
                }
            }
            None => {}
        }
    }
}

/// The file a page was published from; a page written into the call itself gets one.
fn page_file(input: &Value, at: u64) -> Option<PathBuf> {
    if let Some(text) = input["content"].as_str() {
        let path = folder()?.join(format!("artifact-{at}.html"));
        return (path.is_file() || std::fs::write(&path, text).is_ok()).then_some(path);
    }
    let named = input["files"].as_array().into_iter().flatten().find(|f| f["as"] == "index.html").and_then(|f| f["path"].as_str());
    named.or(input["file_path"].as_str()).map(PathBuf::from)
}

/// The title and the address of a published page in a tool's answer: JSON, or Claude Code's own
/// "Published <file> at <address> (Version …".
fn page(text: &str) -> Option<(String, String)> {
    const SITE: &str = "https://claude.ai/";
    if let Some(rest) = text.strip_prefix("Published ") {
        let (file, rest) = rest.split_once(&format!(" at {SITE}"))?;
        let name = file_name(file);
        let title = name.rsplit_once('.').map_or(name.as_str(), |n| n.0).replace(['_', '-'], " ");
        return Some((title, format!("{SITE}{}", rest.split_whitespace().next()?)));
    }
    let page: Value = serde_json::from_str(text).ok()?;
    let url = page["url"].as_str().filter(|u| u.starts_with(SITE))?;
    Some((page["title"].as_str()?.to_string(), url.to_string()))
}

/// Where the next picture's base64 begins: Claude Code's `"data":"…"`, Codex's `data:image/…;base64,…`.
fn next_picture(text: &[u8], from: usize) -> Option<usize> {
    let mut from = from;
    loop {
        let i = from + find(&text[from..], b"data\":\"").map(|i| i + 7).into_iter().chain(find(&text[from..], b";base64,").map(|i| i + 8)).min()?;
        if is_picture(&text[i..]) {
            return Some(i);
        }
        from = i;
    }
}

/// What Codex made in a thread.
pub fn made(id: &str) -> Vec<Shot> {
    let folder = crate::codex::home().join("generated_images").join(id);
    let mut shots: Vec<Shot> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| is_picture_file(&f.file_name().to_string_lossy()))
        .filter_map(|f| {
            let at = f.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
            Some(Shot { at_ms: at, origin: Origin::Made, title: String::new(), source: Source::File(f.path()) })
        })
        .collect();
    shots.sort_by_key(|s| std::cmp::Reverse(s.at_ms));
    shots
}

/// Standard base64, padding and all; `None` for anything else.
fn plain(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0_u32, 0);
    for &b in text.iter().take_while(|&&b| b != b'=') {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | value as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

/// The picture's file as it is.
pub fn bytes(source: &Source) -> Option<Vec<u8>> {
    match source {
        Source::File(path) => std::fs::read(path).ok(),
        Source::Inside(path, at, long) => {
            let mut file = File::open(path).ok()?;
            let mut text = vec![0; *long];
            file.seek(SeekFrom::Start(*at)).ok()?;
            file.read_exact(&mut text).ok()?;
            plain(&text)
        }
        Source::Page(url, at, html) => std::fs::read(page_picture(url, *at, html.as_deref())?).ok(),
    }
}

/// The app's part of the temporary folder.
fn folder() -> Option<PathBuf> {
    let folder = std::env::temp_dir().join("AgentSignals");
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// The picture as a file of its own, for other programs: one inside a conversation is written to
/// the temporary folder first.
pub fn file(source: &Source) -> Option<PathBuf> {
    match source {
        Source::File(path) => path.is_file().then(|| path.clone()),
        Source::Inside(_, at, _) => {
            let bytes = bytes(source)?;
            let end = match bytes.first()? {
                0x89 => "png",
                0xFF => "jpg",
                b'G' => "gif",
                _ => "webp",
            };
            let path = folder()?.join(format!("picture-{at}.{end}"));
            std::fs::write(&path, bytes).ok()?;
            Some(path)
        }
        Source::Page(..) => None,
    }
}

/// A page is drawn this wide, and at most this high.
const PAGE: (i32, i32) = (1280, 6000);

/// The picture of a published page, made once from its file by the browser of this computer, in the
/// background and without the user's own browser profile.
fn page_picture(url: &str, at: u64, html: Option<&Path>) -> Option<PathBuf> {
    let folder = folder()?;
    let id: String = url.rsplit('/').next()?.chars().filter(char::is_ascii_alphanumeric).collect();
    let picture = folder.join(format!("artifact-{id}-{at}.png"));
    if picture.is_file() {
        return Some(picture);
    }
    let html = html?;
    let text = String::from_utf8_lossy(&std::fs::read(html).ok()?).into_owned();
    let browser = crate::platform::browsers().into_iter().find(|b| b.is_file())?;
    let copy = folder.join(format!("artifact-{id}-{at}-copy.html"));
    std::fs::write(&copy, standalone(&text, html.parent()?)).ok()?;
    let run = |args: &[String], out: std::process::Stdio| -> Option<()> {
        let mut child = std::process::Command::new(&browser)
            .args(["--headless=new", "--hide-scrollbars", "--no-first-run", "--disable-extensions", "--disable-sync", "--virtual-time-budget=5000"])
            .arg(format!("--user-data-dir={}", folder.join(format!("browser-{}", std::process::id())).display()))
            .args(args)
            .arg(address(&copy))
            .stdin(std::process::Stdio::null())
            .stdout(out)
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        for _ in 0..300 {
            if let Some(end) = child.try_wait().ok()? {
                return end.success().then_some(());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
        None
    };
    // How high the page is, then all of it at once.
    let dom = folder.join(format!("artifact-{id}-{at}-dom.html"));
    let high = File::create(&dom).ok().and_then(|out| run(&[format!("--window-size={},900", PAGE.0), "--dump-dom".into()], out.into()));
    let high = high.and_then(|_| {
        let dom = std::fs::read_to_string(&dom).ok()?;
        dom.split_once("data-page-high=\"")?.1.split('"').next()?.parse::<i32>().ok()
    });
    let part = folder.join(format!("artifact-{id}-{at}-part.png"));
    let made = run(&[format!("--window-size={},{}", PAGE.0, high.unwrap_or(1600).clamp(400, PAGE.1)), format!("--screenshot={}", part.display())], std::process::Stdio::null());
    let _ = (std::fs::remove_file(copy), std::fs::remove_file(dom));
    made?;
    std::fs::rename(part, &picture).ok()?;
    Some(picture)
}

/// The page with what its publisher adds around it, its files found in `folder`, and a note of its height.
fn standalone(text: &str, folder: &Path) -> String {
    let base = format!("<meta charset=\"utf-8\"><base href=\"{}/\">", address(folder));
    let note = "<script>addEventListener('load',()=>document.documentElement.setAttribute('data-page-high',document.documentElement.scrollHeight))</script>";
    let small = text.to_ascii_lowercase();
    let head = small.find("<head").and_then(|i| small[i..].find('>').map(|j| i + j + 1));
    match head {
        Some(at) => format!("{}{base}{}{note}", &text[..at], &text[at..]),
        None if small.trim_start().starts_with("<!doctype") => {
            let at = small.find('>').map_or(0, |i| i + 1);
            format!("{}{base}{}{note}", &text[..at], &text[at..])
        }
        None => format!("<!doctype html>{base}{text}{note}"),
    }
}

/// A file as an address for the browser.
fn address(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if path.starts_with('/') { "file://" } else { "file:///" });
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b':' | b'.' | b'-' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn load(source: &Source, side: i32) -> Option<Image> {
    if let Source::File(path) = source
        && !is_picture_file(&path.to_string_lossy())
    {
        return crate::platform::thumbnail(path, side);
    }
    let mut image = Image::from_encoded(Data::new_copy(&bytes(source)?))?;
    let mut side = side;
    if matches!(source, Source::Page(..)) {
        if side == LARGE {
            // Shown as wide as there is room, however high it is.
            side = PAGE.1;
        } else {
            // Small: where the page begins.
            let top = drawnui::skia::IRect::from_wh(image.width(), image.height().min(image.width() * 3 / 4));
            image = image.make_raster_image(None, None)?.make_subset(None, top, Default::default())?;
        }
    }
    let (w, h) = (image.width(), image.height());
    let part = (side as f32 / w.max(h) as f32).min(1.0);
    let size = (((w as f32 * part) as i32).max(1), ((h as f32 * part) as i32).max(1));
    let mut surface = surfaces::raster_n32_premul(size)?;
    let smooth = SamplingOptions::new(FilterMode::Linear, MipmapMode::Linear);
    let to = drawnui::skia::Rect::from_iwh(size.0, size.1);
    let whole = if part < 1.0 { image.make_raster_image(None, None)?.with_default_mipmaps()? } else { image };
    surface.canvas().draw_image_rect_with_sampling_options(&whole, None, to, smooth, &drawnui::skia::Paint::default());
    Some(surface.image_snapshot())
}

type Key = (Source, bool);

/// The decoded pictures, and those waiting for it: the one asked for last comes first.
#[derive(Default)]
struct Shelf {
    ready: HashMap<Key, (Option<Image>, u64)>,
    wanted: Vec<(Key, drawnui::Waker, drawnui::ControlId)>,
    turn: u64,
}

static SHELF: LazyLock<Arc<(Mutex<Shelf>, Condvar)>> = LazyLock::new(|| {
    let shelf: Arc<(Mutex<Shelf>, Condvar)> = Default::default();
    // Pages take seconds: they have a thread of their own.
    for pages in [false, false, true] {
        let shelf = shelf.clone();
        std::thread::spawn(move || {
            loop {
                let mut on = shelf.0.lock().unwrap();
                let (key, waker, id) = loop {
                    match on.wanted.iter().rposition(|((source, _), ..)| matches!(source, Source::Page(..)) == pages) {
                        Some(next) => break on.wanted.remove(next),
                        None => on = shelf.1.wait(on).unwrap(),
                    }
                };
                // A large page gets its height from its picture.
                let dirty = if pages && key.1 { drawnui::Dirty::MEASURE } else { drawnui::Dirty::DRAW };
                if on.ready.contains_key(&key) {
                    drop(on);
                    waker.invalidate(id, dirty);
                    continue;
                }
                drop(on);
                let image = load(&key.0, if key.1 { LARGE } else { SMALL });
                let mut on = shelf.0.lock().unwrap();
                on.turn += 1;
                let turn = on.turn;
                // A few screens of small ones and the last large ones stay.
                for (large, keep) in [(false, 160), (true, 3)] {
                    let mut turns: Vec<u64> = on.ready.iter().filter(|(k, _)| k.1 == large).map(|(_, v)| v.1).collect();
                    if turns.len() > keep {
                        turns.sort_unstable();
                        let old = turns[turns.len() - keep];
                        on.ready.retain(|k, v| k.1 != large || v.1 >= old);
                    }
                }
                on.ready.insert(key, (image, turn));
                drop(on);
                waker.invalidate(id, dirty);
            }
        });
    }
    shelf
});

/// The picture when it is decoded (inner `None`: it cannot be shown); else it is decoded on a
/// thread, and the control `id` draws again.
pub fn picture(source: &Source, large: bool, waker: &drawnui::Waker, id: drawnui::ControlId) -> Option<Option<Image>> {
    let key = (source.clone(), large);
    let mut shelf = SHELF.0.lock().unwrap();
    shelf.turn += 1;
    let turn = shelf.turn;
    if let Some((image, used)) = shelf.ready.get_mut(&key) {
        *used = turn;
        return Some(image.clone());
    }
    shelf.wanted.retain(|(_, _, on)| *on != id);
    shelf.wanted.push((key, waker.clone(), id));
    SHELF.1.notify_all();
    None
}

/// It was tried, and there is nothing to show.
pub fn failed(source: &Source) -> bool {
    SHELF.0.lock().unwrap().ready.get(&(source.clone(), true)).is_some_and(|(image, _)| image.is_none())
}

/// Lets the decoded pictures go.
pub fn clear() {
    let mut shelf = SHELF.0.lock().unwrap();
    shelf.ready.clear();
    shelf.wanted.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_kind_of_picture() {
        let mut surface = surfaces::raster_n32_premul((40, 20)).unwrap();
        surface.canvas().clear(drawnui::skia::Color::RED);
        let png = surface.image_snapshot().encode(None, drawnui::skia::EncodedImageFormat::PNG, None).unwrap();
        // Longer than what is taken for a picture.
        let coded = |n: u8| crate::hub::base64(&[png.as_bytes(), &[n; 600]].concat());
        let time = "\"timestamp\":\"2026-12-30T10:00:00.000Z\"";
        let lines = [
            format!(r#"{{"type":"user",{time},"message":{{"role":"user","content":[{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"{}"}}}}]}}}}"#, coded(1)),
            format!(r#"{{"type":"assistant",{time},"message":{{"content":[{{"type":"tool_use","id":"t1","name":"Read","input":{{"file_path":"C:\\art\\chair.png"}}}}]}}}}"#),
            format!(r#"{{"type":"user","message":{{"role":"user","content":[{{"tool_use_id":"t1","type":"tool_result","content":[{{"type":"image","source":{{"type":"base64","data":"{0}"}}}}]}}]}},"pad":"{1}",{time},"toolUseResult":{{"type":"image","file":{{"base64":"{0}"}}}}}}"#, coded(2), "x".repeat(900)),
            format!(r#"{{"type":"assistant",{time},"message":{{"content":[{{"type":"tool_use","id":"t2","name":"SendUserFile","input":{{"files":["a.png","b.txt"],"caption":""}}}}]}}}}"#),
            format!(r#"{{"type":"assistant",{time},"message":{{"content":[{{"type":"tool_use","id":"t3","name":"publish","input":{{"files":[{{"as":"a.css","path":"C:\\\\a.css"}},{{"as":"index.html","path":"C:\\\\page.html"}}]}}}}]}}}}"#),
            format!(r#"{{"type":"user",{time},"message":{{"content":[{{"type":"tool_result","tool_use_id":"t3","content":[{{"type":"text","text":"{{\"slug\":\"x\",\"title\":\"Status\",\"url\":\"https://claude.ai/artifact/abc\"}}"}}]}}]}}}}"#),
            format!(r#"{{"type":"user",{time},"message":{{"content":[{{"type":"tool_result","tool_use_id":"t4","content":"Published C:\\\\work\\\\weekly_plan.html at https://claude.ai/artifact/def (Version 1, version id 1)"}}]}}}}"#),
        ];
        let path = std::env::temp_dir().join(format!("pictures-{}.jsonl", std::process::id()));
        let text = lines.join("\n") + "\n";
        std::fs::write(&path, &text).unwrap();
        let shots = scan(&path, 0, text.len() as u64, MOST);
        let seen: Vec<(Origin, &str)> = shots.iter().map(|s| (s.origin, s.title.as_str())).collect();
        assert_eq!(seen, [(Origin::Page, "weekly plan"), (Origin::Page, "Status"), (Origin::Sent, "a.png"), (Origin::Seen, "chair.png"), (Origin::You, "")]);
        assert!(shots.iter().all(|s| s.at_ms > 0));
        assert!(matches!(&shots[1].source, Source::Page(_, _, Some(html)) if html.to_string_lossy().ends_with("page.html")));
        // Only the page's answer is new: its call stands before.
        let late = scan(&path, text.find("\"t3\",\"content").map(|i| text[..i].rfind('\n').unwrap() + 1).unwrap() as u64, text.len() as u64, MOST);
        assert_eq!(late.len(), 2);
        assert_eq!(late[1].source, shots[1].source);
        let image = load(&shots[4].source, 10).unwrap();
        assert_eq!((image.width(), image.height()), (10, 5));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_page_stands_alone() {
        let folder = Path::new(if cfg!(windows) { "C:\\my work" } else { "/my work" });
        let base = format!("<meta charset=\"utf-8\"><base href=\"{}/my%20work/\">", if cfg!(windows) { "file:///C:" } else { "file://" });
        assert!(standalone("<h1>Hi</h1>", folder).starts_with(&format!("<!doctype html>{base}<h1>Hi</h1><script>")));
        assert!(standalone("<!DOCTYPE html><html><head><title>É</title>", folder).starts_with(&format!("<!DOCTYPE html><html><head>{base}<title>É")));
        assert!(standalone("<!DOCTYPE html>\n<p>", folder).starts_with(&format!("<!DOCTYPE html>{base}\n<p>")));
    }
}
