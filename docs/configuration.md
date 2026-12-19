# Configuration

Set the options with `set -g` before the plugin file is loaded. The sidebar
reads them again whenever it lays out the panes, so `tmux set -g` followed
by `tmux-agentbar sync` applies a change to a running server.

| Option | Default | Meaning |
| --- | --- | --- |
| `@agb-mode` | `hidden` | `hidden`, `compact` or `full`; the current mode |
| `@agb-default-mode` | | The mode when `@agb-mode` is unset, and what `show` uses first |
| `@agb-width` | `26` | Width of the full column, in cells |
| `@agb-width-compact` | `3` | Width of the compact column |
| `@agb-layout` | `auto` | `auto`, `column` or `strip` |
| `@agb-strip-below` | `90` | `auto` uses the strip for windows narrower than this |
| `@agb-position` | `left` | `left` or `right` for the column |
| `@agb-hide-status` | `off` | Hide tmux's status line while the sidebar shows: `off`, `on`, `strip`, `column` |
| `@agb-key` | `e` | Prefix key that shows or hides the sidebar; `none` binds nothing |
| `@agb-key-compact` | `E` | Prefix key that switches between compact and full |
| `@agb-icons` | | A file of icon rules, see below |
| `@agb-on-state-change` | | tmux commands to run after an agent's state changes, see [agent hooks](agents.md#reacting-to-state-changes) |

Not set by you, but read: `@harness_state`, `@harness_since` and
`@harness_prompt` (pane options of tmux-harnessd) take precedence over
`@agb_*`, and `init` appends a poke to the global `@harness-on-state-change`;
see [tmux-harness](agents.md#tmux-harness).

The sidebar keeps its configured width: when tmux hands it space (a closed
neighbour, a window that shrank and grew again, a drag on its border), it
shrinks back. Change the width with the options and `tmux-agentbar sync`.

## Layouts

The column runs the full height of the window, on the left by default. The
strip is one row across the top: chips with the state or
icon, and the name, which shrinks and finally disappears when the row is
full. In compact mode the strip drops the names.

With `@agb-hide-status strip`, a phone in portrait trades the status line for
the strip and keeps the same number of rows for the panes.

## Commands

```sh
tmux-agentbar toggle     # show or hide
tmux-agentbar show       # the last visible mode
tmux-agentbar hide
tmux-agentbar compact    # compact <-> full
tmux-agentbar mode full  # hidden, compact or full
tmux-agentbar sync       # lay out the panes again
tmux-agentbar list       # windows and agent states, tab separated
```

## Icons

A rules file replaces the built-in icons. One rule per line, the first match
wins; `COMMAND:AGENT` matches the pane's `@agent` option as well:

```text
# COMMAND[:AGENT]   ICON  [#RRGGBB]
claude:claude-work       #af87ff
claude                   #f5a582
codex                    #48cdb9
zsh                 
```

## Inside the sidebar

The sidebar keeps the focus away: a click switches windows and hands the
focus back to the pane you came from. When you move the focus there with the
keyboard, `j`/`k` or the arrows select a window, `Enter` or a digit switches,
`c` toggles compact and `q` or `Esc` returns the focus.
