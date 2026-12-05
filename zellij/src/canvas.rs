//! A small cell buffer that prints as ANSI: zellij plugins render by
//! writing their pane's content to stdout.

use std::fmt::Write;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
}

impl Style {
    pub fn fg(c: Rgb) -> Self {
        Self {
            fg: Some(c),
            ..Self::default()
        }
    }
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
    pub fn dim(mut self, on: bool) -> Self {
        self.dim = on;
        self
    }
    pub fn on(mut self, bg: Rgb) -> Self {
        self.bg = Some(bg);
        self
    }
}

#[derive(Clone, Debug)]
struct Cell {
    /// Empty for the cells a wide character covers.
    text: String,
    style: Style,
}

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    cells: Vec<Cell>,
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

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            cells: vec![
                Cell {
                    text: " ".into(),
                    style: Style::default(),
                };
                width * height
            ],
        }
    }

    /// Writes `s` at (x, y), cut to end before `limit`; returns the column
    /// after it.
    pub fn put(&mut self, x: usize, y: usize, limit: usize, s: &str, style: Style) -> usize {
        let limit = limit.min(self.width);
        if y >= self.height || x >= limit {
            return x;
        }
        let s = fit(s, limit - x);
        let mut x = x;
        for c in s.chars() {
            let w = c.width().unwrap_or(0);
            if w == 0 {
                if x > 0 {
                    self.cells[y * self.width + x - 1].text.push(c);
                }
                continue;
            }
            if x + w > limit {
                break;
            }
            let bg = self.cells[y * self.width + x].style.bg;
            let cell = &mut self.cells[y * self.width + x];
            cell.text = c.to_string();
            cell.style = Style {
                bg: style.bg.or(bg),
                ..style
            };
            for i in 1..w {
                self.cells[y * self.width + x + i].text.clear();
            }
            x += w;
        }
        x
    }

    /// Sets the background of a row segment.
    pub fn fill(&mut self, x: usize, y: usize, width: usize, bg: Rgb) {
        if y >= self.height {
            return;
        }
        for cx in x..(x + width).min(self.width) {
            self.cells[y * self.width + cx].style.bg = Some(bg);
        }
    }

    pub fn underline(&mut self, x: usize, y: usize, width: usize) {
        if y >= self.height {
            return;
        }
        for cx in x..(x + width).min(self.width) {
            self.cells[y * self.width + cx].style.underline = true;
        }
    }

    pub fn to_ansi(&self) -> String {
        let mut out = String::new();
        for y in 0..self.height {
            let mut current: Option<Style> = None;
            for x in 0..self.width {
                let cell = &self.cells[y * self.width + x];
                if cell.text.is_empty() {
                    continue;
                }
                if current != Some(cell.style) {
                    out.push_str("\u{1b}[0m");
                    sgr(&mut out, &cell.style);
                    current = Some(cell.style);
                }
                out.push_str(&cell.text);
            }
            out.push_str("\u{1b}[0m");
            if y + 1 < self.height {
                out.push('\n');
            }
        }
        out
    }
}

fn sgr(out: &mut String, s: &Style) {
    if let Some(Rgb(r, g, b)) = s.fg {
        let _ = write!(out, "\u{1b}[38;2;{r};{g};{b}m");
    }
    if let Some(Rgb(r, g, b)) = s.bg {
        let _ = write!(out, "\u{1b}[48;2;{r};{g};{b}m");
    }
    if s.bold {
        out.push_str("\u{1b}[1m");
    }
    if s.dim {
        out.push_str("\u{1b}[2m");
    }
    if s.italic {
        out.push_str("\u{1b}[3m");
    }
    if s.underline {
        out.push_str("\u{1b}[4m");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_cuts_with_an_ellipsis() {
        let mut c = Canvas::new(6, 1);
        let end = c.put(1, 0, 6, "abcdefgh", Style::default());
        assert_eq!(end, 6);
        assert!(c.to_ansi().contains("abcd…"));
    }
}
