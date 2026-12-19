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

## tmux-harness

[tmux-harness](https://github.com/pschmitt/tmux-harness) runs one daemon per
tmux server that follows the agents itself, so the hooks are not needed.
It writes the pane options `@harness_state`, `@harness_since` and
`@harness_prompt` (the same values as `@agb_*`: `idle`, `done`, `working`,
`waiting`, `error`) and then runs the global `@harness-on-state-change`.

- A pane with `@harness_state` set shows that state; a pane without it
  (a host without the daemon, an agent the daemon does not follow, zellij)
  falls back to `@agb_*`, so `tmux-agentbar hook` keeps working unchanged.
  An unknown `@harness_state` value counts as unset.
- The daemon decides between `done` and `idle` when a turn ends. It does not
  clear `done` on a visit, so the sidebar shows a harness `done` as idle
  while its window is the active one of an attached session, and as done
  again only if it is still `done` when you look elsewhere (it never writes
  the daemon's options).
- To redraw on a change without polling, `tmux-agentbar init` (the plugin
  file runs it) appends `run-shell -b "'/path/to/tmux-agentbar' poke"` to
  `@harness-on-state-change`, keeping what the option holds. Reloading does
  not add it twice; after an upgrade it replaces its own segment in place.
  To do it by hand:

  ```sh
  tmux set -ag @harness-on-state-change ' ; run-shell -b "tmux-agentbar poke"'
  ```

  Another plugin that overwrites the option drops the poke until the next
  `tmux-agentbar init`; it should add to the value instead.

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

tmux-harnessd writes the `@harness_*` equivalents, which take precedence. Other tools can set these options themselves; `tmux-agentbar poke` then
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
