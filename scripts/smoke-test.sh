#!/usr/bin/env bash
# End-to-end test against a private tmux server: init, sidebar creation,
# drawing, agent states from a stand-in daemon, the strip layout on narrow windows, compact mode,
# the status bar and hiding.
# Usage: smoke-test.sh PATH_TO_TMUX_AGENTBAR

BIN="$(realpath "$1")"
TMP="$(mktemp -d)"
SOCKET="agb-smoke-$$"
REAL_TMUX="$(command -v tmux)"
FAILED=0

cleanup() {
  "$REAL_TMUX" -L "$SOCKET" kill-server 2>/dev/null
  rm -rf "$TMP"
}
trap cleanup EXIT

# Every tmux call, the binary's own included, goes to the test server
mkdir -p "$TMP/bin"
cat >"$TMP/bin/tmux" <<EOF
#!/bin/sh
exec "$REAL_TMUX" -L "$SOCKET" -f /dev/null "\$@"
EOF
chmod +x "$TMP/bin/tmux"
export PATH="$TMP/bin:$PATH"
unset TMUX TMUX_PANE
export TMUX_TMPDIR="$TMP"
# Where the sidebars look for tmux-harnessd (the default is derived from
# $XDG_RUNTIME_DIR and the tmux socket's name, which the unit tests cover)
HARNESS_SOCK="$TMP/harness.sock"
export TMUX_HARNESS_SOCKET="$HARNESS_SOCK"

fail() {
  printf 'FAIL: %s\n' "$*" >&2
  FAILED=1
}

# Retries a check for a few seconds: the hooks run in the background
eventually() {
  local i
  for i in $(seq 1 30)
  do
    if "$@"
    then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

sidebars() {
  tmux list-panes -a -F '#{window_id} #{pane_width}x#{pane_height} #{@agb_sidebar}' | awk '$3 == 1'
}

sidebar_count_is() {
  [[ "$(sidebars | wc -l)" -eq "$1" ]]
}

sidebar_of() {
  tmux list-panes -t "$1" -F '#{pane_id} #{@agb_sidebar}' | awk '$2 == 1 { print $1 }'
}

sidebar_size_is() {
  [[ "$(tmux list-panes -t "$1" -F '#{pane_width}x#{pane_height} #{@agb_sidebar}' | awk '$2 == 1 { print $1 }')" == "$2" ]]
}

captured_contains() {
  local pane
  pane="$(sidebar_of "$1")"
  [[ -n "$pane" ]] && tmux capture-pane -p -t "$pane" | grep -qF -- "$2"
}

option_is() {
  [[ "$(tmux show-options -pv -t "$1" "$2" 2>/dev/null)" == "$3" ]]
}

tmux new-session -d -s smoke -x 200 -y 50 -n agent-one 'sleep 600'
tmux new-window -d -t smoke -n logs 'sleep 600'
AGENT_PANE="$(tmux list-panes -t smoke:agent-one -F '#{pane_id}' | head -n 1)"
W1="$(tmux display-message -p -t smoke:agent-one '#{window_id}')"
W2="$(tmux display-message -p -t smoke:logs '#{window_id}')"

tmux set-option -g @agb-mode full
tmux set-option -g @agb-hide-status strip
"$BIN" init || fail "init"

eventually sidebar_count_is 2 || fail "expected 2 sidebars: $(sidebars)"
eventually sidebar_size_is "$W1" "26x50" || fail "column size: $(sidebars)"
eventually captured_contains "$W1" "agent-one" || fail "sidebar does not draw the window names"

# A stand-in for tmux-harnessd: serves GET /v1/sessions from a JSON file on a
# Unix socket (HARNESS_SOCK, exported before the tmux server starts).
mkdir -p "$TMP/run"
SESSIONS_JSON="$TMP/sessions.json"
printf '{"host":"smoke","sessions":[]}' >"$SESSIONS_JSON"
python3 - "$HARNESS_SOCK" "$SESSIONS_JSON" <<'PY' &
import socket, sys, os
path, data = sys.argv[1:3]
srv = socket.socket(socket.AF_UNIX)
srv.bind(path)
srv.listen(8)
while True:
    c, _ = srv.accept()
    c.recv(4096)
    body = open(data, "rb").read()
    c.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s" % (len(body), body))
    c.close()
PY
FAKE_DAEMON=$!
trap 'kill "$FAKE_DAEMON" 2>/dev/null; cleanup' EXIT
eventually test -S "$HARNESS_SOCK" || fail "the fake daemon did not start"

# What the daemon would do on a change: serve the new sessions, then run the
# global @harness-on-state-change (init wired the poke into it)
set_sessions() {
  printf '{"host":"smoke","sessions":[{"id":"claude:s1","paneId":"%s","state":"%s","since":%s,"prompt":"%s"}]}' \
    "$AGENT_PANE" "$1" "$(date +%s)" "$2" >"$SESSIONS_JSON"
  tmux run-shell -C -t "$AGENT_PANE" '#{E:@harness-on-state-change}'
  # The test session is detached, so its sidebars count as hidden and ignore
  # the poke; waking the window's sidebar (what showing it does) redraws it
  "$BIN" sync -t "$W1"
}

# The sidebar shows what the daemon reports, on a poke and without polling
set_sessions working "refactor the frobnicator"
eventually captured_contains "$W1" "refactor" || fail "sidebar does not show the prompt"
"$BIN" list | grep -q "agent-one.*working.*refactor" || fail "list ignores the daemon: $("$BIN" list)"
set_sessions waiting "approve the diff"
eventually captured_contains "$W1" "approve the diff" || fail "sidebar does not follow the poke"
"$BIN" list | grep -q "agent-one.*waiting" || fail "list does not show waiting: $("$BIN" list)"

# The daemon's done is seen when the window is looked at, and shown otherwise
set_sessions done "all finished"
"$BIN" list | grep -q "agent-one.*done" || fail "list does not show done: $("$BIN" list)"

# The agent-specific parts go away with the daemon (no hook state is revived)
tmux set-option -p -t "$AGENT_PANE" @agb_state working
kill "$FAKE_DAEMON"; wait "$FAKE_DAEMON" 2>/dev/null; rm -f "$HARNESS_SOCK"
"$BIN" list | grep -qP "agent-one\t-\t" || fail "list shows a state without the daemon: $("$BIN" list)"
tmux set-option -p -t "$AGENT_PANE" -u @agb_state

# init wired the poke into @harness-on-state-change once, next to whatever was there
[[ "$(tmux show-options -gqv @harness-on-state-change | grep -o ' poke"' | wc -l)" == 1 ]] ||
  fail "init did not wire the poke once: $(tmux show-options -gqv @harness-on-state-change)"
tmux set-option -g @harness-on-state-change 'set -g @smoke-other 1'
"$BIN" init
"$BIN" init
[[ "$(tmux show-options -gqv @harness-on-state-change)" == "set -g @smoke-other 1 ; run-shell -b \"'$BIN' poke\"" ]] ||
  fail "poke not appended once next to another command: $(tmux show-options -gqv @harness-on-state-change)"

# A narrow window gets the strip, and the status bar goes away
tmux resize-window -t "$W2" -x 60 -y 40
"$BIN" sync -t "$W2"
eventually sidebar_size_is "$W2" "60x1" || fail "no strip on a narrow window: $(sidebars)"
tmux select-window -t "$W2"
"$BIN" sync -t "$W2"
[[ "$(tmux show-options -v -t smoke status)" == "off" ]] || fail "status bar not hidden with the strip"

# Compact mode narrows the columns
"$BIN" compact
eventually sidebar_size_is "$W1" "3x50" || fail "compact width: $(sidebars)"

# The space of a closed neighbour goes to the panes, not the sidebar
REAL="$(tmux list-panes -t "$W1" -F '#{pane_id} #{@agb_sidebar}' | awk '$2 != 1 { print $1 }')"
tmux split-window -d -h -t "$REAL" 'sleep 600'
tmux kill-pane -t "$REAL"
eventually sidebar_size_is "$W1" "3x50" || fail "sidebar grew after its neighbour closed: $(sidebars)"

# So does the space of a window that shrinks and grows again
tmux resize-window -t "$W1" -x 100 -y 50
tmux resize-window -t "$W1" -x 200 -y 50
eventually sidebar_size_is "$W1" "3x50" || fail "sidebar grew with its window: $(sidebars)"
[[ "$(tmux show-options -gv @agb-mode)" == "compact" ]] || fail "a resize changed the mode"

# Splits keep a single sidebar; hiding removes them all and restores status
tmux split-window -d -t "$W1" 'sleep 600'
"$BIN" sync
eventually sidebar_count_is 2 || fail "duplicate sidebars after a split: $(sidebars)"
"$BIN" hide
eventually sidebar_count_is 0 || fail "hide left sidebars: $(sidebars)"
[[ -z "$(tmux show-options -qv -t smoke status)" ]] || fail "status bar not restored"

# A window whose last real pane goes away closes with its sidebar
"$BIN" show
eventually sidebar_count_is 2 || fail "show"
tmux kill-pane -t "$(tmux list-panes -t "$W2" -F '#{pane_id} #{@agb_sidebar}' | awk '$2 != 1 { print $1 }')"
check_w2_gone() {
  ! tmux list-windows -a -F '#{window_id}' | grep -qx "$W2"
}
eventually check_w2_gone || fail "window with only a sidebar left stays open"

# After an upgrade, a sync moves the sidebars to the new binary
cp "$BIN" "$TMP/bin/tmux-agentbar-new"
"$TMP/bin/tmux-agentbar-new" sync
all_on_new_binary() {
  ! tmux list-panes -a -F '#{@agb_sidebar} #{pane_start_command}' | awk '$1 == 1' | grep -qv "tmux-agentbar-new"
}
eventually all_on_new_binary || fail "sidebars still run the old binary"
eventually sidebar_count_is 1 || fail "upgrade changed the sidebar count: $(sidebars)"

if [[ "$FAILED" -ne 0 ]]
then
  exit 1
fi
printf 'smoke test passed\n'
