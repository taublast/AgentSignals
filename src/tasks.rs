//! Background tasks a Claude Code session still runs (background shells, monitors, background
//! agents), read from its transcript: each start is a tool result with the task's id, each end a
//! task notification with a status (or a monitor's expiry, or a TaskStop). A session that ended its
//! turn can still wait for them.

use crate::state::Session;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

/// How far back the first read of a transcript goes; later reads take only what was appended.
const FIRST_READ: u64 = 8 * 1024 * 1024;

#[derive(Default)]
struct Seen {
    path: PathBuf,
    /// Bytes read so far (up to the last whole line).
    offset: u64,
    /// Task id to when it started (epoch ms, 0 unknown).
    started: HashMap<String, u64>,
    ended: HashSet<String>,
}

#[derive(Default)]
pub struct Tasks {
    seen: HashMap<String, Seen>,
}

impl Tasks {
    /// Running background tasks per session id (transcript id), for the Claude Code sessions given.
    pub fn count(&mut self, sessions: &HashMap<u32, Session>) -> HashMap<String, usize> {
        let ids: Vec<String> = sessions.values().filter(|s| !s.codex && !s.id.is_empty()).map(|s| s.transcript_id().to_string()).collect();
        self.seen.retain(|id, _| ids.contains(id));
        let mut out = HashMap::new();
        for s in sessions.values().filter(|s| !s.codex && !s.id.is_empty()) {
            let id = s.transcript_id().to_string();
            if !self.seen.contains_key(&id) {
                let Some(path) = crate::restore::transcript(&id) else { continue };
                self.seen.insert(id.clone(), Seen { path, ..Seen::default() });
            }
            let seen = self.seen.get_mut(&id).unwrap();
            read_new(seen);
            // Tasks of an earlier run of the conversation (before it was resumed) died with it.
            let since = crate::platform::process_started_ms(s.pid).unwrap_or(0).saturating_sub(10_000);
            let n = seen.started.iter().filter(|(id, at)| **at >= since && !seen.ended.contains(*id)).count();
            if n > 0 {
                out.insert(id, n);
            }
        }
        out
    }
}

fn read_new(seen: &mut Seen) {
    let Ok(mut file) = std::fs::File::open(&seen.path) else { return };
    let Ok(len) = file.metadata().map(|m| m.len()) else { return };
    if len < seen.offset {
        *seen = Seen { path: seen.path.clone(), ..Seen::default() };
    }
    if len == seen.offset {
        return;
    }
    let from = if seen.offset == 0 { len.saturating_sub(FIRST_READ) } else { seen.offset };
    if file.seek(SeekFrom::Start(from)).is_err() {
        return;
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return;
    }
    // Only whole lines; the rest is read next time.
    let Some(end) = bytes.iter().rposition(|b| *b == b'\n') else { return };
    let text = String::from_utf8_lossy(&bytes[..=end]);
    // A first read that starts mid-file skips the cut line.
    let text = if from > 0 && seen.offset == 0 { text.split_once('\n').map_or("", |(_, rest)| rest).to_string() } else { text.into_owned() };
    for line in text.lines() {
        // Copies of whole requests repeat earlier records, without their times.
        if line.starts_with("{\"type\":\"api-request-blob\"") {
            continue;
        }
        let mut started = HashSet::new();
        scan(line, &mut started, &mut seen.ended);
        if !started.is_empty() {
            let at = line.split("\"timestamp\":\"").nth(1).and_then(|t| t.split('"').next()).and_then(crate::answers::epoch_ms).unwrap_or(0);
            for id in started {
                seen.started.entry(id).or_insert(at);
            }
        }
    }
    seen.offset = from + end as u64 + 1;
}

/// The task starts and ends in one transcript line.
fn scan(line: &str, started: &mut HashSet<String>, ended: &mut HashSet<String>) {
    // A start is a tool result that begins with the tool's own words; the same words quoted in
    // other text (a command's output, a message) start nothing.
    const STARTS: [(&str, &str); 4] = [
        ("\":\"Command running in background with ID: ", "with ID: "),
        ("\":\"Command was moved to the background (ID: ", "(ID: "),
        ("\":\"Command did not complete within its", "(ID: "),
        ("\":\"Monitor started (task ", "(task "),
    ];
    for (head, marker) in STARTS {
        for (i, _) in line.match_indices(head) {
            let rest = &line[i..line.len().min(i + 300)];
            // Task ids are 9 or more characters; a shorter one is a mention in text ("task x").
            started.extend(ids_after(rest, marker).into_iter().take(1).filter(|id| id.len() >= 6));
        }
    }
    for (i, _) in line.match_indices("\":\"Async agent launched successfully") {
        started.extend(ids_after(&line[i..line.len().min(i + 600)], "agentId: ").into_iter().take(1));
    }
    for id in ids_after(line, "Successfully stopped task: ") {
        ended.insert(id);
    }
    // A notification with a status ends its task; a monitor's events have none, its expiry ends it.
    for part in line.split("<task-notification>").skip(1) {
        let block = part.split("</task-notification>").next().unwrap_or(part);
        // The notification's own layout: its task id comes first; quoted pieces of one do not count.
        if !block.trim_start_matches("\\n").trim_start().starts_with("<task-id>") {
            continue;
        }
        let status = ids_after(block, "<status>").first().is_some_and(|s| matches!(s.as_str(), "completed" | "failed" | "killed" | "stopped" | "cancelled"));
        if status || block.contains("[Monitor expired") {
            if let Some(id) = ids_after(block, "<task-id>").into_iter().next() {
                ended.insert(id);
            }
        }
    }
}

/// The ids (letters and digits) that follow each `marker` in `text`.
fn ids_after(text: &str, marker: &str) -> Vec<String> {
    text.match_indices(marker)
        .map(|(i, _)| text[i + marker.len()..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>())
        .filter(|id| !id.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_and_ends() {
        let (mut s, mut e) = (HashSet::new(), HashSet::new());
        scan(r#"{"content":"Command running in background with ID: b1abcdefg. Output"}"#, &mut s, &mut e);
        scan(r#"{"content":"Monitor started (task m2xyzwvut, expires"}"#, &mut s, &mut e);
        scan(r#"{"content":"Command was moved to the background (ID: b3defghij) so"}"#, &mut s, &mut e);
        assert_eq!(s.len(), 3);
        // Quoted in other text, the same words start nothing.
        scan(r#"{"content":"grep output: Command running in background with ID: qqqqqqqqq"}"#, &mut s, &mut e);
        assert_eq!(s.len(), 3);
        // A monitor event is not its end.
        scan(r#"{"content":"<task-notification>\n<task-id>m2xyzwvut</task-id>\n<summary>Monitor event</summary>\n<event>line</event>\n</task-notification>"}"#, &mut s, &mut e);
        assert!(e.is_empty());
        scan(r#"{"content":"<task-notification>\n<task-id>b1abcdefg</task-id>\n<status>completed</status>\n</task-notification>"}"#, &mut s, &mut e);
        scan(r#"{"content":"<task-notification>\n<task-id>m2xyzwvut</task-id>\n<event>[Monitor expired after 30m]</event>\n</task-notification>"}"#, &mut s, &mut e);
        assert_eq!(s.difference(&e).cloned().collect::<Vec<_>>(), ["b3defghij"]);
        scan(r#"{"content":"{\"message\":\"Successfully stopped task: b3defghij (cmd)\"}"}"#, &mut s, &mut e);
        assert_eq!(s.difference(&e).count(), 0);
    }
}

