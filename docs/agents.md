# Agent hooks

`tmux-agentbar hook` reads an agent hook event as JSON on stdin and records
it in pane options of `$TMUX_PANE`. It prints nothing and always succeeds,
so it never gets in the way of a turn. Outside tmux it does nothing.

## States

| Event | State |
| --- | --- |
| `SessionStart` | idle (not after a compaction) |
| `UserPromptSubmit` | working, and the prompt becomes the summary |
| `PreToolUse`, `PostToolUse` | working, unless already working (the clock keeps running) |
| `Notification` with `permission_prompt` or `elicitation_dialog`, `PermissionRequest` | needs you |
| `Stop` | done, or idle when you are looking at the window |
| `StopFailure` | error |
| `SessionEnd` | cleared |

Switching to a window marks its finished agents as seen (idle). A window
with several agents shows the most urgent state: needs you, error, done,
working, idle.

Agents without hooks still appear: panes running `claude`, `codex`,
`gemini`, `opencode`, `copilot`, `aider` and a few more count as agents,
in the idle state.

## Claude Code

In `settings.json`:

```json
{
  "hooks": {
    "SessionStart": [{ "hooks": [{ "type": "command", "command": "tmux-agentbar hook" }] }],
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "tmux-agentbar hook" }] }],
    "PostToolUse": [{ "matcher": "", "hooks": [{ "type": "command", "command": "tmux-agentbar hook" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "tmux-agentbar hook" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "tmux-agentbar hook" }] }],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": "tmux-agentbar hook" }] }]
  }
}
```

## Codex

Codex uses the same event names and payloads; add the same command to the
`SessionStart`, `UserPromptSubmit`, `PostToolUse`, `Stop` and `SessionEnd`
hooks of its configuration. Codex has no permission notification, so its
windows do not show "needs you".

## Pane options

| Option | Content |
| --- | --- |
| `@agb_state` | `idle`, `done`, `working`, `waiting` or `error` |
| `@agb_since` | Unix time of the last state change |
| `@agb_prompt` | The last prompt, one line, at most 160 characters |
| `@agent` | Optional: the agent variant (for example a wrapper's name), used for icons |

Other tools can set these options themselves; `tmux-agentbar poke` then
refreshes the visible sidebars.

## Reacting to state changes

After a hook changes a pane's state, and after switching to a window marks
its finished agents as seen, tmux-agentbar runs the tmux commands in the
global option `@agb-on-state-change`, with formats expanded for that pane:

```sh
tmux set -g @agb-on-state-change \
  'run-shell -b "notify-send \"#{window_name}\" \"#{@agb_state}\""'
```

Unset, it runs nothing. The [TermuxPP tmux plugin](https://github.com/pschmitt/termuxpp)
sets it to report the states to the TermuxPP app, which shows Android
notifications for agents that need you.
