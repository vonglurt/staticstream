# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Paul Richeson
#
# staticstream -- Static Stream, the sstr command, ytq, and their Workspace.
#
#   make                 this list
#   make check           what a commit must pass
#   make run ARGS=paths  the sstr command, with arguments
#
# Everything except `tools`, `dist` and `publish` needs nothing but cargo.
# copal-build compiles this checkout on machines that never reach the
# internet, and it calls cargo, not make, so no step here may be one the
# build depends on. Nothing here writes inside a tracked file either: a
# modified tracked file makes `git pull --ff-only` refuse every update after
# it.
#
# ONE CRATE. This was a five-package workspace until the release; the format,
# the armor, ytq and the Workspace are modules of one package named after the
# repository, so `--workspace` and `-p` are gone from every line below and
# `cargo install --path .` installs all three binaries at once.

CARGO ?= cargo
# cargo install writes binaries into $(ROOT)/bin; ~/.local/bin is on Copal's PATH.
ROOT ?= $(HOME)/.local
ARGS ?=

RED = \033[31m
OFF = \033[0m

.DEFAULT_GOAL := help
.PHONY: help build run workspace test deps check workspace-check install tools dist package publish clean

help: ## this list
	@printf 'staticstream -- make TARGET\n\n'
	@grep -E '^[a-z-]+: .*## ' $(MAKEFILE_LIST) | sed 's/:.*## /|/' | awk -F'|' '{printf "  make %-10s %s\n", $$1, $$2}'

build: ## release build of all three binaries; also writes Cargo.lock the first time
	$(CARGO) build --release

run: ## the sstr command:  make run ARGS='paths'
	$(CARGO) run --release --quiet --bin sstr -- $(ARGS)

workspace: ## the terminal Workspace
	$(CARGO) run --release --quiet --bin sstr-workspace -- $(ARGS)

test: ## the tests, including the constants against the frozen prototype
	$(CARGO) test --quiet

deps: ## prove Cargo.lock names no crate from outside this repository
	@test -f Cargo.lock || { printf '$(RED)error:$(OFF) no Cargo.lock -- run make build once, and commit it\n'; exit 1; }
	@if grep -q '^source = ' Cargo.lock; then \
	    printf '$(RED)error:$(OFF) Cargo.lock names crates from outside this repository:\n'; \
	    grep -B2 '^source = ' Cargo.lock | sed -n 's/^name = /  /p'; exit 1; fi
	@printf '  ok      no external crates: %s package, and it is this one\n' "$$(grep -c '^name = ' Cargo.lock)"

# The ytq crosschecks run against the binary, not `sstr ytq`: step 2e's bar is
# that the whole crosscheck passes with `ytq` in the Python one's place, so
# that is what a commit must pass. Run by hand (make ytq-crosscheck) they take
# their default and exercise `sstr ytq` instead, so both spellings are covered.
YTQ_BIN = $(CURDIR)/target/release/ytq

check: deps ## what a commit must pass: no external crates, the tests, an offline release build, the crosscheck
	$(CARGO) test --offline --locked --quiet
	$(CARGO) build --release --offline --locked
	@sh tests/crosscheck.sh
	@SSTR='$(CURDIR)/target/release/sstr' sh tests/outer-check.sh
	@YTQ='$(YTQ_BIN)' sh tests/ytq-crosscheck.sh
	@YTQ='$(YTQ_BIN)' sh tests/ytq-runner-crosscheck.sh
	@YTQ='$(YTQ_BIN)' sh tests/ytq-archive-check.sh
	@YTQ='$(YTQ_BIN)' sh tests/ytq-window-crosscheck.sh
	@WS='$(CURDIR)/target/release/sstr-workspace' sh tests/workspace-check.sh
	@YTQ='$(YTQ_BIN)' sh tests/ytq-hostile-check.sh
	@YTQ='$(YTQ_BIN)' sh tests/ytq-torrent-check.sh
	@YTQ='$(YTQ_BIN)' sh tests/ytq-post-check.sh
	@sh tests/shell-check.sh
	@sh tests/shell-lint.sh
	@printf '  ok      check passed\n'

crosscheck: ## the Rust sstr against the frozen prototype: both directions, damage, armor
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/crosscheck.sh

## outer-check: version 1's outer code -- two records of a group lost, and
## rebuilt, where version 0 loses them
.PHONY: outer-check
outer-check:
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/outer-check.sh

ytq-crosscheck: ## the Rust ytq against the Python ytq of tests/reference: urls, settings, queue, clipboard
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/ytq-crosscheck.sh

# YTQ_REAL=0 leaves out the real download of jNQXAC9IVRw; without a network it is left out anyway.
ytq-runner-crosscheck: ## the Rust runner against the Python ytq's: downloads, stops, cookies, retries, transcripts
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/ytq-runner-crosscheck.sh

ytq-archive-check: ## the Rust ytq archiving downloads into Static Stream: OUTPUT, ARCHIVE_DIR, SSTR_KEY
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/ytq-archive-check.sh

## shell-lint: shellcheck over every script here, the checks included;
## anything it says fails
.PHONY: shell-lint
shell-lint:
	@sh tests/shell-lint.sh

## shell-check: a shell is started by the Workspace's Services and by
## nothing else; a new `Command::new("sh")` fails until it is listed by hand
.PHONY: shell-check
shell-check:
	@sh tests/shell-check.sh

# The tags need ffmpeg and ffprobe; without them that section is skipped.
.PHONY: ytq-hostile-check
ytq-hostile-check: ## the Rust ytq against a yt-dlp whose every field carries an attack: commands, control characters, forged rows, tags
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/ytq-hostile-check.sh

.PHONY: ytq-post-check
ytq-post-check: ## ytq on an X post, against a stand-in yt-dlp: words kept when queued, captions, pasted replies
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/ytq-post-check.sh

.PHONY: ytq-torrent-check
ytq-torrent-check: ## ytq on a .torrent link, against a stand-in aria2c: the folder, the .txt, the filler, a retry
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/ytq-torrent-check.sh

# Needs tmux and Python's curses; without either it is skipped.
ytq-window-crosscheck: ## the Rust window beside the Python ytq's curses window, in tmux: screens, keys, worker, watcher
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/ytq-window-crosscheck.sh

# Needs tmux; without it it is skipped. Phase 3 has no Python to compare
# against, so the bar is the report's own: a column is what `ls` would show.
workspace-check: ## the Workspace's Browser in tmux: the columns against ls, the keys, the frame
	@$(CARGO) build --release --offline --locked --quiet
	@VERBOSE=1 sh tests/workspace-check.sh

# ytq is installed from here since step 2e: it does everything the Python one
# did, and that one is retired from copal-prep.sh. $(ROOT)/bin comes before
# /usr/local/bin on Copal's PATH, so this is the ytq that Super+Shift+Y and
# every `ytq` typed in a shell now reach. One crate, so one install: it puts
# sstr, ytq and sstr-workspace there together.
# --force, AND IT IS NOT A SHRUG. cargo records which package owns each
# installed binary, and until the release this crate WAS three packages --
# staticstream-cli, -ytq and -workspace, one per binary. ba7ec84 collapsed them
# into one crate named after the repository; what it could not reach was
# $(ROOT)/.crates.toml on machines that had already installed the old three.
# Those machines still read
#
#     binary `sstr` already exists in destination as part of
#     `staticstream-cli v0.1.0 (.../crates/staticstream-cli)`
#
# and refuse, naming three package directories that no longer exist. So the
# conflict being overridden here is THIS CRATE'S OWN FORMER NAMES, and cargo
# says as much when it resolves it -- "Replaced package staticstream-cli with
# staticstream" -- after which the registry holds one entry and the flag has
# nothing left to do. It is kept because the machine that has not run it yet
# is the one that needs it, and because `make install` from a path checkout
# means "install what I just built", which is what --force means.
#
# ON COPAL THIS IS NOT THE INSTALLER. copal-build symlinks target/release into
# ~/.local/bin, so a rebuild is live with no install step at all; cargo copies
# instead, and a copy goes stale the next time you build. Whichever ran last
# wins, harmlessly, and `copal-build staticstream` puts the symlinks back.
install: ## sstr, ytq and sstr-workspace into ~/.local/bin (ROOT=DIR for DIR/bin)
	$(CARGO) install --locked --offline --force --root $(ROOT) --path .

tools: ## what `make dist` needs for the targets that are not this machine
	@printf 'make dist builds THIS machine with nothing but cargo. The other\n'
	@printf 'targets of V-E need two things, and dist.sh names whichever is\n'
	@printf 'missing when you run it:\n\n'
	@printf '  a standard library for each  rustup target add aarch64-unknown-linux-musl \\\n'
	@printf '                                 armv7-unknown-linux-musleabihf x86_64-unknown-linux-musl\n'
	@printf '  a linker                     apk add zig && cargo install cargo-zigbuild\n\n'
	@printf "Alpine packages both, and its own rust ships only this target's\n"
	@printf 'standard library -- which is why a cross build wants rustup at all.\n'
	@if command -v apk >/dev/null 2>&1; then printf '\nOn Alpine:  doas apk add rustup zig && rustup-init\n'; fi

dist: check ## release binaries for this machine and the targets of V-E, into dist/
	@sh tools/dist.sh

# ---- crates.io ------------------------------------------------------------
#
# One crate, so one publish, and it is gated on a clean check in this tree,
# now. Nothing goes to crates.io that has not been built and looked at first,
# and `package` is how to look: it prints the file list the tarball will have.
# A crates.io name is permanent -- yank is the most that can ever be undone.

package: check ## the crate tarball, and what is in it -- pushes nothing
	$(CARGO) package --locked --list
	$(CARGO) package --locked

publish: check ## the one cargo publish call
	$(CARGO) publish --locked

clean: ## remove target/ and dist/
	$(CARGO) clean
	rm -rf dist
