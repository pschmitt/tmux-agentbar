# Agent states

tmux-agentbar does not track agents itself. The states come from
[tmux-harness](https://github.com/pschmitt/tmux-harness): one daemon,
`tmux-harnessd`, runs per tmux server, finds the agent panes (Claude Code,
Codex, OpenCode, Antigravity), follows their hooks and transcripts and keeps
each session's state, the time of its last change and its last prompt. The
sidebar only draws what the daemon reports. Without the daemon the sidebar
still lists your windows, but shows no agent state.

## States

| State | Shown as |
| --- | --- |
| `working` | a spinner, and how long it has been working |
| `waiting` | "needs you": a permission prompt or a question is open |
| `error` | the turn ended with an error |
| `done` | a turn finished while you looked elsewhere |
| `idle` | waiting for the next prompt |

A window with several agents shows the most urgent state: needs you, error,
done, working, idle. The daemon reports `done` for a turn that ended off
screen and does not clear it on a visit, so the sidebar shows `done` as idle
while its window is the active one of an attached session.

## How the sidebar gets the data

The sidebar asks the daemon for its sessions with one `GET /v1/sessions` on
the daemon's Unix socket (`$TMUX_HARNESS_SOCKET`, else
`$XDG_RUNTIME_DIR/tmux-harness/NAME.sock`, where `NAME` is the basename of the
tmux socket, `default` for an ordinary server). Each session has a pane id,
which is how it is matched to a window. It asks

- when it starts and when its window comes on screen,
- when poked: the daemon runs the global option `@harness-on-state-change`
  after each state change, and `tmux-agentbar init` (the plugin file runs it)
  appends `run-shell -b "'/path/to/tmux-agentbar' poke"` to it, keeping what
  the option holds. Reloading does not add it twice; after an upgrade it
  replaces its own segment in place. To do it by hand:

  ```sh
  tmux set -ag @harness-on-state-change ' ; run-shell -b "tmux-agentbar poke"'
  ```

  Another plugin that overwrites the option drops the poke until the next
  `tmux-agentbar init`; it should add to the value instead.
- every 30 seconds at the most, in case the daemon started or stopped
  without a state change.

A sidebar whose window is not on screen only notes that it has to ask, and
does so when it is shown again. Nothing polls the daemon while the sidebar is
idle.

It does not hold the daemon's `GET /v1/events` WebSocket open: the poke
carries the same information for free, while a stream would need a
connection (and a thread) in every sidebar, one per window, most of them
asleep.

If the daemon is not running (or its socket is not where the sidebar looks),
no window shows an agent state. Install and configure the daemon as described
in its README; the hooks of the agents are wired by `tmux-harness hook`, not
by tmux-agentbar.

## Reacting to state changes

tmux-agentbar runs nothing on a state change. Use
`@harness-on-state-change` of tmux-harness, a global tmux option whose
commands run for the pane whose state changed, with formats expanded for it
(`#{@harness_state}`):

```sh
tmux set -ag @harness-on-state-change \
  ' ; run-shell -b "notify-send \"#{window_name}\" \"#{@harness_state}\""'
```

## Pane options

| Option | Content |
| --- | --- |
| `@agent` | Optional: the agent variant (for example a wrapper's name), used for icons |
| `@agb_sidebar` | Set on the sidebar panes themselves |

`@harness_state`, `@harness_since` and `@harness_prompt` are written by the
daemon for other tools (status lines, notifications); the sidebar does not
read them.

## Upgrading from the hooks

Earlier versions had a `tmux-agentbar hook` command that agents called from
their hook configuration, with its own state in `@agb_state`, `@agb_since` and
`@agb_prompt` and the option `@agb-on-state-change`. All of that is gone:
remove `tmux-agentbar hook` from the agents' hook configuration (tmux-harness
installs its own `tmux-harness hook`) and move commands from
`@agb-on-state-change` to `@harness-on-state-change`.
