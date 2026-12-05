//! Tabs as the bar shows them, built from zellij's tab and pane updates.

use std::collections::{BTreeMap, HashMap};

use crate::canvas::Rgb;

/// What the model needs of a zellij tab (`TabInfo`).
#[derive(Clone, Debug, Default)]
pub struct TabData {
    pub position: usize,
    pub name: String,
    pub active: bool,
    pub fullscreen: bool,
    pub sync: bool,
    pub bell: bool,
    pub columns: usize,
}

/// A program status record (OSC 7501) of a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramState {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

#[derive(Clone, Debug, Default)]
pub struct StatusRecord {
    pub state: Option<ProgramState>,
    pub updated_ms: u64,
    pub app: Option<String>,
    pub msg: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Cwd {
    pub path: String,
    pub host: Option<String>,
    pub is_local: bool,
}

/// What the model needs of a zellij terminal pane (`PaneInfo`).
#[derive(Clone, Debug, Default)]
pub struct PaneData {
    pub id: u32,
    pub focused: bool,
    pub floating: bool,
    /// The user has seen its last attention change.
    pub seen: bool,
    pub statuses: Vec<StatusRecord>,
    pub cwd: Option<Cwd>,
    /// The command a command pane was started with.
    pub command: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    /// Waiting for the next prompt, already seen.
    Idle,
    /// Finished a turn while the user looked elsewhere.
    Done,
    /// Busy with a turn.
    Working,
    /// Blocked on the user: a permission prompt or a question.
    Waiting,
    /// The turn ended with an error.
    Error,
}

impl AgentState {
    pub fn urgency(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Working => 1,
            Self::Done => 2,
            Self::Error => 3,
            Self::Waiting => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Done => "done",
            Self::Working => "working",
            Self::Waiting => "needs you",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Icon {
    pub glyph: String,
    pub color: Option<Rgb>,
}

/// One icon rule: a command (and optionally the agent app) to a glyph.
#[derive(Clone, Debug)]
pub struct IconRule {
    pub command: String,
    pub agent: Option<String>,
    pub icon: Icon,
}

pub fn hex(s: &str) -> Option<Rgb> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// A color as prompts take it: `#RRGGBB`, an xterm-256 number or a basic
/// color name.
pub fn parse_color(s: &str) -> Option<Rgb> {
    let s = s.trim();
    if s.starts_with('#') {
        return hex(s);
    }
    if let Ok(n) = s.parse::<u8>() {
        return Some(xterm(n));
    }
    let basic = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
    basic.iter().position(|b| *b == s).map(|i| xterm(i as u8))
}

/// The xterm-256 palette.
fn xterm(n: u8) -> Rgb {
    const BASE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 0, 0),
        (0, 205, 0),
        (205, 205, 0),
        (0, 0, 238),
        (205, 0, 205),
        (0, 205, 205),
        (229, 229, 229),
        (127, 127, 127),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (92, 92, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    match n {
        0..=15 => {
            let (r, g, b) = BASE[n as usize];
            Rgb(r, g, b)
        }
        16..=231 => {
            let i = n - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Rgb(level(i / 36), level((i / 6) % 6), level(i % 6))
        }
        _ => {
            let v = 8 + (n - 232) * 10;
            Rgb(v, v, v)
        }
    }
}

/// Reads `COMMAND[:AGENT] ICON [#RRGGBB]` rules, one per line or separated
/// by `;`.
pub fn parse_icons(text: &str) -> Vec<IconRule> {
    text.split(['\n', ';'])
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let key = it.next()?;
            let glyph = it.next()?;
            let color = it.next().and_then(hex);
            let (command, agent) = match key.split_once(':') {
                Some((c, a)) => (c, Some(a.to_string())),
                None => (key, None),
            };
            Some(IconRule {
                command: command.to_string(),
                agent,
                icon: Icon {
                    glyph: glyph.to_string(),
                    color,
                },
            })
        })
        .collect()
}

/// The first rule for the command whose agent (if it names one) matches.
pub fn icon_for(rules: &[IconRule], default: &Icon, command: &str, agent: &str) -> Icon {
    rules
        .iter()
        .find(|r| r.command == command && r.agent.as_deref().is_none_or(|a| a == agent))
        .map(|r| r.icon.clone())
        .unwrap_or_else(|| default.clone())
}

#[derive(Clone, Debug)]
pub struct Agent {
    pub state: AgentState,
    pub since_ms: Option<u64>,
    pub prompt: String,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub position: usize,
    pub name: String,
    pub active: bool,
    pub fullscreen: bool,
    pub sync: bool,
    pub icon: Icon,
    pub agent: Option<Agent>,
    pub path: String,
    pub bell: bool,
}

/// What a pane's program status says, if it reports one.
fn pane_agent(pane: &PaneData, tab_active: bool) -> Option<(Agent, Option<String>)> {
    let record = pane
        .statuses
        .iter()
        .filter(|r| r.state.is_some())
        .max_by_key(|r| r.updated_ms)?;
    let state = match record.state? {
        ProgramState::Idle => AgentState::Idle,
        ProgramState::Working => AgentState::Working,
        ProgramState::Blocked => AgentState::Waiting,
        ProgramState::Error => AgentState::Error,
        // A finished turn the user has looked at is idle again
        ProgramState::Done if tab_active || pane.seen => AgentState::Idle,
        ProgramState::Done => AgentState::Done,
    };
    Some((
        Agent {
            state,
            since_ms: (record.updated_ms > 0).then_some(record.updated_ms),
            prompt: record.msg.clone().unwrap_or_default(),
        },
        record.app.clone(),
    ))
}

/// The tab name, unless zellij made it up: then the command of the pane.
fn label(name: &str, command: &str) -> String {
    let default = name
        .strip_prefix("Tab #")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if default || name.is_empty() {
        command.to_string()
    } else {
        name.to_string()
    }
}

/// The directory a pane reports (OSC 7), `~` for home, `host:` when remote.
fn pane_path(pane: &PaneData, home: &str) -> String {
    let Some(cwd) = &pane.cwd else {
        return String::new();
    };
    let path = match cwd.path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => cwd.path.clone(),
    };
    match (&cwd.host, cwd.is_local) {
        (Some(host), false) => format!("{host}:{path}"),
        _ => path,
    }
}

pub struct Inputs<'a> {
    pub tabs: &'a [TabData],
    /// Terminal panes by tab position.
    pub panes: &'a HashMap<usize, Vec<PaneData>>,
    pub commands: &'a HashMap<u32, String>,
    pub icons: &'a [IconRule],
    pub default_icon: &'a Icon,
    pub home: &'a str,
}

pub fn build(inp: &Inputs) -> Vec<Tab> {
    let mut tabs: Vec<&TabData> = inp.tabs.iter().collect();
    tabs.sort_by_key(|t| t.position);
    tabs.into_iter()
        .map(|t| {
            let empty = Vec::new();
            let panes: Vec<&PaneData> = inp.panes.get(&t.position).unwrap_or(&empty).iter().collect();
            // The pane the tab is about: the focused tiled one, else any
            let main = panes
                .iter()
                .find(|p| p.focused && !p.floating)
                .or_else(|| panes.iter().find(|p| p.focused))
                .or_else(|| panes.first())
                .copied();
            let agents: Vec<(u32, Agent, Option<String>)> = panes
                .iter()
                .filter_map(|p| pane_agent(p, t.active).map(|(a, app)| (p.id, a, app)))
                .collect();
            let agent = agents
                .iter()
                .max_by_key(|(_, a, _)| (a.state.urgency(), a.since_ms))
                .map(|(_, a, _)| a.clone());
            let command = main
                .and_then(|p| inp.commands.get(&p.id).or(p.command.as_ref()))
                .cloned()
                .unwrap_or_else(|| "zsh".to_string());
            let app = main
                .and_then(|m| agents.iter().find(|(id, _, _)| *id == m.id))
                .and_then(|(_, _, app)| app.clone())
                .unwrap_or_default();
            Tab {
                position: t.position,
                name: label(&t.name, &command),
                active: t.active,
                fullscreen: t.fullscreen,
                sync: t.sync,
                icon: icon_for(inp.icons, inp.default_icon, &command, &app),
                agent,
                path: main.map(|p| pane_path(p, inp.home)).unwrap_or_default(),
                bell: t.bell,
            }
        })
        .collect()
}

/// Counts of the states that want attention, for headers.
pub fn summary(tabs: &[Tab]) -> Vec<(AgentState, usize)> {
    [
        AgentState::Waiting,
        AgentState::Error,
        AgentState::Done,
        AgentState::Working,
    ]
    .into_iter()
    .filter_map(|s| {
        let n = tabs
            .iter()
            .filter(|t| t.agent.as_ref().is_some_and(|a| a.state == s))
            .count();
        (n > 0).then_some((s, n))
    })
    .collect()
}

pub fn elapsed(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86399 => format!("{}h{:02}m", s / 3600, (s % 3600) / 60),
        _ => format!("{}d", s / 86400),
    }
}

/// argv[0] of a foreground command, without its directory.
pub fn command_name(argv: &[String]) -> Option<String> {
    let first = argv.first()?;
    let base = first.rsplit('/').next().unwrap_or(first);
    let base = base.trim_start_matches('-');
    (!base.is_empty()).then(|| base.to_string())
}

/// Configuration shared by all slots.
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub icons: Vec<IconRule>,
    pub default_icon: Icon,
    pub host: String,
    pub host_color: Option<Rgb>,
    pub home: String,
    /// Below this many columns the bar is a strip instead of a column.
    pub strip_below: usize,
    pub default_mode: Mode,
    pub last_mode: Mode,
}

impl Config {
    pub fn from(c: &BTreeMap<String, String>) -> Self {
        let get = |k: &str| c.get(k).cloned().unwrap_or_default();
        Self {
            icons: parse_icons(&get("icons")),
            default_icon: Icon {
                glyph: c
                    .get("default_icon")
                    .cloned()
                    .unwrap_or_else(|| "\u{f489}".to_string()),
                color: None,
            },
            host: get("host"),
            host_color: c.get("host_color").and_then(|h| parse_color(h)),
            home: get("home"),
            strip_below: c
                .get("strip_below")
                .and_then(|v| v.parse().ok())
                .unwrap_or(100),
            default_mode: Mode::parse(&get("default_mode")).unwrap_or(Mode::Hidden),
            last_mode: Mode::parse(&get("last_mode"))
                .filter(|m| *m != Mode::Hidden)
                .unwrap_or(Mode::Compact),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Hidden,
    Compact,
    Full,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "hidden" => Some(Self::Hidden),
            "compact" => Some(Self::Compact),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_parse_and_match_agents() {
        let rules = parse_icons("claude:claude-work A #af87ff; claude B #f5a582\nnvim C");
        let d = Icon::default();
        assert_eq!(icon_for(&rules, &d, "claude", "claude-work").glyph, "A");
        assert_eq!(icon_for(&rules, &d, "claude", "claude").glyph, "B");
        assert_eq!(icon_for(&rules, &d, "nvim", "").glyph, "C");
        assert_eq!(icon_for(&rules, &d, "nvim", "").color, None);
        assert_eq!(
            icon_for(&rules, &d, "claude", "").color,
            Some(Rgb(0xf5, 0xa5, 0x82))
        );
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#0B87CA"), Some(Rgb(0x0b, 0x87, 0xca)));
        assert_eq!(parse_color("012"), Some(Rgb(92, 92, 255)));
        assert_eq!(parse_color("129"), Some(Rgb(175, 0, 255)));
        assert_eq!(parse_color("cyan"), Some(Rgb(0, 205, 205)));
        assert_eq!(parse_color("nope"), None);
    }

    #[test]
    fn default_names_follow_the_command() {
        assert_eq!(label("Tab #3", "nvim"), "nvim");
        assert_eq!(label("work", "nvim"), "work");
        assert_eq!(label("Tab #x", "nvim"), "Tab #x");
    }

    #[test]
    fn command_names() {
        let argv = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(command_name(&argv(&["/nix/store/x/bin/nvim", "f"])).as_deref(), Some("nvim"));
        assert_eq!(command_name(&argv(&["-zsh"])).as_deref(), Some("zsh"));
        assert_eq!(command_name(&[]), None);
    }
}
