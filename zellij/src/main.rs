//! zellij-agentbar: one shared plugin instance draws every bar of the
//! session. The layout places it in five roles per tab: a `full` and a
//! `compact` column beside the panes, a `strip` above them for narrow
//! terminals, and the status line, at the bottom (`status`) while the bar
//! is hidden and at the top (`status-top`) while it shows. The slots a mode
//! does not show collapse (give their space back); `prefix e` shows or
//! hides the bar and `prefix E` switches between compact and full, like
//! tmux-agentbar. The `reload` message reloads the plugin from its file, so
//! a new build applies to running sessions.

use std::collections::{BTreeMap, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

use zellij_tile::prelude::*;
use zellij_utils::attention::ProgramState;

use zellij_agentbar::canvas::Canvas;
use zellij_agentbar::model::{self, command_name, Config, Cwd, Inputs, Mode, PaneData, StatusRecord, Tab, TabData};
use zellij_agentbar::ui::{self, Badge, Hit, StatusInfo, Theme, View};

/// The pipe (keybind `MessagePlugin`, `zellij pipe`) the bar listens on.
const PIPE: &str = "agentbar";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Strip,
    Full,
    Compact,
    /// The status line at the bottom, while the bar is hidden.
    Status,
    /// The same at the top, while the bar shows.
    StatusTop,
}

impl Role {
    fn from(c: &BTreeMap<String, String>) -> Option<Self> {
        match c.get("role").map(String::as_str) {
            Some("strip") => Some(Self::Strip),
            Some("full") => Some(Self::Full),
            Some("compact") => Some(Self::Compact),
            Some("status") => Some(Self::Status),
            Some("status-top") => Some(Self::StatusTop),
            _ => None,
        }
    }
}

#[derive(Default)]
struct SlotState {
    role: Option<Role>,
    /// What zellij was last told; None before the first time.
    collapsed: Option<bool>,
    /// Shown again: zellij redraws only the cells that changed since its
    /// last frame, which the screen no longer shows. One frame that differs
    /// everywhere, then the real one, repaint it all.
    repaint: bool,
    scroll: usize,
    hover: Option<usize>,
    hits: Vec<Hit>,
}

#[derive(Default)]
struct State {
    cfg: Config,
    configured: bool,
    theme: Theme,
    slots: BTreeMap<SlotId, SlotState>,
    /// Each client's tabs (its own active tab); `tabs` is the latest.
    client_tabs: BTreeMap<ClientId, Vec<TabData>>,
    tabs: Vec<TabData>,
    /// Terminal panes by tab position.
    panes: HashMap<usize, Vec<PaneData>>,
    /// The tab position of each slot, from the pane manifest.
    slot_tabs: HashMap<SlotId, usize>,
    /// An agent works or waits: the bar animates.
    busy: bool,
    /// Terminal pane id to its foreground command.
    commands: HashMap<u32, String>,
    modes: BTreeMap<ClientId, InputMode>,
    session: String,
    mode: Mode,
    last_mode: Mode,
    load: String,
    /// The local UTC offset, from `date +%z`.
    tz_offset_s: i64,
    frame: u64,
    timer_armed: bool,
    /// Short timers for repaints, which fire before the regular tick.
    repaint_timers: u32,
    last_load_ms: u64,
    last_tz_ms: u64,
}

register_shared_plugin!(State);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn parse_offset(s: &str) -> Option<i64> {
    let s = s.trim();
    let (sign, rest) = match s.as_bytes().first()? {
        b'+' => (1, &s[1..]),
        b'-' => (-1, &s[1..]),
        _ => return None,
    };
    if rest.len() != 4 {
        return None;
    }
    let h: i64 = rest[..2].parse().ok()?;
    let m: i64 = rest[2..].parse().ok()?;
    Some(sign * (h * 3600 + m * 60))
}

fn clock(now_ms: u64, offset_s: i64) -> String {
    let t = (now_ms / 1000) as i64 + offset_s;
    let d = t.rem_euclid(86400);
    format!("{:02}:{:02}:{:02}", d / 3600, (d % 3600) / 60, d % 60)
}

impl State {
    fn configure(&mut self, configuration: &BTreeMap<String, String>) {
        if self.configured {
            return;
        }
        self.configured = true;
        self.cfg = Config::from(configuration);
        self.mode = self.cfg.default_mode;
        self.last_mode = if self.mode == Mode::Hidden {
            self.cfg.last_mode
        } else {
            self.mode
        };
        request_permission(&[
            PermissionType::ReadApplicationState,
            PermissionType::ChangeApplicationState,
            PermissionType::RunCommands,
            PermissionType::ReadCliPipes,
        ]);
        subscribe(&[
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::ModeUpdate,
            EventType::Mouse,
            EventType::Timer,
            EventType::RunCommandResult,
            EventType::CommandChanged,
            EventType::PermissionRequestResult,
        ]);
        self.arm_timer();
    }

    fn arm_timer(&mut self) {
        if self.timer_armed {
            return;
        }
        self.timer_armed = true;
        // Spinners animate while the bar shows a working agent; the clock
        // needs a tick a second
        let animate = self.busy && self.mode != Mode::Hidden;
        set_timeout(if animate { 0.2 } else { 1.0 });
    }

    fn poll(&mut self, now: u64) {
        if now.saturating_sub(self.last_load_ms) >= 5_000 {
            self.last_load_ms = now;
            run_command(
                &["cat", "/proc/loadavg"],
                BTreeMap::from([("agentbar".to_string(), "load".to_string())]),
            );
        }
        if now.saturating_sub(self.last_tz_ms) >= 900_000 {
            self.last_tz_ms = now;
            run_command(
                &["date", "+%z"],
                BTreeMap::from([("agentbar".to_string(), "tz".to_string())]),
            );
        }
    }

    fn tabs_for(&self, client: ClientId) -> &[TabData] {
        self.client_tabs.get(&client).map(Vec::as_slice).unwrap_or(&self.tabs)
    }

    fn model(&self, client: ClientId) -> Vec<Tab> {
        model::build(&Inputs {
            tabs: self.tabs_for(client),
            panes: &self.panes,
            commands: &self.commands,
            icons: &self.cfg.icons,
            default_icon: &self.cfg.default_icon,
            home: &self.cfg.home,
        })
    }

    fn narrow(&self) -> bool {
        self.tabs
            .iter()
            .find(|t| t.active)
            .is_some_and(|t| t.columns > 0 && t.columns < self.cfg.strip_below)
    }

    /// Collapses the slots the current mode and width do not show.
    fn apply_visibility(&mut self) {
        let narrow = self.narrow();
        let mode = self.mode;
        // Tabs built from an older layout have no top status line: their
        // bottom one stays
        let with_top: std::collections::HashSet<usize> = self
            .slots
            .iter()
            .filter(|(_, s)| s.role == Some(Role::StatusTop))
            .filter_map(|(id, _)| self.slot_tabs.get(id).copied())
            .collect();
        let slot_tabs = &self.slot_tabs;
        for (id, slot) in self.slots.iter_mut() {
            let visible = match slot.role {
                None => true,
                Some(Role::Status) => mode == Mode::Hidden || !slot_tabs.get(id).is_some_and(|t| with_top.contains(t)),
                Some(Role::StatusTop) => mode != Mode::Hidden,
                Some(Role::Strip) => mode != Mode::Hidden && narrow,
                Some(Role::Full) => mode == Mode::Full && !narrow,
                Some(Role::Compact) => mode == Mode::Compact && !narrow,
            };
            if slot.collapsed != Some(!visible) {
                slot.repaint = visible && slot.collapsed.is_some();
                slot.collapsed = Some(!visible);
                let _ = set_collapsed_slot(*id, !visible);
            }
        }
    }

    fn sidebar_visible(&self) -> bool {
        self.slots
            .values()
            .any(|s| matches!(s.role, Some(Role::Strip | Role::Full | Role::Compact)) && s.collapsed == Some(false))
    }

    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if mode != Mode::Hidden {
            self.last_mode = mode;
        }
        for slot in self.slots.values_mut() {
            slot.scroll = 0;
        }
        self.apply_visibility();
    }

    fn command(&mut self, payload: &str) -> bool {
        match payload.trim() {
            "toggle" => {
                let next = if self.mode == Mode::Hidden {
                    self.last_mode
                } else {
                    Mode::Hidden
                };
                self.set_mode(next);
            }
            // prefix E: the other of compact and full, shown
            "cycle" => {
                let current = if self.mode == Mode::Hidden {
                    self.last_mode
                } else {
                    self.mode
                };
                self.set_mode(if current == Mode::Full {
                    Mode::Compact
                } else {
                    Mode::Full
                });
            }
            other => match Mode::parse(other) {
                Some(m) => self.set_mode(m),
                None => return false,
            },
        }
        true
    }

    fn mouse(&mut self, mouse: Mouse, slot_id: SlotId) -> RenderResponse {
        let Some(slot) = self.slots.get_mut(&slot_id) else {
            return RenderResponse::Nothing;
        };
        let hit = |hits: &[Hit], line: isize, col: usize| {
            hits.iter()
                .find(|h| line >= 0 && h.y == line as usize && (h.x0..h.x1).contains(&col))
                .map(|h| h.tab)
        };
        match mouse {
            Mouse::LeftClick(line, col) => {
                if let Some(tab) = hit(&slot.hits, line, col) {
                    switch_tab_to(tab as u32 + 1);
                }
                RenderResponse::Nothing
            }
            Mouse::Hover(line, col) => {
                let h = hit(&slot.hits, line, col);
                if h == slot.hover {
                    return RenderResponse::Nothing;
                }
                slot.hover = h;
                RenderResponse::Slots(vec![slot_id])
            }
            Mouse::ScrollUp(n) => {
                slot.scroll = slot.scroll.saturating_sub(n.max(1));
                RenderResponse::Slots(vec![slot_id])
            }
            Mouse::ScrollDown(n) => {
                slot.scroll = slot.scroll.saturating_add(n.max(1)).min(200);
                RenderResponse::Slots(vec![slot_id])
            }
            _ => RenderResponse::Nothing,
        }
    }

    fn badge(&self, client: ClientId) -> Option<Badge> {
        let t = &self.theme;
        let (text, bg) = match self.modes.get(&client)? {
            InputMode::Tmux => ("^A", t.prefix),
            InputMode::Scroll | InputMode::Search => ("COPY", t.copy),
            InputMode::EnterSearch => ("SEARCH", t.copy),
            InputMode::RenameTab | InputMode::RenamePane => ("RENAME", t.rename),
            InputMode::Session => ("SESSION", t.session),
            InputMode::Locked => ("LOCKED", t.error),
            _ => return None,
        };
        Some(Badge { text, bg })
    }
}

fn tab_data(t: &TabInfo) -> TabData {
    TabData {
        position: t.position,
        name: t.name.clone(),
        active: t.active,
        fullscreen: t.is_fullscreen_active,
        sync: t.is_sync_panes_active,
        bell: t.has_bell_notification,
        columns: t.display_area_columns,
    }
}

fn pane_data(p: &PaneInfo) -> PaneData {
    PaneData {
        id: p.id,
        focused: p.is_focused,
        floating: p.is_floating,
        seen: p.attention.seen,
        statuses: p
            .program_status
            .iter()
            .map(|r| StatusRecord {
                state: r.state.map(|s| match s {
                    ProgramState::Idle => model::ProgramState::Idle,
                    ProgramState::Working => model::ProgramState::Working,
                    ProgramState::Done => model::ProgramState::Done,
                    ProgramState::Blocked => model::ProgramState::Blocked,
                    ProgramState::Error => model::ProgramState::Error,
                }),
                updated_ms: r.updated_ms,
                app: r.app.clone(),
                msg: r.msg.clone(),
            })
            .collect(),
        command: p
            .terminal_command
            .as_deref()
            .and_then(|c| command_name(&c.split_whitespace().take(1).map(String::from).collect::<Vec<_>>())),
        cwd: p.command_state.cwd.as_ref().map(|c| Cwd {
            path: c.path.clone(),
            host: c.host.clone(),
            is_local: c.is_local,
        }),
    }
}

impl ZellijSharedPlugin for State {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        self.configure(&configuration);
    }

    fn slot_added(&mut self, slot: Slot) {
        self.configure(&slot.configuration);
        let role = Role::from(&slot.configuration);
        let _ = set_selectable_slot(slot.id, false);
        self.slots.insert(
            slot.id,
            SlotState {
                role,
                ..SlotState::default()
            },
        );
        // Collapsing while zellij still builds the tab breaks its layout:
        // the pane update that follows applies it
    }

    fn slot_removed(&mut self, slot_id: SlotId) {
        self.slots.remove(&slot_id);
        self.slot_tabs.remove(&slot_id);
    }

    fn client_disconnected(&mut self, client_id: ClientId) {
        self.client_tabs.remove(&client_id);
        self.modes.remove(&client_id);
    }

    fn update(&mut self, event: Event, context: EventContext) -> RenderResponse {
        match event {
            Event::TabUpdate(tabs) => {
                let tabs: Vec<TabData> = tabs.iter().map(tab_data).collect();
                match context.client_id {
                    Some(c) => {
                        self.client_tabs.insert(c, tabs.clone());
                    }
                    None => self.client_tabs.clear(),
                }
                self.tabs = tabs;
                self.apply_visibility();
                RenderResponse::All
            }
            Event::PaneUpdate(manifest) => {
                self.slot_tabs = manifest
                    .panes
                    .iter()
                    .flat_map(|(tab, panes)| {
                        panes
                            .iter()
                            .filter(|p| p.is_plugin && self.slots.contains_key(&p.id))
                            .map(move |p| (p.id, *tab))
                    })
                    .collect();
                self.panes = manifest
                    .panes
                    .iter()
                    .map(|(tab, panes)| {
                        let panes = panes
                            .iter()
                            .filter(|p| !p.is_plugin && !p.exited)
                            .map(pane_data)
                            .collect();
                        (*tab, panes)
                    })
                    .collect();
                let live: std::collections::HashSet<u32> = self.panes.values().flatten().map(|p| p.id).collect();
                self.commands.retain(|id, _| live.contains(id));
                self.apply_visibility();
                self.busy = self.panes.values().flatten().flat_map(|p| &p.statuses).any(|r| {
                    matches!(
                        r.state,
                        Some(model::ProgramState::Working | model::ProgramState::Blocked)
                    )
                });
                RenderResponse::All
            }
            Event::ModeUpdate(info) => {
                if let Some(name) = info.session_name.clone() {
                    self.session = name;
                }
                if let Some(c) = context.client_id {
                    self.modes.insert(c, info.mode);
                }
                RenderResponse::All
            }
            Event::CommandChanged(PaneId::Terminal(id), argv, _, _) => match command_name(&argv) {
                Some(name) if self.commands.get(&id) != Some(&name) => {
                    self.commands.insert(id, name);
                    RenderResponse::All
                }
                _ => RenderResponse::Nothing,
            },
            Event::Mouse(mouse) => match context.slot_id {
                Some(slot) => self.mouse(mouse, slot),
                None => RenderResponse::Nothing,
            },
            Event::Timer(_) if self.repaint_timers > 0 => {
                self.repaint_timers -= 1;
                RenderResponse::All
            }
            Event::Timer(_) => {
                self.timer_armed = false;
                self.frame = self.frame.wrapping_add(1);
                self.poll(now_ms());
                self.arm_timer();
                RenderResponse::All
            }
            Event::RunCommandResult(_, stdout, _, ctx) => {
                let out = String::from_utf8_lossy(&stdout);
                match ctx.get("agentbar").map(String::as_str) {
                    Some("load") => {
                        self.load = out.split_whitespace().next().unwrap_or("").to_string();
                        RenderResponse::All
                    }
                    Some("tz") => {
                        if let Some(o) = parse_offset(&out) {
                            self.tz_offset_s = o;
                        }
                        RenderResponse::All
                    }
                    _ => RenderResponse::Nothing,
                }
            }
            Event::PermissionRequestResult(_) => {
                self.last_load_ms = 0;
                self.last_tz_ms = 0;
                self.poll(now_ms());
                self.apply_visibility();
                RenderResponse::All
            }
            _ => RenderResponse::Nothing,
        }
    }

    fn pipe(&mut self, msg: PipeMessage, _context: EventContext) -> RenderResponse {
        if msg.name != PIPE {
            return RenderResponse::Nothing;
        }
        // `zellij pipe` waits until a plugin lets the message through
        if let PipeSource::Cli(id) = &msg.source {
            unblock_cli_pipe_input(id);
        }
        let payload = msg.payload.unwrap_or_default();
        if payload.trim() == "reload" {
            // Any slot reloads the shared instance, from the file again
            if let Some(id) = self.slots.keys().next() {
                reload_plugin_with_id(*id);
            }
            return RenderResponse::Nothing;
        }
        if self.command(&payload) {
            self.timer_armed = false;
            self.arm_timer();
            RenderResponse::All
        } else {
            RenderResponse::Nothing
        }
    }

    fn render(&mut self, rows: usize, cols: usize, slot_id: SlotId, client_id: ClientId) {
        if rows == 0 || cols == 0 {
            return;
        }
        let tabs = self.model(client_id);
        let sidebar = self.sidebar_visible();
        let now = now_ms();
        let Some(slot) = self.slots.get(&slot_id) else {
            return;
        };
        let view = View {
            frame: self.frame,
            now_ms: now,
            hover: slot.hover,
            scroll: slot.scroll,
        };
        let mut c = Canvas::new(cols, rows);
        let t = &self.theme;
        let hits = match slot.role {
            Some(Role::Full) => ui::full(&mut c, &tabs, &self.session, &view, t),
            Some(Role::Compact) => ui::compact(&mut c, &tabs, &view, t),
            Some(Role::Strip) => ui::strip(&mut c, &tabs, self.mode == Mode::Compact, &view, t),
            Some(Role::Status | Role::StatusTop) | None => {
                let clock = clock(now, self.tz_offset_s);
                let info = StatusInfo {
                    session: &self.session,
                    host: &self.cfg.host,
                    host_color: self.cfg.host_color,
                    badge: self.badge(client_id),
                    load: &self.load,
                    clock: &clock,
                    show_tabs: !sidebar,
                };
                ui::status(&mut c, &tabs, &info, &view, t)
            }
        };
        let mut repaint = false;
        if let Some(slot) = self.slots.get_mut(&slot_id) {
            slot.hits = hits;
            repaint = std::mem::take(&mut slot.repaint);
        }
        if repaint {
            c.dim_all();
            if self.repaint_timers == 0 {
                self.repaint_timers += 1;
                set_timeout(0.05);
            }
        }
        print!("{}", c.to_ansi());
    }
}
