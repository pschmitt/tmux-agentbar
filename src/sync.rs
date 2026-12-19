//! Keeps every window's sidebar pane in the shape the mode and the window
//! size ask for: created, resized, switched between column and strip, or
//! removed. Run from tmux hooks and after mode changes.

use std::collections::BTreeMap;
use std::fs;

use anyhow::Result;

use crate::tmux::{self, Batch, Config, HideStatus, Mode, Pane};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope<'a> {
    All,
    Session(&'a str),
    Window(&'a str),
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Keep,
    Create { strip: bool, size: u16 },
    Resize { strip: bool, size: u16 },
    Recreate { strip: bool, size: u16 },
    Remove,
}

struct WinInfo<'a> {
    width: u16,
    height: u16,
    zoomed: bool,
    sidebar: Option<&'a Pane>,
    real: usize,
}

fn plan(cfg: &Config, w: &WinInfo) -> Plan {
    if cfg.mode == Mode::Hidden || w.real == 0 {
        return if w.sidebar.is_some() { Plan::Remove } else { Plan::Keep };
    }
    let strip = cfg.strip_for(w.width);
    let size = if strip { 1 } else { cfg.column_width(cfg.mode) };
    let Some(sb) = w.sidebar else {
        // Splitting a zoomed window would unzoom it: wait for the unzoom
        return if w.zoomed {
            Plan::Keep
        } else {
            Plan::Create { strip, size }
        };
    };
    if w.zoomed {
        return Plan::Keep;
    }
    let is_strip = sb.pane_width == w.width && sb.pane_height < w.height;
    let is_column = sb.pane_height == w.height && sb.pane_width < w.width;
    let edge_ok = if strip {
        sb.pane_top == 0
    } else if cfg.right {
        sb.pane_left + sb.pane_width == w.width
    } else {
        sb.pane_left == 0
    };
    if (strip && !is_strip) || (!strip && !is_column) || !edge_ok {
        return Plan::Recreate { strip, size };
    }
    let current = if strip { sb.pane_height } else { sb.pane_width };
    if current != size {
        Plan::Resize { strip, size }
    } else {
        Plan::Keep
    }
}

fn create(b: &mut Batch, cfg: &Config, window: &str, strip: bool, size: u16) {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "tmux-agentbar".into());
    let mut cmd: Vec<String> = vec!["split-window".into(), "-d".into(), "-f".into()];
    cmd.push(if strip { "-v" } else { "-h" }.into());
    if strip || !cfg.right {
        cmd.push("-b".into());
    }
    cmd.extend([
        "-l".into(),
        size.to_string(),
        "-t".into(),
        window.into(),
        "-e".into(),
        "TMUX_AGENTBAR_SIDEBAR=1".into(),
        exe,
        "render".into(),
    ]);
    b.push(cmd);
}

/// The render process of a sidebar pane: the pane's process itself, or its
/// child when a shell runs it.
pub fn render_pid(pane_pid: u32) -> Option<u32> {
    let is_render = |pid: u32| {
        fs::read(format!("/proc/{pid}/cmdline")).ok().is_some_and(|c| {
            let args: Vec<&[u8]> = c.split(|b| *b == 0).collect();
            args.len() >= 2 && args[1] == b"render" && String::from_utf8_lossy(args[0]).contains("agentbar")
        })
    };
    if is_render(pane_pid) {
        return Some(pane_pid);
    }
    let children = fs::read_to_string(format!("/proc/{pane_pid}/task/{pane_pid}/children")).ok()?;
    children
        .split_whitespace()
        .filter_map(|c| c.parse().ok())
        .find(|c| is_render(*c))
}

/// Wakes render processes: USR2 refreshes unconditionally, USR1 only the
/// visible ones. With no PIDs given, every render process of this user.
pub fn poke(pids: Option<&[u32]>, sig: i32) {
    let send = |pid: u32| unsafe {
        libc::kill(pid as libc::pid_t, sig);
    };
    if let Some(pids) = pids {
        pids.iter().copied().for_each(send);
        return;
    }
    let uid = unsafe { libc::getuid() };
    let Ok(dir) = fs::read_dir("/proc") else { return };
    for e in dir.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let owned = std::os::unix::fs::MetadataExt::uid(&match e.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        }) == uid;
        if owned && render_pid(pid) == Some(pid) {
            send(pid);
        }
    }
}

/// Holds an exclusive lock while alive: hooks fire in bursts (a closed pane
/// runs several), and two syncs at once would both create a sidebar.
struct Lock(#[allow(dead_code)] Option<fs::File>);

impl Lock {
    fn take() -> Self {
        let dir = std::env::var("XDG_RUNTIME_DIR")
            .or_else(|_| std::env::var("TMUX_TMPDIR"))
            .unwrap_or_else(|_| "/tmp".into());
        let uid = unsafe { libc::getuid() };
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(format!("{dir}/tmux-agentbar-{uid}.lock"))
            .ok();
        if let Some(f) = &file {
            unsafe {
                libc::flock(std::os::fd::AsRawFd::as_raw_fd(f), libc::LOCK_EX);
            }
        }
        Self(file)
    }
}

pub fn sync(scope: Scope) -> Result<()> {
    // Released (closed) when dropped at the end of the sync
    let _lock = Lock::take();
    let cfg = Config::load()?;
    let panes = match scope {
        Scope::All => tmux::list_panes(&["-a"])?,
        Scope::Session(s) => tmux::list_panes(&["-s", "-t", s])?,
        Scope::Window(w) => tmux::list_panes(&["-t", w])?,
    };

    let mut windows: BTreeMap<&str, Vec<&Pane>> = BTreeMap::new();
    for p in &panes {
        let v = windows.entry(p.window_id.as_str()).or_default();
        // Linked windows show up once per session
        if !v.iter().any(|q| q.pane_id == p.pane_id) {
            v.push(p);
        }
    }

    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut b = Batch::default();
    let mut wake = Vec::new();
    for (id, ps) in &windows {
        let first = ps[0];
        let sidebars: Vec<&Pane> = ps.iter().copied().filter(|p| p.sidebar).collect();
        // Duplicates (a race between two hooks): keep one
        for extra in sidebars.iter().skip(1) {
            b.push(["kill-pane", "-t", &extra.pane_id]);
        }
        let info = WinInfo {
            width: first.window_width,
            height: first.window_height,
            zoomed: first.window_zoomed,
            sidebar: sidebars.first().copied(),
            real: ps.iter().filter(|p| !p.sidebar).count(),
        };
        let mut plan = plan(&cfg, &info);
        // A sidebar still running an older binary (an upgrade): start it anew
        if let (Plan::Keep | Plan::Resize { .. }, Some(sb)) = (&plan, info.sidebar)
            && !sb.start_command.is_empty()
            && !sb.start_command.contains(&exe)
            && !info.zoomed
        {
            let strip = cfg.strip_for(info.width);
            let size = if strip { 1 } else { cfg.column_width(cfg.mode) };
            plan = Plan::Recreate { strip, size };
        }
        match plan {
            Plan::Keep => {}
            Plan::Remove => b.push(["kill-pane", "-t", &info.sidebar.unwrap().pane_id]),
            Plan::Create { strip, size } => create(&mut b, &cfg, id, strip, size),
            Plan::Recreate { strip, size } => {
                b.push(["kill-pane", "-t", &info.sidebar.unwrap().pane_id]);
                create(&mut b, &cfg, id, strip, size);
            }
            Plan::Resize { strip, size } => {
                let sb = info.sidebar.unwrap();
                let flag = if strip { "-y" } else { "-x" };
                b.push(vec![
                    "resize-pane".to_string(),
                    "-t".into(),
                    sb.pane_id.clone(),
                    flag.into(),
                    size.to_string(),
                ]);
            }
        }
        // Looking at a window acknowledges its finished agents
        if ps.iter().any(|p| p.window_active && p.session_attached) {
            // tmux-harnessd's panes are not ours to write: the model shows them as seen
            for p in ps
                .iter()
                .filter(|p| !p.harness && p.state == Some(crate::state::State::Done))
            {
                b.push(["set-option", "-p", "-t", &p.pane_id, "@agb_state", "idle"]);
                b.push(crate::tmux::state_change_hook(&p.pane_id));
            }
        }
        // The sidebar of a window that just came on screen redraws right away
        if ps.iter().any(|p| p.window_active)
            && let Some(pid) = info.sidebar.and_then(|s| render_pid(s.pane_pid))
        {
            wake.push(pid);
        }
    }

    // The native status bar, per session
    let mut sessions: BTreeMap<&str, (&Pane, bool)> = BTreeMap::new();
    for p in &panes {
        if p.window_active {
            let strip = cfg.strip_for(p.window_width);
            sessions.entry(p.session_id.as_str()).or_insert((p, strip));
        }
    }
    for (sid, (p, strip)) in sessions {
        let hide = cfg.mode != Mode::Hidden
            && match cfg.hide_status {
                HideStatus::Off => false,
                HideStatus::On => true,
                HideStatus::Strip => strip,
                HideStatus::Column => !strip,
            };
        if hide && !p.status_hidden {
            b.push(["set-option", "-t", sid, "status", "off"]);
            b.push(["set-option", "-t", sid, "@agb-status-hidden", "1"]);
        } else if !hide && p.status_hidden {
            b.push(["set-option", "-u", "-t", sid, "status"]);
            b.push(["set-option", "-u", "-t", sid, "@agb-status-hidden"]);
        }
    }

    b.run()?;
    poke(Some(&wake), libc::SIGUSR2);
    Ok(())
}

/// Sets the mode and applies it everywhere.
pub fn set_mode(mode: Mode) -> Result<()> {
    let mut b = Batch::default();
    b.push(["set-option", "-g", "@agb-mode", mode.as_str()]);
    if mode != Mode::Hidden {
        b.push(["set-option", "-g", "@agb-last-mode", mode.as_str()]);
    }
    b.run()?;
    sync(Scope::All)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(mode: &str) -> Config {
        let o: HashMap<String, String> = [("@agb-mode".to_string(), mode.to_string())].into_iter().collect();
        Config::from_options(&o)
    }

    fn sidebar(w: u16, h: u16, left: u16, top: u16) -> Pane {
        Pane {
            pane_width: w,
            pane_height: h,
            pane_left: left,
            pane_top: top,
            sidebar: true,
            ..Default::default()
        }
    }

    #[test]
    fn plans() {
        let info = |sidebar: Option<&'static Pane>, width: u16| WinInfo {
            width,
            height: 50,
            zoomed: false,
            sidebar,
            real: 1,
        };
        assert_eq!(
            plan(&cfg("full"), &info(None, 200)),
            Plan::Create { strip: false, size: 26 }
        );
        assert_eq!(
            plan(&cfg("compact"), &info(None, 50)),
            Plan::Create { strip: true, size: 1 }
        );
        assert_eq!(plan(&cfg("hidden"), &info(None, 200)), Plan::Keep);

        let col: &'static Pane = Box::leak(Box::new(sidebar(26, 50, 0, 0)));
        assert_eq!(plan(&cfg("full"), &info(Some(col), 200)), Plan::Keep);
        assert_eq!(
            plan(&cfg("compact"), &info(Some(col), 200)),
            Plan::Resize { strip: false, size: 3 }
        );
        assert_eq!(
            plan(&cfg("full"), &info(Some(col), 60)),
            Plan::Recreate { strip: true, size: 1 }
        );
        assert_eq!(plan(&cfg("hidden"), &info(Some(col), 200)), Plan::Remove);

        let mut zoomed = info(None, 200);
        zoomed.zoomed = true;
        assert_eq!(plan(&cfg("full"), &zoomed), Plan::Keep);

        let mut empty = info(Some(col), 200);
        empty.real = 0;
        assert_eq!(plan(&cfg("full"), &empty), Plan::Remove);
    }
}
