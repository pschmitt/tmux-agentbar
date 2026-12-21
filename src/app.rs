//! The sidebar process: one per window, asleep unless its window is on
//! screen. It refreshes when poked (tmux-harnessd's state changes, window
//! switches) and on a slow timer, and animates only while something is
//! working. The agent sessions come from the daemon, read again only after
//! a poke or a wake-up (or every 30 seconds, for a daemon that started or
//! stopped without telling us), never on the visible timer.

use std::io::stdout;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyEventKind,
    MouseButton, MouseEventKind,
};
use crossterm::execute;
use ratatui::layout::Rect;
use signal_hook::consts::{SIGUSR1, SIGUSR2};
use signal_hook::iterator::Signals;

use crate::harness::{self, Sessions};
use crate::model::{self, IconRule, Snapshot};
use crate::state::State;
use crate::tmux::{self, Batch, Config, Mode};
use crate::ui::{self, Hit, Theme, View};

enum Msg {
    Term(Event),
    /// Refresh if on screen (agent state changed somewhere).
    Poke,
    /// Refresh no matter what (this window was just switched to).
    Wake,
}

const FRAME: Duration = Duration::from_millis(100);
const REFRESH_VISIBLE: Duration = Duration::from_secs(2);
const REFRESH_HIDDEN: Duration = Duration::from_secs(30);
/// The longest the daemon's sessions are trusted without a poke.
const SESSIONS_MAX_AGE: Duration = Duration::from_secs(30);

struct App {
    pane: String,
    cfg: Config,
    rules: Vec<IconRule>,
    /// The daemon's socket, if the environment names one.
    socket: Option<PathBuf>,
    sessions: Sessions,
    sessions_at: Instant,
    /// Something may have changed at the daemon since `sessions_at`.
    sessions_dirty: bool,
    snap: Snapshot,
    view: View,
    hits: Vec<Hit>,
    area: Rect,
    /// Where a left-button press started, to tell clicks from drags.
    press: Option<String>,
    /// The sidebar got focus from a click: hand it back afterwards.
    focused_by_mouse: bool,
}

impl App {
    fn refresh(&mut self) -> Result<()> {
        if self.sessions_dirty || self.sessions_at.elapsed() >= SESSIONS_MAX_AGE {
            // No daemon: no agent state
            self.sessions = self.socket.as_deref().and_then(harness::fetch).unwrap_or_default();
            self.sessions_at = Instant::now();
            self.sessions_dirty = false;
        }
        let panes = tmux::list_panes(&["-s", "-t", &self.pane])?;
        self.snap = model::build(&panes, &self.sessions, &self.pane, &self.rules);
        Ok(())
    }

    /// tmux hands the space of a closed neighbour (or of a window that
    /// shrank and grew again) to the sidebar: put it back in shape.
    fn reshape(&self) {
        if !self.snap.own_window.is_empty() {
            let _ = crate::sync::sync(crate::sync::Scope::Window(&self.snap.own_window));
        }
    }

    fn animating(&self) -> bool {
        self.snap.visible
            && self.snap.windows.iter().any(|w| {
                w.agent
                    .as_ref()
                    .is_some_and(|a| matches!(a.state, State::Working | State::Waiting))
            })
    }

    fn hit(&self, x: u16, y: u16) -> Option<String> {
        self.hits
            .iter()
            .find(|h| x >= h.rect.x && x < h.rect.x + h.rect.width && y >= h.rect.y && y < h.rect.y + h.rect.height)
            .map(|h| h.window.clone())
    }

    /// Switches to a window and gives the focus back to a real pane.
    fn select(&mut self, window: &str) {
        let mut b = Batch::default();
        if self.focused_by_mouse {
            b.push(["last-pane", "-t", &self.pane]);
            self.focused_by_mouse = false;
        }
        b.push(["select-window", "-t", window]);
        let _ = b.run();
    }

    fn release_focus(&mut self) {
        let _ = tmux::run(&["last-pane", "-t", &self.pane]);
        self.focused_by_mouse = false;
    }

    fn menu(&mut self, window: &str, x: u16, y: u16) {
        let Ok(info) = tmux::run(&["display-message", "-p", "-t", &self.pane, "#{pane_left} #{pane_top}"]) else {
            return;
        };
        let mut it = info.split_whitespace();
        let left: u16 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let top: u16 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        // The client that clicked: the most recently active one on this session
        let client = tmux::run(&[
            "list-clients",
            "-F",
            "#{client_activity} #{client_session} #{client_name}",
        ])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, ' ');
            Some((
                f.next()?.parse::<u64>().ok()?,
                f.next()?.to_string(),
                f.next()?.to_string(),
            ))
        })
        .filter(|(_, s, _)| *s == self.snap.session)
        .max_by_key(|(a, _, _)| *a)
        .map(|(_, _, c)| c)
        .unwrap_or_default();
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "tmux-agentbar".into());
        let name = self
            .snap
            .windows
            .iter()
            .find(|w| w.id == window)
            .map(|w| w.name.replace(['#', '"', '\''], ""))
            .unwrap_or_default();
        let compact = if self.cfg.mode == Mode::Compact {
            "Full sidebar"
        } else {
            "Compact sidebar"
        };
        let mut args: Vec<String> = vec!["display-menu".into(), "-T".into(), format!("#[align=centre] {name} ")];
        if !client.is_empty() {
            args.extend(["-c".into(), client]);
        }
        args.extend([
            "-x".into(),
            (left + x).to_string(),
            "-y".into(),
            (top + y + 1).to_string(),
            "Switch to".into(),
            "Enter".into(),
            format!("select-window -t {window}"),
            "Rename…".into(),
            "r".into(),
            format!("command-prompt -I \"{name}\" \"rename-window -t {window} -- '%%'\""),
            "New window after".into(),
            "n".into(),
            format!("new-window -a -t {window}"),
            "Kill window".into(),
            "X".into(),
            format!("confirm-before -p 'Kill window {name}? (y/n)' 'kill-window -t {window}'"),
            String::new(),
            compact.into(),
            "c".into(),
            format!("run-shell -b '{exe} compact'"),
            "Hide sidebar".into(),
            "h".into(),
            format!("run-shell -b '{exe} hide'"),
        ]);
        let _ = tmux::run(&args);
    }

    fn handle(&mut self, ev: Event) -> bool {
        match ev {
            Event::Mouse(m) => {
                let target = self.hit(m.column, m.row);
                match m.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        self.focused_by_mouse = true;
                        self.press = target;
                    }
                    MouseEventKind::Up(MouseButton::Left) => {
                        match (self.press.take(), target) {
                            (Some(from), Some(to)) if from != to => {
                                let _ = tmux::run(&["swap-window", "-d", "-s", &from, "-t", &to]);
                                if self.focused_by_mouse {
                                    self.release_focus();
                                }
                            }
                            (Some(w), Some(_)) => self.select(&w),
                            _ => {
                                if self.focused_by_mouse {
                                    self.release_focus();
                                }
                            }
                        }
                        let _ = self.refresh();
                    }
                    MouseEventKind::Down(MouseButton::Right) => {
                        self.focused_by_mouse = true;
                        if let Some(w) = target {
                            self.menu(&w, m.column, m.row);
                        }
                        self.release_focus();
                    }
                    MouseEventKind::Down(MouseButton::Middle) => {
                        self.focused_by_mouse = true;
                        self.release_focus();
                    }
                    MouseEventKind::ScrollDown => {
                        self.view.scroll += 1;
                    }
                    MouseEventKind::ScrollUp => {
                        self.view.scroll = self.view.scroll.saturating_sub(1);
                    }
                    MouseEventKind::Moved | MouseEventKind::Drag(_) => {
                        self.view.hover = target;
                    }
                    _ => {}
                }
            }
            Event::Key(k) if k.kind == KeyEventKind::Press => {
                let ids: Vec<String> = self.snap.windows.iter().map(|w| w.id.clone()).collect();
                let cur = self
                    .view
                    .selected
                    .as_ref()
                    .and_then(|s| ids.iter().position(|i| i == s))
                    .or_else(|| self.snap.windows.iter().position(|w| w.active))
                    .unwrap_or(0);
                match k.code {
                    KeyCode::Char('j') | KeyCode::Down | KeyCode::Right => {
                        self.view.selected = ids.get((cur + 1).min(ids.len().saturating_sub(1))).cloned();
                    }
                    KeyCode::Char('k') | KeyCode::Up | KeyCode::Left => {
                        self.view.selected = ids.get(cur.saturating_sub(1)).cloned();
                    }
                    KeyCode::Enter => {
                        if let Some(w) = ids.get(cur).cloned() {
                            self.view.selected = None;
                            self.focused_by_mouse = true;
                            self.select(&w);
                        }
                    }
                    KeyCode::Char(c @ '0'..='9') => {
                        let n = c.to_digit(10).unwrap_or(0);
                        if let Some(w) = self.snap.windows.iter().find(|w| w.index == n) {
                            let id = w.id.clone();
                            self.focused_by_mouse = true;
                            self.select(&id);
                        }
                    }
                    KeyCode::Char('c') => {
                        let _ = crate::sync::set_mode(if self.cfg.mode == Mode::Compact {
                            Mode::Full
                        } else {
                            Mode::Compact
                        });
                    }
                    KeyCode::Char('q') | KeyCode::Esc => {
                        self.view.selected = None;
                        self.release_focus();
                    }
                    _ => {}
                }
            }
            Event::FocusLost => {
                self.view.hover = None;
                self.view.selected = None;
            }
            _ => {}
        }
        true
    }
}

pub fn run() -> Result<()> {
    let pane = std::env::var("TMUX_PANE").context("render runs inside a tmux pane")?;
    let _ = tmux::run(&["set-option", "-p", "-t", &pane, "@agb_sidebar", "1"]);
    let _ = tmux::run(&["select-pane", "-t", &pane, "-T", "agentbar"]);
    let cfg = Config::load()?;
    let rules = model::load_icons(cfg.icons_file.as_deref());

    let (tx, rx) = mpsc::channel();
    let ttx = tx.clone();
    thread::spawn(move || {
        while let Ok(ev) = event::read() {
            if ttx.send(Msg::Term(ev)).is_err() {
                break;
            }
        }
    });
    let mut signals = Signals::new([SIGUSR1, SIGUSR2])?;
    thread::spawn(move || {
        for s in signals.forever() {
            let msg = if s == SIGUSR2 { Msg::Wake } else { Msg::Poke };
            if tx.send(msg).is_err() {
                break;
            }
        }
    });

    let mut terminal = ratatui::init();
    execute!(stdout(), EnableMouseCapture, EnableFocusChange)?;
    let result = event_loop(
        &mut terminal,
        App {
            pane,
            cfg,
            rules,
            socket: harness::default_socket(),
            sessions: Sessions::new(),
            sessions_at: Instant::now(),
            sessions_dirty: true,
            snap: Snapshot::default(),
            view: View::default(),
            hits: Vec::new(),
            area: Rect::default(),
            press: None,
            focused_by_mouse: false,
        },
        &rx,
    );
    let _ = execute!(stdout(), DisableMouseCapture, DisableFocusChange);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut ratatui::DefaultTerminal, mut app: App, rx: &mpsc::Receiver<Msg>) -> Result<()> {
    let theme = Theme::default();
    let start = Instant::now();
    app.area = terminal.size().map(|s| Rect::new(0, 0, s.width, s.height))?;
    app.refresh()?;
    let mut last_refresh = Instant::now();
    loop {
        if !app.snap.own_pane_found || app.snap.siblings == 0 {
            return Ok(());
        }
        app.view.now = tmux::now();
        app.view.frame = (start.elapsed().as_millis() / FRAME.as_millis()) as u64;
        app.view.terse = app.cfg.mode == Mode::Compact;
        terminal.draw(|f| {
            let area = f.area();
            app.area = area;
            app.hits = ui::draw(f.buffer_mut(), area, &app.snap, &app.view, &theme);
        })?;

        let refresh_every = if app.snap.visible {
            REFRESH_VISIBLE
        } else {
            REFRESH_HIDDEN
        };
        let timeout = if app.animating() {
            FRAME
        } else if app.snap.visible {
            Duration::from_secs(1)
        } else {
            refresh_every
        };
        let mut need = false;
        match rx.recv_timeout(timeout) {
            Ok(Msg::Term(Event::Resize(..))) => {
                app.area = terminal.size().map(|s| Rect::new(0, 0, s.width, s.height))?;
                app.reshape();
                need = true;
            }
            Ok(Msg::Term(ev)) => {
                app.handle(ev);
            }
            Ok(Msg::Poke) => {
                app.sessions_dirty = true;
                need = app.snap.visible;
            }
            Ok(Msg::Wake) => {
                app.sessions_dirty = true;
                app.cfg = Config::load().unwrap_or_else(|_| app.cfg.clone());
                need = true;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        if need || last_refresh.elapsed() >= refresh_every {
            if app.refresh().is_err() {
                // The pane or the server is gone
                return Ok(());
            }
            last_refresh = Instant::now();
        }
    }
}
