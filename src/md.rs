//! The agents' texts, written in markdown: whole and formatted, or their first words without the marks.

use super::*;

/// What people and agents write is lighter than the window's own words. Dark text on a light page is
/// thinner already: there it stays as it is.
pub fn font() -> &'static str {
    if theme::is_dark() { "Chat" } else { "Default" }
}

/// A formatted text in the window's colors; its web links open in the browser.
pub fn rich(size: i32) -> Build<SkiaRichLabel> {
    SkiaRichLabel::new("")
        .font_family(font())
        .font_size(size)
        .text_color(hex(pal().answer))
        .paragraph_spacing(0.45)
        .heading_text_color(hex(pal().text))
        .code_text_color(hex(pal().text))
        .code_background_color(hex(pal().border))
        .code_block_background_color(hex(pal().border))
        .link_color(hex(pal().accent))
        // Another agent wrote it: only the web, never a file or a program.
        .on_link_tapped(|_me, _app: &mut App, _cx, url| {
            if url.starts_with("https://") || url.starts_with("http://") {
                platform::open_url(url);
            }
        })
}

/// The text for `rich`: Windows paths keep their backslashes, names their underscores and lists
/// their numbers. Code stays as it is.
pub fn source(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    let mut code = false;
    for line in text.split_inclusive('\n') {
        let fence = line.trim_start().starts_with("```");
        if fence || code {
            code ^= fence;
            out.push_str(line);
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let start = chars.iter().take_while(|c| c.is_whitespace()).count();
        let number = start + chars[start..].iter().take_while(|c| c.is_ascii_digit()).count();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            let next = chars.get(i + 1).copied().unwrap_or(' ');
            if c == '`' && let Some(n) = chars[i + 1..].iter().position(|c| *c == '`') {
                out.extend(&chars[i..=i + 1 + n]);
                i += n + 2;
                continue;
            }
            let escape = match c {
                '\\' if "*_`[]#~|".contains(next) => {
                    out.extend([c, next]);
                    i += 2;
                    continue;
                }
                '\\' => true,
                '.' | ')' => i == number && number > start && next.is_whitespace(),
                '_' => {
                    let before = chars[..i].iter().rev().find(|c| **c != '_');
                    let after = chars[i..].iter().find(|c| **c != '_');
                    before.is_some_and(|c| c.is_alphanumeric()) && after.is_some_and(|c| c.is_alphanumeric())
                }
                _ => false,
            };
            if escape {
                out.push('\\');
            }
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Its first words in one line, without the marks.
pub fn gist(text: &str, words: usize) -> String {
    let marks = |w: &&str| !w.chars().all(|c| c == '#') && !w.starts_with("```");
    text.split_whitespace().filter(marks).take(words).collect::<Vec<_>>().join(" ").replace("**", "").replace('`', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_agents_wrote() {
        for (text, wanted) in [
            (r"See C:\Users\.claude\a and \\pc\x", r"See C:\\Users\\.claude\\a and \\\\pc\\x"),
            ("save_page_2 and _soft_ words", r"save\_page\_2 and _soft_ words"),
            ("2. Second\n\n10) Tenth, 1.5 x", "2\\. Second\n\n10\\) Tenth, 1.5 x"),
            (r"`C:\a_b_c` stays, \*so does this\*", r"`C:\a_b_c` stays, \*so does this\*"),
            ("```\nC:\\a_b\n1. x\n```\na_b", "```\nC:\\a_b\n1. x\n```\na\\_b"),
            ("an open ` mark in C:\\é", "an open ` mark in C:\\\\é"),
        ] {
            assert_eq!(source(text), wanted);
        }
        assert_eq!(gist("## Done\n\n**Open:** run `a b` now", 5), "Done Open: run a b");
    }
}
