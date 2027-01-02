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

/// The text for `rich`: Windows paths keep their backslashes (`\.` is an escape in markdown). Code
/// stays as it is, and so do escapes of markdown's own marks.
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
        let mut rest = line;
        while let Some(c) = rest.chars().next() {
            let mut taken = c.len_utf8();
            let next = rest[taken..].chars().next().unwrap_or(' ');
            if c == '`' && let Some(end) = rest[1..].find('`') {
                taken += end + 1;
            } else if c == '\\' && "*_`[]#~|".contains(next) {
                taken += 1;
            } else if c == '\\' && next.is_ascii_punctuation() {
                out.push(c);
            }
            out.push_str(&rest[..taken]);
            rest = &rest[taken..];
        }
    }
    out
}

/// Its first words in one line, without the marks.
pub fn gist(text: &str, words: usize) -> String {
    let marks = |w: &&str| !w.chars().all(|c| c == '#') && !w.starts_with("```");
    text.split_whitespace().filter(marks).take(words).collect::<Vec<_>>().join(" ").replace("**", "").replace('`', "")
}

/// Its first words as one paragraph that keeps what is bold: for `rich`.
pub fn lead(text: &str, words: usize) -> String {
    let marks = |w: &&str| !w.chars().all(|c| "#|-:>".contains(c));
    // Blocks of code stay out.
    let mut all = text.split("```").step_by(2).flat_map(str::split_whitespace).filter(marks);
    let mut lead = all.by_ref().take(words).collect::<Vec<_>>().join(" ");
    for mark in ["**", "`"] {
        if lead.matches(mark).count() % 2 == 1 {
            lead.push_str(mark);
        }
    }
    if all.next().is_some() {
        lead.push('…');
    }
    source(&lead)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_agents_wrote() {
        for (text, wanted) in [
            (r"See C:\Users\.claude\a and \\pc\x", r"See C:\Users\\.claude\a and \\\pc\x"),
            ("save_page_2, 2. Second", "save_page_2, 2. Second"),
            (r"`C:\.a_b` stays, \*so does this\*", r"`C:\.a_b` stays, \*so does this\*"),
            ("```\nC:\\.a\n```\nC:\\.a", "```\nC:\\.a\n```\nC:\\\\.a"),
            ("an open ` mark in C:\\.é", "an open ` mark in C:\\\\.é"),
        ] {
            assert_eq!(source(text), wanted);
        }
        assert_eq!(lead("## Done\n```\nls\n```\n**Open now:** run `a b`\n| x | y |\n|---|---|", 3), "Done **Open now:**…");
        assert_eq!(lead("**Open now** it is", 1), "**Open**…");
        assert_eq!(gist("## Done\n\n**Open:** run `a b` now", 5), "Done Open: run a b");
    }
}
