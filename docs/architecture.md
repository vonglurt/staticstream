<!-- SPDX-License-Identifier: MIT — Copyright (c) 2026 Paul Richeson -->

# The architecture of staticstream

One crate, four modules, three binaries, one queue file and one file format.
This describes what is there today, the agreements that hold it together, and
the one seam the comments work is meant to go through.

It is written outside in: what a person touches first, then what is under
that, and so on down to the bytes. Each layer gets its own section, and the
last two sections are the two things that cross every layer — the data flow,
and the contract with yt-dlp.

---

## 0. The shape, in one view

```
              THE PERSON
   keybinding   shell    ytq window    Workspace
       │          │          │             │
       └──────────┴────┬─────┴─────────────┘
                       │
                  ┌────┴─────┐
                  │   ytq    │  the queue, the settings, the runner
                  └────┬─────┘
                       │  drives                    reads/writes
              ┌────────┴────────┐            ┌──────────────────┐
              │     yt-dlp      │            │   queue.json     │
              │  (not ours)     │            │  + two locks     │
              └────────┬────────┘            └──────────────────┘
                       │  leaves an MP4
                  ┌────┴─────┐
                  │  format  │  record, RS(255,223), P+Q, sign, verify
                  └────┬─────┘
                       │
                  ┌────┴─────┐
                  │   disk   │  Author-Title_ID.sstr  + .txt
                  └──────────┘
```

`tty` (the armor) sits beside `format` and is reached only by `sstr armor`,
`unarmor` and `recv`. `workspace` sits beside `ytq` and reaches down into both
`format` and the queue, and is the only module that is purely a way of
looking.

**The stacking rule, from `lib.rs`: `format` knows nothing above it and holds
no I/O policy.** It does not know what a download is, where `ARCHIVE_DIR` is,
or that yt-dlp exists. Everything about *why* a file is being recorded lives
in `ytq`. This is the single most load-bearing boundary in the crate, because
it is what lets the format be checked against a frozen Python prototype
without any of the queue being involved.

---

## 1. Outside in: the four faces

The same program is reached four ways. They are not four programs, and they
are not a core with three wrappers — they are four ways of sending the same
messages.

### The keyboard

| Chord | What happens |
|---|---|
| Super+Shift+Y | `ytq clip` — whatever is on the clipboard is read for video links, each queued once |
| Super+Shift+A | `sstr-workspace` — the Browser over the archive, queue included |

Nothing else. The keyboard is the thinnest face and deliberately so: one key
to capture, one key to look. Both are guarded — until something on PATH
answers to the name, the key does nothing.

### The shell

```
ytq clip | add URL… | run | status | cookies | list | clear
ytq transcript URL | ytq talk URL | ytq --help
sstr record | play | verify | armor | unarmor | recv | paths
sstr ytq …                     the same program under another name
sstr-workspace [DIR]
```

**Everything the other three faces do, this face can do.** That is not a
courtesy; it is the check. The Workspace's Services are command lines, and the
test that they are correct is that they can be pasted into this face and mean
the same thing.

### The window (`ytq` with no arguments)

A full-screen list of the queue with a live line above it. While it has focus
every URL copied is queued. Keys: `h` twice to forget history, `c` to retry
through Brave's cookies, `d` to send yt-dlp at the selection now.

It is a **view of `queue.json`**, not an owner of it. Two windows, a `ytq run`
and a background runner can all be open at once and none of them is the
authority — the file is.

### The Workspace (`sstr-workspace`)

The NeXTSTEP face: a **Browser** in columns over a folder of streams, a
**Shelf** to put a selection down on, an **Inspector** that shows what
`sstr verify` says about the selection *in the same words*, a **Transcript**
that follows the log, and **Services** sent to the selection with one key.
`Q` brings ytq's queue in as one more column to browse.

It owns nothing and keeps no database. The Browser reads the disk; the
Inspector reads a file's own header. There is nothing to keep in step,
which is why there is no synchronisation anywhere in this module.

---

## 2. The layers, and what each is allowed to know

| Layer | Module | Knows about | Must not know about |
|---|---|---|---|
| Interface | `ytq::window`, `ytq::term`, `workspace` | the queue file, the archive folder, the terminal | how a record is laid out, how yt-dlp is invoked |
| Policy | `ytq::cli`, `ytq::settings` | what the person asked, what the config files say | terminals, escape codes |
| Work | `ytq::runner`, `ytq::queue` | yt-dlp, locks, the queue file, `format`'s writer and reader | which key was pressed |
| Format | `format::*` | records, parity, signatures, bytes | files' meanings, folders, settings |
| Serial | `tty` | base64url lines, CRC, erasures | everything else |

`ytq::sys` is the thin floor under all of it — clocks, signals, `kill`,
`strftime` — so that the layers above can be tested with time and signals
supplied rather than real.

**Why `urls.rs` is its own module and contains no regex.** Which text counts
as a video is *specification*, not convenience: it decides what a keypress
captures. It is written as a hand-matched transliteration of the Python
ytq's expressions, step for step in the order Python's engine tries them,
because the crate takes no dependencies and because an equivalent-looking
regex is not the same thing as the same regex.

---

## 3. The agreements

These are the promises each layer makes to the others. Everything else in the
design is negotiable; these are not, because other parts are correct only
while they hold.

**A1 — One file is the queue.** `~/.local/share/ytq/queue.json`. Every change
takes `queue.lock` (`flock`), **reads the file afresh**, changes only what it
came to change, and writes it back. No process keeps its own copy. This was
learned the hard way: a private copy meant a `ytq add` made during a download
vanished at the runner's next save.

**A2 — Exactly one process downloads.** Whichever holds `run.lock`, with its
pid written inside. A background runner releases it *while still holding*
`queue.lock`, so a `ytq clip` that adds a URL and then looks for a runner
under that same lock can never look in the gap between the two.

**A3 — The queue file is byte-compatible with Python's `json.dump(indent=1)`.**
This is why the Rust and Python ytq can share one queue, and it is the chain
back to the specification. It is checked, not assumed.

**A4 — Nine states, and `cookies` is not work.** An entry is one of
`downloading, cookies, retry-cookies, checking, queued, retry, done, failed,
rejected`. Three are history (`ytq clear` forgets those); five are pending.
`cookies` is in neither list, because it is waiting on a *person*, and a
runner that treated it as work would loop against a sign-in page forever.
Leaving it is the person's move, and both of their keys mean "signed in":
`c` and `r` (or `ytq retry URL`) send it to `retry-cookies`. **This is a
deliberate difference from the Python ytq**, whose `r` sent it to `queued` --
plain yt-dlp again, the same sign-in page, and Brave's cookies never tried.

When ytq starts Brave itself (a sign-in page, or a video to warm), it first
turns Brave's "Continue where you left off" into "Open the New Tab page", so
that the window ytq opens is not one among every tab of the last session.
Only while Brave is not running, only from that setting or from no setting,
and as a one-value text edit that is parsed back before it is kept:
`src/ytq/brave.rs`.

A sign-in's Brave is noted (when, and which window, in `brave-signin` beside
the queue), and the cookie retry first asks whether Brave has written its
`Cookies` file since. Brave keeps cookies in memory and writes them about
every 30 s and when it closes, so a retry pressed straight after signing in
could read a file without the sign-in in it. If the file is older than the
sign-in page, ytq closes the window it opened -- by address, never one of
the person's own -- and waits up to 30 s for the file to move, or for Brave
to exit; the log says which. This watches a time, not a cookie: it is what
can be known without reading the cookies, and it tells "not saved yet" from
"not signed in".

A link from a playlist (`watch?v=ID&list=…&index=N`) is queued as the plain
video, as ever, and its playlist noted in `playlists` beside the queue. The
window marks such an entry `[playlist #N: n next, N go on]`. `n` (`ytq next
URL`) queues the next video not already in the queue, and only that one: a
person keeps pressing it to keep going. `N` (`ytq next --auto URL`) makes the
playlist go on by itself, still one at a time -- each of its videos that is
done queues the next -- so a playlist of 500 is never 500 entries in the
queue. Over ten left, `N` asks to be pressed again within 10 s (`--yes` on
the command line). `N` on a playlist going on stops it, `--stop` likewise,
and `n` or `N` on any of its videos resumes from there: each is noted with
its number. The list is read once with `yt-dlp --flat-playlist` when a person
asks, and kept as `playlist-LIST`; `playlists-auto` names the lists going on.
Both notes are files of their own rather than fields of an entry, because the
queue is the Python ytq's format byte for byte (A3); and only an entry from a
playlist link shows the mark, the key and the message, so every frame the
window crosscheck compares is as the Python ytq drew it.

**A5 — The original is deleted only after the copy has been proved.** The MP4
goes only when the capture has been written, read back, verified, and its
played-back payload's SHA-256 equals the original file's. Anything short of
that keeps the MP4 and says why in the log. This is the agreement that makes
`OUTPUT=sstr` safe to have as the default.

**A6 — A capture is self-describing.** Source URL, licence, title and author,
creation time, content type, and the FEC parameters are in the capture's own
header. A capture separated from this program, this queue and this machine
still says what it is.

**A7 — Every Service is a command line, printed before it runs.** Not an argv
built twice; the string that was printed is the string that runs. Absolute
paths, shell-quoted, no reliance on the Workspace's directory — so it means
the same thing pasted into a terminal tomorrow. *A record of what was asked is
worth more than a record of what happened, because only one of them can be
acted on.*

**A8 — The crate takes no dependency outside this repository.** `make deps`
proves it from `Cargo.lock`. zlib, SHA-256, CRC-32 and JSON are written here.
This is what lets one `cargo build` produce a static binary for a Pi 2B.

**A9 — A step that can fail alone must fail alone.** See §6.

---

## 4. Data flow: one URL, end to end

```
  clipboard text
        │  urls: every video link, each once
        ▼
  ┌──────────────┐   A1
  │  queue.json  │◄──────── ytq clip / add / window / Workspace
  └──────┬───────┘
         │  a runner takes the lock            A2
         ▼
  ① CHECK      yt-dlp --simulate --print '%(title)s\t%(height)s\t%(ext)s'
         │     ← can it be got, and at what height?   → rejected, or queued
         ▼
  ② DOWNLOAD   yt-dlp  NAME_OPTS + META_OPTS + progress template
         │     → PROGRESS …   every line, into the live record
         │     → FILE  …      the path after the move
         │     → NOTES  {…}   metadata as JSON
         ▼
     Author-Title_ID.mp4
         │
         ▼
  ③ ARCHIVE    format::writer  →  .sstr   (RS inner, P+Q outer, signed)
         │     format::reader  →  read back, verify, compare SHA-256
         │                                                        A5
         ├─ identical ──→ delete the MP4   (OUTPUT=sstr, the default)
         └─ anything else → keep the MP4, log why
         ▼
  ④ TRANSCRIPT  a SECOND yt-dlp run          A9
         │     → STEM …   → META {…}   → .vtt per language
         │     vtt → plain text, notes on top
         ▼
     Author-Title_ID.txt
         │
         ▼
     status: done          the live record cleared, the log written
```

Two flows are not on this diagram because they do not touch the queue at all:
`sstr` on a capture directly, and the Workspace's Services, which are that
same `sstr` reached with one key.

**The live record** is the thread that makes this legible while it happens: a
small object updated as yt-dlp's lines arrive, written into the entry at most
once a second (because every write is a turn at `queue.lock` that a
`ytq clip` may be waiting for), and read back by the window, by `ytq status`,
and by the Workspace's queue column — whichever happens to be looking.

---

## 5. The contract with yt-dlp

yt-dlp is **not a library here and never becomes one.** It is a program driven
over an argv and read back over stdout. That is the whole interface, and it is
worth being precise about, because it is the only place this crate depends on
something it does not control.

### What we send

| Group | Purpose |
|---|---|
| `NAME_OPTS` | the filename rule: up to three words of the uploader run together, title (cut to fit 140), id, in the URL-safe base64 alphabet and nothing else |
| `META_OPTS` | the same notes written into the MP4's own metadata, when ffmpeg is there |
| `tag_video()` | after the transcript run and before any capture: the full notes as the MP4's comment, the transcript as its lyrics, tags as keywords, chapters, and the thumbnail as cover, via an FFMETADATA file |
| progress template | one `PROGRESS` line per update, fields `\|`-separated in a fixed order |
| `--print` | `FILE`, `NOTES`, and on the transcript run `STEM` and `META` |

### What we read

**yt-dlp answers in tagged lines, and that is a protocol.** Every line of its
stdout is one of:

```
PROGRESS  pct|got|total|est|speed|eta|elapsed|frag|frags|fmt|vcodec|acodec|height|state
FILE      /abs/path/after/the/move.mp4
NOTES     {"webpage_url":…,"license":…,"title":…,"uploader":…,"channel":…}
STEM      /abs/path/without/extension        (transcript run)
META      {"title":…,"timestamp":…,"subtitles":…,…}   (transcript run)
[MetadataParser] …                            deliberately ignored
anything else                                 → the log, and the live "last" line
```

**Two hard-won points about this contract**, both of which are in the report
and both of which cost a day to find:

1. **`--print` puts yt-dlp in quiet mode**, and quiet mode hides the progress
   lines. Asking for a `FILE` line silently cost us every progress line, and
   the window sat blank through a three-minute merge. `--progress --no-quiet`
   asks for them back.
2. **An unknown line is never an error.** It goes to the log and to the live
   record's `last` field. A parser that insisted on knowing every line would
   break on the next yt-dlp release; one that keeps the last six lines as
   context for a failure message does not.

### What we read is cleaned where it comes in

**Every word of `NOTES`, `META` and the comments was chosen by a stranger**,
and so was any line of yt-dlp's that quotes the site. They go on to the
`.txt`, the video's tags, the capture's header, the queue, the log, a
notification and the terminal, and each of those gives some character a
meaning. So the text is cleaned once, at the door (`src/ytq/clean.rs`), and
escaped again at each exit:

| Where | What is done | By |
|---|---|---|
| `NOTES`, `META`, the comments, as parsed | control characters out; every string one line, but the description and a comment's text | `clean_info` |
| every line yt-dlp writes; the check's title | one line, no control characters | `one_line` |
| a caption file's words | control characters out, after the entities are undone | `clean` |
| a URL | refused if it holds a control character | `as_url` |
| a `FILE` or `STEM` line | believed only if the path is in `DIR` itself, in ytq's alphabet, and — for a YouTube video — ends in the id the URL gave | `own_path` |
| every yt-dlp command | `--` before the URL | `runner.rs` |
| the FFMETADATA file | `= ; # \`, newline and carriage return escaped; NUL left out | `ffescape` |
| the log, a notification, what `ytq` and `sstr verify` print | `^[` for an escape, line by line | `term::printable` |
| a Service's shell line | one quoted word | `services::quote` |

**A tagged line is checked, not believed.** The tags share yt-dlp's output
with everything it prints, and some of that quotes the site. What `NOTES`
and `META` carry is the site's own words in any case, and is cleaned. What
`FILE` carries is a path that ytq goes on to rewrite, record and — with
`OUTPUT=sstr` — remove, so a line that names somebody else's file is logged
and left alone. Giving yt-dlp's errors a pipe of their own was considered
and not done: the log would lose the order its lines were written in, and
yt-dlp quotes the site on its standard output too.

**A shell is started in two places, both the Workspace's**, where a Service
is a line a person can read and retype. `make shell-check` fails on a third.

**This is a deliberate difference from the Python ytq**, which writes what it
is given. It shows only where a site sends a control character or puts a
newline in a name, and the crosschecks — whose fixtures do neither — agree as
they did. The reasoning, and the run that found the four defects this
closes, are in copal's `docs/text-safety-lab-report.md`.

### Where it is allowed to change under us

Everything in that table is a *format string we send*, so a yt-dlp change
breaks it loudly and in one place. The one thing we read structurally is the
JSON of `NOTES` and `META`, and every field is picked with a
"present and truthy, else a stated default" helper — so a field that
disappears upstream degrades to `unknown` or `not stated` rather than to a
panic.

---

## 6. The seam: why transcripts work, and how comments ride the same rail

This is the agreement the comments work depends on, so it gets its own
section.

**A9 — a step that can fail alone must fail alone.**

The transcript is a **second yt-dlp run, after the video's**, and the reason
is exact: a caption download that fails makes the whole run exit non-zero,
`-i` or not, *even though the video was written*. Had captions been asked for
in the download run, a 429 on a subtitle — and YouTube answers 429 to captions
far sooner than to video — would have put a finished 200 MB download back in
the queue to be fetched again.

So the shape is:

```
   download  ──→ succeeds or fails on its own terms
        │
        └─→ transcript ──→ succeeds or fails on its own terms
                            and says which, in the "done" message:
                            "done: … + transcript"  /  "… (no transcript)"
```

The download's outcome is already decided and already written when the
transcript is attempted. **That is the seam**, and it has three properties
worth naming, because they are exactly what was asked for:

- **Isolated.** Nothing after the archive step can turn a finished download
  into an unfinished one.
- **Editable.** It is one function, with its own command line, its own
  timeout, and its own entry in the log.
- **Removable.** `SUBS=` in the config turns it off entirely and nothing else
  changes.

### Comments go on this rail, not beside it

The rule that follows: **the comment fetch is its own run with its own
failure**, not an extra flag on a run that already matters.

It is tempting to add `--write-comments` to the transcript run, since one is
already happening and the metadata line is already being parsed. It is the
wrong call, for the same reason the transcript is not on the download run: a
comment fetch is the slowest and most rate-limited thing yt-dlp does here, and
attaching it to the transcript would mean a 429 on comments costs you the
captions. The ladder only works if each rung is allowed to fall on its own.

| Step | Fails how | Costs what |
|---|---|---|
| download | on its own | everything after it |
| archive | on its own | the MP4 stays, and says why |
| transcript | on its own | `(no transcript)` in the done line |
| **comments** | **on its own** | **`(no discussion)`, and nothing else** |

What we take, where it exists:

- **the text** of each comment
- **the author** — the display name and the stable id, because a display name
  can be changed afterwards and the id cannot
- **when** it was written
- **what it answers** — `parent`, `'root'` or another comment's id, which is
  the difference between a discussion and a list
- **whether it is pinned**, which is the uploader's own mark on it
- **its like count**, with the same stamping caveat as every other count

Capped, and off by one setting, exactly as `SUBS` is.

**What cannot be taken, stated plainly:** X reply *text* is not available from
yt-dlp at all — the extractor has no comment extraction, `--write-comments`
returns nothing, and the public syndication endpoint returns a conversation
*count* and no replies. On an X post the count is recorded and the discussion
is absent. That is a hole with a name, not a silence.

A person can fill it. They read the replies in their browser, select them and
copy, and `ytq talk URL` (`src/ytq/talk.rs`) takes the copy apart into a
**Conversation** section, always the last of the post's `.txt`. It is not
called a Discussion because it holds less: a copy does not say who answered
whom, so it is a flat list; its times are "2h", so they are written "about";
a reply X had shortened is marked as cut; the advertisements are left out. X
drops the replies that have scrolled away, so a thread takes several copies:
at a terminal it waits for them, and each adds only what is new, by handle
and words. Another download of the
post writes its `.txt` anew and carries the section over.

---

## 7. The reference card

Every download carries a card saying where it came from and when it was taken.
It is written in **three places, deliberately**, because each survives a
different accident:

| Where | Survives | Lost when |
|---|---|---|
| `Author-Title_ID.txt` | being read by anything at all, forever | the file is deleted or separated |
| the MP4's own metadata | being copied, renamed, sent | the container is transcoded away |
| the `.sstr` header | everything above; it is the record | nothing short of losing the capture |

The card answers what a citation needs — **who published it, its full title,
when it was published, the URL, and when you retrieved it** — because a video
can be retitled, edited, made private or deleted after you saw it, and the
retrieval date is the only part of that a reader cannot reconstruct.

To that, this phase adds the counts, and the counts change the card's
character in a way worth stating:

> Title, author, published date and licence are properties of the **thing**.
> Views, likes, reposts and replies are properties of a **moment**. They are
> different the second after they are read.

So they are stamped with their own reading time, separate from `Downloaded:`
— two rows that are usually equal being cheaper than one row that is
sometimes a lie. A stamped count is a record; an unstamped one is a rumour.

---

## 8. Integrity: from a byte to a signature

Four mechanisms, at four scopes. They are separate on purpose — each one
catches a thing the others cannot, and each can be absent without disabling
the rest.

| Scope | Mechanism | Catches |
|---|---|---|
| a record's header | CRC-32 over the 28 bare header bytes, stored beside them | a header corrupted into a plausible one |
| a record's body | `body_crc` in that header | a body that decoded to the wrong bytes |
| a record's bytes | RS(255,223) inner code, interleaved | bit errors, corrected without anyone being told |
| a group of 16 | the P+Q outer rows of version 1 | **two whole records lost outright**, rebuilt |
| the whole stream | a hash chain, checkpointed and signed | any edit anywhere, including a re-ordering |
| the payload | its SHA-256, written into the capture | the capture being a faithful record of the wrong file |

### The chain

Each record has a hash of its own header and body:

```
record_hash   = SHA-256( 28-byte header ‖ plain body )
```

Those are linked, so a checkpoint commits to everything before it:

```
genesis       = SHA-256( "sstr-v0 genesis"    ‖ stream_id )
checkpoint(n) = SHA-256( "sstr-v0 checkpoint" ‖ checkpoint(n-1)
                         ‖ for each entry: seq ‖ record_hash )
```

A checkpoint is written every 64 records or 10 seconds, whichever comes
first. **Changing any record changes every checkpoint after it**, which is
what makes the chain worth more than a per-record hash: it fixes the *order*
and the *set*, not only the contents.

### The signature

The last link is signed, and this is where the no-dependency rule shows its
teeth:

```
message  = "sstr-v0 " ‖ stream_id ‖ checkpoint_digest
signed   = ssh-keygen -Y sign,     namespace  sstr@copal
verified = ssh-keygen -Y verify -n sstr@copal -f <allowed_signers>
```

**We shell out to `ssh-keygen` rather than vendoring Ed25519.** That is the
honest consequence of A8: the crate will not take a crypto dependency, and
writing our own signature scheme would be far worse than using the one every
machine already has. It buys three things beyond the bytes:

- the key is **the one already on the machine** — `SSTR_KEY` defaults to
  `~/.ssh/id_ed25519` when there is one, so signing is on without anybody
  configuring it;
- the signature is an **SSHSIG**, a format other tools can verify without
  this program;
- the **namespace** `sstr@copal` means a signature made here cannot be
  replayed as a git commit signature, or the reverse.

Signing is optional and its absence is stated, not hidden: `SSTR_KEY=` turns
it off, a machine with no key records unsigned, and the log says which of the
two happened on every archive. Verification is likewise opt-in — without an
`allowed_signers` file, `sstr verify` checks every hash and says the signature
was *not* checked, rather than quietly calling an unverified capture good.

### And the one that guards the deletion

Separately from all of the above, `archive()` computes the SHA-256 of the
**original file** and of the **played-back payload**, and compares them. This
is the agreement A5 rests on, and the distinction matters: the chain proves
the capture has not been altered *since it was written*; this comparison
proves it was written *from the right bytes in the first place*. Only the
second one earns the right to delete the MP4.

---

## 9. The configuration, as Copal sets it, and what lands on disk

Nothing below was typed into this machine except one line. Everything else is
a default doing its job — which is the design working, but it also means the
resolved state is not visible in any file, so it is written out here.

### What is actually on the disk

```
~/.config/copal/media.conf     — does not exist
~/.config/ytq/config           — one line:  DIR=~/Downloads/SharedVM
~/.config/ytq/auto             — exists, empty
```

### How a setting is resolved

```
   built-in defaults
        ↓  overridden by
   ~/.config/copal/media.conf      shared by sstr, ytq and the Workspace
        ↓  overridden by
   ~/.config/ytq/config            ytq's own file always wins
```

`KEY=VALUE`, `#` for comments, keys case-insensitive, quotes stripped, a
leading `~` expanded. **Four** settings are not in that chain at all, because
they are resolved by a function with a fallback rather than by a default
string — `OUTPUT`, `ARCHIVE_DIR`, `SSTR_KEY` and `COMMENTS` — and those four
are exactly the ones that decide what a download *becomes*.

That is not only a tidy grouping; it is enforced. The settings map is compared
to the Python ytq's `settings()` **byte for byte**, so a key the frozen
specification has never heard of cannot go in it. `COMMENTS` was put there
first, during phase 5, and five of the 32 comparisons failed within the hour —
which is the check doing precisely the job it exists for.

### The resolved state

| Setting | Value here | Where from |
|---|---|---|
| `DIR` | `~/Downloads/SharedVM` | **the one line that was typed** |
| `ARCHIVE_DIR` | `~/Downloads/SharedVM` | unset → falls back to `DIR` |
| `WORK` | `~/.cache/ytq/work` | unset → the built-in fallback; a download is put together there and copied once into a `DIR` on another filesystem (the 9p share), given 16 GiB free |
| `OUTPUT` | `mp4` | `~/.config/copal/media.conf`, which Copal now installs |
| `SSTR_KEY` | `~/.ssh/id_ed25519` | unset → the key that exists |
| `SUBS` | `en,en-orig,en-US,en-GB` | default |
| `COMMENTS` | `200` | unset → the built-in fallback |
| `FORMAT` | best mp4/avc1 + m4a, falling back | default |
| `POLL` | `1` | default |
| autostart | **on** | `~/.config/ytq/auto` exists |

### What happens when a link is copied

`~/.config/ytq/auto` exists, so Super+Shift+Y does not merely queue: a
background runner starts whenever nothing else is downloading, works the
queue, notifies as each file finishes, and leaves when the queue is empty.
Nothing has to be run by hand. **That one empty file is the difference
between a queue and an appliance.**

`OUTPUT` **was** unset, and its fallback is `sstr`: every download was
recorded into a capture, read back, verified against the original's SHA-256,
and only then was the MP4 removed. That is why MP4s stopped appearing — and
also why, on a folder whose whole purpose is that a Mac reads it over 9p, it
was the wrong default for this machine. A `.sstr` is not a file a player
opens, and a share full of them looks empty to everything but `sstr`.

So `OUTPUT=mp4` now comes from `~/.config/copal/media.conf`, which
`install_ytq` in copal-prep.sh writes through `install_home_once` — created
once, never written again, the user's from then on. The crate's own default
is still `sstr`, and that is not a contradiction: **the archive default and
the desktop default are answers to different questions**, and the one that
belongs to the machine is written where the machine's owner can see it.

Nothing is stranded in either direction. `sstr export DIR` writes a folder of
captures back out as the files they hold; `ytq --sstr URL` keeps one download
as a capture without editing anything.

### What lands on disk

`~/Downloads/SharedVM` is a symlink to `/mnt/share`, genuinely mounted — the
folder the Mac also sees. One download leaves **two files**:

```
Author-Title_ID.mp4      the video, with the notes in its metadata
Author-Title_ID.txt      the reference card, the description, the transcript
```

— or `.sstr` in place of the `.mp4` under `OUTPUT=sstr`, and both under
`both`. The `.txt` is owed to **every** download and no longer only to a
YouTube one: the notes cost no second yt-dlp run at all, since the metadata
is already in hand from the run that has just finished, and only the captions
need a YouTube video and a `SUBS` list. That was phase 5's gap and it is
closed.

A Reddit post gets the captions and the discussion as well (`urls::talks`).
yt-dlp's Reddit extractor gives neither, and since Reddit kept its `.json` for
signed-in accounts it gives nothing at all without one; Copal's yt-dlp plugin
`copal_reddit` (stage 10 writes it into `/etc/yt-dlp/plugins`) reads the
post's public page instead, after the stock extractor is refused: the video,
Reddit's captions with their one-cue-a-word karaoke folded into one cue a
line, the post's details, and the thread: the first page holds about 25
comments, and the plugin posts the page's own "more comments" forms after
it, the next top-level comments first and then the hidden replies, until
`reddit:max_comments` -- ytq's COMMENTS cap, passed for a Reddit URL only, so
a YouTube run line is unchanged -- or the thread runs out. Its
`comment_count` stays the post's, so the heading reads `135 of 149`; what
is missing is mostly deleted. A Reddit thread nests deeper than YouTube's one
level, so `discussion` draws a reply under the one it answers at any depth,
a `|  ` per level; a YouTube discussion is drawn as before. A Reddit video
with no captions answers its caption address with 403, and the plugin then
offers none rather than that address. Without the plugin a Reddit download
fails as it did before, and ytq asks for a Brave sign-in.

A post of photos is kept as a video. An X post of photos, a Reddit image or
gallery, and a YouTube community post (`youtube.com/post/ID`) were all "No
video could be found" to yt-dlp, and ytq rejected them. The same plugin
package now reads their photos at the stored size: X's from the post's own
GraphQL answer (a guest's, which the stock extractor has already read; X's
syndication endpoint, used at first, has refused every post with 403 since
December 2026), Reddit's from the post's page, YouTube's from the post's page. Its
`copal_slideshow` then makes them one MP4 inside yt-dlp, before yt-dlp's own
post-processors run: 5 s a photo, an animated GIF played through, a chapter
each, the first photo as the cover. An X post of text alone becomes a card
instead: the author's picture, name, `@handle` and date and the text,
wrapped by libass, held about as long as it takes to read (5 to 60 s); what
it replies to or quotes is shown smaller under it, and the card is the
cover. A Reddit post of text alone becomes the same card: `u/author`, the
date, the title and the text, around the author's Reddit picture. The notes
carry the text exactly, a long post's ("note tweet") in full. ytq downloads either as it would any video: it gets an `after_move:`
path to an MP4, with the true length and chapters in its notes, and names,
tags, notes and archives it the same way. Only its queue line needed a
change: when ytq checks the URL, yt-dlp names the photo's extension (`jpg`),
the plugin's height being already the video's, and `made_ext` shows the
`mp4` that is kept, so the line reads `1318p mp4`. A Reddit link post to an
article, such as an SEC filing, is still not media: it is rejected as the
linked page's "Unsupported URL".

An X video usually has captions X made itself, in its HLS playlist, and
yt-dlp lists them as subtitles. The transcript run therefore asks for them on
an X post too. yt-dlp cannot say who wrote them, so the Captions row says
"from X: nearly always its speech recognition". A post without any is not a
failure: its done line says `+ notes`.

A post can be deleted between the queue and the download. The check has read
it by then, so an X or Reddit post's fields are kept from the check in
`posts/` beside the queue (`src/ytq/seen.rs`). A download that fails for good
writes them out as the `.txt`, saying why there is no video; one that
succeeds removes them; an unused one goes after 90 days.

An X post that X shows only to someone signed in -- marked sensitive, or
from a protected account -- fails with yt-dlp's "... Use --cookies", which
ytq already counts as a cookie problem: `c` (or `ytq cookies`) retries it
through yt-brave with Brave's cookies, yt-dlp's own way in. For that Brave
must be signed in to X: `i` in the window on an X post, `ytq x signin`, or
Sign in to X in the menu opens X's sign-in page through copal's `copal-x`,
and Brave keeps the session until X ends it (`ytq x` shows until when, from
the cookie's date; whether there is one is read from its name, never its
value). A post's thread -- the author's own replies, "2)" and on -- is not
read: X shows a conversation only through a private query of its web
client. A post that says it goes on (a 👇 or 🧵, "thread", "below", "1/")
gets a line in the log saying so, and each reply's own link can be queued:
it is a post like any other, read anonymously.

A `.torrent` link never reaches yt-dlp, whose generic extractor would keep
the .torrent itself as a "direct video link". `src/ytq/runner/torrent.rs`
reads it, and runs aria2c the way the runner runs yt-dlp: one foreground
child, no daemon and no RPC, its progress line parsed into the live record.
The payload goes straight into `DIR/NAME/`, never through WORK, because a
torrent can be larger than the local disk and a resume needs the partial
files in place. Before it starts, the free space is checked against what is
still missing; after it ends, every file's size is checked against the
torrent and the padding files (BEP 47) are removed.

Torrents have a lane of their own. `serve()` runs a second thread that claims
only `.torrent` entries, while its main loop claims everything else, so one
torrent and one video download at once: a torrent can take a day, and no
video waits on it. It is still one queue file and one `run.lock`, and the
runner leaves only when both lanes are done.

A cookie problem on an X post first asks `copal-x check` whether Brave is
signed in to X already. If it is, a sign-in page would change nothing, and
the wait it starts -- for Brave to write its cookie file -- would last until
something else made Brave write it (21 minutes, the first time it was
seen): ytq puts the post straight back as a cookie retry instead, and the
log says so. A cookie problem is also never one that names X's embed
(syndication) endpoint, which takes no account at all (`NOT_COOKIE_WORDS`).

A Hacker News item (`news.ycombinator.com/item?id=N`) is kept by
copal_hackernews, which yt-dlp lacked: the story as a card -- the title and
its site, an Ask or Show HN's text, the points, the comment count and the
address it links to, around HN's own icon -- and its discussion from the
item's own page, in HN's order, each comment under the one it answers, a
[flagged] or [deleted] one kept as that so its replies keep their place.
HN sends the whole thread in a page or two, so all of it is read, past the
COMMENTS cap (which is there for what each comment costs to fetch); empty
COMMENTS still asks for none. The article the story links to is not
fetched; a video it links to can be queued by its own address.

Its Notes block names where a post came from in whichever way its site means
it — `r/SUBREDDIT` for Reddit, the `@handle` for x.com, the channel for
YouTube when that is not simply the uploader's name again — along with the
site, how long the thing runs, and, on Reddit alone, the downvotes it gives.

Names carry up to three words of the uploader, the title and the id, in the
URL-safe base64 alphabet and nothing else. Observed in that folder now: 26
captures, 41 text files, and 117 older `.mp4` and `.webm` from before
archiving was in effect, in 24 GB.

### Choosing what is kept

| `OUTPUT` | Leaves | For |
|---|---|---|
| `sstr` | the capture and the text | the archive, and the crate's default |
| `both` | the capture, the MP4, and the text | keeping something every player opens |
| `mp4` | the MP4 and the text | a share another machine reads — what Copal installs |

**If what is wanted is "the file, plus its text, plus the archive", that is
`OUTPUT=both`** — one line in `~/.config/ytq/config`, and neither is deleted.
Nothing else changes.

Three ways to decide it, in the order they are read:

```
~/.config/copal/media.conf   OUTPUT=mp4     sstr, ytq and the Workspace
~/.config/ytq/config         OUTPUT=both    ytq alone, and it wins
ytq --sstr URL                              this one download, and it wins over both
```

And the fourth, for a decision already made the other way:

```
sstr export DIR              every capture in a folder, back out as its file
```

which is the Workspace's **X** on a folder, and is why `OUTPUT` is a choice
rather than a commitment.

### One risk worth writing down

`videos_dir()` takes `~/Downloads/SharedVM` **only when it is really a mount**
— checking device and inode — and falls back to `~/Videos` otherwise,
precisely so that an unmounted share cannot be filled as if it were a folder
on the root disk.

Setting `DIR` explicitly, as is done here, **bypasses that guard.** The value
is the same one the default would choose today, so nothing is wrong now. But
if `/mnt/share` is ever not mounted when a download runs, the explicit setting
still points at the empty mount point, and the video goes onto the root
filesystem instead. Removing that one line restores the guard and changes
nothing else while the share is up.

---

## 10. What is checked, and against what

| Battery | Holds | Count |
|---|---|---|
| `crosscheck` | `sstr` against the frozen Python prototype, at version 0 | 44 |
| `outer-check` | version 1's P+Q: two lost records rebuilt where version 0 loses both | 26 |
| `ytq-crosscheck` | urls, settings, queue, clipboard against the Python ytq | 32 |
| `ytq-runner-crosscheck` | downloads, stops, cookies, retries, transcripts | 51 |
| `ytq-archive-check` | `OUTPUT`, `ARCHIVE_DIR`, `SSTR_KEY` | 34 |
| `ytq-window-crosscheck` | the window beside the Python one, in tmux | 133 |
| `workspace-check` | the Browser's columns against `ls`, the keys, the frame | 80 |
| `ytq-hostile-check` | ytq against a yt-dlp whose every field carries an attack: nothing run, no control character kept or printed, no forged row, the tags whole, no file touched that is not the download's | 36 |
| `ytq-post-check` | an X post: its words kept when queued and written when it is gone, its captions, its pasted replies | 17 |
| | **total** | **453** |
| `shell-check` | a shell is started by the Workspace's Services and nowhere else | — |
| `shell-lint` | shellcheck over every script here, these checks included: anything it says fails, and so does a script with no `set -u` or a guessable name in `/tmp` | — |

**Two specifications, both frozen, both Python**: `tests/reference/copal-sstr.py`
for the format at version 0, and `tests/reference/ytq.py` for the queue, the
clipboard, the settings and the filenames. Neither is changed to make a test
tidier — they are the chain back to what was agreed, and a chain that is
adjusted to fit is not holding anything.

**Where there is no Python, there is an experiment instead.** Version 1 had
none, so its bar was falsifiable and run both ways: damage a capture so two
records of one group are lost; version 0 loses them, version 1 plays back
byte-identical. *A battery that only ever passes is measuring the battery.*
The comments work is in the same position and takes the same answer —
recorded payloads rendered to an expected `.txt`, byte for byte.
