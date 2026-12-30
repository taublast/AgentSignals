//! The pictures of a session: those the agent read, those the user pasted, those it sent or made,
//! and the pages it published. They come from the session's conversation file, newest first; the
//! pictures inside it stay there and are decoded when they are shown.

use drawnui::skia::{Data, FilterMode, Image, MipmapMode, SamplingOptions, surfaces};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex};

/// Pictures listed at most, and how much of a conversation is looked through for them.
const MOST: usize = 240;
const FIRST: usize = 16;
const DEPTH: u64 = 700_000_000;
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
    /// A page the agent published: no picture, a link.
    Page,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    File(PathBuf),
    /// Base64 in the conversation file.
    Inside(PathBuf, u64, usize),
    Link(String),
}

#[derive(Clone, Debug)]
pub struct Shot {
    pub at_ms: u64,
    pub origin: Origin,
    pub title: String,
    pub source: Source,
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
    let floor = from.max(to.saturating_sub(DEPTH));
    let mut block = Vec::new();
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
        }
        (end, size) = (start + skip as u64, BLOCK);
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
        let mut mine = if codex { made(&id) } else { Vec::new() };
        let mut drawn = mine.len();
        let look = |most: usize, mine: Vec<Shot>| {
            let mut shots = path.as_ref().map(|p| scan(p, 0, read, most)).unwrap_or_default();
            shots.extend(mine);
            shots.sort_by_key(|s| std::cmp::Reverse(s.at_ms));
            shots
        };
        // The newest ones at once: a long conversation takes seconds to look through.
        let first = look(FIRST, mine.clone());
        let more = first.len() >= FIRST;
        let mut goes_on = publish(true, first);
        if goes_on && more {
            goes_on = publish(true, look(MOST, std::mem::take(&mut mine)));
        }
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
                for file in input["files"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|f| is_picture_file(f)) {
                    let title = input["caption"].as_str().filter(|c| !c.is_empty()).map_or_else(|| file_name(file), str::to_string);
                    shots.push(Shot { at_ms: when(), origin: Origin::Sent, title, source: Source::File(file.into()) });
                }
            }
            Some(tool) => {
                for i in part["id"].as_str().and_then(|id| calls.remove(id)).into_iter().flatten() {
                    shots[i].title = input["file_path"].as_str().map_or_else(|| tool.rsplit("__").next().unwrap_or(tool).replace('_', " "), file_name);
                }
            }
            None if part["type"] == "tool_result" => {
                let texts = part["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).chain(part["content"].as_str());
                for (title, url) in texts.filter_map(page) {
                    if pages.insert(url.clone()) {
                        shots.push(Shot { at_ms: when(), origin: Origin::Page, title, source: Source::Link(url) });
                    }
                }
            }
            None => {}
        }
    }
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
        Source::Link(_) => None,
    }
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
            let path = std::env::temp_dir().join("AgentSignals").join(format!("picture-{at}.{end}"));
            std::fs::create_dir_all(path.parent()?).ok()?;
            std::fs::write(&path, bytes).ok()?;
            Some(path)
        }
        Source::Link(_) => None,
    }
}

fn load(source: &Source, side: i32) -> Option<Image> {
    let image = Image::from_encoded(Data::new_copy(&bytes(source)?))?;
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
    for _ in 0..2 {
        let shelf = shelf.clone();
        std::thread::spawn(move || {
            loop {
                let mut on = shelf.0.lock().unwrap();
                let (key, waker, id) = loop {
                    match on.wanted.pop() {
                        Some(next) => break next,
                        None => on = shelf.1.wait(on).unwrap(),
                    }
                };
                if on.ready.contains_key(&key) {
                    drop(on);
                    waker.invalidate(id, drawnui::Dirty::DRAW);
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
                waker.invalidate(id, drawnui::Dirty::DRAW);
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
    SHELF.1.notify_one();
    None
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
        let image = load(&shots[4].source, 10).unwrap();
        assert_eq!((image.width(), image.height()), (10, 5));
        std::fs::remove_file(path).unwrap();
    }
}
