//! Talking to tmux: commands, options and pane listings.

use std::collections::HashMap;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::state::{Options, State, resolve};

/// Field separator for list formats. Printable ASCII on purpose: without a
/// UTF-8 locale tmux replaces control characters in its output with `_`.
pub const SEP: &str = "|\u{60}agb\u{60}|";

pub fn run<S: AsRef<str>>(args: &[S]) -> Result<String> {
    let out = Command::new("tmux")
        .args(args.iter().map(AsRef::as_ref))
        .stdin(Stdio::null())
        .output()
        .context("running tmux")?;
    if !out.status.success() {
        bail!(
            "tmux {}: {}",
            args.first().map(AsRef::as_ref).unwrap_or_default(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Several tmux commands in one invocation.
#[derive(Default)]
pub struct Batch(Vec<String>);

impl Batch {
    pub fn push<S: Into<String>, I: IntoIterator<Item = S>>(&mut self, cmd: I) {
        if !self.0.is_empty() {
            self.0.push(";".into());
        }
        self.0.extend(cmd.into_iter().map(Into::into));
    }

    pub fn run(self) -> Result<()> {
        if !self.0.is_empty() {
            run(&self.0)?;
        }
        Ok(())
    }
}

/// Runs the tmux commands of the global option `@agb-on-state-change` for a
/// pane whose state just changed, with formats expanded for that pane. An
/// unset option runs nothing.
pub fn state_change_hook(pane: &str) -> [String; 5] {
    ["run-shell", "-C", "-t", pane, "#{E:@agb-on-state-change}"].map(String::from)
}

/// The global option tmux-harnessd runs, for the pane, after it wrote the
/// pane's `@harness_*` options.
pub const HARNESS_HOOK: &str = "@harness-on-state-change";

fn poke_segment(exe: &str) -> String {
    format!("run-shell -b \"'{exe}' poke\"")
}

/// The value of `@harness-on-state-change` that also pokes the sidebars, or
/// `None` when it already does. Whatever else the option holds (another
/// plugin's command, the user's) stays; our segment is replaced in place
/// when the binary moved (an upgrade), never added twice.
pub fn with_poke(current: &str, exe: &str) -> Option<String> {
    let segment = poke_segment(exe);
    let current = current.trim();
    let tail = "' poke\"";
    if let Some(end) = current.find(tail).map(|i| i + tail.len()) {
        let head = "run-shell -b \"'";
        if let Some(start) = current[..end].rfind(head)
            && current[start + head.len()..end - tail.len()].ends_with("agentbar")
        {
            if current[start..end] == segment {
                return None;
            }
            return Some(format!("{}{}{}", &current[..start], segment, &current[end..]));
        }
    }
    Some(if current.is_empty() {
        segment
    } else {
        format!("{current} ; {segment}")
    })
}

/// Makes tmux-harnessd's state changes redraw the sidebars, without
/// polling. Idempotent: reloading the configuration does not stack it.
pub fn wire_harness(exe: &str) -> Result<()> {
    let current = run(&["show-options", "-gqv", HARNESS_HOOK])?;
    if let Some(value) = with_poke(current.trim_end_matches('\n'), exe) {
        run(&["set-option", "-g", HARNESS_HOOK, &value])?;
    }
    Ok(())
}

/// tmux's format quoting for user options read back by `show-options`.
fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && (v.starts_with('"') && v.ends_with('"') || v.starts_with('\'') && v.ends_with('\'')) {
        let inner = &v[1..v.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else {
                out.push(c);
            }
        }
        return out;
    }
    v.to_string()
}

/// The global `@agb-*` options.
pub fn global_options() -> Result<HashMap<String, String>> {
    let out = run(&["show-options", "-g"])?;
    Ok(out
        .lines()
        .filter(|l| l.starts_with("@agb-"))
        .filter_map(|l| l.split_once(' '))
        .map(|(k, v)| (k.to_string(), unquote(v)))
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Hidden,
    Compact,
    Full,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "hidden" | "off" => Some(Self::Hidden),
            "compact" => Some(Self::Compact),
            "full" | "on" => Some(Self::Full),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Compact => "compact",
            Self::Full => "full",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutPref {
    Auto,
    Column,
    Strip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideStatus {
    Off,
    On,
    Strip,
    Column,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub mode: Mode,
    pub last_mode: Mode,
    pub width_full: u16,
    pub width_compact: u16,
    pub layout: LayoutPref,
    pub strip_below: u16,
    pub hide_status: HideStatus,
    pub right: bool,
    pub key_toggle: String,
    pub key_compact: String,
    pub icons_file: Option<String>,
}

impl Config {
    pub fn load() -> Result<Self> {
        Ok(Self::from_options(&global_options()?))
    }

    pub fn from_options(o: &HashMap<String, String>) -> Self {
        let get = |k: &str| o.get(k).map(String::as_str).unwrap_or_default();
        let num = |k: &str, d: u16| get(k).parse().ok().filter(|n| *n > 0).unwrap_or(d);
        let mode = Mode::parse(get("@agb-mode"))
            .or_else(|| Mode::parse(get("@agb-default-mode")))
            .unwrap_or(Mode::Hidden);
        let last_mode = Mode::parse(get("@agb-last-mode"))
            .filter(|m| *m != Mode::Hidden)
            .or_else(|| Mode::parse(get("@agb-default-mode")).filter(|m| *m != Mode::Hidden))
            .unwrap_or(Mode::Full);
        Self {
            mode,
            last_mode,
            width_full: num("@agb-width", 26),
            width_compact: num("@agb-width-compact", 3),
            layout: match get("@agb-layout") {
                "column" => LayoutPref::Column,
                "strip" => LayoutPref::Strip,
                _ => LayoutPref::Auto,
            },
            strip_below: num("@agb-strip-below", 90),
            hide_status: match get("@agb-hide-status") {
                "on" | "always" => HideStatus::On,
                "strip" => HideStatus::Strip,
                "column" => HideStatus::Column,
                _ => HideStatus::Off,
            },
            right: get("@agb-position") == "right",
            key_toggle: Some(get("@agb-key")).filter(|k| !k.is_empty()).unwrap_or("e").into(),
            key_compact: Some(get("@agb-key-compact"))
                .filter(|k| !k.is_empty())
                .unwrap_or("E")
                .into(),
            icons_file: Some(get("@agb-icons")).filter(|k| !k.is_empty()).map(Into::into),
        }
    }

    /// Whether a window of this size gets the top strip instead of a column.
    pub fn strip_for(&self, window_width: u16) -> bool {
        match self.layout {
            LayoutPref::Strip => true,
            LayoutPref::Column => false,
            LayoutPref::Auto => window_width < self.strip_below,
        }
    }

    pub fn column_width(&self, mode: Mode) -> u16 {
        if mode == Mode::Compact {
            self.width_compact
        } else {
            self.width_full
        }
    }
}

/// One pane of a listing.
#[derive(Clone, Debug, Default)]
pub struct Pane {
    pub session_id: String,
    pub session_name: String,
    pub session_attached: bool,
    pub status_hidden: bool,
    pub window_id: String,
    pub window_index: u32,
    pub window_name: String,
    pub window_active: bool,
    pub window_zoomed: bool,
    pub window_activity: bool,
    pub window_bell: bool,
    pub window_width: u16,
    pub window_height: u16,
    pub pane_id: String,
    pub pane_pid: u32,
    pub pane_active: bool,
    pub pane_width: u16,
    pub pane_height: u16,
    pub pane_left: u16,
    pub pane_top: u16,
    pub command: String,
    pub path: String,
    pub agent: String,
    pub state: Option<State>,
    pub since: Option<u64>,
    pub prompt: String,
    /// The state comes from tmux-harnessd's `@harness_*` options.
    pub harness: bool,
    pub sidebar: bool,
    pub start_command: String,
}

const FIELDS: &[&str] = &[
    "session_id",
    "session_name",
    "session_attached",
    "@agb-status-hidden",
    "window_id",
    "window_index",
    "window_name",
    "window_active",
    "window_zoomed_flag",
    "window_activity_flag",
    "window_bell_flag",
    "window_width",
    "window_height",
    "pane_id",
    "pane_pid",
    "pane_active",
    "pane_width",
    "pane_height",
    "pane_left",
    "pane_top",
    "pane_current_command",
    "pane_current_path",
    "@agent",
    "@agb_state",
    "@agb_since",
    "@agb_prompt",
    "@agb_sidebar",
    "pane_start_command",
    "@harness_state",
    "@harness_since",
    "@harness_prompt",
];

pub fn format() -> String {
    FIELDS.iter().map(|f| format!("#{{{f}}}")).collect::<Vec<_>>().join(SEP)
}

pub fn parse_line(line: &str) -> Option<Pane> {
    let f: Vec<&str> = line.split(SEP).collect();
    if f.len() != FIELDS.len() {
        return None;
    }
    let shown = resolve(
        Options {
            state: f[28],
            since: f[29],
            prompt: f[30],
        },
        Options {
            state: f[23],
            since: f[24],
            prompt: f[25],
        },
    );
    let flag = |i: usize| f[i] != "0" && !f[i].is_empty();
    let n16 = |i: usize| f[i].parse().unwrap_or(0);
    let start = f[27];
    Some(Pane {
        session_id: f[0].into(),
        session_name: f[1].into(),
        session_attached: flag(2),
        status_hidden: flag(3),
        window_id: f[4].into(),
        window_index: f[5].parse().unwrap_or(0),
        window_name: f[6].into(),
        window_active: flag(7),
        window_zoomed: flag(8),
        window_activity: flag(9),
        window_bell: flag(10),
        window_width: n16(11),
        window_height: n16(12),
        pane_id: f[13].into(),
        pane_pid: f[14].parse().unwrap_or(0),
        pane_active: flag(15),
        pane_width: n16(16),
        pane_height: n16(17),
        pane_left: n16(18),
        pane_top: n16(19),
        command: f[20].into(),
        path: f[21].into(),
        agent: f[22].into(),
        state: shown.state,
        since: shown.since,
        prompt: shown.prompt,
        harness: shown.harness,
        sidebar: flag(26) || (start.contains("agentbar") && start.contains("render")),
        start_command: start.into(),
    })
}

/// Panes of `scope`: `-a` (everything), `-s -t SESSION` or `-t WINDOW`.
pub fn list_panes(scope: &[&str]) -> Result<Vec<Pane>> {
    let fmt = format();
    let mut args = vec!["list-panes"];
    args.extend_from_slice(scope);
    args.extend(["-F", &fmt]);
    Ok(run(&args)?.lines().filter_map(parse_line).collect())
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_listing_line() {
        let vals = [
            "$1",
            "main",
            "1",
            "",
            "@3",
            "2",
            "my win",
            "1",
            "0",
            "0",
            "1",
            "200",
            "50",
            "%7",
            "1234",
            "1",
            "26",
            "50",
            "0",
            "0",
            "claude",
            "/tmp",
            "claude-work",
            "waiting",
            "1700000000",
            "fix it",
            "",
            "/nix/store/x/bin/tmux-agentbar render",
            "",
            "",
            "",
        ];
        let line = vals.join(SEP);
        let p = parse_line(&line).unwrap();
        assert!(!p.harness);
        assert_eq!(p.window_name, "my win");
        assert!(p.window_bell && !p.window_zoomed);
        assert_eq!(p.state, Some(State::Waiting));
        assert_eq!(p.since, Some(1_700_000_000));
        assert!(p.sidebar);
        assert!(parse_line("nope").is_none());
    }

    #[test]
    fn harness_state_wins_in_a_listing() {
        let mut vals: Vec<String> = vec![String::new(); FIELDS.len()];
        vals[23] = "working".into();
        vals[24] = "5".into();
        vals[28] = "waiting".into();
        vals[29] = "9".into();
        vals[30] = "approve?".into();
        let p = parse_line(&vals.join(SEP)).unwrap();
        assert_eq!((p.state, p.since, p.harness), (Some(State::Waiting), Some(9), true));
        assert_eq!(p.prompt, "approve?");
        vals[28].clear();
        let p = parse_line(&vals.join(SEP)).unwrap();
        assert_eq!((p.state, p.since, p.harness), (Some(State::Working), Some(5), false));
    }

    #[test]
    fn config_defaults_and_overrides() {
        let c = Config::from_options(&HashMap::new());
        assert_eq!(c.mode, Mode::Hidden);
        assert_eq!(c.last_mode, Mode::Full);
        assert!(c.strip_for(60) && !c.strip_for(200));
        let o: HashMap<String, String> = [
            ("@agb-mode", "compact"),
            ("@agb-layout", "column"),
            ("@agb-hide-status", "strip"),
            ("@agb-width", "30"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let c = Config::from_options(&o);
        assert_eq!(c.mode, Mode::Compact);
        assert!(!c.strip_for(10));
        assert_eq!(c.hide_status, HideStatus::Strip);
        assert_eq!(c.column_width(Mode::Full), 30);
    }

    #[test]
    fn wires_the_poke_idempotently() {
        let exe = "/nix/store/a/bin/tmux-agentbar";
        let ours = "run-shell -b \"'/nix/store/a/bin/tmux-agentbar' poke\"";
        assert_eq!(with_poke("", exe).as_deref(), Some(ours));
        assert_eq!(with_poke(ours, exe), None);
        let other = "run-shell -b \"'/x/notify.sh' report '#{session_id}'\"";
        let both = format!("{other} ; {ours}");
        assert_eq!(with_poke(other, exe), Some(both.clone()));
        assert_eq!(with_poke(&both, exe), None);
        // An upgraded binary replaces our segment in place, keeping the rest
        let old = format!("{other} ; run-shell -b \"'/nix/store/old/bin/tmux-agentbar' poke\" ; display x");
        assert_eq!(with_poke(&old, exe), Some(format!("{other} ; {ours} ; display x")));
        // Somebody else's poke is not ours
        let foreign = "run-shell -b \"'/bin/foo' poke\"";
        assert_eq!(with_poke(foreign, exe), Some(format!("{foreign} ; {ours}")));
    }

    #[test]
    fn unquotes_option_values() {
        assert_eq!(unquote("\"a b\""), "a b");
        assert_eq!(unquote("plain"), "plain");
        assert_eq!(unquote("\"x\\\"y\""), "x\"y");
    }
}
