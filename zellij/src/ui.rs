//! Drawing the four roles: the full and compact columns, the strip and the
//! status line.

use unicode_width::UnicodeWidthStr;

use crate::canvas::{fit, Canvas, Rgb, Style};
use crate::model::{elapsed, summary, AgentState, Tab};

const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub struct Theme {
    pub dim: Rgb,
    pub muted: Rgb,
    pub bright: Rgb,
    pub accent: Rgb,
    pub working: Rgb,
    pub waiting: Rgb,
    pub done: Rgb,
    pub error: Rgb,
    pub hover_bg: Rgb,
    pub active_bg: Rgb,
    /// The status line: inactive tabs, the current one, mode badges.
    pub status_fg: Rgb,
    pub current: Rgb,
    pub badge_fg: Rgb,
    pub prefix: Rgb,
    pub copy: Rgb,
    pub rename: Rgb,
    pub session: Rgb,
    pub other_session: Rgb,
}

impl Default for Theme {
    fn default() -> Self {
        let rgb = |v: u32| Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        Self {
            dim: rgb(0x4c566a),
            muted: rgb(0x7b8394),
            bright: rgb(0xeceff4),
            accent: rgb(0x88c0d0),
            working: rgb(0x81a1c1),
            waiting: rgb(0xebcb8b),
            done: rgb(0xa3be8c),
            error: rgb(0xbf616a),
            hover_bg: rgb(0x3b4252),
            active_bg: rgb(0x2e3440),
            status_fg: rgb(0x4c4d4e),
            current: rgb(0x72c03d),
            badge_fg: rgb(0x2e3440),
            prefix: rgb(0x81a1c1),
            copy: rgb(0xebcb8b),
            rename: rgb(0x88c0d0),
            session: rgb(0xb48ead),
            other_session: rgb(0xd08770),
        }
    }
}

/// What the event loop knows that the tabs do not.
#[derive(Clone, Debug, Default)]
pub struct View {
    /// Animation frame, about five per second.
    pub frame: u64,
    pub now_ms: u64,
    /// The hovered tab (position).
    pub hover: Option<usize>,
    /// Rows (column) or chips (strip) scrolled away.
    pub scroll: usize,
}

/// A clickable region (one row, columns `x0..x1`) and the tab it selects.
#[derive(Clone, Debug)]
pub struct Hit {
    pub y: usize,
    pub x0: usize,
    pub x1: usize,
    pub tab: usize,
}

fn state_color(s: AgentState, t: &Theme) -> Rgb {
    match s {
        AgentState::Idle => t.muted,
        AgentState::Done => t.done,
        AgentState::Working => t.working,
        AgentState::Waiting => t.waiting,
        AgentState::Error => t.error,
    }
}

/// The state glyph, animated; None when the tab's icon says enough.
fn state_glyph(s: AgentState, frame: u64) -> Option<&'static str> {
    match s {
        AgentState::Working => Some(SPINNER[(frame % SPINNER.len() as u64) as usize]),
        AgentState::Waiting => Some(if (frame / 3).is_multiple_of(2) { "◆" } else { "◇" }),
        AgentState::Done => Some("✓"),
        AgentState::Error => Some("✗"),
        AgentState::Idle => None,
    }
}

fn icon_style(w: &Tab, t: &Theme) -> Style {
    Style::fg(w.icon.color.unwrap_or(if w.active { t.bright } else { t.muted }))
}

fn name_style(w: &Tab, t: &Theme) -> Style {
    if w.active {
        Style::fg(t.bright).bold()
    } else if w.agent.as_ref().is_some_and(|a| a.state == AgentState::Waiting) {
        Style::fg(t.waiting)
    } else {
        Style::fg(t.muted)
    }
}

/// The accent bar left of a tab: active, needs attention, or nothing.
fn bar(w: &Tab, view: &View, t: &Theme) -> (&'static str, Style) {
    let attention = w.agent.as_ref().map(|a| a.state);
    if w.active {
        ("▌", Style::fg(t.accent))
    } else if attention == Some(AgentState::Waiting) {
        ("▌", Style::fg(t.waiting).dim(!(view.frame / 3).is_multiple_of(2)))
    } else if attention == Some(AgentState::Done) {
        ("▏", Style::fg(t.done))
    } else {
        (" ", Style::default())
    }
}

fn summary_width(items: &[(AgentState, usize)]) -> usize {
    items.iter().map(|(_, n)| 2 + n.to_string().len()).sum()
}

fn draw_summary(c: &mut Canvas, x: usize, y: usize, items: &[(AgentState, usize)], view: &View, t: &Theme) {
    let mut x = x;
    let limit = c.width;
    for (s, n) in items {
        let g = state_glyph(*s, view.frame).unwrap_or("·");
        x = c.put(x, y, limit, g, Style::fg(state_color(*s, t)));
        x = c.put(x, y, limit, &format!("{n} "), Style::fg(t.muted));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Title,
    Status,
    Detail,
    Gap,
}

fn lines_for(w: &Tab, level: u8) -> Vec<Line> {
    let mut v = vec![Line::Title];
    match &w.agent {
        Some(a) => {
            if level >= 1 {
                v.push(Line::Status);
            }
            if level >= 3 && !a.prompt.is_empty() {
                v.push(Line::Detail);
            }
        }
        None => {
            if level >= 3 && !w.path.is_empty() {
                v.push(Line::Detail);
            }
        }
    }
    if level >= 2 {
        v.push(Line::Gap);
    }
    v
}

pub fn full(c: &mut Canvas, tabs: &[Tab], session: &str, view: &View, t: &Theme) -> Vec<Hit> {
    let right = c.width;
    let mut hits = Vec::new();

    // Header: the session name and what needs attention
    let items = summary(tabs);
    let sw = summary_width(&items);
    c.put(1, 0, right.saturating_sub(sw + 1), session, Style::fg(t.dim).bold());
    draw_summary(c, right.saturating_sub(sw), 0, &items, view, t);
    let top = 2;
    let height = c.height.saturating_sub(top);

    // The densest level that fits, else the tightest one, scrolled
    let level = (0..=3u8)
        .rev()
        .find(|l| tabs.iter().map(|w| lines_for(w, *l).len()).sum::<usize>() <= height)
        .unwrap_or(0);
    let mut rows: Vec<(usize, Line)> = Vec::new();
    for (i, w) in tabs.iter().enumerate() {
        for l in lines_for(w, level) {
            rows.push((i, l));
        }
    }
    if rows.last().is_some_and(|(_, l)| *l == Line::Gap) {
        rows.pop();
    }
    let max_scroll = rows.len().saturating_sub(height);
    let mut scroll = view.scroll.min(max_scroll);
    if view.scroll == 0 {
        if let Some(first) = rows.iter().position(|(i, _)| tabs[*i].active) {
            if first >= height {
                scroll = (first + 3).saturating_sub(height).min(max_scroll);
            }
        }
    }

    for (row, (i, kind)) in rows.iter().enumerate().skip(scroll).take(height) {
        let w = &tabs[*i];
        let y = top + row - scroll;
        if *kind == Line::Gap {
            continue;
        }
        if view.hover == Some(w.position) {
            c.fill(0, y, right, t.hover_bg);
        } else if w.active {
            c.fill(0, y, right, t.active_bg);
        }
        hits.push(Hit {
            y,
            x0: 0,
            x1: right,
            tab: w.position,
        });
        let (b, bs) = bar(w, view, t);
        c.put(0, y, right, b, bs);
        match kind {
            Line::Title => {
                let x = c.put(2, y, right, &w.icon.glyph, icon_style(w, t));
                let tail: Option<(String, Style)> = match &w.agent {
                    Some(a) => state_glyph(a.state, view.frame)
                        .map(|g| (g.to_string(), Style::fg(state_color(a.state, t)))),
                    None if w.bell => Some(("!".into(), Style::fg(t.waiting).bold())),
                    None => None,
                };
                let tail_w = tail.as_ref().map_or(0, |(g, _)| g.width() + 1);
                c.put(x + 1, y, right.saturating_sub(tail_w), &w.name, name_style(w, t));
                if let Some((g, s)) = tail {
                    c.put(right - tail_w, y, right, &g, s);
                }
            }
            Line::Status => {
                let Some(a) = &w.agent else { continue };
                let mut x = c.put(4, y, right, a.state.label(), Style::fg(state_color(a.state, t)));
                if let Some(since) = a.since_ms {
                    let e = elapsed(view.now_ms.saturating_sub(since));
                    x = c.put(x, y, right, " · ", Style::fg(t.dim));
                    c.put(x, y, right, &e, Style::fg(t.muted));
                }
            }
            Line::Detail => {
                let text = match &w.agent {
                    Some(a) => a.prompt.as_str(),
                    None => w.path.as_str(),
                };
                c.put(4, y, right.saturating_sub(1), text, Style::fg(t.dim).italic());
            }
            Line::Gap => {}
        }
    }
    if scroll > 0 {
        c.put(right - 1, top, right, "↑", Style::fg(t.dim));
    }
    if scroll < max_scroll {
        c.put(right - 1, c.height - 1, right, "↓", Style::fg(t.dim));
    }
    hits
}

pub fn compact(c: &mut Canvas, tabs: &[Tab], view: &View, t: &Theme) -> Vec<Hit> {
    let right = c.width;
    let mut hits = Vec::new();
    let height = c.height;
    let max_scroll = tabs.len().saturating_sub(height);
    let mut scroll = view.scroll.min(max_scroll);
    if view.scroll == 0 {
        if let Some(a) = tabs.iter().position(|w| w.active) {
            if a >= height {
                scroll = (a + 1).saturating_sub(height).min(max_scroll);
            }
        }
    }
    for (row, w) in tabs.iter().enumerate().skip(scroll).take(height) {
        let y = row - scroll;
        if view.hover == Some(w.position) {
            c.fill(0, y, right, t.hover_bg);
        } else if w.active {
            c.fill(0, y, right, t.active_bg);
        }
        hits.push(Hit {
            y,
            x0: 0,
            x1: right,
            tab: w.position,
        });
        let (b, bs) = bar(w, view, t);
        c.put(0, y, right, b, bs);
        let (glyph, gs) = match w
            .agent
            .as_ref()
            .and_then(|a| state_glyph(a.state, view.frame).map(|g| (g, a.state)))
        {
            Some((g, s)) => (g.to_string(), Style::fg(state_color(s, t))),
            None => (w.icon.glyph.clone(), icon_style(w, t)),
        };
        c.put(1, y, right, &glyph, gs);
    }
    hits
}

/// One chip of the strip at a given name width (0: no name): glyph, name.
fn chip(w: &Tab, name_w: usize, view: &View) -> (String, String) {
    let glyph = w
        .agent
        .as_ref()
        .and_then(|a| state_glyph(a.state, view.frame))
        .map(str::to_string)
        .unwrap_or_else(|| w.icon.glyph.clone());
    let name = if name_w == 0 {
        String::new()
    } else {
        format!(" {}", fit(&w.name, name_w))
    };
    (glyph, format!("{name} "))
}

fn chip_width(w: &Tab, name_w: usize, view: &View) -> usize {
    let (g, n) = chip(w, name_w, view);
    1 + g.width() + n.width()
}

pub fn strip(c: &mut Canvas, tabs: &[Tab], terse: bool, view: &View, t: &Theme) -> Vec<Hit> {
    let right = c.width;
    let items = summary(tabs);
    let mut hits = Vec::new();
    let total = |nw: usize| tabs.iter().map(|w| chip_width(w, nw, view)).sum::<usize>();
    let avail = c.width;
    // The widest name that lets every chip fit (names of 1-2 cells are noise)
    let name_w = if terse {
        0
    } else {
        (3..=24).rev().find(|nw| total(*nw) <= avail).unwrap_or(0)
    };
    let widths: Vec<usize> = tabs.iter().map(|w| chip_width(w, name_w, view)).collect();
    let fits = widths.iter().sum::<usize>() <= avail;

    // When even bare chips overflow, start where the active one stays visible
    let mut first = 0;
    if !fits {
        if let Some(a) = tabs.iter().position(|w| w.active) {
            let mut used: usize = widths[..=a].iter().sum();
            while used + 2 > avail && first < a {
                used -= widths[first];
                first += 1;
            }
        }
    }
    first = first.max(view.scroll.min(tabs.len().saturating_sub(1)));

    let mut x = 0;
    if first > 0 {
        x = c.put(x, 0, right, "‹", Style::fg(t.dim));
    }
    for (i, w) in tabs.iter().enumerate().skip(first) {
        let wd = widths[i];
        if x + wd > right {
            c.put(right - 1, 0, right, "›", Style::fg(t.dim));
            break;
        }
        let waiting = w.agent.as_ref().is_some_and(|a| a.state == AgentState::Waiting);
        if w.active {
            c.fill(x, 0, wd, t.hover_bg);
        } else if view.hover == Some(w.position) {
            c.fill(x, 0, wd, t.active_bg);
        }
        let (glyph, name) = chip(w, name_w, view);
        let base = if w.active {
            Style::fg(t.bright).bold()
        } else if waiting {
            Style::fg(t.waiting)
        } else {
            Style::fg(t.muted)
        };
        let gs = match &w.agent {
            Some(a) if a.state != AgentState::Idle => Style::fg(state_color(a.state, t)),
            _ => icon_style(w, t),
        };
        let cx = c.put(x + 1, 0, right, &glyph, gs);
        c.put(cx, 0, right, &name, base);
        if w.active {
            c.underline(x, 0, wd);
        }
        hits.push(Hit {
            y: 0,
            x0: x,
            x1: x + wd,
            tab: w.position,
        });
        x += wd;
    }

    // What needs attention, right-aligned, when there is room
    let sw = summary_width(&items);
    if fits && x + sw < right && !items.is_empty() {
        draw_summary(c, right - sw, 0, &items, view, t);
    }
    hits
}

/// The input mode badge, like tmux-prefix-highlight.
pub struct Badge {
    pub text: &'static str,
    pub bg: Rgb,
}

pub struct StatusInfo<'a> {
    pub session: &'a str,
    pub host: &'a str,
    pub host_color: Option<Rgb>,
    pub badge: Option<Badge>,
    pub load: &'a str,
    pub clock: &'a str,
    /// The sidebar shows the tabs, so the status line leaves them out.
    pub show_tabs: bool,
}

/// The tmux status line: session (unless main), host, the tabs with their
/// icons (the current one colored); mode, load and clock on the right.
pub fn status(c: &mut Canvas, tabs: &[Tab], s: &StatusInfo, view: &View, t: &Theme) -> Vec<Hit> {
    let right = c.width;
    let mut hits = Vec::new();

    // The right side first: it is what must stay visible
    let tail = format!("{} · {} ", s.load, s.clock);
    let badge_w = s.badge.as_ref().map_or(0, |b| b.text.width() + 3);
    let right_w = tail.width() + badge_w;
    let left_limit = right.saturating_sub(right_w);
    let mut rx = left_limit;
    if let Some(b) = &s.badge {
        rx = c.put(rx, 0, right, &format!(" {} ", b.text), Style::fg(t.badge_fg).on(b.bg));
        rx = c.put(rx, 0, right, " ", Style::default());
    }
    c.put(rx, 0, right, &tail, Style::fg(t.status_fg));

    let mut x = c.put(0, 0, left_limit, " ", Style::default());
    match s.session {
        "main" | "" => {}
        "bg" => x = c.put(x, 0, left_limit, "bg ", Style::fg(Rgb(0x6c, 0x75, 0x70)).bold()),
        "scratchpad" => x = c.put(x, 0, left_limit, "📔 ", Style::fg(Rgb(0x8f, 0xbc, 0xbb))),
        other => x = c.put(x, 0, left_limit, &format!("{other} "), Style::fg(t.other_session)),
    }
    x = c.put(x, 0, left_limit, s.host, Style::fg(s.host_color.unwrap_or(t.accent)));
    x = c.put(x, 0, left_limit, " ", Style::default());
    if !s.show_tabs {
        return hits;
    }
    for w in tabs {
        let start = x;
        let (index_style, text_style) = if w.active {
            (Style::fg(t.current).bold(), Style::fg(t.current).bold())
        } else {
            (Style::fg(t.status_fg), Style::fg(t.status_fg))
        };
        if w.active {
            x = c.put(x, 0, left_limit, " ", text_style);
        }
        x = c.put(x, 0, left_limit, &format!("{} ", w.position + 1), index_style);
        // The current tab colors its icon; agents show their state instead
        let (glyph, gs) = match w.agent.as_ref().and_then(|a| {
            state_glyph(a.state, view.frame).map(|g| (g, a.state))
        }) {
            Some((g, st)) => (g.to_string(), Style::fg(state_color(st, t))),
            None if w.active => (
                w.icon.glyph.clone(),
                w.icon.color.map_or(text_style, |col| Style::fg(col).bold()),
            ),
            None => (w.icon.glyph.clone(), text_style),
        };
        x = c.put(x, 0, left_limit, &glyph, gs);
        x = c.put(x, 0, left_limit, &format!(" {}", w.name), text_style);
        if w.active && w.fullscreen {
            x = c.put(x, 0, left_limit, " 🔍", text_style);
        }
        if w.sync {
            x = c.put(x, 0, left_limit, " SYNC", Style::fg(t.session));
        }
        x = c.put(x, 0, left_limit, " ", text_style);
        if view.hover == Some(w.position) && !w.active {
            c.fill(start, 0, x - start, t.hover_bg);
        }
        hits.push(Hit {
            y: 0,
            x0: start,
            x1: x,
            tab: w.position,
        });
        if x >= left_limit {
            break;
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Agent, Icon};

    fn tab(pos: usize, name: &str, state: Option<AgentState>, active: bool) -> Tab {
        Tab {
            position: pos,
            name: name.into(),
            active,
            fullscreen: false,
            sync: false,
            icon: Icon {
                glyph: "x".into(),
                color: None,
            },
            agent: state.map(|state| Agent {
                state,
                since_ms: Some(0),
                prompt: "fix the bug".into(),
            }),
            path: "~/src".into(),
            bell: false,
        }
    }

    #[test]
    fn every_role_draws_and_hits_each_tab() {
        let tabs = vec![
            tab(0, "zsh", None, false),
            tab(1, "claude", Some(AgentState::Waiting), true),
            tab(2, "codex", Some(AgentState::Working), false),
        ];
        let view = View::default();
        let t = Theme::default();
        let mut c = Canvas::new(26, 20);
        assert_eq!(full(&mut c, &tabs, "main", &view, &t).len(), 8);
        let mut c = Canvas::new(3, 20);
        assert_eq!(compact(&mut c, &tabs, &view, &t).len(), 3);
        let mut c = Canvas::new(60, 1);
        assert_eq!(strip(&mut c, &tabs, false, &view, &t).len(), 3);
        let mut c = Canvas::new(120, 1);
        let info = StatusInfo {
            session: "main",
            host: "box",
            host_color: None,
            badge: None,
            load: "0.42",
            clock: "12:00:00",
            show_tabs: true,
        };
        assert_eq!(status(&mut c, &tabs, &info, &view, &t).len(), 3);
        assert!(c.to_ansi().contains("12:00:00"));
    }
}
