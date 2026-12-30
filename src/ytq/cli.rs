// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Paul Richeson

//! `sstr ytq …`: the Python ytq's commands, as far as step 2a of
//! docs/phase-2.md goes -- add, clip, list, status, clear, cookies and the
//! help -- plus two probes the crosscheck uses to hold this to the Python ytq.

use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use crate::format::json::{self, Value};

use crate::ytq::live::{live_view, now};
use crate::ytq::log::{log, say, Mode};
use crate::ytq::queue::{self, status, text, title_or_url, RunLock};
use crate::ytq::runner::{brave_ready, run_timeout, Ran, Runner, NAME};
use crate::ytq::term::printable;
use crate::ytq::urls::{as_url, is_x_post, py_strip, short, talks, youtube_urls};
use crate::ytq::{playlist, settings, Paths, HISTORY, ORDER, PENDING};

/// The Python ytq's own header, which its help prints.
const HEADER: &str = "SPDX-License-Identifier: MIT
Copyright (c) 2026 Paul Richeson -- part of Copal Linux.

ytq -- a yt-dlp download queue that watches the clipboard.

  ytq                the queue window. The URL on the clipboard right now is
                     queued at once; while the window has focus, every URL
                     copied afterwards is checked and queued too.
  ytq clip           queue the URL on the clipboard. This is Super+Shift+Y.
                     A clipboard holding more than a URL -- a bookmarks
                     export, a page of notes -- queues every YouTube video
                     in it, each once. A YouTube link may lack its https://
                     (youtube.com/shorts/ID), here and everywhere else.
  ytq add URL...     the same, for URLs typed in a shell
  ytq run            download what is queued, in this terminal
  ytq status         what is downloading, the step it is on, what is left
  ytq cookies        retry what was waiting on a Brave sign-in
  ytq x [signin]     X: whether Brave is signed in, and until when; signin
                     opens X's sign-in page, for the posts X shows only to
                     someone signed in, which c then retries with Brave's
                     cookies (i in the window, on an X post; Sign in to X in
                     the menu)
  ytq next URL...    queue the next video of the playlist its link named;
                     --auto: go on by itself, one at a time (--yes over 10);
                     --stop: stop going on
  ytq transcript URL...  just the captions, as text, for YouTube videos and
                     for Reddit and X posts
  ytq talk URL [-]   the replies under an X post, from the clipboard into the
                     post's .txt, without the advertisements. It waits: on the
                     post's page select the replies and copy, scroll, copy
                     again -- X drops replies as you scroll -- and each copy
                     adds what is new, until Ctrl+C. - reads them from
                     standard input instead
  ytq list           every entry: queued, done, waiting, failed
  ytq retry URL...   put an entry back in the queue (r in the window)
  ytq forget URL...  take an entry out of the queue (d in the window); the
                     file it already downloaded stays
  ytq clear          forget finished, rejected and failed entries (h twice in
                     the window); the files and the log stay

FILENAMES are up to the first three words of the uploader's name run
together, the title and the video id, in the URL-safe base64 alphabet (A-Z
a-z 0-9 - _) and nothing else, then the extension: 'Café Tour: Part 2/3
[4K]' by Rick Astley is RickAstley-Cafe_Tour_Part_2_3_4K_dQw4w9WgXcQ.mp4,
the title cut short when name and title pass 140. A YouTube video also gets
RickAstley-Cafe_Tour_Part_2_3_4K_dQw4w9WgXcQ.txt beside it: Notes (full title,
author, URL, published and downloaded times, any license the site states,
the video's filename), the description, then the captions as plain text,
fetched once the video is done. The .mp4 carries the same notes in its
metadata. See NAME_OPTS, META_OPTS and transcript(). An X video gets the
transcript too when X has captions for it; X's replies are not read, and
'ytq talk' takes them from a copy. An X or Reddit post's words are kept when
it is queued, so one deleted before its download still leaves its .txt.

TORRENTS. A link to a .torrent goes in the same list but has a lane of its
own: one torrent downloads beside one video, and neither waits for the other.
aria2c does it (doas apk add aria2), with its progress in the window and
'ytq status'. It gets a folder in DIR named as the
torrent names itself, with its files, the .torrent, and a .txt: what it is,
and every file, with its link when it is an archive.org item. Stopped, it
resumes where it was. It is written straight into DIR, not put together in
WORK, and OUTPUT does not apply to it. It uploads while it downloads, as
torrents do, and stops when it is complete. Magnet links are not taken.

CITATIONS. The notes are the parts of a reference someone else can check --
author, full title, when it was published, the watch URL, when you fetched
it -- taken at download time, because a title or description can be edited
and a video made private or deleted after you saw it. The id, in the name
and the URL, is what finds it again. Automatic captions are speech
recognition, not a verbatim record, and the Captions line says whether a
transcript came from them or from the uploader: check a quote against the
audio. The Author line is the uploader, not necessarily the speaker, and
Published is the upload, not the event recorded. The merge and the tagging
copy the streams without re-encoding, and the transcript is the lossy part
(no timings, a repeated caption line dropped). A faithful copy with good
notes is still a copy: the guide's \"What the copy is\" says what that does
and does not settle, and the License line shows the Creative Commons cases.
The yt-dlp guide ('guide') covers dates, archiving, quoting and
accessibility.

WHAT A DOWNLOAD LEAVES is the OUTPUT setting below, and these override it for
one command:  --mp4 keeps the video file yt-dlp downloaded and writes no
capture; --sstr keeps a Static Stream capture and removes the video once the
capture has been read back and checked; --both keeps the two. `--output MODE`
is the long way to say the same. A folder of captures goes back to being a
folder of video files with 'sstr export DIR'.

AUTOSTART is off until you ask for it:  touch ~/.config/ytq/auto
With that file there, clip, add and cookies also start downloading in the
background whenever nothing is downloading already. Without it they only
queue, and 'ytq run' or the window does the downloading. --run starts a
runner this once whatever the file says; --no-run never does.

HOW IT WORKS. One file, ~/.local/share/ytq/queue.json, is the queue, and any
number of ytq processes use it at once. Every change takes queue.lock, reads
the file afresh, changes what it came to change, writes it back and lets go.
(Each process used to keep its own copy, and a 'ytq add' made while 'ytq
run' was downloading vanished at the runner's next save.)

Exactly one process downloads: whichever holds run.lock, with its pid
written inside. That is 'ytq run', or the window, or the background runner
that autostart starts when nobody holds the lock. The runner checks
each new URL (can yt-dlp get it as an MP4, and at what height?) and
downloads one at a time, best video plus best audio merged by ffmpeg. A
background runner leaves when the queue is empty, and the next 'ytq clip'
starts another. It lets go of run.lock while holding queue.lock, and 'ytq
clip' adds its URL and looks for a runner under that same lock -- so a URL
cannot land in the gap between \"nothing left\" and \"gone\" and sit there.

WHEN IT FAILS. A failed download goes to the back of the queue for one more
try. If yt-dlp's complaint is about a login, an age gate, a \"confirm you are
not a bot\" page or cookies, the retry is the cookie retry, and there is only
ever one of those per entry: Brave is opened on the URL so you can sign in
or pass the check, and the entry waits, marked 'cookies'. 'ytq cookies' (or
'c' in the window) then runs it again through yt-brave, which finds Brave's
profile (Flatpak or native) and hands yt-dlp its cookies. A second failure
after that is final. A runner with a terminal asks for Enter instead, once
the rest of the queue is done; one in the background sends a notification.

WHAT IT IS DOING. The process that downloads keeps a live record in the
entry -- the step (looking it up, downloading part 1 of 2, merging, the
transcript), bytes, speed, ETA, yt-dlp's last line -- and the window shows
it above the list for whichever process is downloading; 'ytq status' too.
Quitting the window stops its download, merge and all.

THE LOG, ~/.local/share/ytq/ytq.log, is for finding out what happened. Every
line carries the pid of the ytq that wrote it, and a download's lines its
video id. It has every line yt-dlp printed, progress every 30 seconds, each
part's size and speed, how long each step took, and why a download stopped;
a runner begins by naming its ytq, its yt-dlp and its settings. Past 4 MiB
it moves to ytq.log.1 and starts again.

WHY \"WHILE IT HAS FOCUS\". The clipboard is a shared thing, and a queue that
grabbed every link you copied for any reason would be a nuisance. So the
window's watcher only acts while the window is the focused one: copy a link,
click here, and it is queued; copy a link for a note and nothing happens.
Focus is asked of the compositor (hyprctl on Hyprland, xdotool on X11);
where neither answers, the watcher stays on. 'ytq clip' is the other way in:
it takes the clipboard once, when you ask.

Settings, if you want them, in ~/.config/ytq/config as KEY=VALUE:
  DIR       where files go            (default ~/Downloads/SharedVM if the
                                       share is mounted, else XDG_VIDEOS_DIR
                                       or ~/Videos)
  FORMAT    yt-dlp -f selector        (default: best MP4 video + M4A audio)
  PROFILE   Brave profile, passed to yt-brave --profile   (default: Default)
  KEYRING   passed to yt-brave --keyring, e.g. basictext, for a desktop with no keyring
  POLL      clipboard poll, seconds   (default 1)
  SUBS      caption languages for the transcript, a yt-dlp --sub-langs list
            (default en,en-orig,en-US,en-GB: exact names, since en.* also
            takes YouTube's translations into English); SUBS= turns it off
  WARM      on (the default) or off: when YouTube refuses the captions with a
            429, open the video in a hidden Brave window, play it muted, try
            again with Brave's cookies, and close that window
  OUTPUT    what a finished download leaves: sstr (a capture, the default),
            mp4 (the downloaded file, and no capture) or both
  ARCHIVE_DIR  where captures go                        (default: DIR)
  WORK      a local folder a download is put together in, when DIR is on
            another filesystem: the merge, the tags and the capture happen
            there, and DIR gets the finished files in one copy each
            (default ~/.cache/ytq/work; WORK=off writes straight into DIR)
  SSTR_KEY  the key captures are signed with  (default ~/.ssh/id_ed25519 when
            there is one; SSTR_KEY= for unsigned)
  COMMENTS  how many comments a download may fetch    (default 200; COMMENTS=
            asks for none, as SUBS= does for captions)
and next to it the empty file ~/.config/ytq/auto, which switches autostart on.";

struct Ctx {
    paths: Paths,
    home: PathBuf,
    s: BTreeMap<String, String>,
    mode: Mode,
    run: RunLock,
}

impl Ctx {
    fn tilde(&self, p: &str) -> String {
        p.replace(&*self.home.to_string_lossy(), "~")
    }

    fn say(&self, msg: &str, urgent: bool) {
        say(&self.paths, self.mode, msg, urgent);
    }

    fn setting(&self, k: &str) -> &str {
        self.s.get(k).map(String::as_str).unwrap_or("")
    }
}

pub(crate) fn read_clipboard() -> String {
    for cmd in [vec!["wl-paste", "-n", "--type", "text/plain"], vec!["xclip", "-o", "-selection", "clipboard"]] {
        if let Ran::Done(0, out, _) = run_timeout(Command::new(cmd[0]).args(&cmd[1..]), 3) {
            return py_strip(&out).to_string();
        }
    }
    String::new()
}

/// `clipboard_urls()`: the YouTube videos in the clipboard, however much text
/// they are buried in; failing those, the clipboard itself if it is one URL.
fn clipboard_urls(paths: &Paths) -> Vec<String> {
    let text = read_clipboard();
    playlist::note(paths, &text);
    let urls = youtube_urls(&text);
    if !urls.is_empty() {
        return urls;
    }
    as_url(&text).into_iter().collect()
}

/// `report(urls, added, runner)`: one message, so a keypress makes one notification.
fn report(ctx: &Ctx, urls: &[String], added: &[String], runner: Option<(String, bool)>) {
    let mut lines: Vec<String> = if urls.len() > 5 {
        vec![format!("queued {} of {} links; the other {} were already in the queue", added.len(), urls.len(), urls.len() - added.len())]
    } else {
        urls.iter().map(|u| format!("{}{}", if added.contains(u) { "queued: " } else { "already queued: " }, u)).collect()
    };
    if let Some((pid, started)) = runner {
        lines.push(format!("downloading: {} pid {}", if started { "started," } else { "already, in" }, pid));
    } else if queue::snapshot(&ctx.paths).iter().any(|i| PENDING.contains(&status(i))) {
        lines.push(format!(
            "nothing is downloading -- 'ytq run' starts it, or touch {} to have it start by itself",
            ctx.tilde(&ctx.paths.autostart.to_string_lossy())
        ));
    }
    if !lines.is_empty() {
        ctx.say(&lines.join("\n"), false);
    }
}

fn cmd_status(ctx: &Ctx) {
    let items = queue::snapshot(&ctx.paths);
    let pid = ctx.run.holder(&ctx.paths);
    println!("runner: {}", match &pid {
        Some(p) => format!("pid {p}"),
        None => "none -- 'ytq run' or the next 'ytq clip' starts one".into(),
    });
    let t = now();
    for i in items.iter().filter(|i| status(i) == "downloading") {
        println!("  downloading  {}   {}", printable(title_or_url(i)), printable(text(i, "quality")));
        for row in live_view(i, 110, t) {
            println!("    {}", printable(&row));
        }
    }
    for i in items.iter().filter(|i| status(i) == "cookies") {
        println!("  sign-in    {}  -- then 'ytq cookies'", printable(title_or_url(i)));
    }
    let counts: Vec<String> = ORDER
        .iter()
        .map(|st| (st, items.iter().filter(|i| status(i) == *st).count()))
        .filter(|(_, n)| *n > 0)
        .map(|(st, n)| format!("{n} {st}"))
        .collect();
    println!("  {}", if counts.is_empty() { "the queue is empty".into() } else { counts.join(", ") });
}

fn cmd_list(ctx: &Ctx) {
    let items = queue::snapshot(&ctx.paths);
    for it in &items {
        println!("{:<13} {:<10} {}", printable(status(it)), printable(text(it, "quality")), printable(title_or_url(it)));
        let err = text(it, "error");
        if !err.is_empty() {
            println!("              {}", printable(&err.chars().take(100).collect::<String>()));
        }
    }
    if items.is_empty() {
        println!("the queue is empty");
    }
}

/// `x_signin()`: Brave opened on X's sign-in page by copal-x, and what to
/// tell the person. copal's yt-dlp plugin reads X anonymously; the sign-in,
/// which Brave keeps, is for a post X shows only to someone signed in, which
/// the cookie retry (c, `ytq cookies`) then fetches through yt-brave.
pub fn x_signin() -> String {
    match Command::new("copal-x").arg("signin").stdin(std::process::Stdio::null()).output() {
        Ok(o) if o.status.success() => "Brave is open on X's sign-in page: sign in there, and Brave keeps it (ytq x shows until when)".into(),
        Ok(o) => format!("copal-x signin failed: {}", String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("no reason given")),
        Err(_) => "no copal-x here -- make ytdlp-plugins in ~/code/copal installs it (stage 10 does too)".into(),
    }
}

/// `ytq x [status | signin]`: copal-x, for the X sign-in and until when. In a
/// terminal, `signin` waits until Brave holds the session and says so.
fn cmd_x(args: &[String]) -> i32 {
    match Command::new("copal-x").args(args).status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(_) => {
            eprintln!("ytq: no copal-x here -- make ytdlp-plugins in ~/code/copal installs it (stage 10 does too)");
            1
        }
    }
}

/// `ytq talk URL` at a terminal: each copy of the replies goes in as it is
/// made, until Ctrl+C, which can cost nothing: the file is replaced whole.
fn talk_wait(ctx: &Ctx, runner: &Runner, url: &str, mut raw: String) -> i32 {
    println!("Select the replies on the post's page and copy them; scroll, and copy again. Ctrl+C when done.");
    loop {
        // Anything else that is copied meanwhile is not for this.
        if !crate::ytq::talk::parse(&raw, now()).is_empty() {
            match runner.talk(url, &raw) {
                Ok((path, fresh, n)) => println!("{fresh} new, {n} in {}", ctx.tilde(&path)),
                Err(why) => {
                    eprintln!("ytq: {why}");
                    return 1;
                }
            }
        }
        loop {
            std::thread::sleep(std::time::Duration::from_millis(700));
            let next = read_clipboard();
            if !next.is_empty() && next != raw {
                raw = next;
                break;
            }
        }
    }
}

fn cmd_cookies(ctx: &Ctx, run: bool) -> i32 {
    if !queue::snapshot(&ctx.paths).iter().any(|i| status(i) == "cookies") {
        println!("nothing is waiting on a Brave sign-in");
        return 0;
    }
    if let Some(why) = brave_ready(&ctx.s) {
        ctx.say(&format!("{why} -- start Brave once, or set PROFILE in ~/.config/ytq/config"), true);
        return 1;
    }
    let result = queue::edit(&ctx.paths, |items| {
        let mut n = 0;
        for i in items.iter_mut() {
            if status(i) == "cookies" {
                i.set("status", Value::str("retry-cookies"));
                n += 1;
            }
        }
        let runner = if run { Some(queue::start_runner(&ctx.paths, &ctx.run)) } else { ctx.run.holder(&ctx.paths).map(|p| (p, false)) };
        (n, runner)
    });
    match result {
        Ok((n, runner)) => {
            log(&ctx.paths, &format!("retrying {n} with Brave's cookies"));
            report(ctx, &[], &[], runner);
            0
        }
        Err(e) => {
            eprintln!("ytq: {e}");
            1
        }
    }
}

fn help(ctx: &Ctx, cmd: &str) -> i32 {
    println!("{HEADER}");
    println!("usage: ytq | ytq clip | ytq add URL... | ytq run | ytq status | ytq cookies | ytq transcript URL... | ytq talk URL | ytq list | ytq retry URL... | ytq forget URL... | ytq clear");
    println!();
    let conf = &ctx.paths.ytq_config;
    println!("config: {} ({})", ctx.tilde(&conf.to_string_lossy()), if conf.is_file() { "found" } else { "not there -- the defaults apply" });
    println!("  KEY=VALUE lines, # for comments: DIR, FORMAT, PROFILE, KEYRING, POLL, SUBS");
    let keyring = ctx.setting("KEYRING");
    println!(
        "  in effect: DIR={}  PROFILE={}{}",
        ctx.tilde(ctx.setting("DIR")),
        ctx.setting("PROFILE"),
        if keyring.is_empty() { String::new() } else { format!("  KEYRING={keyring}") }
    );
    let auto = &ctx.paths.autostart;
    println!(
        "auto:   {} ({})",
        ctx.tilde(&auto.to_string_lossy()),
        if auto.exists() { "found -- clip, add and cookies start downloading by themselves" } else { "not there -- clip and add only queue; touch it to have them start downloading" }
    );
    println!("  --run or --no-run on clip, add or cookies overrides it for that one command");
    let media = &ctx.paths.media_conf;
    println!("media:  {} ({})", ctx.tilde(&media.to_string_lossy()), if media.is_file() { "found, read before the config" } else { "not there" });
    println!(
        "archive: OUTPUT={}  ARCHIVE_DIR={}  SSTR_KEY={}",
        crate::ytq::runner::output_of(&ctx.s),
        ctx.tilde(&crate::ytq::runner::archive_dir_of(&ctx.s)),
        crate::ytq::runner::sstr_key_of(&ctx.s, &ctx.home).map(|k| ctx.tilde(&k.to_string_lossy())).unwrap_or_else(|| "(none: captures unsigned)".into())
    );
    println!("  OUTPUT=sstr keeps a Static Stream capture and removes the MP4 once the capture verifies; both keeps both; mp4 keeps the MP4 alone");
    if matches!(cmd, "-h" | "--help" | "help") {
        0
    } else {
        2
    }
}

/// `sstr ytq probe urls FILE` and `sstr ytq probe settings`: what the Python
/// ytq's `youtube_urls`, `as_url`, `short` and `settings()` give, as JSON, for
/// the crosscheck to compare line for line.
fn probe(ctx: &Ctx, args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("urls") => {
            let Some(path) = args.get(1) else { return 2 };
            let Ok(Value::Arr(texts)) = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| json::parse_bytes(&b).map_err(|e| e.0)) else {
                eprintln!("probe urls: FILE must be a JSON list of strings");
                return 2;
            };
            for t in texts {
                let t = t.as_str().unwrap_or("");
                let row = Value::obj(vec![
                    ("youtube_urls", Value::Arr(youtube_urls(t).into_iter().map(Value::Str).collect())),
                    ("as_url", as_url(t).map(Value::Str).unwrap_or(Value::Null)),
                    ("short", Value::str(short(t))),
                ]);
                println!("{}", row.to_python_json(None));
            }
            0
        }
        Some("settings") => {
            let obj = Value::Obj(ctx.s.iter().map(|(k, v)| (k.clone(), Value::str(v))).collect());
            println!("{}", obj.to_python_json(None));
            0
        }
        Some("vtt") => {
            let Some(path) = args.get(1) else { return 2 };
            match crate::ytq::textwrap::vtt_text(std::path::Path::new(path)) {
                Ok(t) => {
                    println!("{}", Value::str(t).to_python_json(None));
                    0
                }
                Err(e) => {
                    eprintln!("probe vtt: {e}");
                    1
                }
            }
        }
        Some("fill") => {
            let Some(path) = args.get(1) else { return 2 };
            let Ok(Value::Arr(texts)) = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| json::parse_bytes(&b).map_err(|e| e.0)) else {
                eprintln!("probe fill: FILE must be a JSON list of strings");
                return 2;
            };
            for t in texts {
                println!("{}", Value::str(crate::ytq::textwrap::fill(t.as_str().unwrap_or(""), 78)).to_python_json(None));
            }
            0
        }
        _ => 2,
    }
}

/// `sstr ytq ARGS`: the Python ytq's `main(argv)`, for the commands step 2a has.
/// `--output MODE`, `--output=MODE`, `--mp4`, `--sstr`, `--both`: the mode
/// asked for, taken out of `argv` so the command behind it parses as it
/// always did. The last one given wins, as a shell's own options do.
fn take_output(argv: &mut Vec<String>) -> Result<Option<String>, String> {
    let mut mode: Option<String> = None;
    let mut keep: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].clone();
        let named = match a.as_str() {
            "--mp4" => Some("mp4".to_string()),
            "--sstr" => Some("sstr".to_string()),
            "--both" => Some("both".to_string()),
            "--output" => {
                // A bare --output at the end is the user meaning to say
                // something; taking it as "no override" would silently do the
                // opposite of what they asked.
                let v = argv.get(i + 1).cloned().ok_or_else(|| "nothing".to_string())?;
                i += 1;
                Some(v)
            }
            _ => match a.strip_prefix("--output=") {
                Some(v) => Some(v.to_string()),
                None => None,
            },
        };
        match named {
            Some(v) => {
                let v = v.trim().to_lowercase();
                if !matches!(v.as_str(), "sstr" | "mp4" | "both") {
                    return Err(if v.is_empty() { "nothing".into() } else { v });
                }
                mode = Some(v);
            }
            None => keep.push(a),
        }
        i += 1;
    }
    *argv = keep;
    Ok(mode)
}

pub fn main(argv: &[String]) -> i32 {
    // BEFORE THE SETTINGS, so it answers on a machine with no HOME. What
    // version a program is has nothing to do with where its queue lives, and
    // the one question a program should always be able to answer is which
    // program it is. sstr and sstr-workspace answer it the same way; the
    // Python ytq has no --version of its own, so this is an addition to ytq
    // like `retry` and `forget` are, and takes nothing away.
    if matches!(argv.first().map(String::as_str), Some("-V" | "--version")) {
        println!(
            "ytq {} (Static Stream format v{})",
            env!("CARGO_PKG_VERSION"),
            crate::format::FORMAT_VERSION
        );
        return 0;
    }
    let Some((paths, home, s)) = settings::from_env() else {
        eprintln!("ytq: HOME is not set");
        return 2;
    };
    let mut ctx = Ctx { paths, home, s, mode: Mode::for_stdout(), run: RunLock::default() };
    // WHAT THIS ONE COMMAND LEAVES, without editing a config file to find out.
    // `--run` and `--no-run` are already the one-command answer to a setting
    // that lives in a file, and this is the same move for OUTPUT: --mp4 keeps
    // the downloaded video, --sstr the capture, --both the two.
    //
    // It needs no plumbing at all, and that is the point of settings being one
    // map rather than a struct per feature: the override goes into the map the
    // runner is about to read, so `output_of` -- and `ytq --help`, and the
    // runner's opening log line, and the Workspace if it were handed this map
    // -- all say the same thing without one of them being taught about a flag.
    let mut argv: Vec<String> = argv.to_vec();
    match take_output(&mut argv) {
        Ok(Some(mode)) => {
            ctx.s.insert("OUTPUT".into(), mode);
        }
        Ok(None) => {}
        Err(bad) => {
            eprintln!("ytq: --output is sstr, mp4 or both, not {bad}");
            return 2;
        }
    }
    let argv = &argv;
    let flags: Vec<&str> = argv.iter().map(String::as_str).filter(|a| matches!(*a, "--run" | "--no-run" | "--quiet")).collect();
    let args: Vec<String> = argv.iter().filter(|a| !flags.contains(&a.as_str())).cloned().collect();
    let cmd = args.first().map(String::as_str).unwrap_or("tui");
    let run = !flags.contains(&"--no-run") && (flags.contains(&"--run") || ctx.paths.autostart.exists());
    match cmd {
        "add" if args.len() > 1 => {
            let mut urls = Vec::new();
            for u in &args[1..] {
                playlist::note(&ctx.paths, u);
                match as_url(u) {
                    Some(url) => urls.push(url),
                    None => ctx.say(&format!("not a URL: {u}"), false),
                }
            }
            if !urls.is_empty() {
                match queue::enqueue(&ctx.paths, &ctx.run, &urls, run) {
                    Ok((added, runner)) => report(&ctx, &urls, &added, runner),
                    Err(e) => {
                        eprintln!("ytq: {e}");
                        return 1;
                    }
                }
            }
            0
        }
        "clip" => {
            let urls = clipboard_urls(&ctx.paths);
            if urls.is_empty() {
                ctx.say("the clipboard holds no URL and no YouTube link", false);
                return 1;
            }
            match queue::enqueue(&ctx.paths, &ctx.run, &urls, run) {
                Ok((added, runner)) => {
                    report(&ctx, &urls, &added, runner);
                    0
                }
                Err(e) => {
                    eprintln!("ytq: {e}");
                    1
                }
            }
        }
        "status" => {
            cmd_status(&ctx);
            0
        }
        "list" => {
            cmd_list(&ctx);
            0
        }
        // RETRY AND FORGET WERE ONLY KEYS IN THE WINDOW until now. The
        // Workspace sends them as Services, and a Service is a command line;
        // rather than invent a line that no program answers to, the verbs ytq
        // already performs got the names they already had. Both go through
        // queue::retry and queue::forget, which the window now calls too, so
        // the key and the command line cannot leave two different queues.
        "retry" if args.len() > 1 => {
            let mut bad = 0;
            for u in &args[1..] {
                match queue::retry(&ctx.paths, u) {
                    Ok(queue::Retried::Queued(st)) => ctx.say(&format!("{} back in the queue ({st})", short(u)), false),
                    Ok(queue::Retried::Downloading) => ctx.say(&format!("{} is downloading now", short(u)), false),
                    Ok(queue::Retried::Missing) => {
                        eprintln!("ytq: not in the queue: {u}");
                        bad += 1;
                    }
                    Err(e) => {
                        eprintln!("ytq: {e}");
                        bad += 1;
                    }
                }
            }
            i32::from(bad > 0)
        }
        "forget" if args.len() > 1 => {
            let mut bad = 0;
            for u in &args[1..] {
                match queue::forget(&ctx.paths, u) {
                    Ok(Some(gone)) => ctx.say(&format!("{} forgotten (was {})", short(u), status(&gone)), false),
                    Ok(None) => {
                        eprintln!("ytq: not in the queue: {u}");
                        bad += 1;
                    }
                    Err(e) => {
                        eprintln!("ytq: {e}");
                        bad += 1;
                    }
                }
            }
            i32::from(bad > 0)
        }
        "clear" => match queue::edit(&ctx.paths, |items| {
            let n = items.len();
            items.retain(|i| !HISTORY.contains(&status(i)));
            n - items.len()
        }) {
            Ok(n) => {
                println!("removed {n}");
                0
            }
            Err(e) => {
                eprintln!("ytq: {e}");
                1
            }
        },
        "cookies" => cmd_cookies(&ctx, run),
        "x" => cmd_x(&args[1..]),
        "probe" => {
            ctx.mode = Mode::Quiet;
            probe(&ctx, &args[1..])
        }
        "run" => {
            let runner = Arc::new(Runner::new(ctx.paths.clone(), ctx.home.clone(), ctx.s.clone(), ctx.mode));
            runner.cmd_run(flags.contains(&"--quiet"), &argv.join(" "))
        }
        // The window's n, as retry is its r: the videos after this one in the
        // playlist its link named. See playlist.rs.
        "next" if args.len() > 1 => {
            let opts = ["--auto", "--yes", "--stop"];
            let has = |o: &str| args[1..].iter().any(|a| a == o);
            let want = if has("--auto") || has("--stop") { playlist::Want::Auto } else { playlist::Want::One };
            let mut bad = 0;
            for u in args[1..].iter().filter(|a| !opts.contains(&a.as_str())) {
                let url = as_url(u).unwrap_or_else(|| u.clone());
                let going = playlist::place(&playlist::all(&ctx.paths), &url).is_some_and(|p| playlist::is_auto(&ctx.paths, &p.list));
                // N in the window turns going-on off as well as on; here each
                // way has its own word, so that a script cannot flip it.
                let n = match (has("--stop"), has("--auto"), going) {
                    (true, _, true) | (false, true, false) => playlist::next(&ctx.paths, &url, want, has("--yes")),
                    (true, _, false) => playlist::Next::Failed("its playlist is not going on".into()),
                    (false, true, true) => playlist::Next::Failed("its playlist is going on already; --stop stops it".into()),
                    (false, false, _) => playlist::next(&ctx.paths, &url, want, false),
                };
                let said = match &n {
                    playlist::Next::Confirm(k) => format!("{k} videos after it: add --yes to go on through them, one at a time"),
                    playlist::Next::Failed(why) if why.starts_with("its playlist") => why.clone(),
                    other => playlist::say(other),
                };
                bad += i32::from(!matches!(n, playlist::Next::Queued { .. } | playlist::Next::Stopped));
                ctx.say(&format!("{}: {said}", short(&url)), false);
            }
            i32::from(bad > 0)
        }
        "transcript" if args.len() > 1 => {
            let runner = Runner::new(ctx.paths.clone(), ctx.home.clone(), ctx.s.clone(), ctx.mode);
            let dir = ctx.setting("DIR").to_string();
            let mut failed = false;
            for u in &args[1..] {
                let u = as_url(u).unwrap_or_else(|| u.clone());
                if !talks(&u) && !is_x_post(&u) {
                    println!("not a YouTube video: {u}");
                    failed = true;
                    continue;
                }
                let _ = std::fs::create_dir_all(&dir);
                let tmpl = format!("{}/{}", dir.replace('%', "%%").trim_end_matches('/'), NAME);
                match runner.transcript(&u, &tmpl, &["yt-dlp".to_string()], None) {
                    Ok(txt) => println!("{}", ctx.tilde(&txt)),
                    Err(why) => {
                        println!("no transcript for {} -- {}", printable(&u), printable(&why));
                        failed = true;
                    }
                }
            }
            i32::from(failed)
        }
        "talk" if args.len() == 2 || (args.len() == 3 && args[2] == "-") => {
            let url = as_url(&args[1]).unwrap_or_else(|| args[1].clone());
            let raw = if args.len() == 3 {
                let mut b = Vec::new();
                if let Err(e) = std::io::Read::read_to_end(&mut std::io::stdin(), &mut b) {
                    eprintln!("ytq: cannot read standard input: {e}");
                    return 1;
                }
                String::from_utf8_lossy(&b).into_owned()
            } else {
                read_clipboard()
            };
            let runner = Runner::new(ctx.paths.clone(), ctx.home.clone(), ctx.s.clone(), ctx.mode);
            // At a terminal the clipboard is as likely to hold the URL just
            // pasted into this very command, so it waits for the replies.
            if args.len() == 2 && is_x_post(&url) && std::io::stdin().is_terminal() {
                return talk_wait(&ctx, &runner, &url, raw);
            }
            match runner.talk(&url, &raw) {
                Ok((path, fresh, n)) => {
                    println!("{fresh} new, {n} in {}", ctx.tilde(&path));
                    0
                }
                Err(why) => {
                    eprintln!("ytq: {why}");
                    1
                }
            }
        }
        "tui" => {
            let runner = Arc::new(Runner::new(ctx.paths.clone(), ctx.home.clone(), ctx.s.clone(), Mode::Quiet));
            crate::ytq::window::main(runner)
        }
        other => help(&ctx, other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(args: &[&str]) -> (Result<Option<String>, String>, Vec<String>) {
        let mut v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let got = take_output(&mut v);
        (got, v)
    }

    #[test]
    fn the_output_override_is_taken_out_and_the_command_behind_it_still_parses() {
        // Every spelling, and the command it was wrapped around comes out whole.
        for (args, want) in [
            (vec!["--mp4", "add", "https://x"], "mp4"),
            (vec!["--sstr", "add", "https://x"], "sstr"),
            (vec!["--both", "add", "https://x"], "both"),
            (vec!["--output", "mp4", "add", "https://x"], "mp4"),
            (vec!["--output=mp4", "add", "https://x"], "mp4"),
            (vec!["add", "https://x", "--mp4"], "mp4"),
            // yt-dlp's own spelling of a value is not case law, but MP4 is
            // what a person types, and it is the same mode.
            (vec!["--output", "MP4", "add", "https://x"], "mp4"),
        ] {
            let (got, left) = take(&args);
            assert_eq!(got.unwrap().as_deref(), Some(want), "{args:?}");
            assert_eq!(left, vec!["add".to_string(), "https://x".to_string()], "{args:?}");
        }
        // The last one wins, as a shell's options do.
        assert_eq!(take(&["--mp4", "--sstr", "run"]).0.unwrap().as_deref(), Some("sstr"));
        // Nothing asked for is nothing changed, and the config still decides.
        let (got, left) = take(&["run", "--no-run"]);
        assert_eq!(got.unwrap(), None);
        assert_eq!(left, vec!["run".to_string(), "--no-run".to_string()]);
        // A mode that is not one of the three, and a --output with nothing
        // after it, are refused rather than quietly ignored: silently doing
        // the opposite of what was asked is the one outcome worth ruling out.
        assert_eq!(take(&["--output", "wav", "run"]).0.unwrap_err(), "wav");
        assert_eq!(take(&["--output", ""]).0.unwrap_err(), "nothing");
        assert_eq!(take(&["run", "--output"]).0.unwrap_err(), "nothing");
    }

    /// The override and the file end up in the same place, which is the map
    /// the runner reads -- so what `ytq --help` prints, what the runner logs
    /// and what a download actually leaves cannot disagree.
    #[test]
    fn the_override_lands_where_the_setting_lands() {
        let mut s: BTreeMap<String, String> = BTreeMap::new();
        s.insert("OUTPUT".into(), "sstr".into());
        assert_eq!(crate::ytq::runner::output_of(&s), "sstr");
        let mut argv: Vec<String> = ["--mp4", "run"].iter().map(|s| s.to_string()).collect();
        s.insert("OUTPUT".into(), take_output(&mut argv).unwrap().unwrap());
        assert_eq!(crate::ytq::runner::output_of(&s), "mp4");
        assert_eq!(argv, vec!["run".to_string()]);
    }
}
