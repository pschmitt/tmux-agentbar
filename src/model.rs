//! Windows as the sidebar shows them: built from a pane listing.

use std::path::Path;

use ratatui::style::Color;

use crate::harness::Sessions;
use crate::state::State;
use crate::tmux::Pane;

const SHELLS: &[&str] = &[
    "zsh", "bash", "sh", "fish", "dash", "nu", "ksh", "tcsh", "-zsh", "-bash",
];

#[derive(Clone, Debug)]
pub struct Icon {
    pub glyph: String,
    pub color: Option<Color>,
}

/// One icon rule: a command (and optionally the `@agent` tag) to a glyph.
#[derive(Clone, Debug)]
pub struct IconRule {
    pub command: String,
    pub agent: Option<String>,
    pub icon: Icon,
}

pub fn hex(s: &str) -> Option<Color> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn rule(command: &str, agent: Option<&str>, glyph: &str, color: Option<&str>) -> IconRule {
    IconRule {
        command: command.into(),
        agent: agent.map(Into::into),
        icon: Icon {
            glyph: glyph.into(),
            color: color.and_then(hex),
        },
    }
}

/// Built-in icons (Nerd Fonts 3.5+). A rules file replaces them.
pub fn default_icons() -> Vec<IconRule> {
    let mut v = vec![
        rule("claude", None, "\u{ec1e}", Some("f5a582")),
        rule("codex", None, "\u{ec1f}", Some("48cdb9")),
        rule("copilot", None, "\u{ec1c}", None),
        rule("agy", None, "\u{f02ad}", Some("8bb5ff")),
        rule("ssh", None, "\u{f08a9}", None),
        rule("mosh", None, "\u{f08a9}", None),
        rule("nvim", None, "\u{e62b}", None),
        rule("vim", None, "\u{e62b}", None),
        rule("htop", None, "\u{f0128}", None),
        rule("btop", None, "\u{f0128}", None),
        rule("tail", None, "\u{f0219}", None),
        rule("less", None, "\u{f0219}", None),
        rule("journalctl", None, "\u{f0219}", None),
    ];
    for a in ["gemini", "opencode", "aider", "mimo"] {
        v.push(rule(a, None, "\u{f06a9}", None));
    }
    for s in SHELLS {
        v.push(rule(s, None, "\u{f489}", None));
    }
    v
}

/// Reads `COMMAND[:AGENT] ICON [#RRGGBB]` lines; `#` starts a comment line.
pub fn parse_icons(text: &str) -> Vec<IconRule> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let key = it.next()?;
            let glyph = it.next()?;
            let color = it.next();
            let (command, agent) = match key.split_once(':') {
                Some((c, a)) => (c, Some(a)),
                None => (key, None),
            };
            Some(rule(command, agent, glyph, color))
        })
        .collect()
}

pub fn load_icons(path: Option<&str>) -> Vec<IconRule> {
    path.and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| parse_icons(&t))
        .filter(|r| !r.is_empty())
        .unwrap_or_else(default_icons)
}

pub fn icon_for(rules: &[IconRule], command: &str, agent: &str) -> Icon {
    rules
        .iter()
        .find(|r| r.command == command && r.agent.as_deref().is_none_or(|a| a == agent))
        .map(|r| r.icon.clone())
        .unwrap_or(Icon {
            glyph: "\u{f489}".into(),
            color: None,
        })
}

#[derive(Clone, Debug)]
pub struct Agent {
    pub state: State,
    pub since: Option<u64>,
    pub prompt: String,
}

#[derive(Clone, Debug)]
pub struct Window {
    pub id: String,
    pub index: u32,
    pub name: String,
    pub active: bool,
    pub activity: bool,
    pub bell: bool,
    pub icon: Icon,
    pub agent: Option<Agent>,
    pub path: String,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub session: String,
    pub windows: Vec<Window>,
    /// The sidebar's own window is the active window of an attached session.
    pub visible: bool,
    pub own_window: String,
    /// Own window width, to tell a user's drag from a window resize.
    pub window_width: u16,
    /// Other panes in the sidebar's window; zero means the window is done.
    pub siblings: usize,
    pub own_pane_found: bool,
}

/// The agent of a pane: what tmux-harnessd reports for it. A session left
/// over in a pane that is back at its shell does not count.
pub fn agent_of<'a>(p: &Pane, sessions: &'a Sessions) -> Option<&'a Agent> {
    sessions
        .get(&p.pane_id)
        .filter(|_| !SHELLS.contains(&p.command.as_str()))
}

pub fn build(panes: &[Pane], sessions: &Sessions, own_pane: &str, rules: &[IconRule]) -> Snapshot {
    let mut snap = Snapshot::default();
    if let Some(me) = panes.iter().find(|p| p.pane_id == own_pane) {
        snap.own_pane_found = true;
        snap.session = me.session_name.clone();
        snap.own_window = me.window_id.clone();
        snap.visible = me.window_active && me.session_attached;
        snap.window_width = me.window_width;
    }
    for p in panes {
        if p.sidebar {
            continue;
        }
        if p.window_id == snap.own_window {
            snap.siblings += 1;
        }
        let pos = match snap.windows.iter().position(|w| w.id == p.window_id) {
            Some(i) => i,
            None => {
                snap.windows.push(Window {
                    id: p.window_id.clone(),
                    index: p.window_index,
                    name: p.window_name.clone(),
                    active: p.window_active,
                    activity: p.window_activity,
                    bell: p.window_bell,
                    icon: icon_for(rules, &p.command, &p.agent),
                    agent: None,
                    path: p.path.clone(),
                });
                snap.windows.len() - 1
            }
        };
        let w = &mut snap.windows[pos];
        if p.pane_active && w.agent.is_none() {
            w.icon = icon_for(rules, &p.command, &p.agent);
            w.path = p.path.clone();
        }
        if let Some(found) = agent_of(p, sessions) {
            let mut agent = found.clone();
            // tmux-harnessd marks a turn that ended off screen as done and
            // does not clear it on a visit: looking at the window is seeing it
            if agent.state == State::Done && p.window_active && p.session_attached {
                agent.state = State::Idle;
            }
            let louder = w
                .agent
                .as_ref()
                .is_none_or(|a| agent.state.urgency() > a.state.urgency());
            if louder {
                w.icon = icon_for(rules, &p.command, &p.agent);
                w.agent = Some(agent);
            }
        }
    }
    snap.windows.sort_by_key(|w| w.index);
    snap
}

/// `~/devel/x` style path tail for the details line.
pub fn short_path(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let p = if !home.is_empty() && path.starts_with(&home) {
        format!("~{}", &path[home.len()..])
    } else {
        path.to_string()
    };
    Path::new(&p)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or(p)
}

pub fn elapsed(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        3600..86400 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(win: &str, idx: u32, id: &str, cmd: &str) -> Pane {
        Pane {
            window_id: win.into(),
            window_index: idx,
            window_name: format!("w{idx}"),
            pane_id: id.into(),
            command: cmd.into(),
            session_attached: true,
            ..Default::default()
        }
    }

    fn agent(state: State) -> Agent {
        Agent {
            state,
            since: None,
            prompt: String::new(),
        }
    }

    fn sessions(list: &[(&str, State)]) -> Sessions {
        list.iter().map(|(p, s)| (p.to_string(), agent(*s))).collect()
    }

    #[test]
    fn groups_windows_and_picks_loudest_agent() {
        let a = pane("@1", 1, "%1", "claude");
        let b = pane("@1", 1, "%2", "codex");
        let mut side = pane("@1", 1, "%3", "tmux-agentbar");
        side.sidebar = true;
        side.window_active = true;
        let c = pane("@2", 0, "%4", "zsh");
        let s = sessions(&[("%1", State::Working), ("%2", State::Waiting)]);
        let snap = build(&[a, b, side, c], &s, "%3", &default_icons());
        assert!(snap.visible);
        assert_eq!(snap.siblings, 2);
        assert_eq!(snap.windows.len(), 2);
        assert_eq!(snap.windows[0].id, "@2");
        assert!(snap.windows[0].agent.is_none());
        assert_eq!(snap.windows[1].agent.as_ref().unwrap().state, State::Waiting);
    }

    #[test]
    fn without_sessions_nothing_is_an_agent() {
        let p = pane("@1", 1, "%1", "claude");
        let snap = build(&[p], &Sessions::new(), "%9", &default_icons());
        assert!(snap.windows[0].agent.is_none());
    }

    #[test]
    fn done_is_seen_in_the_active_window() {
        let done = |active: bool, attached: bool| {
            let mut p = pane("@1", 1, "%1", "claude");
            p.window_active = active;
            p.session_attached = attached;
            let snap = build(&[p], &sessions(&[("%1", State::Done)]), "%9", &default_icons());
            snap.windows[0].agent.as_ref().unwrap().state
        };
        assert_eq!(done(true, true), State::Idle);
        assert_eq!(done(false, true), State::Done);
        assert_eq!(done(true, false), State::Done);
    }

    #[test]
    fn stale_session_in_a_shell_is_ignored() {
        let p = pane("@1", 1, "%1", "zsh");
        assert!(agent_of(&p, &sessions(&[("%1", State::Done)])).is_none());
    }

    #[test]
    fn icon_rules() {
        let rules = parse_icons("# c\nclaude:claude-work X #af87ff\nclaude Y\n");
        assert_eq!(icon_for(&rules, "claude", "claude-work").glyph, "X");
        assert_eq!(icon_for(&rules, "claude", "other").glyph, "Y");
        assert_eq!(
            icon_for(&rules, "claude", "claude-work").color,
            Some(Color::Rgb(0xaf, 0x87, 0xff))
        );
    }

    #[test]
    fn formats_elapsed() {
        assert_eq!(elapsed(5), "5s");
        assert_eq!(elapsed(125), "2m");
        assert_eq!(elapsed(7300), "2h");
        assert_eq!(elapsed(200_000), "2d");
    }
}
