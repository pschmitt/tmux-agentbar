<p align="center">
  <img src="assets/logo.svg" width="160" alt="tmux-agentbar logo: a terminal with a slim sidebar of agent states">
</p>

<h1 align="center">tmux-agentbar</h1>

<p align="center">
  A responsive tmux sidebar that knows what your coding agents are doing.
</p>

<p align="center">
  <a href="https://build.brkn.lol/badge/tmux-agentbar"><img src="https://build.brkn.lol/badge/tmux-agentbar.svg" alt="circus"></a>
</p>

One tmux window per agent session is a good way to run Claude Code, Codex
and friends side by side, but the status line cannot tell you which of them
waits for you. tmux-agentbar lists the windows of the session with each
agent's state and how long it has been in it, and gives back the screen
space when you do not need it: a slim column on a desktop, a single row on
a phone in portrait.

## Features

- **Agent states.** Shows whether an agent is working, needs you (a
  permission prompt), has finished while you looked elsewhere, or is idle,
  plus the last prompt, as reported by the [tmux-harness](https://github.com/pschmitt/tmux-harness)
  daemon, which the sidebar needs for agent states. See [agent states](docs/agents.md).
- **Responsive.** A full column (about 26 cells), a compact one (3 cells),
  or a one-row strip of chips on narrow windows, picked from the window
  size; names shrink before chips disappear.
- **Show, hide, compact.** `prefix e` toggles the sidebar, `prefix E`
  switches between compact and full; the sidebar keeps its width when panes
  next to it close or the window changes size.
- **Mouse.** Click a window to switch, drag one onto another to swap them,
  scroll long lists, right-click for a menu (rename, new, kill, compact,
  hide).
- **Status bar optional.** It can turn tmux's own status line off while the
  sidebar shows the windows, for example only for the strip.
- **Cheap.** One small process per window, asleep unless its window is on
  screen; the daemon wakes it, and it animates only while an agent works.
- **zellij too.** `zellij-agentbar` is the same bar as a zellij plugin, with
  a status line; agents report their state with zellij's OSC 7501. See
  [zellij](docs/zellij.md).

## Install

With Nix, add the flake and load the plugin file:

```nix
inputs.tmux-agentbar.url = "github:pschmitt/tmux-agentbar";
# tmux.conf:
#   run-shell ${tmux-agentbar}/share/tmux-plugins/tmux-agentbar/tmux-agentbar.tmux
```

Without Nix, `cargo install --git https://github.com/pschmitt/tmux-agentbar`
and add `run-shell /path/to/plugin/tmux-agentbar.tmux` to `tmux.conf`. It
needs tmux 3.2 or newer and a Nerd Font for the window icons.

The package also installs `agbctl` and `tmux-agb`, short names for
`tmux-agentbar`.

## Quick start

```sh
tmux set -g @agb-mode full        # show it from the start
tmux run-shell /path/to/tmux-agentbar.tmux
agbctl compact                    # or prefix E
agbctl list                       # the windows and agent states as text
```

Agent states need [tmux-harness](https://github.com/pschmitt/tmux-harness) running, see [agent states](docs/agents.md).

## Documentation

| Topic | |
| --- | --- |
| [Configuration](docs/configuration.md) | Options, keys, layouts, icons and the status bar |
| [Agent states](docs/agents.md) | Where the states come from (tmux-harness), and what they mean |
| [How it works](docs/internals.md) | Panes, processes, tmux hooks and how the daemon wakes the sidebars |
| [zellij](docs/zellij.md) | The zellij plugin: layout, keys, options and agent states |

## License

GPL-3.0-only, see [LICENSE](LICENSE).
