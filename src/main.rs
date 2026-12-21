//! tmux-agentbar: a responsive tmux sidebar that knows what your coding
//! agents are doing.

mod app;
mod harness;
mod model;
mod state;
mod sync;
mod tmux;
mod ui;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::sync::Scope;
use crate::tmux::{Batch, Config, Mode};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Install the tmux hooks and key bindings (run by the plugin file)
    Init,
    /// Show the sidebar, or hide it
    Toggle,
    /// Show the sidebar
    Show,
    /// Hide the sidebar
    Hide,
    /// Switch between the compact and the full sidebar
    Compact,
    /// Set the mode: hidden, compact or full
    Mode { mode: String },
    /// Bring the sidebar panes in line with the mode and window sizes
    Sync {
        /// A window (or with --session, a session); default: everything
        #[arg(short, long)]
        target: Option<String>,
        #[arg(long)]
        session: bool,
    },
    /// Make visible sidebars refresh now (tmux-harnessd runs it on state changes)
    Poke,
    /// List the windows of the current session with their agent states
    List,
    /// Draw the sidebar (the sidebar pane's process)
    Render,
}

fn exe() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "tmux-agentbar".into())
}

fn init() -> Result<()> {
    let exe = exe();
    let cfg = Config::load()?;
    let window = format!("run-shell -b \"{exe} sync -t '#{{window_id}}'\"");
    let session = format!("run-shell -b \"{exe} sync --session -t '#{{session_id}}'\"");
    let all = format!("run-shell -b \"{exe} sync\"");
    let poke = format!("run-shell -b \"{exe} poke\"");
    let mut b = Batch::default();
    for (hook, cmd) in [
        ("after-new-window", &window),
        ("session-window-changed", &session),
        ("window-resized", &window),
        ("after-kill-pane", &window),
        ("window-unzoomed", &window),
        ("client-attached", &session),
        ("client-session-changed", &session),
        ("pane-exited", &all),
        ("window-renamed", &poke),
        ("window-linked", &poke),
        ("window-unlinked", &poke),
    ] {
        b.push(["set-hook", "-g", &format!("{hook}[88]"), cmd]);
    }
    for (key, sub) in [(&cfg.key_toggle, "toggle"), (&cfg.key_compact, "compact")] {
        if key != "none" {
            b.push(["bind-key", key, "run-shell", "-b", &format!("{exe} {sub}")]);
        }
    }
    // Hooks that do not exist in an older tmux fail the batch: retry one by one
    if b.run().is_err() {
        for (hook, cmd) in [
            ("after-new-window", &window),
            ("session-window-changed", &session),
            ("window-resized", &window),
            ("after-kill-pane", &window),
            ("window-unzoomed", &window),
            ("client-attached", &session),
            ("client-session-changed", &session),
            ("pane-exited", &all),
            ("window-renamed", &poke),
        ] {
            let _ = tmux::run(&["set-hook", "-g", &format!("{hook}[88]"), cmd]);
        }
    }
    // tmux-harnessd's state changes wake the sidebars (it is not an error
    // when tmux refuses the option: the sidebars still refresh on window events)
    let _ = tmux::wire_harness(&exe);
    sync::sync(Scope::All)
}

fn list() -> Result<()> {
    let pane = std::env::var("TMUX_PANE").unwrap_or_default();
    let scope: Vec<&str> = if pane.is_empty() {
        vec!["-s"]
    } else {
        vec!["-s", "-t", &pane]
    };
    let panes = tmux::list_panes(&scope)?;
    let sessions = harness::default_socket()
        .and_then(|s| harness::fetch(&s))
        .unwrap_or_default();
    let snap = model::build(&panes, &sessions, &pane, &model::default_icons());
    let now = tmux::now();
    for w in &snap.windows {
        let (state, age, prompt) = match &w.agent {
            Some(a) => (
                a.state.as_str(),
                a.since
                    .map(|s| model::elapsed(now.saturating_sub(s)))
                    .unwrap_or_default(),
                a.prompt.as_str(),
            ),
            None => ("-", String::new(), ""),
        };
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}",
            w.index,
            if w.active { "*" } else { "" },
            w.name,
            state,
            age,
            prompt
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Init => init(),
        Cmd::Toggle => {
            let cfg = Config::load()?;
            sync::set_mode(if cfg.mode == Mode::Hidden {
                cfg.last_mode
            } else {
                Mode::Hidden
            })
        }
        Cmd::Show => sync::set_mode(Config::load()?.last_mode),
        Cmd::Hide => sync::set_mode(Mode::Hidden),
        Cmd::Compact => {
            let cfg = Config::load()?;
            sync::set_mode(if cfg.mode == Mode::Compact {
                Mode::Full
            } else {
                Mode::Compact
            })
        }
        Cmd::Mode { mode } => match Mode::parse(&mode) {
            Some(m) => sync::set_mode(m),
            None => anyhow::bail!("unknown mode {mode:?}: hidden, compact or full"),
        },
        Cmd::Sync { target, session } => match (target.as_deref(), session) {
            (Some(t), true) => sync::sync(Scope::Session(t)),
            (Some(t), false) => sync::sync(Scope::Window(t)),
            (None, _) => sync::sync(Scope::All),
        },
        Cmd::Poke => {
            sync::poke(None, libc::SIGUSR1);
            Ok(())
        }
        Cmd::List => list(),
        Cmd::Render => {
            let r = app::run();
            if let Err(e) = &r {
                // Slow down a crash loop through the pane-exited hook
                eprintln!("tmux-agentbar: {e:#}");
                std::thread::sleep(std::time::Duration::from_secs(10));
            }
            r
        }
    }
}
