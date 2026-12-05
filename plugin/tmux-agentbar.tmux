#!/usr/bin/env sh
# tmux plugin entry point: load it with `run-shell /path/to/tmux-agentbar.tmux`
# (or through TPM). Set the @agb-* options before this line.
# It installs the hooks and key bindings, then lays out the sidebars.

exe="@exe@"
case "$exe" in
  @*)
    # Not substituted by a package build: use the binary from PATH
    exe="tmux-agentbar"
    ;;
esac

tmux run-shell -b "'$exe' init"
