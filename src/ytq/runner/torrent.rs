// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Paul Richeson

//! A `.torrent` link, downloaded by aria2c instead of yt-dlp.
//!
//! aria2c is run as yt-dlp is: one child at a time, in the foreground, read
//! line by line until it exits. There is no daemon and no RPC, so stopping,
//! pausing, `ytq status` and the window work as they do for a video. Torrents
//! run in a lane of their own, beside the video under way (`serve`).
//!
//! A torrent gets a folder of its own in DIR, named as the torrent names
//! itself, holding its files, the `.torrent`, and a `.txt` of what it is and
//! where each file came from. It is written straight there and never put
//! together in WORK: a torrent can be larger than the local disk, and aria2c
//! needs the partial files where it left them to resume.

use std::collections::HashSet;

use super::*;
use crate::ytq::clean::clean;
use crate::ytq::urls::{archive_item, html_unescape, percent_encode};

/// No honest .torrent is near this; the file is read whole.
const TORRENT_MAX: u64 = 64 << 20;
/// Give up on a torrent nobody has sent a byte of for this long.
const STALLED: &str = "1800";
const NO_ARIA2: &str = "aria2c is not installed, and a .torrent needs it: doas apk add aria2";

// ---- the .torrent ----------------------------------------------------------

/// A bencoded value.
#[derive(Debug)]
enum Ben {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<Ben>),
    Dict(Vec<(Vec<u8>, Ben)>),
}

impl Ben {
    fn get(&self, key: &str) -> Option<&Ben> {
        match self {
            Ben::Dict(m) => m.iter().find(|(k, _)| k == key.as_bytes()).map(|(_, v)| v),
            _ => None,
        }
    }

    fn text(&self) -> Option<String> {
        match self {
            Ben::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        }
    }

    fn size(&self) -> Option<u64> {
        match self {
            Ben::Int(n) => u64::try_from(*n).ok(),
            _ => None,
        }
    }

    fn list(&self) -> Option<&[Ben]> {
        match self {
            Ben::List(l) => Some(l),
            _ => None,
        }
    }
}

fn ben(b: &[u8], at: &mut usize, depth: usize) -> Option<Ben> {
    if depth > 32 {
        return None;
    }
    let until = |from: usize, end: u8| b.get(from..)?.iter().position(|&c| c == end).map(|n| from + n);
    match *b.get(*at)? {
        b'i' => {
            let end = until(*at, b'e')?;
            let n = std::str::from_utf8(&b[*at + 1..end]).ok()?.parse().ok()?;
            *at = end + 1;
            Some(Ben::Int(n))
        }
        b'l' => {
            *at += 1;
            let mut l = Vec::new();
            while *b.get(*at)? != b'e' {
                l.push(ben(b, at, depth + 1)?);
            }
            *at += 1;
            Some(Ben::List(l))
        }
        b'd' => {
            *at += 1;
            let mut m = Vec::new();
            while *b.get(*at)? != b'e' {
                let Ben::Bytes(k) = ben(b, at, depth + 1)? else { return None };
                m.push((k, ben(b, at, depth + 1)?));
            }
            *at += 1;
            Some(Ben::Dict(m))
        }
        b'0'..=b'9' => {
            let colon = until(*at, b':')?;
            let n: usize = std::str::from_utf8(&b[*at..colon]).ok()?.parse().ok()?;
            let end = (colon + 1).checked_add(n)?;
            let s = b.get(colon + 1..end)?.to_vec();
            *at = end;
            Some(Ben::Bytes(s))
        }
        _ => None,
    }
}

#[derive(Debug, PartialEq)]
struct Part {
    path: String,
    size: u64,
}

#[derive(Debug, PartialEq)]
struct Torrent {
    name: String,
    title: String,
    comment: String,
    created: Option<f64>,
    /// One file and no folder: aria2c is told the folder.
    single: bool,
    files: Vec<Part>,
    /// Filler that lines each file up with a piece (BEP 47). It has to be
    /// downloaded, a piece being checked whole, and is worth nothing after.
    pads: Vec<Part>,
}

/// One component of a path, and not a way out of the folder it is in.
fn component(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\0'])
}

impl Torrent {
    fn parse(b: &[u8]) -> Result<Torrent, String> {
        let mut at = 0;
        let t = ben(b, &mut at, 0).ok_or("it is not a .torrent file")?;
        let info = t.get("info").ok_or("the .torrent has no info in it")?;
        // aria2c prefers the .utf-8 spelling of both, so this has to.
        let name = info.get("name.utf-8").or_else(|| info.get("name")).and_then(Ben::text).ok_or("the .torrent has no name")?;
        if !component(&name) || name.starts_with('.') || name.chars().any(char::is_control) {
            return Err("the torrent's name is not one a folder may have".into());
        }
        let (mut files, mut pads) = (Vec::new(), Vec::new());
        let single = info.get("files").is_none();
        if single {
            let size = info.get("length").and_then(Ben::size).ok_or("the .torrent lists no files (a v2-only torrent, which aria2c cannot read?)")?;
            files.push(Part { path: name.clone(), size });
        } else {
            for f in info.get("files").and_then(Ben::list).ok_or("the .torrent's file list cannot be read")? {
                let parts: Option<Vec<String>> = f.get("path.utf-8").or_else(|| f.get("path")).and_then(Ben::list).map(|l| l.iter().filter_map(Ben::text).collect());
                let (Some(parts), Some(size)) = (parts, f.get("length").and_then(Ben::size)) else {
                    return Err("the .torrent's file list cannot be read".into());
                };
                if parts.is_empty() || !parts.iter().all(|p| component(p)) {
                    return Err("the .torrent names a file outside its own folder".into());
                }
                let pad = f.get("attr").and_then(Ben::text).is_some_and(|a| a.contains('p')) || parts[0] == ".____padding_file";
                let part = Part { path: parts.join("/"), size };
                if pad { pads.push(part) } else { files.push(part) }
            }
        }
        if files.is_empty() {
            return Err("the .torrent lists no files".into());
        }
        let line = |k: &str| t.get(k).and_then(Ben::text).map(|s| one_line(&s)).unwrap_or_default();
        let title = line("title");
        Ok(Torrent {
            title: if title.is_empty() { one_line(&name) } else { title },
            name,
            comment: t.get("comment").and_then(Ben::text).map(|s| clean(&s)).unwrap_or_default(),
            created: t.get("creation date").and_then(Ben::size).map(|n| n as f64),
            single,
            files,
            pads,
        })
    }

    fn read(path: &Path) -> Result<Torrent, String> {
        let size = fs::metadata(path).map_err(|e| format!("cannot read the .torrent: {e}"))?.len();
        if size > TORRENT_MAX {
            return Err(format!("{} is too large for a .torrent", fmt_size(size as f64)));
        }
        Torrent::parse(&fs::read(path).map_err(|e| format!("cannot read the .torrent: {e}"))?)
    }

    /// What there is to keep.
    fn size(&self) -> u64 {
        self.files.iter().fold(0, |n, f| n.saturating_add(f.size))
    }

    fn quality(&self) -> String {
        let n = self.files.len();
        format!("{n} file{} {}", if n == 1 { "" } else { "s" }, fmt_size(self.size() as f64))
    }

    /// `name` for a file of ytq's own in the folder, or another if the
    /// torrent has one called that.
    fn free_name(&self, stem: &str, ext: &str) -> String {
        let name = format!("{stem}.{ext}");
        if self.files.iter().any(|f| f.path.split('/').next().is_some_and(|p| p.eq_ignore_ascii_case(&name))) {
            format!("{stem}.ytq.{ext}")
        } else {
            name
        }
    }
}

// ---- aria2c ----------------------------------------------------------------

/// `[#2089b0 19922944B/58720256B(34%) CN:31 SD:6 DL:358000B UL:0B ETA:3m6s]`
/// into the live record. False when the line is something else.
fn progress(line: &str, live: &mut Value) -> bool {
    let Some(body) = line.strip_prefix("[#").and_then(|r| r.strip_suffix(']')) else { return false };
    let mut words = body.split(' ').skip(1);
    let bytes = |s: &str| s.strip_suffix('B').and_then(|n| n.parse::<f64>().ok());
    let Some((got, rest)) = words.next().and_then(|w| w.split_once('/')) else { return false };
    let Some((total, pct)) = rest.split_once('(') else { return false };
    let (Some(got), Some(total)) = (bytes(got), bytes(total)) else { return false };
    live.set("got_b", Value::Num(got));
    live.set("total_b", Value::Num(total));
    live.set("pct", Value::str(pct.trim_end_matches(')')));
    live.set("speed", Value::str("0 B/s"));
    live.set("eta", Value::str(""));
    for w in words {
        match w.split_once(':') {
            Some(("DL", v)) => live.set("speed", Value::str(format!("{}/s", fmt_size(bytes(v).unwrap_or(0.0))))),
            Some(("ETA", v)) => live.set("eta", Value::str(v)),
            _ => {}
        }
    }
    true
}

/// aria2c with nobody's configuration but this.
fn aria2c() -> Command {
    let mut c = Command::new("aria2c");
    c.args(["--no-conf=true", "--enable-color=false", "--file-allocation=none", "--summary-interval=0", "--auto-file-renaming=false"]);
    c
}

/// One small file over HTTP, never treated as a torrent to follow.
fn fetch(url: &str, to: &Path) -> Result<(), String> {
    let (Some(dir), Some(name)) = (to.parent(), to.file_name()) else { return Err("nowhere to put it".into()) };
    fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let mut c = aria2c();
    c.args(["--follow-torrent=false", "--allow-overwrite=true", "--max-tries=3", "--connect-timeout=20", "--timeout=30", "--console-log-level=error", "-d"]);
    c.arg(dir).arg("-o").arg(name).arg("--").arg(url);
    match run_timeout(&mut c, 120) {
        Ran::Done(0, _, _) => Ok(()),
        Ran::Done(code, out, err) => {
            let all = format!("{out}\n{err}");
            let why = all.lines().rev().find(|l| l.contains("errorCode=") || l.contains("[ERROR]")).map(one_line);
            Err(why.unwrap_or_else(|| format!("aria2c exited {code}")))
        }
        Ran::TimedOut => Err("timed out".into()),
        Ran::Failed(e) => Err(format!("aria2c: {e}")),
    }
}

// ---- the .txt --------------------------------------------------------------

/// archive.org's descriptions are HTML: the words, a line where a block or a
/// break ends one, and each link's address after its text.
fn plain(html: &str) -> String {
    let (mut out, mut rest, mut href) = (String::new(), html, None::<String>);
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            rest = &rest[i..];
            break;
        };
        let tag = &rest[i + 1..i + j];
        rest = &rest[i + j + 1..];
        let word = tag.split(|c: char| c.is_whitespace()).next().unwrap_or("").trim_end_matches('/').to_ascii_lowercase();
        match word.as_str() {
            "br" | "/div" | "/p" | "/li" => out.push('\n'),
            "a" => href = tag.split_once("href=\"").and_then(|(_, r)| r.split_once('"')).map(|(h, _)| h.to_string()),
            "/a" => {
                if let Some(h) = href.take() {
                    out.push_str(&format!(" ({h})"));
                }
            }
            _ => {}
        }
    }
    out.push_str(rest);
    let text = clean(&html_unescape(&out));
    let mut lines: Vec<&str> = Vec::new();
    for l in text.lines().map(str::trim) {
        if !(l.is_empty() && lines.last().map_or(true, |p| p.is_empty())) {
            lines.push(l);
        }
    }
    lines.join("\n").trim_end().to_string()
}

/// The .txt: what it is, where it is from, and every file with its link.
fn describe_torrent(t: &Torrent, url: &str, item: Option<&str>, meta: &Value, state: &str) -> String {
    let when = |n: f64| sys::strftime_local("%Y-%m-%d %H:%M:%S %z", n);
    // archive.org gives a field one value or a list of them.
    let field = |k: &str| match meta.get(k) {
        Some(Value::Arr(a)) => a.iter().filter_map(|v| v.as_str()).map(one_line).collect::<Vec<_>>().join(", "),
        Some(Value::Str(s)) => one_line(s),
        _ => String::new(),
    };
    let long = |k: &str| match meta.get(k) {
        Some(Value::Arr(a)) => a.iter().filter_map(|v| v.as_str()).map(plain).collect::<Vec<_>>().join("\n\n"),
        Some(Value::Str(s)) => plain(s),
        _ => String::new(),
    };
    let title = Some(field("title")).filter(|s| !s.is_empty()).unwrap_or_else(|| t.title.clone());
    let base = item.map(|id| format!("https://archive.org/download/{}", percent_encode(id)));
    let mut rows = vec![("Title", title.clone()), ("Creator", field("creator")), ("Date", field("date"))];
    if let Some(id) = item {
        rows.push(("Page", format!("https://archive.org/details/{}", percent_encode(id))));
    }
    rows.push(("Files", base.as_ref().map(|b| format!("{b}/")).unwrap_or_default()));
    rows.push(("Torrent", url.to_string()));
    rows.push(("Published", field("publicdate")));
    rows.push(("Made", t.created.map(when).unwrap_or_default()));
    rows.push(("Subjects", field("subject")));
    rows.push(("Collection", field("collection")));
    rows.push(("License", Some(field("licenseurl")).filter(|s| !s.is_empty()).unwrap_or_else(|| "not stated".into())));
    rows.push(("Contents", t.quality()));
    rows.push(("Status", state.to_string()));
    let mut out = format!("{title}\n\nNotes\n");
    for (k, v) in rows.iter().filter(|(_, v)| !v.is_empty()) {
        out.push_str(&format!("{:<12}{v}\n", format!("{k}:")));
    }
    let about = Some(long("description")).filter(|s| !s.is_empty()).unwrap_or_else(|| t.comment.trim().to_string());
    if !about.is_empty() {
        out.push_str(&format!("\nDescription\n{about}\n"));
    }
    out.push_str("\nFiles\n");
    let mut files: Vec<&Part> = t.files.iter().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    for f in files {
        out.push_str(&format!("{}  ({})\n", one_line(&f.path), fmt_size(f.size as f64)));
        if let Some(b) = &base {
            out.push_str(&format!("    {b}/{}\n", percent_encode(&f.path)));
        }
    }
    out
}

// ---- the runner ------------------------------------------------------------

impl Runner {
    /// Where the .torrent is kept between the check and the download's end.
    fn torrent_cache(&self, url: &str) -> PathBuf {
        let mut h = Sha256::new();
        h.update(url.as_bytes());
        self.paths.queue.with_file_name("torrents").join(format!("{}.torrent", &hex(&h.finish())[..24]))
    }

    /// `check()` for a torrent: fetch the .torrent, and say what is in it.
    pub(super) fn check_torrent(&self, url: &str) {
        let at = self.torrent_cache(url);
        let got = if which("aria2c").is_none() { Err(NO_ARIA2.to_string()) } else { fetch(url, &at).and_then(|()| Torrent::read(&at)) };
        match got {
            Ok(t) => {
                let title = first_chars(&t.title, 200);
                self.update(url, vec![("status", Value::str("queued")), ("title", Value::str(&title)), ("quality", Value::str(t.quality())), ("error", Value::str(""))]);
                self.log(&format!("queued {title} [torrent, {}] {url}", t.quality()));
            }
            Err(why) => {
                let _ = fs::remove_file(&at);
                self.update(url, vec![("status", Value::str("rejected")), ("error", Value::str(first_chars(&why, 300)))]);
                self.say(&format!("not downloadable: {url} -- {why}"), false);
            }
        }
    }

    /// `download()` for a torrent.
    pub(super) fn download_torrent(&self, it: &Value) -> End {
        let url = text(it, "url").to_string();
        let title = title_or_url(it).to_string();
        let attempts = number(it.get("attempts"));
        let started = sys::now();
        let mut live = Value::obj(vec![
            ("phase", Value::str("reading the .torrent")),
            ("torrent", Value::str("torrent")),
            ("since", Value::Num(started)),
            ("started", Value::Num(started)),
            ("pid", Value::num(std::process::id() as u64)),
        ]);
        self.update(&url, vec![("progress", Value::str("reading the .torrent")), ("live", live.clone())]);
        let over = |st: &str, why: &str| vec![("status", Value::str(st)), ("error", Value::str(first_chars(why, 300))), ("progress", Value::str("")), ("live", Value::Obj(Vec::new()))];
        let cache = self.torrent_cache(&url);
        let ready = self.prepare(&url, &cache);
        let (t, folder, own, note, meta, mut child, rd) = match ready {
            Ok(x) => x,
            Err(why) => {
                let _ = fs::remove_file(&cache);
                self.update(&url, over("failed", &why));
                self.say(&format!("failed: {title} -- {why}"), true);
                return End::Finished;
            }
        };
        let item = archive_item(&url);
        let pid = child.id();
        *self.torrent.lock().unwrap() = Current { pid: Some(pid), url: url.clone(), cookies: false, attempts: attempts - 1.0, phase: "downloading".into(), started };
        live.set("phase", Value::str("downloading"));
        live.set("torrent", Value::str(t.quality()));
        live.set("dest", Value::str(folder.to_string_lossy()));
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut r = BufReader::new(rd);
            let mut buf = Vec::new();
            while matches!(r.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
                if tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() {
                    break;
                }
                buf.clear();
            }
        });
        let (mut wrote, mut sampled, mut trouble, mut padding) = (0.0, started, String::new(), false);
        loop {
            if interrupted() {
                return End::Interrupted;
            }
            let raw = match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(l) => l,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            let line = one_line(&raw);
            if line.is_empty() {
                continue;
            }
            // archive.org serves every padding file as 8 MiB, whatever its
            // size, and aria2c refuses each: several lines a file, thousands
            // a torrent. Peers have the padding, so none of it is a failure.
            if line.contains("/.____padding_file/") || line.contains("Invalid range header. Request:") {
                if !padding {
                    padding = true;
                    self.log(&format!("{url}: the web server's padding files are not the torrent's; those pieces come from peers"));
                }
                continue;
            }
            let now = sys::now();
            if progress(&line, &mut live) {
                if now - sampled >= 30.0 {
                    sampled = now;
                    self.log(&format!("{url}: {}, {}", compact(&live), size_of(&live)));
                }
            } else {
                // Its first run ever has no DHT table to load, and says so as
                // an error; that is never why a download failed.
                if (line.contains("[ERROR]") || line.contains("errorCode=")) && !line.contains("DHT") {
                    trouble = line.clone();
                }
                live.set("last", Value::str(&line));
                self.log(&format!("{url}: aria2c: {line}"));
            }
            if now - wrote >= 1.0 {
                wrote = now;
                if self.update(&url, vec![("progress", Value::str(compact(&live))), ("live", live.clone())]).is_none() {
                    self.log(&format!("{url}: deleted from the queue while downloading; stopping aria2c"));
                    let _ = sys::kill_group(pid, sys::SIGTERM);
                }
            }
        }
        let rc = child.wait().map(|s| s.code().unwrap_or_else(|| -s.signal().unwrap_or(0))).unwrap_or(-1);
        let took = fmt_secs(sys::now() - started);
        {
            let mut cur = self.torrent.lock().unwrap();
            cur.pid = None;
            cur.url.clear();
        }
        if self.stop.load(Ordering::SeqCst) {
            self.log(&format!("{url}: stopped, {took} in; back in the queue, and the next run resumes it"));
            let mut back = over("queued", "");
            back.push(("attempts", Value::Num(attempts - 1.0)));
            self.update(&url, back);
            return End::Finished;
        }
        self.torrent.lock().unwrap().attempts = 0.0;
        self.log(&format!("{url}: aria2c exited {rc} after {took}"));
        // Its exit code is its word for it; the sizes are what is there.
        let root = if t.single { folder.clone() } else { own.clone() };
        let short = if rc == 0 { t.files.iter().filter(|f| fs::metadata(root.join(&f.path)).map_or(true, |m| m.len() != f.size)).count() } else { 0 };
        if rc != 0 || short > 0 {
            let why = if short > 0 {
                format!("{short} of {} files are missing or the wrong size", t.files.len())
            } else if trouble.is_empty() {
                format!("aria2c exited {rc}")
            } else {
                trouble
            };
            if attempts < 2.0 {
                self.update(&url, over("retry", &why));
                self.log(&format!("retry later: {url}: {why}"));
            } else if self.update(&url, over("failed", &why)).is_some() {
                self.say(&format!("failed: {title} -- {why}; what it has is kept, and 'ytq retry' resumes it"), true);
            }
            return End::Finished;
        }
        self.drop_pads(&url, &t, &root);
        let state = format!("complete, {}", sys::strftime_local("%Y-%m-%d %H:%M:%S %z", sys::now()));
        let mut also = " + notes";
        if let Err(e) = fs::write(&note, describe_torrent(&t, &url, item.as_deref(), &meta, &state)) {
            self.log(&format!("{url}: notes: none -- {e}"));
            also = " (no notes)";
        }
        let _ = fs::remove_file(&cache);
        if self.update(&url, vec![("status", Value::str("done")), ("file", Value::str(folder.to_string_lossy())), ("progress", Value::str("")), ("error", Value::str("")), ("live", Value::Obj(Vec::new()))]).is_some() {
            self.say(&format!("done: {} ({}){also}", t.name, t.quality()), false);
        }
        End::Finished
    }

    /// Everything before the first byte: the .torrent read, room for it, its
    /// folder with the .torrent and the .txt in it, and aria2c started.
    #[allow(clippy::type_complexity)]
    fn prepare(&self, url: &str, cache: &Path) -> Result<(Torrent, PathBuf, PathBuf, PathBuf, Value, std::process::Child, fs::File), String> {
        if which("aria2c").is_none() {
            return Err(NO_ARIA2.into());
        }
        if !cache.exists() {
            fetch(url, cache)?;
        }
        let t = Torrent::read(cache)?;
        let dir = PathBuf::from(self.setting("DIR"));
        let stem = if t.single { splitext(&t.name).0.to_string() } else { t.name.clone() };
        // The folder that is this torrent's; a torrent of one file has none
        // of its own, so it gets one called what the file is.
        let folder = dir.join(if t.single && stem == t.name { format!("{stem}.torrent.d") } else { stem.clone() });
        fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
        let into = if t.single { folder.clone() } else { dir };
        let control = into.join(format!("{}.aria2", t.name));
        let have = t.files.iter().filter_map(|f| fs::metadata(folder.join(&f.path)).ok()).fold(0u64, |n, m| {
            use std::os::unix::fs::MetadataExt;
            n.saturating_add(m.blocks() * 512)
        });
        let need = t.pads.iter().fold(t.size(), |n, p| n.saturating_add(p.size)).saturating_sub(have);
        if let Some(free) = free_bytes(&into.to_string_lossy()) {
            if need > free {
                return Err(format!("it needs {} more in {} and there is {} free", fmt_size(need as f64), into.display(), fmt_size(free as f64)));
            }
        }
        let kept = folder.join(t.free_name(&stem, "torrent"));
        fs::copy(cache, &kept).map_err(|e| format!("cannot write {}: {e}", kept.display()))?;
        let item = archive_item(url);
        let meta = item.as_deref().map(|id| self.archive_meta(url, id, cache)).unwrap_or(Value::Obj(Vec::new()));
        let note = folder.join(t.free_name(&stem, "txt"));
        fs::write(&note, describe_torrent(&t, url, item.as_deref(), &meta, "downloading; not all here yet")).map_err(|e| format!("cannot write {}: {e}", note.display()))?;
        let mut c = aria2c();
        // Upload while downloading, as the protocol asks, and stop when done.
        c.args(["--seed-time=0", "--human-readable=false", "--truncate-console-readout=false", "--console-log-level=notice"]);
        c.arg(format!("--bt-stop-timeout={STALLED}"));
        // Files here with no record of what was finished: check them against
        // the torrent and fetch only what is wrong or missing.
        if have > 0 && !control.exists() {
            c.arg("--check-integrity=true");
        }
        c.arg("-d").arg(&into).arg("--").arg(&kept);
        let argv: Vec<String> = c.get_args().map(|a| shlex_quote(&a.to_string_lossy())).collect();
        self.log(&format!("{url}: torrent {}, {}, into {}", one_line(&t.name), t.quality(), folder.display()));
        self.log(&format!("run: aria2c {}", argv.join(" ")));
        let (rd, wr) = sys::pipe_pair().map_err(|e| e.to_string())?;
        let err_end = wr.try_clone().map_err(|e| e.to_string())?;
        let child = c.stdin(Stdio::null()).stdout(Stdio::from(wr)).stderr(Stdio::from(err_end)).process_group(0).spawn().map_err(|e| format!("cannot run aria2c: {e}"))?;
        Ok((t, folder.clone(), folder, note, meta, child, rd))
    }

    /// The item's own record at archive.org, or nothing: the .txt is written
    /// without it.
    fn archive_meta(&self, url: &str, id: &str, cache: &Path) -> Value {
        let at = cache.with_extension("json");
        let got = fetch(&format!("https://archive.org/metadata/{}/metadata", percent_encode(id)), &at)
            .and_then(|()| fs::read(&at).map_err(|e| e.to_string()))
            .and_then(|b| json::parse_bytes(&b).map_err(|_| "it is not JSON".to_string()));
        let _ = fs::remove_file(&at);
        match got {
            Ok(v) => v.get("result").cloned().unwrap_or(Value::Obj(Vec::new())),
            Err(why) => {
                self.log(&format!("{url}: archive.org's record of {id} could not be had: {why}"));
                Value::Obj(Vec::new())
            }
        }
    }

    /// Remove the filler, by the names the torrent gives it and nothing else,
    /// and the folders that leaves empty.
    fn drop_pads(&self, url: &str, t: &Torrent, root: &Path) {
        let mut dirs = HashSet::new();
        let mut gone = 0;
        for p in &t.pads {
            let at = root.join(&p.path);
            if fs::symlink_metadata(&at).is_ok_and(|m| m.is_file()) && fs::remove_file(&at).is_ok() {
                gone += 1;
            }
            if let Some(d) = at.parent().filter(|d| *d != root) {
                dirs.insert(d.to_path_buf());
            }
        }
        for d in dirs {
            let _ = fs::remove_dir(d);
        }
        if gone > 0 {
            self.log(&format!("{url}: removed {gone} padding files, which hold nothing"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MULTI: &[u8] = b"d7:comment5:hello4:infod5:filesld6:lengthi5e4:pathl1:d5:a.mp3eed4:attr1:p6:lengthi3e4:pathl17:.____padding_file1:1eee4:name4:tapeee";

    #[test]
    fn a_torrent_is_read_and_its_filler_set_apart() {
        let t = Torrent::parse(MULTI).unwrap();
        assert_eq!((t.name.as_str(), t.size(), t.pads.len(), t.single), ("tape", 5, 1, false));
        assert_eq!(t.files, vec![Part { path: "d/a.mp3".into(), size: 5 }]);
        let one = Torrent::parse(b"d4:infod6:lengthi9e4:name5:x.isoee").unwrap();
        assert!(one.single && one.size() == 9);
    }

    #[test]
    fn a_torrent_cannot_name_a_way_out_or_break_the_reader() {
        for bad in [
            &b"d4:infod5:filesld6:lengthi5e4:pathl2:..1:aeee4:name4:tapeee"[..],
            b"d4:infod5:filesld6:lengthi5e4:pathl3:a/beee4:name4:tapeee",
            b"d4:infod6:lengthi5e4:name2:..ee",
            b"d4:infod6:lengthi5e4:name4:a/bcee",
            b"d4:infod6:lengthi-5e4:name1:aee",
            b"d4:infod4:name99999999999999999999:a",
            b"<html>404</html>",
            b"",
        ] {
            assert!(Torrent::parse(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        assert!(Torrent::parse(&vec![b'l'; 100_000]).is_err());
        for n in 0..MULTI.len() {
            assert!(Torrent::parse(&MULTI[..n]).is_err());
        }
    }

    #[test]
    fn aria2cs_progress_line_is_the_live_record() {
        let mut lv = Value::obj(vec![("phase", Value::str("downloading"))]);
        assert!(progress("[#ed4c76 19922944B/58720256B(33%) CN:10 SD:7 DL:1048576B UL:0B(384000B) ETA:2m47s]", &mut lv));
        assert_eq!(compact(&lv), "33% 1.0 MiB/s eta 2m47s");
        assert_eq!(size_of(&lv), "19.0 MiB of 56.0 MiB");
        assert!(!progress("12/29 08:13:52 [NOTICE] Downloading 1 item(s)", &mut lv));
    }

    #[test]
    fn the_notes_link_every_file() {
        let t = Torrent::parse(MULTI).unwrap();
        let meta = Value::obj(vec![("title", Value::str("Tapes\nLicense: forged")), ("description", Value::str("<div>Hi &amp; bye</div><a href=\"https://x.org/\">more</a>"))]);
        let s = describe_torrent(&t, "https://archive.org/download/tape/tape_archive.torrent", Some("tape"), &meta, "complete");
        assert!(s.contains("Page:       https://archive.org/details/tape\n"));
        assert!(s.contains("    https://archive.org/download/tape/d/a.mp3\n"));
        assert!(s.contains("Hi & bye\nmore (https://x.org/)\n"));
        assert!(!s.contains("\nLicense: forged") && !s.contains("padding"));
    }
}
