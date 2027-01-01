//! The interface. Independent of the window system: `shell` feeds it input and
//! shows the result.

mod core;
mod desktop;
mod dialogs;
mod fonts;
mod icons;
mod perf;
mod presets;
mod raster;
mod settings;
mod shell;
#[cfg(feature = "shots")]
mod shots;
mod table;
mod theme;
mod widgets;
mod winicon;

use self::core::{detail, helper_state, messages, Act, Core, Msg, Op};
use dialogs::Dialog;
use egui::containers::menu::SubMenu;
use egui::{pos2, vec2, Align, Align2, Context, Id, Key, LayerId, Layout, Modifiers, Order, Popup, PopupCloseBehavior, Pos2, Rect, Sense, Ui, UiBuilder, Vec2};
use std::sync::atomic::Ordering::Relaxed;
use jarvis_core::engine::{self, Helper, HELPER_ASKING, HELPER_FAILED, HELPER_ON, SHARED};
use jarvis_core::view::*;
use widgets::{act, item, key, row, separator, Item};

const IDS: [&str; 7] = ["processes", "performance", "history", "startup", "users", "details", "services"];
const TITLES: [&str; 7] = ["Processes", "Performance", "App history", "Startup", "Users", "Details", "Services"];
/// Table shown by each tab; the performance page has none.
const TABS: [Option<usize>; 7] =
    [Some(PROCESSES), None, Some(HISTORY), Some(STARTUP), Some(USERS), Some(DETAILS), Some(SERVICES)];

/// Requests to the window.
pub enum Cmd {
    Size(Vec2),
    MinSize(Vec2),
    Above(bool),
    Raise,
    Close,
}

#[derive(Clone, Copy)]
enum MenuKind {
    Columns(usize),
    Process(usize),
    Service,
    Startup,
    Graph,
}

pub struct App {
    ctx: Context,
    core: Core,
    theme: theme::Theme,
    icons: icons::Icons,
    tables: [table::Table; TABLES],
    perf: perf::PerfPage,
    tab: usize,
    tabs: Vec<usize>,
    compact: bool,
    summary: bool,
    find: Option<String>,
    find_focus: bool,
    dialogs: Vec<Dialog>,
    menu: Option<(Pos2, MenuKind)>,
    pending: Option<Act>,
    services_age: u32,
    since: String,
    cleared: bool,
    /// Frames in which the style still has to be applied.
    restyle: u8,
    size: Vec2,
    pub maximized: bool,
    pub visible: bool,
    pub cmds: Vec<Cmd>,
}

pub fn run(cfg: jarvis_core::config::Config) {
    core::set_interval(cfg.int("interval"));
    let core = Core::new(cfg);
    #[cfg(feature = "shots")]
    if std::env::var_os("JARVIS_SCRIPT").is_some() {
        return shots::run(core);
    }
    shell::run(core);
}

fn now() -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

impl App {
    pub fn new(ctx: &Context, core: Core) -> Self {
        let theme = theme::Theme::load(&core);
        fonts::install(ctx, &theme.family);
        fonts::fallbacks(ctx);
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let mut a = Self {
            ctx: ctx.clone(),
            perf: perf::PerfPage::new(&core),
            compact: core.on("compact"),
            core,
            theme,
            icons: Default::default(),
            tables: Default::default(),
            tab: 0,
            tabs: Vec::new(),
            summary: false,
            find: None,
            find_focus: false,
            dialogs: Vec::new(),
            menu: None,
            pending: None,
            services_age: 0,
            since: now(),
            cleared: false,
            restyle: 1,
            size: Vec2::ZERO,
            maximized: false,
            visible: true,
            cmds: Vec::new(),
        };
        a.read_tabs();
        let first = match a.core.get("start.tab") {
            "last" => a.core.get("last.tab"),
            x => x,
        };
        let t = a.tabs.iter().copied().find(|&i| IDS[i] == first).unwrap_or(a.tabs[0]);
        a.open_tab(t);
        a
    }

    /// Size the window should start with. Call after the first pass.
    pub fn first_size(&self) -> (Vec2, Vec2) {
        let min = if self.compact { vec2(280.0, 240.0) } else { vec2(600.0, 440.0) };
        let saved = self.core.get(if self.compact { "size.compact" } else { "size" });
        let saved = saved.split_once('x').and_then(|(w, h)| Some(vec2(w.parse().ok()?, h.parse().ok()?)));
        // Wide fonts get a wider window so that nothing starts out cut off.
        let normal = || {
            let w = self.ctx.fonts_mut(|f| f.glyph_width(&self.theme.font, 'x'));
            vec2((w * 130.0).clamp(960.0, 1280.0).round(), (self.theme.fh * 43.0).clamp(680.0, 920.0).round())
        };
        (saved.unwrap_or_else(|| if self.compact { vec2(380.0, 380.0) } else { normal() }).max(min), min)
    }

    fn table_id(&self) -> Option<usize> {
        if self.compact { Some(COMPACT) } else { TABS[self.tab] }
    }

    fn selected(&mut self) -> Option<(usize, Row, u32)> {
        let t = self.table_id()?;
        self.tables[t].locate(&mut self.core, t);
        table::current(&mut self.core, t, &self.tables[t]).map(|(r, f)| (t, r, f))
    }

    fn read_tabs(&mut self) {
        self.tabs = self.core.get("tabs").split(',').filter_map(|s| IDS.iter().position(|i| *i == s)).collect();
        if self.tabs.is_empty() {
            self.tabs.push(0);
        }
    }

    /// Tell the engine whether the details of each process are needed.
    pub fn demand(&self) {
        detail(self.visible && self.table_id().is_some_and(|t| !matches!(t, STARTUP | SERVICES)));
    }

    fn open_tab(&mut self, tab: usize) {
        self.set_find(None);
        self.tab = tab;
        self.core.set("last.tab", IDS[tab]);
        match TABS[tab] {
            Some(STARTUP) => self.core.load_startup(),
            Some(SERVICES) => desktop::load_services(),
            _ => {}
        }
        self.services_age = 0;
        self.demand();
        self.ctx.request_repaint();
    }

    fn step_tab(&mut self, by: usize) {
        let at = self.tabs.iter().position(|&t| t == self.tab).unwrap_or(0);
        self.open_tab(self.tabs[(at + by) % self.tabs.len()]);
    }

    fn set_find(&mut self, s: Option<String>) {
        if let Some(t) = self.table_id() {
            self.core.view.set_filter(t, s.as_deref().unwrap_or("").trim());
        }
        self.find = s;
    }

    /// Settings changed: read colours, fonts and tabs again.
    fn refresh_style(&mut self) {
        let t = theme::Theme::load(&self.core);
        if t.family != self.theme.family {
            fonts::install(&self.ctx, &t.family);
        }
        self.icons.clear();
        let (fh, row) = (self.theme.fh, self.theme.row);
        self.theme = t;
        (self.theme.fh, self.theme.row) = (fh, row);
        self.restyle = 2;
        self.read_tabs();
        if !self.tabs.contains(&self.tab) {
            self.open_tab(self.tabs[0]);
        }
        self.ctx.request_repaint();
    }

    pub fn save_size(&mut self) {
        if !self.maximized && !self.summary && self.size.x > 1.0 {
            let s = format!("{:.0}x{:.0}", self.size.x, self.size.y);
            self.core.set(if self.compact { "size.compact" } else { "size" }, &s);
        }
    }

    fn set_compact(&mut self, on: bool) {
        self.save_size();
        self.set_find(None);
        self.compact = on;
        self.core.set("compact", if on { "1" } else { "" });
        let (size, min) = self.first_size();
        self.cmds.push(Cmd::MinSize(min));
        self.cmds.push(Cmd::Size(size));
        self.demand();
    }

    fn message(&mut self, s: String) {
        self.dialogs.push(Dialog::Message(s));
    }

    // ---- events from other threads -----------------------------------------

    /// Returns true if something on screen may have changed.
    pub fn pump(&mut self) -> bool {
        let mut dirty = false;
        for m in messages() {
            dirty = true;
            match m {
                Msg::Tick => dirty = self.tick(),
                Msg::Windows(w) => {
                    *SHARED.windows.lock().unwrap() = Some(w);
                    engine::kick();
                }
                Msg::Services(user, list) => self.core.set_services(user, list),
                Msg::Activate => {
                    desktop::raise();
                    self.cmds.push(Cmd::Raise);
                }
                Msg::Error(e) => self.message(e),
                Msg::Picked(f) => {
                    if let Some(Dialog::Run { cmd, .. }) = self.dialogs.last_mut() {
                        *cmd = format!("'{}'", f.replace('\'', "'\\''"));
                    }
                }
                Msg::Refresh => {
                    desktop::load_services();
                    engine::kick();
                }
                Msg::Quit => self.cmds.push(Cmd::Close),
            }
        }
        dirty
    }

    fn tick(&mut self) -> bool {
        if helper_state() == HELPER_FAILED {
            Helper::stop();
            let e = SHARED.helper_error.lock().unwrap().clone();
            self.message(e);
        }
        if SHARED.control_state.load(Relaxed) == HELPER_FAILED {
            self.pending = None;
            Helper::stop_control();
            let e = SHARED.helper_error.lock().unwrap().clone();
            self.message(e);
        }
        if Helper::can_control() {
            if let Some(a) = self.pending.take() {
                let e = self.core.perform(&a);
                if e != 0 {
                    self.message(format!("{} failed: {}", a.label, core::error_text(e)));
                }
            }
        }
        if desktop::kde_changed() {
            self.refresh_style();
        }
        if !self.core.tick() {
            return true;
        }
        if self.visible && self.table_id() == Some(SERVICES) {
            self.services_age += 1;
            if self.services_age >= 3 {
                self.services_age = 0;
                desktop::load_services();
            }
        }
        true
    }

    // ---- actions -----------------------------------------------------------

    fn perform(&mut self, a: Act) {
        let e = self.core.perform(&a);
        if e == 0 {
            return;
        }
        if (e == libc::EPERM || e == libc::EACCES) && !Helper::can_control() {
            let text = format!("{} needs administrator rights. Continue?", a.label);
            return self.dialogs.push(Dialog::ask(text, dialogs::Yes::Admin(a), false));
        }
        self.message(format!("{} failed: {}", a.label, core::error_text(e)));
    }

    fn launch_helper(&self) {
        if cfg!(feature = "shots") {
            return eprintln!("not done: administrator helper");
        }
        Helper::launch(self.core.on("admin.once"), core::wake);
    }

    fn need_admin(&mut self, a: Act) {
        if cfg!(feature = "shots") {
            return eprintln!("not done: administrator helper");
        }
        self.pending = Some(a);
        Helper::launch_control(core::wake);
        core::wake();
    }

    fn end(&mut self, tree: bool, sig: i32) {
        let Some((t, r, f)) = self.selected() else { return };
        if f & F_PROC == 0 || f & F_KERNEL != 0 {
            return;
        }
        let name = self.core.name(t, r.id);
        let a = Act { t, id: r.id, op: Op::Signal { tree, sig }, label: format!("Ending \"{name}\"") };
        let ask = if f & F_SYSTEM != 0 && self.core.on("confirm.system") {
            format!("Do you want to end the system process \"{name}\"?\n\nEnding it may close your session, make the system unstable or lose unsaved work.")
        } else if self.core.on("confirm.all") || tree {
            let all = if tree { " and everything it started" } else { "" };
            format!("Do you want to end \"{name}\"{all}?\n\nUnsaved work will be lost.")
        } else {
            return self.perform(a);
        };
        self.dialogs.push(Dialog::ask(ask, dialogs::Yes::Act(a), true));
    }

    /// The button at the bottom right.
    fn primary(&mut self) {
        if self.table_id() == Some(STARTUP) {
            self.toggle_startup();
        } else {
            self.end(false, libc::SIGTERM);
        }
    }

    fn toggle_startup(&mut self) {
        let Some((STARTUP, r, f)) = self.selected() else { return };
        let on = f & F_DIM != 0;
        if cfg!(feature = "shots") && std::env::var_os("JARVIS_TARGET").is_none() {
            return eprintln!("not done: change startup entry");
        }
        if let Some(Err(e)) = self.core.startup_item(r.id).map(|i| jarvis_core::startup::set_enabled(i, on)) {
            self.message(format!("The entry could not be changed: {e}"));
        }
        self.core.load_startup();
    }

    fn go_to_details(&mut self) {
        let Some((t, r, _)) = self.selected() else { return };
        let Some(id) = self.core.main_proc(t, r.id).map(proc_id) else { return };
        if self.compact {
            self.set_compact(false);
        }
        if self.tabs.contains(&5) {
            self.open_tab(5);
            self.tables[DETAILS].select(id);
        }
    }

    fn open_row(&mut self) {
        match self.selected() {
            Some((PROCESSES, ..)) => self.go_to_details(),
            Some((DETAILS, r, _)) => self.dialogs.push(Dialog::Properties(self.core.summary(DETAILS, r.id))),
            _ => {}
        }
    }

    fn service(&mut self, verb: &'static str) {
        if let Some((SERVICES, r, f)) = self.selected() {
            desktop::service_action(self.core.unit(r.id), f & F_USER_UNIT != 0, verb);
        }
    }

    fn refresh(&mut self) {
        match self.table_id() {
            Some(STARTUP) => self.core.load_startup(),
            Some(SERVICES) => desktop::load_services(),
            _ => {}
        }
        engine::kick();
    }

    // ---- drawing -----------------------------------------------------------

    fn apply_style(&mut self, ui: &mut Ui) {
        self.theme.apply(&self.ctx, self.core.int("density"));
        ui.set_style(self.ctx.global_style());
    }

    /// First pass, only to learn the size of the font.
    fn theme_only(&mut self, ui: &mut Ui) {
        self.apply_style(ui);
    }

    pub fn frame(&mut self, ui: &mut Ui) {
        if self.restyle > 0 {
            self.restyle -= 1;
            self.apply_style(ui);
            if self.restyle > 0 {
                self.ctx.request_repaint();
            }
        }
        let th = self.theme.clone();
        let r = ui.max_rect();
        self.size = r.size();
        th.fill(ui.painter(), r, th.chrome);
        let popup = self.menu.is_some() || Popup::is_any_open(&self.ctx);
        let keys = self.dialogs.is_empty() && !popup;
        if keys {
            self.shortcuts(ui);
        }
        let free = keys && self.ctx.memory(|m| m.focused().is_none());
        // The page is a panel lying on the window.
        let mut panel = r.shrink(8.0);
        if !self.compact && !self.summary {
            let w = if r.width() >= 860.0 { (th.width(ui.painter(), "Performance", &th.font) + 72.0).clamp(170.0, 230.0).round() } else { 58.0 };
            self.sidebar(ui, r.with_max_x(r.min.x + w));
            panel.min.x = r.min.x + w;
        }
        th.round(ui.painter(), panel, 12.0, th.bg);
        let mut body = panel.shrink2(vec2(4.0, 6.0));
        let mut next = None;
        if self.compact {
            let h = th.fh + 24.0;
            body.max.y -= h - 6.0;
            self.footer(ui, Rect::from_min_max(pos2(panel.min.x, panel.max.y - h), panel.max));
        } else if !self.summary {
            let h = th.fh + 36.0;
            self.top_bar(ui, panel.with_max_y(panel.min.y + h));
            body.min.y = panel.min.y + h;
        }
        if self.table_id() == Some(HISTORY) {
            let h = th.fh + 14.0;
            self.history_top(ui, body.with_max_y(body.min.y + h));
            body.min.y += h;
        }
        match self.table_id() {
            Some(t) => {
                let o = self.tables[t].show(ui, body, &mut self.core, &th, &mut self.icons, t, free);
                if let Some(p) = o.header_menu {
                    next = Some((p, MenuKind::Columns(t)));
                }
                if let Some(p) = o.menu {
                    next = match t {
                        SERVICES => Some((p, MenuKind::Service)),
                        STARTUP => Some((p, MenuKind::Startup)),
                        HISTORY => None,
                        _ => Some((p, MenuKind::Process(t))),
                    };
                }
                if o.open {
                    self.open_row();
                }
            }
            None => {
                let o = self.perf.show(ui, body, &self.core, &th, self.summary, free);
                next = o.menu.map(|p| (p, MenuKind::Graph));
                if o.summary {
                    self.summary = !self.summary;
                    self.ctx.request_repaint();
                }
                if let Some(id) = o.picked {
                    self.core.set("perf.page", &id);
                }
            }
        }
        self.context_menu(ui, &th);
        self.show_dialogs(ui);
        // Shown from the next frame on, or the click that opened it would close it.
        if next.is_some() && self.dialogs.is_empty() {
            self.menu = next;
            self.ctx.request_repaint();
        }
    }

    fn shortcuts(&mut self, ui: &Ui) {
        let hit = |m: Modifiers, k: Key| ui.input_mut(|i| i.consume_key(m, k));
        if hit(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
            self.step_tab(self.tabs.len() - 1);
        } else if hit(Modifiers::CTRL, Key::Tab) {
            self.step_tab(1);
        }
        if hit(Modifiers::CTRL, Key::F) && self.table_id().is_some() && !self.summary {
            self.find.get_or_insert_default();
            self.find_focus = true;
        }
        if hit(Modifiers::CTRL, Key::N) {
            self.run_dialog();
        }
        if hit(Modifiers::CTRL, Key::Comma) && !self.compact {
            self.dialogs.push(Dialog::Settings(0));
        }
        if self.table_id() == Some(PROCESSES) && hit(Modifiers::CTRL, Key::G) {
            self.flat_view(!self.is_flat());
        }
        if hit(Modifiers::NONE, Key::F5) {
            self.refresh();
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            if self.summary {
                self.summary = false;
            } else if self.find.is_some() {
                self.set_find(None);
                self.ctx.request_repaint();
            }
        }
        if !self.ctx.text_edit_focused()
            && self.table_id().is_some_and(|t| matches!(t, PROCESSES | DETAILS | COMPACT | USERS))
            && hit(Modifiers::NONE, Key::Delete)
        {
            self.primary();
        }
    }

    fn run_dialog(&mut self) {
        self.dialogs.push(Dialog::Run { cmd: String::new(), root: false, fresh: true });
    }

    /// The Processes page lists single processes instead of apps.
    fn is_flat(&self) -> bool {
        self.core.get("proc.view") == "all"
    }

    fn flat_view(&mut self, on: bool) {
        self.core.set("proc.view", if on { "all" } else { "apps" });
        self.core.view.touch(PROCESSES);
        self.tables[PROCESSES].select(0);
        self.ctx.request_repaint();
    }

    fn sidebar(&mut self, ui: &mut Ui, r: Rect) {
        let th = self.theme.clone();
        let p = ui.painter().clone();
        let wide = r.width() > 100.0;
        let ih = th.fh + 19.0;
        // Name of the program.
        let mark = Rect::from_min_size(pos2(r.min.x + if wide { 18.0 } else { 17.0 }, r.min.y + 18.0), vec2(24.0, 24.0));
        self.icons.draw_logo(&p, mark);
        if wide {
            let t = Rect::from_min_max(pos2(mark.max.x + 11.0, mark.min.y), pos2(r.max.x, mark.max.y));
            th.put(&p, t, Align::Min, "Jarvis", &th.scaled(1.4), th.text);
        }
        let entry = |ui: &Ui, y: f32, name: &str, icon: &str, on: bool| {
            let c = Rect::from_min_max(pos2(r.min.x + 8.0, y), pos2(r.max.x - 8.0, y + ih - 3.0));
            let resp = ui.interact(c, Id::unique(("nav", icon)), Sense::click());
            if on {
                th.round(&p, c, 8.0, theme::mix(th.chrome, th.accent, if th.dark { 0.20 } else { 0.18 }));
                let bar = Rect::from_center_size(pos2(c.min.x + 1.5, c.center().y), vec2(3.0, ih * 0.45));
                th.round(&p, bar, 1.5, th.accent);
            } else if resp.hovered() {
                th.round(&p, c, 8.0, theme::mix(th.chrome, th.text, 0.06));
            }
            if resp.has_focus() {
                th.outline(&p, c, 8.0, th.accent);
            }
            let ink = if on || resp.hovered() { th.text } else { th.dim };
            let i = Rect::from_center_size(pos2(c.min.x + 21.0, c.center().y), vec2(17.0, 17.0));
            icons::line_icon(&p, i, icon, if on { th.section } else { ink });
            if wide {
                th.put(&p, c.with_min_x(c.min.x + 42.0), Align::Min, name, &th.font, ink);
                resp
            } else {
                resp.on_hover_text(name)
            }
        };
        let mut y = r.min.y + 60.0;
        let mut open = None;
        for &t in &self.tabs {
            let resp = entry(ui, y, TITLES[t], IDS[t], t == self.tab);
            let press = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed());
            if (press || resp.clicked()) && t != self.tab {
                open = Some(t);
            }
            y += ih;
        }
        let mut b = r.max.y - 6.0 - ih * 2.0;
        if entry(ui, b, "Compact view", "compact", false).clicked() {
            self.set_compact(true);
        }
        if entry(ui, b + ih, "Settings", "settings", false).clicked() {
            self.dialogs.push(Dialog::Settings(0));
        }
        // Load at a glance, on every page.
        let gh = th.fh + 13.0;
        b -= gh * 2.0 + 14.0;
        if wide && b > y + 6.0 {
            for (name, col, c) in [("CPU", Col::Cpu, th.graph[0]), ("Memory", Col::Mem, th.graph[1])] {
                let v = self.core.view.total(PROCESSES, col);
                let line = Rect::from_min_max(pos2(r.min.x + 20.0, b), pos2(r.max.x - 20.0, b + th.fh));
                th.put(&p, line, Align::Min, name, &th.font, th.dim);
                th.put(&p, line, Align::Max, &v, &th.font, th.text);
                let bar = Rect::from_min_size(pos2(line.min.x, line.max.y + 3.0), vec2(line.width(), 4.0));
                th.round(&p, bar, 2.0, theme::mix(th.chrome, th.text, 0.10));
                let f = v.trim_end_matches('%').parse::<f32>().unwrap_or(0.0) / 100.0;
                if f > 0.0 {
                    th.round(&p, bar.with_max_x(bar.min.x + (bar.width() * f.min(1.0)).max(4.0)), 2.0, c);
                }
                b += gh;
            }
        }
        if let Some(t) = open {
            self.open_tab(t);
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, r: Rect) {
        let th = self.theme.clone();
        let inner = r.shrink2(vec2(16.0, 0.0));
        let title = TITLES[self.tab];
        let big = th.scaled(1.4);
        let tw = th.width(ui.painter(), title, &big);
        let table = self.table_id();
        let seg = ["Apps", "All processes"];
        let sw = if table == Some(PROCESSES) { th.width(ui.painter(), &seg.concat(), &th.font) + 66.0 } else { 0.0 };
        let button = table.is_some_and(|t| t != HISTORY && t != SERVICES);
        let bw = if button { th.width(ui.painter(), "End task", &th.font) + 40.0 } else { 0.0 };
        let mut room = inner.width() - tw - sw - bw - (th.fh + 20.0) * 2.0 - 24.0;
        // Where space is short the sidebar already says which page this is.
        let named = room >= if table.is_some() { 110.0 } else { 0.0 };
        if !named {
            room += tw;
        }
        let mut c = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
        if named {
            let (t, _) = c.allocate_exact_size(vec2(tw + 6.0, inner.height()), Sense::hover());
            th.put(ui.painter(), t.expand2(vec2(4.0, 0.0)), Align::Min, title, &big, th.text);
        }
        if table == Some(PROCESSES) {
            if let Some(i) = widgets::segments(&mut c, &th, &seg, self.is_flat() as usize) {
                self.flat_view(i == 1);
            }
        }
        let mut find = None;
        c.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let more = widgets::icon_button(ui, &th, "more", "More (F10)");
            let id = Id::unique("main menu");
            let f10 = self.dialogs.is_empty() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F10));
            if f10 {
                Popup::open_id(&self.ctx, id);
            }
            Popup::menu(&more).id(id).align(egui::RectAlign::BOTTOM_END).gap(4.0).show(|ui| self.main_menu(ui, &th));
            if widgets::icon_button(ui, &th, "add", "Run new task (Ctrl+N)").clicked() {
                self.run_dialog();
            }
            if button {
                self.main_button(ui, &th);
            }
            if table.is_some() {
                find = Some((ui.next_widget_position(), room.clamp(90.0, 260.0)));
            }
        });
        if let Some((at, w)) = find {
            let h = th.fh + 12.0;
            self.search(ui, &th, Rect::from_min_size(pos2(at.x - w, r.center().y - h / 2.0), vec2(w, h)));
        }
    }

    /// Ends the selected task, or switches the selected startup entry.
    fn main_button(&mut self, ui: &mut Ui, th: &theme::Theme) {
        let t = self.table_id();
        let (text, on, look) = match (t, self.selected()) {
            (Some(STARTUP), Some((_, _, f))) if f & F_DIM != 0 => ("E&nable", true, widgets::Look::Main),
            (Some(STARTUP), s) => ("Disa&ble", s.is_some(), widgets::Look::Plain),
            (_, s) => ("&End task", s.is_some_and(|s| s.2 & F_PROC != 0 && s.2 & F_KERNEL == 0), widgets::Look::Danger),
        };
        if widgets::button_as(ui, th, text, on, 84.0, look).clicked() {
            self.primary();
        }
    }

    fn search(&mut self, ui: &mut Ui, th: &theme::Theme, r: Rect) {
        let id = Id::unique("find");
        let focus = self.ctx.memory(|m| m.has_focus(id));
        th.round(ui.painter(), r, 7.0, theme::mix(th.bg, th.text, 0.06));
        if focus {
            th.outline(ui.painter(), r, 7.0, th.accent);
        }
        let i = Rect::from_center_size(pos2(r.min.x + 15.0, r.center().y), vec2(14.0, 14.0));
        icons::line_icon(ui.painter(), i, "search", th.dim);
        let mut s = self.find.clone().unwrap_or_default();
        let had = !s.is_empty();
        let mut c = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(pos2(r.min.x + 28.0, r.min.y), pos2(r.max.x - if had { 26.0 } else { 6.0 }, r.max.y)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        c.set_clip_rect(c.max_rect().intersect(c.clip_rect()));
        let hint = if r.width() > th.fh * 11.0 && self.table_id().is_some_and(|t| matches!(t, PROCESSES | DETAILS | USERS)) { "Search name or PID" } else { "Search" };
        let e = egui::TextEdit::singleline(&mut s).id(id).hint_text(hint).frame(egui::Frame::NONE).align(egui::Align2::LEFT_CENTER).min_size(vec2(0.0, r.height())).desired_width(c.available_width());
        let e = c.add(e);
        if std::mem::take(&mut self.find_focus) {
            e.request_focus();
            if let Some(mut st) = egui::TextEdit::load_state(&self.ctx, id) {
                let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(s.chars().count()));
                st.cursor.set_char_range(Some(all));
                st.store(&self.ctx, id);
            }
        }
        if e.changed() {
            self.set_find(Some(s));
            self.ctx.request_repaint();
        }
        if had {
            let x = Rect::from_center_size(pos2(r.max.x - 14.0, r.center().y), vec2(20.0, 20.0));
            let resp = ui.interact(x, id.with("clear"), Sense::click());
            icons::line_icon(ui.painter(), x.shrink(4.0), "close", if resp.hovered() { th.text } else { th.dim });
            if resp.on_hover_text("Clear (Esc)").clicked() {
                self.set_find(None);
                self.ctx.request_repaint();
            }
        }
    }

    fn history_top(&mut self, ui: &mut Ui, r: Rect) {
        let th = self.theme.clone();
        let mut c = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        c.weak(if self.cleared { format!("Since {}.", self.since) } else { format!("Since Jarvis was opened at {}.", self.since) });
        if widgets::link(&mut c, &th, "Delete usage history", 0).clicked() {
            SHARED.usage.lock().unwrap().clear();
            engine::kick();
            self.since = now();
            self.cleared = true;
        }
    }

    /// Bottom of the compact view.
    fn footer(&mut self, ui: &mut Ui, r: Rect) {
        let th = self.theme.clone();
        let mut c = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(8.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        if self.find.is_some() {
            let h = th.fh + 12.0;
            let w = (c.available_width() - 130.0).max(80.0);
            let at = Rect::from_min_size(pos2(r.min.x + 8.0, r.center().y - h / 2.0), vec2(w, h));
            self.search(ui, &th, at);
        } else if widgets::link(&mut c, &th, "More &details", -1).clicked() {
            self.set_compact(false);
        }
        c.with_layout(Layout::right_to_left(Align::Center), |ui| self.main_button(ui, &th));
    }

    // ---- menus -------------------------------------------------------------

    fn main_menu(&mut self, ui: &mut Ui, th: &theme::Theme) {
        if item(ui, th, "Run &new task...", true, None, "Ctrl+N") {
            self.run_dialog();
        }
        if item(ui, th, "&Refresh now", true, None, "F5") {
            self.refresh();
        }
        let r = row(ui, th, Item { text: "&Update speed", on: true, check: None, key: "", sub: true });
        SubMenu::new().show(ui, &r, |ui| {
            for (text, ms) in [("&High", "500"), ("&Normal", "1000"), ("&Low", "4000"), ("&Paused", "0")] {
                if item(ui, th, text, true, Some(self.core.get("interval") == ms), "") {
                    self.core.set("interval", ms);
                }
            }
        });
        separator(ui, th);
        if self.table_id() == Some(PROCESSES) {
            let flat = self.is_flat();
            if item(ui, th, "Show all &processes", true, Some(flat), "Ctrl+G") {
                self.flat_view(!flat);
            }
            let by = self.core.on("group.type");
            if item(ui, th, "&Group by type", !flat, Some(by), "") {
                self.core.set("group.type", if by { "0" } else { "1" });
            }
        }
        if let Some(t @ (PROCESSES | USERS)) = self.table_id() {
            let ok = t == USERS || !self.is_flat();
            for (text, on) in [("&Expand all", true), ("&Collapse all", false)] {
                if act(ui, th, text, ok) {
                    self.core.view.expand_all(t, on);
                }
            }
            separator(ui, th);
        }
        let top = self.core.on("ontop");
        if item(ui, th, "&Always on top", true, Some(top), "") {
            self.core.set("ontop", if top { "" } else { "1" });
            self.cmds.push(Cmd::Above(!top));
        }
        let s = helper_state();
        let on = s == HELPER_ASKING || s == HELPER_ON;
        let text = "A&dministrator readings";
        let r = row(ui, th, Item { text, on: s != HELPER_ASKING, check: Some(on), key: "", sub: false });
        let r = r.on_hover_text("Read exact figures of system processes and per-app network use");
        let hit = theme::mnemonic_key(text).is_some_and(|k| key(ui, k));
        if hit {
            ui.close();
        }
        if r.clicked() || hit {
            if on {
                Helper::stop();
                engine::kick();
            } else {
                self.launch_helper();
            }
        }
        separator(ui, th);
        if item(ui, th, "&Settings...", true, None, "Ctrl+,") {
            self.dialogs.push(Dialog::Settings(0));
        }
        if act(ui, th, "E&xit", true) {
            self.cmds.push(Cmd::Close);
        }
    }

    fn context_menu(&mut self, ui: &mut Ui, th: &theme::Theme) {
        let Some((at, kind)) = self.menu else { return };
        let mut open = true;
        let close = match kind {
            MenuKind::Columns(_) => PopupCloseBehavior::CloseOnClickOutside,
            _ => PopupCloseBehavior::CloseOnClick,
        };
        let layer = LayerId::new(Order::Middle, Id::unique("context"));
        let max = ui.max_rect().height() - 24.0;
        Popup::new(Id::unique("context menu"), self.ctx.clone(), at, layer)
            .kind(egui::PopupKind::Menu)
            .layout(Layout::top_down_justified(Align::Min))
            .align(egui::RectAlign { parent: Align2::LEFT_TOP, child: Align2::LEFT_TOP })
            .gap(0.0)
            .close_behavior(close)
            .open_bool(&mut open)
            .show(|ui| {
                // Taller than the window: scroll.
                egui::ScrollArea::vertical().max_height(max).show(ui, |ui| match kind {
                    MenuKind::Columns(t) => self.columns_menu(ui, th, t),
                    MenuKind::Process(t) => self.process_menu(ui, th, t),
                    MenuKind::Service => self.service_menu(ui, th),
                    MenuKind::Startup => self.startup_menu(ui, th),
                    MenuKind::Graph => self.graph_menu(ui, th),
                })
            });
        if !open {
            self.menu = None;
            self.ctx.request_repaint();
        }
    }

    fn columns_menu(&mut self, ui: &mut Ui, th: &theme::Theme, t: usize) {
        // Not through the helper itself, which may be busy reading.
        let net = helper_state() == HELPER_ON && SHARED.helper_net.load(Relaxed);
        for (k, &c) in self.core.view.avail(t).iter().enumerate() {
            let mut s = def(c).title.to_string();
            if matches!(c, Col::Net | Col::HNet) && !net {
                s.push_str(" (needs administrator readings)");
            }
            if item(ui, th, &s, k > 0, Some(self.core.view.col_shown(t, c)), "") {
                self.core.view.col_toggle(t, k);
            }
        }
        separator(ui, th);
        if act(ui, th, "Reset columns", true) {
            self.core.view.col_reset(t);
        }
    }

    fn process_menu(&mut self, ui: &mut Ui, th: &theme::Theme, t: usize) {
        let Some((_, r, f)) = self.selected() else { return ui.close() };
        let id = r.id;
        if f & F_EXPANDABLE != 0 {
            if act(ui, th, if r.expanded { "&Collapse" } else { "&Expand" }, true) {
                self.core.view.expand(t, id, !r.expanded);
            }
            separator(ui, th);
        }
        if f & F_PROC == 0 {
            return;
        }
        let ok = f & F_KERNEL == 0;
        if act(ui, th, "&End task", ok) {
            self.end(false, libc::SIGTERM);
        }
        if act(ui, th, "End task by &force", ok) {
            self.end(false, libc::SIGKILL);
        }
        if t == DETAILS && act(ui, th, "End process &tree", ok) {
            self.end(true, libc::SIGTERM);
        }
        let stopped = f & F_SUSPENDED != 0;
        if act(ui, th, if stopped { "Res&ume" } else { "S&uspend" }, ok) {
            let sig = if stopped { libc::SIGCONT } else { libc::SIGSTOP };
            let label = if stopped { "Resuming" } else { "Suspending" }.to_string();
            let a = Act { t, id, op: Op::Signal { tree: false, sig }, label };
            if !stopped && f & F_SYSTEM != 0 {
                let s = "Suspending a system process can freeze your desktop. Continue?".to_string();
                self.dialogs.push(Dialog::ask(s, dialogs::Yes::Act(a), true));
            } else {
                self.perform(a);
            }
        }
        separator(ui, th);
        let (nice, exe) = self.core.main_proc(t, id).map(|p| (p.nice, p.info.exe.to_string())).unwrap_or_default();
        let b = row(ui, th, Item { text: "Set &priority", on: ok, check: None, key: "", sub: true });
        if ok {
            SubMenu::new().show(ui, &b, |ui| {
                for (text, n) in [("&High", -10), ("&Above normal", -5), ("&Normal", 0), ("&Below normal", 5), ("&Low", 19)] {
                    if item(ui, th, text, true, Some(n == nice), "") {
                        self.perform(Act { t, id, op: Op::Nice(n), label: "Changing the priority".into() });
                    }
                }
            });
        }
        if act(ui, th, "Set &affinity...", ok) {
            let on = self.core.affinity(t, id);
            self.dialogs.push(Dialog::Affinity { t, id, name: self.core.name(t, id), on });
        }
        separator(ui, th);
        if t != DETAILS && act(ui, th, "Go to &details", true) {
            self.go_to_details();
        }
        let (dir, name) = exe.rsplit_once('/').unwrap_or(("", &exe));
        if act(ui, th, "&Open file location", exe.starts_with('/')) {
            desktop::open(if dir.is_empty() { "/" } else { dir });
        }
        if act(ui, th, "&Search online", !name.is_empty()) {
            let q: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            desktop::open(&format!("https://duckduckgo.com/?q=linux+process+{q}"));
        }
        if act(ui, th, "&Copy details", true) {
            let s: Vec<String> = self.core.summary(t, id).iter().map(|(a, b)| format!("{a}\t{b}")).collect();
            self.ctx.copy_text(s.join("\n"));
        }
        if act(ui, th, "P&roperties", true) {
            self.dialogs.push(Dialog::Properties(self.core.summary(t, id)));
        }
    }

    fn service_menu(&mut self, ui: &mut Ui, th: &theme::Theme) {
        let Some((_, r, f)) = self.selected() else { return ui.close() };
        let on = f & F_DIM == 0;
        if act(ui, th, "&Start", !on) {
            self.service("start");
        }
        if act(ui, th, "S&top", on) {
            self.service("stop");
        }
        if act(ui, th, "&Restart", on) {
            self.service("restart");
        }
        separator(ui, th);
        if act(ui, th, "&Copy name", true) {
            self.ctx.copy_text(self.core.unit(r.id));
        }
    }

    fn startup_menu(&mut self, ui: &mut Ui, th: &theme::Theme) {
        let Some((_, r, f)) = self.selected() else { return ui.close() };
        if act(ui, th, if f & F_DIM != 0 { "&Enable" } else { "&Disable" }, true) {
            self.toggle_startup();
        }
        if act(ui, th, "&Open file location", true) {
            let dir = self.core.startup_item(r.id).and_then(|i| i.path.parent()).map(|p| p.to_string_lossy().into_owned());
            if let Some(d) = dir {
                desktop::open(&d);
            }
        }
    }

    fn graph_menu(&mut self, ui: &mut Ui, th: &theme::Theme) {
        if self.perf.page(&self.core).is_some_and(|p| p.kind == 0) {
            let r = row(ui, th, Item { text: "Change &graph to", on: true, check: None, key: "", sub: true });
            SubMenu::new().show(ui, &r, |ui| {
                let logical = self.core.get("cpu.graph") == "logical";
                if item(ui, th, "&Overall utilization", true, Some(!logical), "") {
                    self.core.set("cpu.graph", "");
                }
                if item(ui, th, "&Logical processors", true, Some(logical), "") {
                    self.core.set("cpu.graph", "logical");
                }
            });
            let k = self.core.on("cpu.kernel");
            if item(ui, th, "Show &kernel times", true, Some(k), "") {
                self.core.set("cpu.kernel", if k { "" } else { "1" });
            }
            separator(ui, th);
        }
        if item(ui, th, "Graph &summary view", true, Some(self.summary), "") {
            self.summary = !self.summary;
        }
        if act(ui, th, "&Copy", true) {
            self.ctx.copy_text(self.perf.copy(&self.core));
        }
    }
}
