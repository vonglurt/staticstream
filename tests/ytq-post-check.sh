#!/bin/sh
# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Paul Richeson
#
# ytq-post-check.sh -- make ytq-post-check: an X post through ytq, against a
# stand-in yt-dlp and no network. Its words are kept when it is queued and
# written out when it is gone by the time it is downloaded; X's captions
# become its transcript; and 'ytq talk' puts pasted replies in its .txt,
# where another download of the post leaves them.
#
# Every condition is a string in single quotes that check() hands to eval.
# shellcheck disable=SC2016

set -u
ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
SSTR=${SSTR:-$ROOT/target/release/sstr}
# Left unquoted where it is called, so that 'sstr ytq' is two words.
YTQ=${YTQ:-$SSTR ytq}

W=$(mktemp -d "${TMPDIR:-/tmp}/sstr-ytq-post.XXXXXX")
trap 'rm -rf "$W"' EXIT INT TERM
FAILED=0
PASSED=0
ok() { PASSED=$((PASSED + 1)); [ -n "${VERBOSE:-}" ] && printf '  ok      %s\n' "$1"; return 0; }
bad() { FAILED=$((FAILED + 1)); printf '  FAIL    %s\n' "$1"; }
check() { if eval "$2"; then ok "$1"; else bad "$1"; fi; }

mkdir -p "$W/stub" "$W/dl" "$W/.config/ytq"
printf 'DIR=%s/dl\nOUTPUT=mp4\nWORK=off\n' "$W" > "$W/.config/ytq/config"
cat > "$W/stub/yt-dlp" <<'SH'
#!/bin/sh
for url; do :; done
id=${url##*/}; id=${id%%\?*}
stem="Ann-hello_$id"
meta='{"webpage_url": "'$url'", "webpage_url_domain": "x.com", "extractor_key": "Twitter", "title": "hello", "uploader": "Ann", "uploader_id": "ann", "description": "hello, all of it", "timestamp": 1798650000, "resolution": "9x9", "subtitles": {"en": []}}'
case " $* " in
*" --version "*) echo 2026.01.01; exit 0;;
*" --simulate "*) printf 'STEM %s\nMETA %s\nhello\t720\tmp4\n' "$stem" "$meta"; exit 0;;
esac
if [ -e "$HOME/gone" ]; then echo "ERROR: [twitter+copal] 14031: X says this post is gone: deleted, or taken down" >&2; exit 1; fi
case " $* " in
*" --skip-download "*)
    printf 'STEM %s\nMETA %s\n' "$HOME/dl/$stem.mp4" "$meta"
    [ -e "$HOME/mute" ] || printf 'WEBVTT\n\n00:00:00.400 --> 00:00:02.481\n<X-word-ms ms=1,2 index=1>spoken words</X-word-ms>\n' > "$HOME/dl/$stem.en.vtt";;
*)  echo video > "$HOME/dl/$stem.mp4"
    printf 'FILE %s\nNOTES %s\n' "$HOME/dl/$stem.mp4" "$meta";;
esac
SH
for b in wl-paste xclip ffmpeg ffprobe copal-x; do printf '#!/bin/sh\nexit 1\n' > "$W/stub/$b"; done
printf '#!/bin/sh\nexit 0\n' > "$W/stub/notify-send"
for b in brave flatpak xdg-open; do printf '#!/bin/sh\necho "%s $*" >> "$HOME/opened"\n' "$b" > "$W/stub/$b"; done
chmod +x "$W/stub"/*
# shellcheck disable=SC2086 # two words, on purpose
ytq() { env -u XDG_CONFIG_HOME -u XDG_DATA_HOME -u XDG_CACHE_HOME HOME="$W" PATH="$W/stub:$PATH" $YTQ "$@"; }

U='https://x.com/ann/status/14031?s=20'
T="$W/dl/Ann-hello_14031.txt"
# shellcheck disable=SC2034 # read in the conditions
P="$W/.local/share/ytq/posts/x-14031.json"
# shellcheck disable=SC2034
L="$W/.local/share/ytq/ytq.log"
POSTS="Conversation\nBob\n@bob\n·\n2h\nfirst\nCo\n\n@co\nAd\nBuy it\nAnn\n@Ann\n·\n1h\nthanks\n"

# Queued, then deleted before the download.
ytq add --no-run "$U" >/dev/null
touch "$W/gone"
ytq run >/dev/null 2>&1
check 'a post that is gone leaves its words' 'grep -q "^hello, all of it$" "$T" && grep -q "Video: *none downloaded" "$T"'
check 'and the reason it is all there is' 'grep -q "None: ERROR: .*this post is gone" "$T"'
check 'the failed line names the file' 'grep -q "failed: hello .*its words are kept: Ann-hello_14031.txt" "$L"'
check 'a 403 in its number asks for no sign-in' '[ ! -e "$W/opened" ] && ! grep -q "sign-in" "$L"'
check 'its words stay for another try' '[ -s "$P" ]'

# Its replies, pasted.
printf '%b' "$POSTS" | ytq talk "$U" - > "$W/talk"
check 'the replies go in, the advertisement does not' 'grep -q "^Conversation  (2 replies, pasted from X)$" "$T" && ! grep -q "Buy it" "$T"'
check 'the author is marked' 'grep -q "^  Ann  (@Ann) .*\* the post.s author$" "$T"'
cp "$T" "$W/before"
printf '%b' "$POSTS" | ytq talk 'https://twitter.com/Ann/status/14031' - > "$W/talk"
check 'the same paste changes nothing' 'cmp -s "$T" "$W/before" && grep -q "^0 new, 2 in" "$W/talk"'
check 'a paste with no replies is refused' '! echo "$U" | ytq talk "$U" - 2>/dev/null'
check 'so is a link that is not to a post' '! printf '%b' "$POSTS" | ytq talk https://example.com/a - 2>/dev/null'

# Downloaded after all.
rm "$W/gone"
ytq retry "$U" >/dev/null
ytq run >/dev/null 2>&1
check 'the captions are its transcript' 'grep -q "^Transcript$" "$T" && grep -q "^spoken words$" "$T" && grep -q "Captions: *en, from X" "$T"'
check 'the pasted replies are still there, once and last' '[ "$(grep -c "^Conversation  (2 replies" "$T")" = 1 ] && tail -n 1 "$T" | grep -q "^    thanks$"'
check 'its kept words are removed' '[ ! -e "$P" ]'

# A post with no captions is no failure, and one never seen gets a file.
touch "$W/mute"
ytq add --no-run https://x.com/ann/status/15 >/dev/null
ytq run >/dev/null 2>&1
check 'no captions is notes, not a missing transcript' 'grep -q "done: Ann-hello_15.mp4 + notes" "$L"'
printf '%b' "$POSTS" | ytq talk https://x.com/ann/status/16 - > "$W/talk"
check 'replies to a post ytq never had get a file' 'grep -q "^Conversation  (2 replies" "$W/dl/ann-X_post_16.txt"'

# At a terminal it waits: the URL on the clipboard first, then two copies.
if command -v python3 >/dev/null 2>&1; then
    printf '#!/bin/sh\ncat "$HOME/clip"\n' > "$W/stub/wl-paste"
    printf '%s' "$U" > "$W/clip"
    cat > "$W/tty.py" <<'PY'
import os, pty, signal, sys, time
home, first, second, *cmd = sys.argv[1:]
pid, fd = pty.fork()
if pid == 0:
    os.execvp(cmd[0], cmd)
for text in (first, second):
    time.sleep(1.5)
    open(home + "/clip.new", "w").write(text)
    os.rename(home + "/clip.new", home + "/clip")
time.sleep(1.5)
os.kill(pid, signal.SIGINT)
os.waitpid(pid, 0)
PY
    # shellcheck disable=SC2086 # two words, on purpose
    env -u XDG_CONFIG_HOME -u XDG_DATA_HOME HOME="$W" PATH="$W/stub:$PATH" python3 -I "$W/tty.py" "$W" \
        "$(printf '%b' "$POSTS")" "$(printf 'Dee\n@dee\n·\n3m\nlater\n')" $YTQ talk "$U"
    check 'at a terminal each copy is added as it is made' 'grep -q "^Conversation  (3 replies" "$T" && grep -q "^    later$" "$T"'
fi
rm "$W/mute"
ytq transcript "$U" >/dev/null
check 'ytq transcript keeps the pasted replies' 'grep -q "^spoken words$" "$T" && grep -q "^    thanks$" "$T"'

if [ "$FAILED" -gt 0 ]; then
    printf '  FAIL    ytq-post-check: %s of %s\n' "$FAILED" "$((FAILED + PASSED))"
    exit 1
fi
printf '  ok      ytq-post-check: %s conditions hold\n' "$PASSED"
