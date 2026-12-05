# zellij

`zellij-agentbar` is the agentbar as a zellij (0.46) plugin. One shared
plugin instance draws every bar of a session, in five roles:

- `status`: the tmux-like status line, at the bottom while the bar is
  hidden. It shows the session (unless it is
  `main`), the host, the tabs with their icons (the current tab's icon in
  its color, agents as their state), the input mode, the load and a clock.
  It leaves out the tabs while the sidebar shows them.
- `status-top`: the same line at the top, while the bar shows. Without a
  `status-top` slot in the tab, `status` stays.
- `compact` and `full`: the sidebar column beside the panes.
- `strip`: one row above the panes, used instead of the column when the
  terminal is narrower than `strip_below` columns.

Slots that the current mode does not show collapse: zellij gives their
space to the other panes.

## Build

```sh
nix build github:pschmitt/tmux-agentbar#zellij-agentbar
# share/zellij/plugins/zellij-agentbar.wasm
```

Without Nix, `cargo build --release` in `zellij/` with a Rust toolchain
that has the `wasm32-wasip1` target (`rustup target add wasm32-wasip1`).

## Layout

zellij fills only a top-level `children` with a pane, so new tabs need
their own `new_tab_template` with a `pane` where `children` is. The
column goes on whichever side its slots are:

```kdl
layout {
    default_tab_template {
        pane size=1 borderless=true { plugin location="file:/path/zellij-agentbar.wasm" { role "status-top"; } }
        pane size=1 borderless=true { plugin location="file:/path/zellij-agentbar.wasm" { role "strip"; } }
        pane split_direction="vertical" {
            children
            pane size=3 borderless=true { plugin location="file:/path/zellij-agentbar.wasm" { role "compact"; } }
            pane size=28 borderless=true { plugin location="file:/path/zellij-agentbar.wasm" { role "full"; } }
        }
        pane size=1 borderless=true { plugin location="file:/path/zellij-agentbar.wasm" { role "status"; } }
    }
    // new_tab_template: the same, with `pane` instead of `children`
    tab {
        pane
    }
}
```

The plugin asks for `ReadApplicationState`, `ChangeApplicationState`,
`RunCommands` (the load average and the UTC offset) and `ReadCliPipes`
(`zellij pipe` messages).

## Updates

zellij loads a plugin once per session, from its path. Give the layout a
path that stays the same across updates (a link to the current build),
then reload the running sessions after an update:

```sh
zellij -s SESSION pipe --name agentbar -- reload
```

The bar starts again with `default_mode`.

## Keys

The bar listens on the `agentbar` pipe. Payloads: `toggle`, `cycle`
(compact and full), `hidden`, `compact`, `full` and `reload`.

```kdl
bind "e" { MessagePlugin { name "agentbar"; payload "toggle"; }; SwitchToMode "Normal"; }
bind "E" { MessagePlugin { name "agentbar"; payload "cycle"; }; SwitchToMode "Normal"; }
```

From a shell: `zellij pipe --name agentbar -- toggle`.

Click a tab to switch to it; the wheel scrolls the column.

## Options

Every slot takes the same options; the first slot's apply.

| Option | Default | |
| --- | --- | --- |
| `role` | | `status`, `status-top`, `full`, `compact` or `strip` |
| `icons` | | `COMMAND[:AGENT] ICON [#RRGGBB]` rules, separated by `;` |
| `default_icon` | U+F489 | The icon of commands without a rule |
| `host` | | The host name in the status line |
| `host_color` | | `#RRGGBB`, an xterm-256 number or a color name |
| `home` | | Shown as `~` in paths |
| `strip_below` | `100` | Narrower terminals get the strip instead of the column |
| `default_mode` | `hidden` | `hidden`, `compact` or `full` |
| `last_mode` | `compact` | What `toggle` shows first |

A tab named by zellij (`Tab #N`) shows the foreground command of its
focused pane, which also picks its icon.

## Agent states

Agents report their state with zellij's program status (OSC 7501):

```sh
printf '\033]7501;state=working:app=claude:msg=%s\007' "$(printf 'the prompt' | base64 -w0)"
```

`state` is `idle`, `working`, `done`, `blocked` (needs you) or `error`;
`app` selects `COMMAND:AGENT` icon rules, `msg` is the prompt the full
column shows. A finished turn counts as idle once you have looked at it.
