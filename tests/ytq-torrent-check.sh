#!/bin/sh
# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Paul Richeson
#
# ytq-torrent-check.sh -- make ytq-torrent-check: ytq on a link to a .torrent,
# against a stand-in aria2c (tests/standin/aria2c). No network, no real queue.
#
# Every condition is a string in single quotes that check() hands to eval, as
# in the other checks here: written in this file, never read from anywhere.
# shellcheck disable=SC2016,SC2034

set -u
ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
# Left unquoted where it is called, so that 'sstr ytq' is two words.
YTQ=${YTQ:-$ROOT/target/release/sstr ytq}
command -v python3 >/dev/null 2>&1 || { printf '  --      ytq-torrent-check skipped: no python3 for the stand-in aria2c\n'; exit 0; }

W=$(mktemp -d "${TMPDIR:-/tmp}/sstr-ytq-torrent.XXXXXX")
trap 'rm -rf "$W"' EXIT INT TERM
FAILED=0
PASSED=0
ok() { PASSED=$((PASSED + 1)); [ -n "${VERBOSE:-}" ] && printf '  ok      %s\n' "$1"; return 0; }
bad() { FAILED=$((FAILED + 1)); printf '  FAIL    %s\n' "$1"; }
check() { if eval "$2"; then ok "$1"; else bad "$1"; fi; }

mkdir -p "$W/stub" "$W/fix" "$W/home/.config/ytq" "$W/out"
cp "$ROOT/tests/standin/aria2c" "$W/stub/aria2c"
printf '#!/bin/sh\necho "$*" >> "$HOME/ytdlp.log"\ncase "$*" in *--simulate*) printf "Vid\\t720\\tmp4\\n"; exit 0 ;; *--version*) ;; *) rm -f "$HOME/slow" ;; esac\nexit 1\n' > "$W/stub/yt-dlp"
printf '#!/bin/sh\nexit 0\n' > "$W/stub/notify-send"
chmod +x "$W/stub"/*
printf 'DIR=%s\n' "$W/out" > "$W/home/.config/ytq/config"
printf 'd13:creation datei0e4:infod5:filesld6:lengthi5e4:pathl6:Side A14:one [1992].mp3eed4:attr1:p6:lengthi3e4:pathl17:.____padding_file1:1eee4:name4:tapeee' > "$W/fix/tape_archive.torrent"
printf '<html>not here</html>' > "$W/fix/page.torrent"
printf '{"result":{"title":"The Tape","date":"1992","description":"<div>Two <b>sides</b></div>"}}' > "$W/fix/metadata"

export HOME="$W/home" FIXTURES="$W/fix" PATH="$W/stub:$PATH"
unset XDG_CONFIG_HOME XDG_DATA_HOME
URL=https://archive.org/download/tape/tape_archive.torrent
T="$W/out/tape"
# With no terminal, what ytq says is in its log.
LOG="$HOME/.local/share/ytq/ytq.log"

touch "$HOME/broken"
$YTQ add --no-run "$URL" https://archive.org/download/tape/page.torrent https://archive.org/download/tape/gone.torrent > /dev/null
$YTQ run < /dev/null > /dev/null 2>&1
check 'a download that breaks twice is failed'      '$YTQ list | grep -q "failed"'
check 'and says why, in aria2c'"'"'s words'         'grep -q "failed: tape -- .*it broke" "$LOG"'
check 'a page called .torrent is refused'           'grep -q "page.torrent -- it is not a .torrent" "$LOG"'
check 'a .torrent that is not there is refused'     'grep -q "gone.torrent -- .*errorCode=3" "$LOG"'

rm "$HOME/broken"
$YTQ retry "$URL" > /dev/null
$YTQ run < /dev/null > /dev/null 2>&1
check 'a retry finishes it'                         'grep -q "done: tape (1 file 5 B) + notes" "$LOG"'
check 'its files are in a folder of its own'        '[ "$(wc -c < "$T/Side A/one [1992].mp3")" -eq 5 ]'
check 'the padding is gone, and its folder'         '[ ! -e "$T/.____padding_file" ]'
check 'the .torrent is kept beside them'            'cmp -s "$T/tape.torrent" "$W/fix/tape_archive.torrent"'
check 'the .txt has the title and the item page'    'grep -q "^Title: *The Tape$" "$T/tape.txt" && grep -q "^Page: *https://archive.org/details/tape$" "$T/tape.txt"'
check 'the .txt links each file, spelled for a URL' 'grep -qF "https://archive.org/download/tape/Side%20A/one%20%5B1992%5D.mp3" "$T/tape.txt"'
check 'the .txt says it is complete'                'grep -q "^Status: *complete, " "$T/tape.txt"'
check 'aria2c did not seed, or read a config'       'grep -e "--seed-time=0" "$HOME/aria2c.log" | grep -qe "--no-conf=true"'
check 'yt-dlp was asked nothing about it'           '! grep -q torrent "$HOME/ytdlp.log" 2>/dev/null'
check 'nothing of it is left in the data folder'    '[ -z "$(ls "$HOME/.local/share/ytq/torrents")" ]'

# The torrent is held until a video's download starts, and gives up if none does.
touch "$HOME/slow"
$YTQ forget "$URL" > /dev/null
: > "$LOG"
$YTQ add --no-run "$URL" https://example.org/video > /dev/null
$YTQ run < /dev/null > /dev/null 2>&1
check 'a video downloads beside a torrent, not after' '[ ! -e "$HOME/slow" ] && ! grep -q "nothing else was let run" "$LOG"'
check 'and the torrent finishes'                    'grep -q "done: tape" "$LOG"'
check 'the runner leaves when both lanes are done'  'tail -1 "$LOG" | grep -q "the queue is empty, leaving"'

if [ "$FAILED" -eq 0 ]; then
    printf '  ok      ytq-torrent-check: %s conditions\n' "$PASSED"
else
    printf '  FAIL    ytq-torrent-check: %s of %s\n' "$FAILED" "$((PASSED + FAILED))"
    exit 1
fi
