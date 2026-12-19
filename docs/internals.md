# How it works

## Panes

Each window gets its own sidebar pane, a full-height split on the left (or a
full-width one-row split at the top), running `tmux-agentbar render`. The
pane is tagged with the pane option `@agb_sidebar` and left out of every
listing. `tmux-agentbar sync` compares each window's sidebar with the mode and
the window size and creates, resizes, recreates or removes it; it never
splits a zoomed window. A window left with only its sidebar closes.

## tmux hooks

`init` sets hooks at index 88, so loading the plugin again replaces them:
new windows, resized and unzoomed windows and killed panes run `sync` for
the window, window switches and attaching clients for the whole session; a
sidebar whose own size changes runs it for its window; renamed or
moved windows wake the sidebars. Switching to a window also marks its
finished agents as seen.

`init` also appends `tmux-agentbar poke` to the global option
`@harness-on-state-change`, which tmux-harnessd runs after it wrote a pane's
`@harness_*` state options; the listing reads those before `@agb_*`.

## Processes

A render process lists the panes of its session with one `tmux list-panes`
call. It does that every two seconds while its window is on screen and every
30 seconds otherwise, and right away when woken: `SIGUSR2` (from `sync`, for
the window that just came on screen) always refreshes, `SIGUSR1` (from agent
hooks and `poke`) only refreshes the visible ones. It redraws ten times a
second while an agent works or waits, for the animation, and once a second
otherwise.

## Status line

With `@agb-hide-status`, `sync` sets the session option `status off` and
marks the session with `@agb-status-hidden`; hiding the sidebar unsets both,
so the global `status` applies again.
