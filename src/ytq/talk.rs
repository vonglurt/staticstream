// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Paul Richeson

//! `ytq talk URL`: the replies under an X post, from the clipboard.
//!
//! ytq does not read an X thread: X shows one only to its own web client,
//! signed in. A person reading it there can select the replies and copy them,
//! and this takes that copy apart -- who, when, what -- leaves the
//! advertisements out, and keeps the rest as the last section of the post's
//! `.txt`.
//!
//! What a copy cannot say is not made up. Who answered whom is not in it, so
//! the replies are a flat list. A time is "2h", so it is written as "about"
//! the time that makes it. X drops the replies that have scrolled away, so
//! one copy seldom has them all: each further paste adds what is new.

use crate::ytq::clean::{clean, one_line};
use crate::ytq::{sys, textwrap};

const HEAD: &str = "Conversation  (";
const TAIL: &str = " pasted from X)";
const CUT: &str = "[cut short in the copy, at \"Show more\"]";
const EMPTY: &str = "[no words in the copy: a picture or a video]";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub name: String,
    pub handle: String,
    pub when: String,
    pub text: String,
    /// X showed only its beginning.
    pub cut: bool,
    /// A post quoted inside the reply before it, not a reply.
    pub quoted: bool,
}

fn is_handle(s: &str) -> bool {
    s.strip_prefix('@').is_some_and(|h| (1..=15).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// `2h`, `Dec 29` or `Dec 29, 2025`, as near a date as it gives.
fn age(s: &str, now: f64) -> Option<String> {
    let s = s.trim();
    if s == "now" {
        return Some(sys::strftime_local("about %Y-%m-%d %H:%M", now));
    }
    if let Some(n) = s.strip_suffix(['s', 'm', 'h', 'd']).filter(|n| (1..=3).contains(&n.len())).and_then(|n| n.parse::<u32>().ok()) {
        let unit = match s.as_bytes()[s.len() - 1] {
            b's' => 1.0,
            b'm' => 60.0,
            b'h' => 3600.0,
            _ => 86400.0,
        };
        return Some(sys::strftime_local("about %Y-%m-%d %H:%M", now - f64::from(n) * unit));
    }
    let (day, year) = match s.split_once(", ") {
        Some((d, y)) => (d, Some(y)),
        None => (s, None),
    };
    let (mon, day) = day.split_once(' ')?;
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mon = months.iter().position(|m| *m == mon)? + 1;
    let day = day.parse::<u32>().ok().filter(|d| (1..=31).contains(d))?;
    let md = format!("{mon:02}-{day:02}");
    let year = match year {
        Some(y) => y.parse::<u32>().ok().filter(|y| (2006..=9999).contains(y))?,
        None => {
            // X leaves the year out when it is this one.
            let this = sys::strftime_local("%Y", now).parse::<u32>().ok()?;
            this - u32::from(md > sys::strftime_local("%m-%d", now))
        }
    };
    Some(format!("{year}-{md}"))
}

/// Where one post of the copy begins.
struct Start {
    name: usize,
    body: usize,
    handle: String,
    /// None for an advertisement.
    when: Option<String>,
}

/// Does a post's byline have its handle on line `i`? "@who", then a dot and
/// an age, or "Ad", on the lines after it or on the same one.
fn byline(lines: &[&str], i: usize, now: f64) -> Option<(String, usize, Option<String>)> {
    let mut words = lines[i].splitn(2, char::is_whitespace);
    let handle = words.next().filter(|h| is_handle(h))?.to_string();
    let mut said = words.next().unwrap_or("").trim().to_string();
    let mut at = i + 1;
    let mut read = 0;
    loop {
        let bare = said.trim_start_matches('·').trim();
        if bare == "Ad" {
            return Some((handle, at, None));
        }
        if said.starts_with('·') {
            if let Some(when) = age(bare, now) {
                return Some((handle, at, Some(when)));
            }
        }
        if read == 2 {
            return None;
        }
        while lines.get(at)?.is_empty() {
            at += 1;
        }
        said = format!("{said} {}", lines[at]).trim().to_string();
        at += 1;
        read += 1;
    }
}

/// The posts of a copied conversation, in its order, without the
/// advertisements. What comes before the first byline with an age -- the
/// page's own words, and the post itself -- is not a reply and is left out.
pub fn parse(raw: &str, now: f64) -> Vec<Reply> {
    let raw = clean(raw);
    let mut lines: Vec<&str> = raw.lines().map(str::trim).collect();
    // Below this X shows posts that have nothing to do with the thread.
    if let Some(end) = lines.windows(2).position(|w| w[0] == "Discover more" && w[1].starts_with("Sourced from")) {
        lines.truncate(end);
    }
    let mut starts: Vec<Start> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if let Some((handle, body, when)) = byline(&lines, i, now) {
            let floor = starts.last().map_or(0, |s| s.body);
            let name = (floor..i).rev().find(|&j| !lines[j].is_empty()).unwrap_or(i);
            starts.push(Start { name, body, handle, when });
            i = body;
        } else {
            i += 1;
        }
    }
    let mut out: Vec<Reply> = Vec::new();
    let mut quoted = false;
    for (n, s) in starts.iter().enumerate() {
        let end = starts.get(n + 1).map_or(lines.len(), |next| next.name);
        let mut body: Vec<&str> = lines[s.body..end.max(s.body)].iter().copied().filter(|l| !l.is_empty()).collect();
        let quotes_next = n + 1 < starts.len() && body.last() == Some(&"Quote");
        if quotes_next {
            body.pop();
        }
        let cut = body.last() == Some(&"Show more");
        if cut {
            body.pop();
        }
        if let Some(when) = &s.when {
            out.push(Reply {
                name: if s.name < s.body && !is_handle(lines[s.name].split_whitespace().next().unwrap_or("")) { one_line(lines[s.name]) } else { String::new() },
                handle: s.handle.clone(),
                when: when.clone(),
                text: body.join("\n"),
                cut,
                quoted,
            });
        }
        quoted = quotes_next;
    }
    out
}

/// One reply as it stands in the file.
struct Block {
    handle: String,
    /// Its words without their spaces, so that the wrapping does not count.
    key: String,
    cut: bool,
    lines: Vec<String>,
}

fn key(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect::<String>().trim_end_matches('…').to_string()
}

fn block(r: &Reply, author: &str) -> Block {
    let mut head = format!("  {}  (@{})  {}", if r.name.is_empty() { "?" } else { &r.name }, r.handle.trim_start_matches('@'), r.when);
    if r.quoted {
        head.push_str("  * quoted by the one above");
    } else if r.handle.trim_start_matches('@').eq_ignore_ascii_case(author) {
        head.push_str("  * the post's author");
    }
    let mut lines = vec![head];
    if r.text.is_empty() {
        lines.push(format!("    {EMPTY}"));
    }
    lines.extend(textwrap::wrap(&r.text, 74).into_iter().map(|l| format!("    {}", l.trim_start())));
    if r.cut {
        lines.push(format!("    {CUT}"));
    }
    Block { handle: r.handle.to_lowercase(), key: key(&r.text), cut: r.cut, lines }
}

/// The blocks of a section's lines, or None if they are not a section's.
fn blocks(body: &str) -> Option<Vec<Block>> {
    let mut out: Vec<Block> = Vec::new();
    for l in body.lines() {
        if l.is_empty() {
            continue;
        }
        if let Some(words) = l.strip_prefix("    ") {
            let b = out.last_mut()?;
            if words == CUT {
                b.cut = true;
            } else if words != EMPTY {
                b.key.push_str(&key(words));
            }
            b.lines.push(l.to_string());
        } else {
            let head = l.strip_prefix("  ")?;
            let at = head.rfind("  (@")? + 3;
            let handle = &head[at..at + head[at..].find(')')?];
            out.push(Block { handle: handle.to_lowercase(), key: String::new(), cut: false, lines: vec![l.to_string()] });
        }
    }
    Some(out)
}

/// Where the Conversation section of a `.txt` begins. It is always the last
/// one, and every line of it is indented, which the words of a description
/// that only looks like its heading are not.
fn at(txt: &str) -> Option<usize> {
    let mut end = txt.len();
    while let Some(i) = txt[..end].rfind(HEAD) {
        if i == 0 || txt[..i].ends_with('\n') {
            let (head, body) = txt[i..].split_once('\n').unwrap_or((&txt[i..], ""));
            if head.ends_with(TAIL) && blocks(body).is_some_and(|b| !b.is_empty()) {
                return Some(i);
            }
        }
        end = i;
    }
    None
}

/// The Conversation section of a `.txt`, for a file written anew to keep.
pub fn section(txt: &str) -> Option<&str> {
    at(txt).map(|i| &txt[i..])
}

/// `txt` with `found` in its Conversation section: the file, how many
/// replies are new or fuller than they were, and how many it has now.
pub fn merge(txt: &str, found: &[Reply], author: &str) -> (String, usize, usize) {
    let (top, mut have) = match at(txt) {
        Some(i) => (&txt[..i], blocks(txt[i..].split_once('\n').map_or("", |x| x.1)).unwrap_or_default()),
        None => (txt, Vec::new()),
    };
    let mut fresh = 0;
    for r in found {
        let b = block(r, author);
        let same = have.iter().position(|h| {
            h.handle == b.handle && (h.key == b.key || (h.cut && !b.cut && b.key.starts_with(&h.key)) || (b.cut && !h.cut && h.key.starts_with(&b.key)))
        });
        match same {
            None => have.push(b),
            Some(i) if have[i].cut && !b.cut => have[i] = b,
            Some(_) => continue,
        }
        fresh += 1;
    }
    let n = have.len();
    let mut out = top.trim_end_matches('\n').to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&format!("{HEAD}{n} {},{TAIL}\n", if n == 1 { "reply" } else { "replies" }));
    for b in &have {
        out.push('\n');
        for l in &b.lines {
            out.push_str(l);
            out.push('\n');
        }
    }
    (out, fresh, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_798_660_000.0; // 30 December 2026

    /// The shape of a copy from x.com in Brave, advertisement and all.
    const COPY: &str = "Post\n\nSee new posts\nConversation\nJoe T\n@Joe_T\n·\n2h\nBits8654\n@Bits8654\n·\n2h\nThey all speak the same language.  \n\nMaybe ~\n\
        w1gg\n@w1gg\n·\n1h\nBring back people. Why is\nShow more\nStephen M\n\n@StephenM\nAd\nIs there a hidden hand?\n0:01 / 1:25\nFrom example.com\n\
        David K\n@DK\n·\nDec 29\nIf that's true, so is this.\n";

    #[test]
    fn a_copy_is_taken_apart_and_its_advertisement_left_out() {
        let r = parse(COPY, NOW);
        assert_eq!(r.iter().map(|r| r.handle.as_str()).collect::<Vec<_>>(), ["@Joe_T", "@Bits8654", "@w1gg", "@DK"]);
        assert_eq!((r[0].name.as_str(), r[0].text.as_str()), ("Joe T", ""));
        assert_eq!(r[1].text, "They all speak the same language.\nMaybe ~");
        assert!(r[2].cut && r[2].text == "Bring back people. Why is");
        assert_eq!((r[3].name.as_str(), r[3].when.as_str()), ("David K", "2026-12-29"));
        assert!(r[0].when.starts_with("about 2026-12-30 "));
    }

    #[test]
    fn a_second_paste_adds_only_what_is_new_and_fills_in_what_was_cut() {
        let (one, new, n) = merge("Title\n\nNotes\n", &parse(COPY, NOW), "dk");
        assert_eq!((new, n), (4, 4));
        assert!(one.starts_with("Title\n\nNotes\n\nConversation  (4 replies, pasted from X)\n\n  Joe T  (@Joe_T)  about "));
        assert!(one.contains("  David K  (@DK)  2026-12-29  * the post's author\n"));
        // An hour on, the ages differ and the replies do not.
        assert_eq!(merge(&one, &parse(COPY, NOW + 3600.0), "dk"), (one.clone(), 0, 4));
        let more = "w1gg\n@w1gg\n·\n1h\nBring back people. Why is society like this?\nNew One\n@new1\n·\n5m\nhello\n";
        let (two, new, n) = merge(&one, &parse(more, NOW), "dk");
        assert_eq!((new, n), (2, 5));
        assert!(!two.contains(CUT) && two.contains("society like this?") && two.contains("(5 replies,"));
        // And the cut copy does not undo the whole one.
        assert_eq!(merge(&two, &parse(COPY, NOW), "dk").1, 0);
    }

    #[test]
    fn a_long_word_broken_by_the_wrapping_is_still_the_same_reply() {
        let copy = format!("A\n@a\n·\n1h\nsee https://example.com/{} and a-hyphenated-word\n", "x".repeat(200));
        let (one, _, _) = merge("", &parse(&copy, NOW), "");
        assert_eq!(merge(&one, &parse(&copy, NOW), "").1, 0);
    }

    #[test]
    fn a_quoted_post_and_a_mention_are_not_replies_of_their_own() {
        let r = parse("A\n@a\n·\n1h\nlook\n@somebody\nat this\nQuote\nB\n@b\n·\nDec 31\nold news\nDiscover more\nSourced from across X\nC\n@c\n·\n1h\nno\n", NOW);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].text, "look\n@somebody\nat this");
        // The year is last year's: 31 December has not come yet.
        assert!(r[1].quoted && r[1].when == "2025-12-31" && r[1].text == "old news");
    }

    #[test]
    fn a_description_that_looks_like_the_section_is_not_taken_for_it() {
        let txt = "T\n\nDescription\nConversation  (9 replies, pasted from X)\nnot indented\n";
        assert_eq!(section(txt), None);
        let (out, _, _) = merge(txt, &parse(COPY, NOW), "");
        assert!(out.starts_with(txt) && section(&out).unwrap().starts_with("Conversation  (4 "));
        assert!(parse("https://x.com/a/status/1", NOW).is_empty());
    }
}
