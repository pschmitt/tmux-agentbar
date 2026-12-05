//! Drawing: a column (full or compact) or a one-row strip, picked from the
//! pane's own size, so the sidebar follows drags and phone rotations.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::model::{Snapshot, Window, elapsed, short_path};
use crate::state::State;

const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub struct Theme {
    pub dim: Color,
    pub muted: Color,
    pub bright: Color,
    pub accent: Color,
    pub working: Color,
    pub waiting: Color,
    pub done: Color,
    pub error: Color,
    pub hover_bg: Color,
    pub active_bg: Color,
}

impl Default for Theme {
    fn default() -> Self {
        let rgb = |v: u32| Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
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
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Strip,
    Compact,
    Full,
}

pub fn shape_for(area: Rect) -> Shape {
    if area.height <= 2 && area.width > area.height * 4 {
        Shape::Strip
    } else if area.width <= 9 {
        Shape::Compact
    } else {
        Shape::Full
    }
}

/// What the event loop knows that the snapshot does not.
#[derive(Clone, Debug, Default)]
pub struct View {
    /// Animation frame, about ten per second.
    pub frame: u64,
    pub now: u64,
    pub hover: Option<String>,
    pub selected: Option<String>,
    /// Rows (column) or cells (strip) scrolled away.
    pub scroll: usize,
    /// The strip drops the names (compact mode).
    pub terse: bool,
}

/// A clickable region and the window it selects.
#[derive(Clone, Debug)]
pub struct Hit {
    pub rect: Rect,
    pub window: String,
}

pub fn draw(buf: &mut Buffer, area: Rect, snap: &Snapshot, view: &View, theme: &Theme) -> Vec<Hit> {
    match shape_for(area) {
        Shape::Strip => strip(buf, area, snap, view, theme),
        Shape::Compact => compact(buf, area, snap, view, theme),
        Shape::Full => full(buf, area, snap, view, theme),
    }
}

/// Truncates to `w` cells, ending with `…` when cut.
pub fn fit(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if used + cw > w - 1 {
            break;
        }
        used += cw;
        out.push(c);
    }
    out.push('…');
    out
}

fn put(buf: &mut Buffer, x: u16, y: u16, limit: u16, s: &str, style: Style) -> u16 {
    if x >= limit {
        return x;
    }
    let max = (limit - x) as usize;
    let s = fit(s, max);
    let (nx, _) = buf.set_stringn(x, y, &s, max, style);
    nx
}

fn fill(buf: &mut Buffer, rect: Rect, bg: Color) {
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            buf[(x, y)].set_bg(bg);
        }
    }
}

fn state_color(s: State, t: &Theme) -> Color {
    match s {
        State::Idle => t.muted,
        State::Done => t.done,
        State::Working => t.working,
        State::Waiting => t.waiting,
        State::Error => t.error,
    }
}

/// The state glyph, animated; None when the window's icon says enough.
fn state_glyph(s: State, frame: u64) -> Option<&'static str> {
    match s {
        State::Working => Some(SPINNER[(frame % SPINNER.len() as u64) as usize]),
        State::Waiting => Some(if (frame / 6).is_multiple_of(2) { "◆" } else { "◇" }),
        State::Done => Some("✓"),
        State::Error => Some("✗"),
        State::Idle => None,
    }
}

fn icon_style(w: &Window, t: &Theme) -> Style {
    Style::default().fg(w.icon.color.unwrap_or(if w.active { t.bright } else { t.muted }))
}

fn name_style(w: &Window, t: &Theme) -> Style {
    if w.active {
        Style::default().fg(t.bright).add_modifier(Modifier::BOLD)
    } else if w.agent.as_ref().is_some_and(|a| a.state == State::Waiting) {
        Style::default().fg(t.waiting)
    } else {
        Style::default().fg(t.muted)
    }
}

/// The accent bar left of a window: active, needs attention, or nothing.
fn bar(w: &Window, view: &View, t: &Theme) -> (&'static str, Style) {
    let attention = w.agent.as_ref().map(|a| a.state);
    if w.active {
        ("▌", Style::default().fg(t.accent))
    } else if attention == Some(State::Waiting) {
        (
            "▌",
            Style::default()
                .fg(t.waiting)
                .add_modifier(if (view.frame / 6).is_multiple_of(2) {
                    Modifier::empty()
                } else {
                    Modifier::DIM
                }),
        )
    } else if attention == Some(State::Done) {
        ("▏", Style::default().fg(t.done))
    } else {
        (" ", Style::default())
    }
}

/// Small flags for windows without an agent: activity and bell.
fn flags(w: &Window, t: &Theme) -> Option<(&'static str, Style)> {
    if w.bell {
        Some(("!", Style::default().fg(t.waiting).add_modifier(Modifier::BOLD)))
    } else if w.activity {
        Some(("•", Style::default().fg(t.muted)))
    } else {
        None
    }
}

/// Counts of the states that want attention, for headers.
fn summary(snap: &Snapshot) -> Vec<(State, usize)> {
    let mut out = Vec::new();
    for s in [State::Waiting, State::Error, State::Done, State::Working] {
        let n = snap
            .windows
            .iter()
            .filter(|w| w.agent.as_ref().is_some_and(|a| a.state == s))
            .count();
        if n > 0 {
            out.push((s, n));
        }
    }
    out
}

fn summary_width(items: &[(State, usize)]) -> u16 {
    items.iter().map(|(_, n)| 2 + n.to_string().len() as u16).sum::<u16>()
}

fn draw_summary(buf: &mut Buffer, x: u16, y: u16, limit: u16, items: &[(State, usize)], view: &View, t: &Theme) {
    let mut x = x;
    for (s, n) in items {
        let g = state_glyph(*s, view.frame).unwrap_or("·");
        x = put(buf, x, y, limit, g, Style::default().fg(state_color(*s, t)));
        x = put(buf, x, y, limit, &format!("{n} "), Style::default().fg(t.muted));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Title,
    Status,
    Detail,
    Gap,
}

fn lines_for(w: &Window, level: u8) -> Vec<Line> {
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

fn full(buf: &mut Buffer, area: Rect, snap: &Snapshot, view: &View, t: &Theme) -> Vec<Hit> {
    let right = area.right();
    let mut hits = Vec::new();

    // Header: session name and what needs attention
    let items = summary(snap);
    let sw = summary_width(&items);
    put(
        buf,
        area.x + 1,
        area.y,
        right.saturating_sub(sw + 1),
        &snap.session,
        Style::default().fg(t.dim).add_modifier(Modifier::BOLD),
    );
    draw_summary(buf, right.saturating_sub(sw), area.y, right, &items, view, t);
    let body = Rect {
        y: area.y + 2,
        height: area.height.saturating_sub(2),
        ..area
    };

    // The densest level that fits, else the tightest one, scrolled
    let level = (0..=3u8)
        .rev()
        .find(|l| snap.windows.iter().map(|w| lines_for(w, *l).len()).sum::<usize>() <= body.height as usize)
        .unwrap_or(0);
    let mut rows: Vec<(usize, Line)> = Vec::new();
    for (i, w) in snap.windows.iter().enumerate() {
        for l in lines_for(w, level) {
            rows.push((i, l));
        }
    }
    if rows.last().is_some_and(|(_, l)| *l == Line::Gap) {
        rows.pop();
    }
    let height = body.height as usize;
    let max_scroll = rows.len().saturating_sub(height);
    let mut scroll = view.scroll.min(max_scroll);
    if view.scroll == 0
        && let Some(first) = rows.iter().position(|(i, _)| snap.windows[*i].active)
        && first >= height
    {
        scroll = (first + 3).saturating_sub(height).min(max_scroll);
    }

    for (row, (i, kind)) in rows.iter().enumerate().skip(scroll).take(height) {
        let w = &snap.windows[*i];
        let y = body.y + (row - scroll) as u16;
        let line_rect = Rect {
            x: area.x,
            y,
            width: area.width,
            height: 1,
        };
        if *kind == Line::Gap {
            continue;
        }
        if view.hover.as_deref() == Some(&w.id) || view.selected.as_deref() == Some(&w.id) {
            fill(buf, line_rect, t.hover_bg);
        } else if w.active {
            fill(buf, line_rect, t.active_bg);
        }
        hits.push(Hit {
            rect: line_rect,
            window: w.id.clone(),
        });
        let (b, bs) = bar(w, view, t);
        put(buf, area.x, y, right, b, bs);
        match kind {
            Line::Title => {
                let idx = format!("{:>2}", w.index);
                let mut x = put(buf, area.x + 1, y, right, &idx, Style::default().fg(t.dim));
                x = put(buf, x + 1, y, right, &w.icon.glyph, icon_style(w, t));
                let tail: Option<(String, Style)> = match &w.agent {
                    Some(a) => state_glyph(a.state, view.frame)
                        .map(|g| (g.to_string(), Style::default().fg(state_color(a.state, t)))),
                    None => flags(w, t).map(|(g, s)| (g.to_string(), s)),
                };
                let tail_w = tail.as_ref().map_or(0, |(g, _)| g.width() as u16 + 1);
                put(buf, x + 1, y, right.saturating_sub(tail_w), &w.name, name_style(w, t));
                if let Some((g, s)) = tail {
                    put(buf, right - tail_w, y, right, &g, s);
                }
            }
            Line::Status => {
                let Some(a) = &w.agent else { continue };
                let mut x = area.x + 6;
                x = put(
                    buf,
                    x,
                    y,
                    right,
                    a.state.label(),
                    Style::default().fg(state_color(a.state, t)),
                );
                if let Some(since) = a.since {
                    let e = elapsed(view.now.saturating_sub(since));
                    x = put(buf, x, y, right, " · ", Style::default().fg(t.dim));
                    put(buf, x, y, right, &e, Style::default().fg(t.muted));
                }
            }
            Line::Detail => {
                let text = match &w.agent {
                    Some(a) => a.prompt.clone(),
                    None => short_path(&w.path),
                };
                put(
                    buf,
                    area.x + 6,
                    y,
                    right.saturating_sub(1),
                    &text,
                    Style::default().fg(t.dim).add_modifier(Modifier::ITALIC),
                );
            }
            Line::Gap => {}
        }
    }
    if scroll > 0 {
        put(buf, right - 1, body.y, right, "↑", Style::default().fg(t.dim));
    }
    if scroll < max_scroll {
        put(
            buf,
            right - 1,
            body.bottom() - 1,
            right,
            "↓",
            Style::default().fg(t.dim),
        );
    }
    hits
}

fn compact(buf: &mut Buffer, area: Rect, snap: &Snapshot, view: &View, t: &Theme) -> Vec<Hit> {
    let right = area.right();
    let mut hits = Vec::new();
    let n = snap.windows.len();
    let airy = n * 2 <= area.height as usize;
    let step = if airy { 2 } else { 1 };
    let height = area.height as usize / step;
    let max_scroll = n.saturating_sub(height);
    let mut scroll = view.scroll.min(max_scroll);
    if view.scroll == 0
        && let Some(a) = snap.windows.iter().position(|w| w.active)
        && a >= height
    {
        scroll = (a + 1).saturating_sub(height).min(max_scroll);
    }
    for (row, w) in snap.windows.iter().enumerate().skip(scroll).take(height) {
        let y = area.y + ((row - scroll) * step) as u16;
        let rect = Rect {
            x: area.x,
            y,
            width: area.width,
            height: 1,
        };
        if view.hover.as_deref() == Some(&w.id) || view.selected.as_deref() == Some(&w.id) {
            fill(buf, rect, t.hover_bg);
        } else if w.active {
            fill(buf, rect, t.active_bg);
        }
        hits.push(Hit {
            rect: Rect {
                height: step as u16,
                ..rect
            },
            window: w.id.clone(),
        });
        let (b, bs) = bar(w, view, t);
        put(buf, area.x, y, right, b, bs);
        let (glyph, gs) = match w
            .agent
            .as_ref()
            .and_then(|a| state_glyph(a.state, view.frame).map(|g| (g, a.state)))
        {
            Some((g, s)) => (g.to_string(), Style::default().fg(state_color(s, t))),
            None => (w.icon.glyph.clone(), icon_style(w, t)),
        };
        let idx_w = area.width.saturating_sub(3).max(1) as usize;
        let idx = format!("{:>idx_w$}", w.index);
        let idx_style = if w.active {
            Style::default().fg(t.bright).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.muted)
        };
        let x = put(buf, area.x + 1, y, right, &idx, idx_style);
        put(buf, x + 1, y, right, &glyph, gs);
    }
    hits
}

/// One chip of the strip at a given name width (0: no name).
fn chip(w: &Window, name_w: usize, view: &View) -> (String, String, String) {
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
    (format!(" {}", w.index), glyph, format!("{name} "))
}

fn chip_width(w: &Window, name_w: usize, view: &View) -> usize {
    let (a, g, b) = chip(w, name_w, view);
    a.width() + 1 + g.width() + b.width()
}

fn strip(buf: &mut Buffer, area: Rect, snap: &Snapshot, view: &View, t: &Theme) -> Vec<Hit> {
    let right = area.right();
    let items = summary(snap);
    let mut hits = Vec::new();
    let total = |nw: usize| snap.windows.iter().map(|w| chip_width(w, nw, view)).sum::<usize>();
    let avail = area.width as usize;
    // The widest name that lets every chip fit (names of 1-2 cells are noise)
    let name_w = if view.terse {
        0
    } else {
        (3..=24).rev().find(|nw| total(*nw) <= avail).unwrap_or(0)
    };
    let widths: Vec<usize> = snap.windows.iter().map(|w| chip_width(w, name_w, view)).collect();
    let fits = widths.iter().sum::<usize>() <= avail;

    // When even bare chips overflow, start where the active one stays visible
    let mut first = 0;
    if !fits && let Some(a) = snap.windows.iter().position(|w| w.active) {
        let mut used: usize = widths[..=a].iter().sum();
        while used + 2 > avail && first < a {
            used -= widths[first];
            first += 1;
        }
    }
    first = first.max(view.scroll.min(snap.windows.len().saturating_sub(1)));

    let mut x = area.x;
    if first > 0 {
        x = put(buf, x, area.y, right, "‹", Style::default().fg(t.dim));
    }
    for (i, w) in snap.windows.iter().enumerate().skip(first) {
        let wd = widths[i] as u16;
        if x + wd > right {
            put(buf, right - 1, area.y, right, "›", Style::default().fg(t.dim));
            break;
        }
        let rect = Rect {
            x,
            y: area.y,
            width: wd,
            height: area.height,
        };
        let hovered = view.hover.as_deref() == Some(&w.id) || view.selected.as_deref() == Some(&w.id);
        let waiting = w.agent.as_ref().is_some_and(|a| a.state == State::Waiting);
        let bg = if w.active {
            Some(t.hover_bg)
        } else if hovered {
            Some(t.active_bg)
        } else {
            None
        };
        if let Some(bg) = bg {
            fill(buf, rect, bg);
        }
        let (idx, glyph, name) = chip(w, name_w, view);
        let base = if w.active {
            Style::default().fg(t.bright).add_modifier(Modifier::BOLD)
        } else if waiting {
            Style::default().fg(t.waiting)
        } else {
            Style::default().fg(t.muted)
        };
        let gs = match &w.agent {
            Some(a) if a.state != State::Idle => Style::default().fg(state_color(a.state, t)),
            _ => icon_style(w, t),
        };
        let mut cx = put(
            buf,
            x,
            area.y,
            right,
            &idx,
            if w.active { base } else { Style::default().fg(t.dim) },
        );
        cx = put(buf, cx + 1, area.y, right, &glyph, gs);
        put(buf, cx, area.y, right, &name, base);
        if w.active {
            for ux in x..x + wd {
                buf[(ux, area.y)].set_style(
                    Style::default()
                        .add_modifier(Modifier::UNDERLINED)
                        .underline_color(t.accent),
                );
            }
        }
        hits.push(Hit {
            rect,
            window: w.id.clone(),
        });
        x += wd;
    }

    // What needs attention, right-aligned, when there is room
    let sw = summary_width(&items);
    if fits && x + sw < right && !items.is_empty() {
        draw_summary(buf, right - sw, area.y, right, &items, view, t);
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Agent, Icon};

    fn win(idx: u32, name: &str, state: Option<State>, active: bool) -> Window {
        Window {
            id: format!("@{idx}"),
            index: idx,
            name: name.into(),
            active,
            activity: false,
            bell: false,
            icon: Icon {
                glyph: "x".into(),
                color: None,
            },
            agent: state.map(|s| Agent {
                state: s,
                since: Some(0),
                prompt: "fix the thing".into(),
            }),
            path: "/home/u/proj".into(),
        }
    }

    fn snap() -> Snapshot {
        Snapshot {
            session: "main".into(),
            windows: vec![
                win(1, "nix-config", Some(State::Working), true),
                win(2, "rbw-release", Some(State::Waiting), false),
                win(3, "logs", None, false),
            ],
            visible: true,
            ..Default::default()
        }
    }

    fn text(buf: &Buffer) -> String {
        let a = buf.area;
        (a.top()..a.bottom())
            .map(|y| {
                (a.left()..a.right())
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn picks_the_shape_from_the_size() {
        assert_eq!(shape_for(Rect::new(0, 0, 60, 1)), Shape::Strip);
        assert_eq!(shape_for(Rect::new(0, 0, 5, 40)), Shape::Compact);
        assert_eq!(shape_for(Rect::new(0, 0, 26, 40)), Shape::Full);
    }

    #[test]
    fn full_column_shows_names_states_and_hits() {
        let area = Rect::new(0, 0, 26, 20);
        let mut buf = Buffer::empty(area);
        let hits = draw(
            &mut buf,
            area,
            &snap(),
            &View {
                now: 300,
                ..Default::default()
            },
            &Theme::default(),
        );
        let out = text(&buf);
        assert!(out.contains("nix-config"), "{out}");
        assert!(out.contains("needs you"), "{out}");
        assert!(out.contains("5m"), "{out}");
        assert!(out.contains("fix the thing"), "{out}");
        assert!(hits.iter().any(|h| h.window == "@3"));
    }

    #[test]
    fn full_column_degrades_when_short() {
        let area = Rect::new(0, 0, 26, 5);
        let mut buf = Buffer::empty(area);
        let hits = draw(&mut buf, area, &snap(), &View::default(), &Theme::default());
        let out = text(&buf);
        assert!(out.contains("nix-config") && out.contains("logs"), "{out}");
        assert_eq!(hits.len(), 3);
    }

    #[test]
    fn strip_fits_and_shrinks_names() {
        let area = Rect::new(0, 0, 80, 1);
        let mut buf = Buffer::empty(area);
        let hits = draw(&mut buf, area, &snap(), &View::default(), &Theme::default());
        assert!(text(&buf).contains("rbw-release"));
        assert_eq!(hits.len(), 3);

        let area = Rect::new(0, 0, 20, 1);
        let mut buf = Buffer::empty(area);
        let hits = draw(&mut buf, area, &snap(), &View::default(), &Theme::default());
        assert_eq!(hits.len(), 3, "{}", text(&buf));
        assert!(!text(&buf).contains("rbw-release"));
    }

    #[test]
    fn strip_scrolls_to_the_active_window() {
        let mut s = snap();
        s.windows = (0..30).map(|i| win(i, "w", None, i == 25)).collect();
        let area = Rect::new(0, 0, 30, 1);
        let mut buf = Buffer::empty(area);
        let hits = draw(&mut buf, area, &s, &View::default(), &Theme::default());
        assert!(hits.iter().any(|h| h.window == "@25"), "{}", text(&buf));
    }

    #[test]
    fn compact_column() {
        let area = Rect::new(0, 0, 5, 10);
        let mut buf = Buffer::empty(area);
        let hits = draw(&mut buf, area, &snap(), &View::default(), &Theme::default());
        assert_eq!(hits.len(), 3);
        assert!(text(&buf).contains('◆'), "{}", text(&buf));
    }

    #[test]
    fn fit_truncates_with_ellipsis() {
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("abc", 4), "abc");
        assert_eq!(fit("abc", 0), "");
    }
}
