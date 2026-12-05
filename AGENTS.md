# Development guidelines for tmux-agentbar

tmux-agentbar is a Rust (ratatui) tmux sidebar for coding-agent sessions.

- Build, test and lint on an `rworker` (see the `rworker` skill), not on an
  interactive machine: `nix develop -c cargo clippy --all-targets -- -D warnings`,
  `nix develop -c cargo test`, and `nix build` (which runs
  `scripts/smoke-test.sh` against a private tmux server).
- `scripts/smoke-test.sh PATH_TO_BINARY` is the end-to-end test; extend it
  when tmux interaction changes.
- Keep `README.md` short (see the `readme` skill); options and details go to
  `docs/`.
- The logo is `assets/logo.svg`; Circus and the README use it.
- No private infrastructure details in this public repository.
- License: GPL-3.0-only.
