//! What the user writes in a chat, typed into the session's own terminal: Claude Code takes it as the
//! user's words, which nothing that arrives through its inbox or hooks is to it. Only for the user's own
//! messages (`hub::send_from_user`), only while the prompt is empty.

use std::time::{Duration, Instant};

/// A terminal a session runs in.
pub trait Terminal {
    /// The lines it shows, top to bottom, and whether the cursor stands where a prompt's text begins
    /// (None: cannot tell).
    fn screen(&mut self) -> Result<(Vec<String>, Option<bool>), String>;
    /// Presses keys: text, and `\n` for a new line in the prompt.
    fn keys(&mut self, text: &str) -> Result<(), String>;
    fn enter(&mut self) -> Result<(), String>;
    /// Types a whole message, a few characters at a time. False: this terminal cannot, nothing was typed.
    fn write(&mut self, text: &str) -> Result<bool, String> {
        for part in text.chars().collect::<Vec<_>>().chunks(AT_ONCE) {
            self.keys(&part.iter().collect::<String>())?;
            std::thread::sleep(Duration::from_millis(12));
        }
        Ok(true)
    }

    /// Takes the last `count` characters before the cursor out again. False: this terminal cannot.
    fn erase(&mut self, _count: usize) -> Result<bool, String> {
        Ok(false)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    Sent,
    /// Not at an empty prompt (half a line stands there, a question is open): nothing was typed.
    NotNow,
    /// Typed, but the prompt does not show it as written: left there for the user, Enter not pressed.
    Stands,
}

/// Longer texts go through the mailbox.
// ponytail: about 4 s of key presses; measure before raising it.
pub const LONGEST: usize = 4000;

/// How many characters go at once: more in one go, and Claude Code takes them for a paste, which it
/// hands over with a note that somebody else may have written it.
const AT_ONCE: usize = 12;

/// What stands in Claude Code's prompt: the text after `❯` between the two lines around it. None when
/// the screen shows no prompt.
fn prompt(rows: &[String]) -> Option<String> {
    let rule = |s: &String| s.trim_start().starts_with("──");
    let end = rows.iter().rposition(rule)?;
    let start = rows[..end].iter().rposition(rule)?;
    let text = rows[start + 1..end].join("\n");
    Some(text.trim_start().strip_prefix('❯')?.trim().to_string())
}

/// The letters and digits a screen shows one cell each: what two texts are compared by.
fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() && (*c as u32) < 0x1100).collect()
}

/// Whether the prompt ends with what was typed, and, when it all fits, holds nothing else.
fn shows(prompt: &str, text: &str) -> bool {
    let (shown, typed) = (plain(prompt), plain(text));
    if typed.is_empty() {
        return !prompt.is_empty();
    }
    let tail: String = typed.chars().skip(typed.chars().count().saturating_sub(40)).collect();
    shown.ends_with(&tail) && typed.ends_with(&shown)
}

/// Whether the prompt shows `text` with `old` still behind it: that was no suggestion but a line of the
/// user's, with the cursor at its start.
fn before(prompt: &str, text: &str, old: &str) -> bool {
    let (shown, old) = (plain(prompt), plain(old));
    !old.is_empty() && shown.strip_suffix(&old).is_some_and(|rest| !rest.is_empty() && shows(rest, text))
}

fn until(terminal: &mut impl Terminal, wait: Duration, done: impl Fn(&str) -> bool) -> Result<bool, String> {
    let end = Instant::now() + wait;
    loop {
        if prompt(&terminal.screen()?.0).is_some_and(|p| done(&p)) {
            return Ok(true);
        }
        if Instant::now() >= end {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

pub fn send(terminal: &mut impl Terminal, text: &str) -> Result<Typed, String> {
    // Control characters would be keys of their own.
    let text: String = text.replace("\r\n", "\n").replace('\t', "    ").chars().filter(|c| *c == '\n' || !c.is_control()).collect();
    let text = text.trim();
    if text.is_empty() || text.chars().count() > LONGEST {
        return Ok(Typed::NotNow);
    }
    let (rows, at_start) = terminal.screen()?;
    // A grey suggestion stands in an empty prompt too, the cursor before it.
    let Some(old) = prompt(&rows).filter(|p| p.is_empty() || at_start == Some(true) && !plain(text).is_empty()) else {
        return Ok(Typed::NotNow);
    };
    // `!` and `?` are keys at the start of a prompt; a space at the end closes the list of files or
    // commands that Enter would pick from.
    let first = if text.starts_with(['!', '?', '#']) { " " } else { "" };
    let keys = format!("{first}{text} ");
    if !terminal.write(&keys)? {
        return Ok(Typed::NotNow);
    }
    until(terminal, Duration::from_secs(3), |p| shows(p, text) || before(p, text, &old))?;
    if !until(terminal, Duration::ZERO, |p| shows(p, text))? {
        let taken_back = until(terminal, Duration::ZERO, |p| before(p, text, &old))? && terminal.erase(keys.chars().count())?;
        return Ok(if taken_back { Typed::NotNow } else { Typed::Stands });
    }
    for _ in 0..2 {
        terminal.enter()?;
        if until(terminal, Duration::from_millis(1200), |p| !shows(p, text))? {
            return Ok(Typed::Sent);
        }
        // The prompt is gone: the message went, and what is open now (a permission request) is not
        // for another Enter.
        if !until(terminal, Duration::ZERO, |p| shows(p, text))? {
            return Ok(Typed::Sent);
        }
    }
    Ok(Typed::Stands)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A prompt that takes keys; `deaf`: it loses them. `sent`: what Enter handed over.
    #[derive(Default)]
    struct Fake {
        text: String,
        sent: Vec<String>,
        suggestion: &'static str,
        dialog: bool,
        deaf: bool,
        slow: u32,
        /// Enter opens a question at once.
        asks: bool,
        enters: u32,
        /// The user's own line behind the cursor.
        behind: &'static str,
    }

    impl Terminal for Fake {
        fn screen(&mut self) -> Result<(Vec<String>, Option<bool>), String> {
            let shown = if self.text.is_empty() { self.suggestion } else { &self.text };
            let shown = format!("{shown}{}", self.behind);
            let rule = "─".repeat(20);
            let mut rows = vec!["● Done.".to_string(), rule.clone()];
            if self.dialog {
                rows = vec!["Do you want to proceed?".into(), "❯ 1. Yes".into(), "  2. No".into()];
            } else {
                rows.extend(format!("❯\u{a0}{shown}").lines().map(String::from));
                rows.extend([rule, "  ⏵⏵ auto mode on".into()]);
            }
            Ok((rows, Some(self.text.is_empty())))
        }

        fn keys(&mut self, text: &str) -> Result<(), String> {
            if !self.deaf {
                self.text.push_str(text);
            }
            Ok(())
        }

        fn erase(&mut self, count: usize) -> Result<bool, String> {
            let left = self.text.chars().count().saturating_sub(count);
            self.text = self.text.chars().take(left).collect();
            Ok(true)
        }

        fn enter(&mut self) -> Result<(), String> {
            self.enters += 1;
            self.dialog = self.asks;
            if self.slow > 0 {
                self.slow -= 1;
                return Ok(());
            }
            self.sent.push(std::mem::take(&mut self.text));
            Ok(())
        }
    }

    #[test]
    fn types_only_into_an_empty_prompt() {
        let text = "Ship it, please.\nAll of it: 8 files";
        let mut t = Fake::default();
        assert_eq!(send(&mut t, text), Ok(Typed::Sent));
        assert_eq!(t.sent, [format!("{text} ")]);
        let mut t = Fake { suggestion: "run the tests", ..Default::default() };
        assert_eq!(send(&mut t, "!!! stop"), Ok(Typed::Sent));
        assert_eq!(t.sent, [" !!! stop "]);
        // Enter that the prompt did not take is pressed once more.
        let mut t = Fake { slow: 1, ..Default::default() };
        assert_eq!(send(&mut t, "да"), Ok(Typed::Sent));
        // A question that opens right after the message gets no Enter.
        let mut t = Fake { asks: true, ..Default::default() };
        assert_eq!((send(&mut t, text), t.enters), (Ok(Typed::Sent), 1));
        // Half a line of the user's own, a question, a text too long: nothing is typed.
        let mut t = Fake { text: "half a li".into(), ..Default::default() };
        assert_eq!(send(&mut t, text), Ok(Typed::NotNow));
        assert_eq!((t.text.as_str(), t.sent.len()), ("half a li", 0));
        // The same with the cursor moved to its start: what was typed is taken out again.
        for words in [text, "🙂"] {
            let mut t = Fake { behind: "half a line", ..Default::default() };
            assert_eq!((send(&mut t, words), t.text.as_str(), t.enters), (Ok(Typed::NotNow), "", 0));
        }
        let mut t = Fake { dialog: true, ..Default::default() };
        assert_eq!(send(&mut t, "1"), Ok(Typed::NotNow));
        assert_eq!(send(&mut Fake::default(), &"a".repeat(LONGEST + 1)), Ok(Typed::NotNow));
        // Enter is never pressed on something else than the message.
        let mut t = Fake { deaf: true, ..Default::default() };
        assert_eq!(send(&mut t, text), Ok(Typed::Stands));
        assert_eq!(t.sent.len(), 0);
        assert!(!shows("Ship it mine", "Ship it") && !shows("mine Ship it", "Ship it"));
    }
}
