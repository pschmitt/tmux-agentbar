#!/usr/bin/env bash
# End-to-end test against a private tmux server: init, sidebar creation,
# drawing, agent hooks, the strip layout on narrow windows, compact mode,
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

# An agent hook marks its pane, and the sidebar shows it
printf '{"hook_event_name":"UserPromptSubmit","prompt":"refactor the frobnicator"}' |
  TMUX_PANE="$AGENT_PANE" "$BIN" hook || fail "hook"
option_is "$AGENT_PANE" @agb_state working || fail "hook did not set working"
option_is "$AGENT_PANE" @agb_prompt "refactor the frobnicator" || fail "hook did not keep the prompt"
printf '{"hook_event_name":"Notification","notification_type":"permission_prompt"}' |
  TMUX_PANE="$AGENT_PANE" "$BIN" hook
option_is "$AGENT_PANE" @agb_state waiting || fail "permission prompt is not waiting"
printf '{"hook_event_name":"PostToolUse"}' | TMUX_PANE="$AGENT_PANE" "$BIN" hook
option_is "$AGENT_PANE" @agb_state working || fail "tool use did not resume working"
"$BIN" sync -t "$W1"
eventually captured_contains "$W1" "refactor" || fail "sidebar does not show the prompt"

# The unattended session counts as not looking: the turn ends as done
printf '{"hook_event_name":"Stop"}' | TMUX_PANE="$AGENT_PANE" "$BIN" hook
option_is "$AGENT_PANE" @agb_state done || fail "stop is not done"

# @agb-on-state-change runs for the pane after a state change
tmux set -g @agb-on-state-change 'set -g @smoke-changed "#{pane_id} #{@agb_state}"'
printf '{"hook_event_name":"Notification","notification_type":"permission_prompt"}' |
  TMUX_PANE="$AGENT_PANE" "$BIN" hook
[[ "$(tmux show-options -gv @smoke-changed)" == "$AGENT_PANE waiting" ]] ||
  fail "state change hook: $(tmux show-options -gv @smoke-changed)"
tmux set -gu @agb-on-state-change
printf '{"hook_event_name":"Stop"}' | TMUX_PANE="$AGENT_PANE" "$BIN" hook
"$BIN" list | grep -q "agent-one" || fail "list"

# tmux-harnessd's @harness_* options win over the hook's, and init wired the poke
# into @harness-on-state-change once, next to whatever was there
tmux set-option -p -t "$AGENT_PANE" @harness_state waiting
tmux set-option -p -t "$AGENT_PANE" @harness_since "$(date +%s)"
"$BIN" list | grep -q "agent-one.*waiting" || fail "list ignores @harness_state: $("$BIN" list)"
tmux set-option -p -t "$AGENT_PANE" -u @harness_state
tmux set-option -p -t "$AGENT_PANE" -u @harness_since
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
