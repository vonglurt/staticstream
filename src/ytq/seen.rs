// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Paul Richeson

//! What a post said when it was queued.
//!
//! The check that lets a link into the queue has read the post already, and
//! the download may be a night away. A post deleted in between used to leave
//! nothing; now its words are kept from the check, in `posts/` beside the
//! queue, and a download that fails for good writes them out as the `.txt`
//! the post would have had. A download that succeeds removes them.

use std::path::PathBuf;

use crate::format::json::{self, Value};
use crate::ytq::urls::{is_reddit_post, x_post_id};
use crate::ytq::{sys, Paths};

/// How long an unused one is kept: the queue may be cleared without it.
const DAYS: u64 = 90;

/// The name a post's words are kept under, or None for a link that is not to
/// a post. A video site's page is not read for its words.
fn name(url: &str) -> Option<String> {
    if let Some(id) = x_post_id(url) {
        return Some(format!("x-{id}.json"));
    }
    if !is_reddit_post(url) {
        return None;
    }
    let id = url.split("/comments/").nth(1)?.split(['/', '?', '#']).next()?;
    Some(format!("reddit-{id}.json"))
}

pub fn is_post(url: &str) -> bool {
    name(url).is_some()
}

fn path(paths: &Paths, url: &str) -> Option<PathBuf> {
    Some(paths.queue.parent()?.join("posts").join(name(url)?))
}

/// Keep what the check read. `stem` is the name the download would have.
pub fn keep(paths: &Paths, url: &str, stem: &str, meta: Value) -> std::io::Result<()> {
    let Some(p) = path(paths, url) else { return Ok(()) };
    let dir = p.parent().expect("in posts/");
    std::fs::create_dir_all(dir)?;
    for old in std::fs::read_dir(dir)?.flatten() {
        let age = old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a.as_secs() > DAYS * 86400) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let v = Value::obj(vec![("stem", Value::str(stem)), ("read", Value::Num(sys::now())), ("meta", meta)]);
    std::fs::write(p, v.to_python_json(None))
}

/// What was kept: the stem, when it was read, and the post's fields.
pub fn get(paths: &Paths, url: &str) -> Option<(String, f64, Value)> {
    let v = json::parse_bytes(&std::fs::read(path(paths, url)?).ok()?).ok()?;
    let stem = v.get("stem")?.as_str().filter(|s| good_stem(s))?.to_string();
    Some((stem, v.get("read")?.as_num()?, v.get("meta")?.clone()))
}

/// Is `s` in the alphabet NAME_OPTS keeps? It becomes a file's name.
pub fn good_stem(s: &str) -> bool {
    !s.is_empty() && s.len() <= 240 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn drop(paths: &Paths, url: &str) {
    if let Some(p) = path(paths, url) {
        let _ = std::fs::remove_file(p);
    }
}
