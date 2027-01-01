//! The window: feeds input to the interface and draws the result into shared
//! memory with the CPU. No graphics driver is loaded, which is what keeps
//! memory use low.

use super::core::{self, post, Core, Msg};
use super::raster::{Raster, Target};
use super::{desktop, App, Cmd};
use egui::epaint::ClippedShape;
use egui::{Context, Event, OutputCommand, RawInput, Vec2, ViewportId};
use egui_winit::winit;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use jarvis_core::engine::{self, Helper};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle};
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::{Window, WindowId, WindowLevel};

struct Win {
    win: Rc<Window>,
    surface: softbuffer::Surface<OwnedDisplayHandle, Rc<Window>>,
    input: egui_winit::State,
    /// What is on screen, to skip drawing the same thing again.
    shown: Vec<ClippedShape>,
    size: (u32, u32),
    /// When a redraw was asked for that has not come yet.
    asked: Option<Instant>,
}

struct Shell {
    ctx: Context,
    app: App,
    raster: Raster,
    win: Option<Win>,
    clip: Clipboard,
    wayland: bool,
    repaint: Option<Instant>,
    mods: winit::keyboard::ModifiersState,
    ticks: u32,
    start: Instant,
}

/// Connected to on first use: it needs a thread and a connection of its own.
enum Clipboard {
    None,
    Wayland(smithay_clipboard::Clipboard),
    X11(arboard::Clipboard),
}

impl Clipboard {
    fn open(&mut self, w: &Window) {
        if !matches!(self, Clipboard::None) {
            return;
        }
        match w.display_handle().map(|h| h.as_raw()) {
            // The display outlives the clipboard: both live until we exit.
            Ok(RawDisplayHandle::Wayland(d)) => {
                *self = Clipboard::Wayland(unsafe { smithay_clipboard::Clipboard::new(d.display.as_ptr()) });
            }
            _ => {
                if let Ok(c) = arboard::Clipboard::new() {
                    *self = Clipboard::X11(c);
                }
            }
        }
    }

    fn set(&mut self, w: &Window, s: String) {
        self.open(w);
        match self {
            Clipboard::Wayland(c) => c.store(s),
            Clipboard::X11(c) => drop(c.set_text(s)),
            Clipboard::None => {}
        }
    }

    fn get(&mut self, w: &Window) -> String {
        self.open(w);
        match self {
            Clipboard::Wayland(c) => c.load().unwrap_or_default(),
            Clipboard::X11(c) => c.get_text().unwrap_or_default(),
            Clipboard::None => String::new(),
        }
    }
}

impl Shell {
    fn ask(&mut self) {
        if let Some(w) = &mut self.win {
            w.asked.get_or_insert_with(Instant::now);
            w.win.request_redraw();
        }
    }

    fn commands(&mut self, el: &ActiveEventLoop) {
        let Some(w) = &self.win else { return };
        for c in std::mem::take(&mut self.app.cmds) {
            let size = |v: Vec2| LogicalSize::new(v.x, v.y);
            match c {
                Cmd::Size(s) => {
                    w.win.set_maximized(false);
                    let _ = w.win.request_inner_size(size(s));
                }
                Cmd::MinSize(s) => w.win.set_min_inner_size(Some(size(s))),
                Cmd::Above(on) if self.wayland => desktop::keep_above(on),
                Cmd::Above(on) => w.win.set_window_level(if on { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }),
                Cmd::Raise => {
                    w.win.set_minimized(false);
                    w.win.focus_window();
                }
                Cmd::Close => el.exit(),
            }
        }
    }

    fn draw(&mut self) {
        let Some(w) = &mut self.win else { return };
        let forced = w.asked.take().is_none();
        if !self.app.visible {
            self.app.visible = true;
            self.app.demand();
        }
        self.app.maximized = w.win.is_maximized();
        let input = w.input.take_egui_input(&w.win);
        let mut out = self.ctx.run_ui(input, |ui| self.app.frame(ui));
        out.platform_output.commands.retain(|c| match c {
            OutputCommand::CopyText(s) => {
                self.clip.set(&w.win, s.clone());
                false
            }
            _ => true,
        });
        w.input.handle_platform_output(&w.win, out.platform_output);
        let delay = out.viewport_output.get(&ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        self.repaint = Instant::now().checked_add(delay);
        let textures = !out.textures_delta.set.is_empty();
        self.raster.textures(&out.textures_delta);
        let z = w.win.inner_size();
        let same = !forced && !textures && w.size == (z.width, z.height) && w.shown == out.shapes;
        if let (false, Some(x), Some(y)) = (same, NonZeroU32::new(z.width), NonZeroU32::new(z.height)) {
            let ppp = out.pixels_per_point;
            w.shown.clone_from(&out.shapes);
            let prims = self.ctx.tessellate(out.shapes, ppp);
            if w.surface.resize(x, y).is_ok() {
                if let Ok(mut b) = w.surface.buffer_mut() {
                    self.raster.draw(&mut Target { px: &mut b, w: z.width as usize, h: z.height as usize }, &prims, ppp);
                    w.win.pre_present_notify();
                    if b.present().is_ok() {
                        w.size = (z.width, z.height);
                    }
                }
            }
        }
        self.raster.free(&out.textures_delta);
    }
}

impl ApplicationHandler<()> for Shell {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        let (size, min) = self.app.first_size();
        #[allow(unused_mut)]
        let mut a = Window::default_attributes()
            .with_title("Jarvis")
            .with_inner_size(LogicalSize::new(size.x, size.y))
            .with_min_inner_size(LogicalSize::new(min.x, min.y));
        self.wayland = matches!(el.owned_display_handle().display_handle().map(|h| h.as_raw()), Ok(RawDisplayHandle::Wayland(_)));
        {
            use winit::platform::startup_notify::{EventLoopExtStartupNotify, WindowAttributesExtStartupNotify};
            if let Some(t) = el.read_token_from_env() {
                winit::platform::startup_notify::reset_activation_token_env();
                a = a.with_activation_token(t);
            }
        }
        // On Wayland the icon is set below, or comes from the .desktop file.
        a = if self.wayland {
            winit::platform::wayland::WindowAttributesExtWayland::with_name(a, "jarvis", "jarvis")
        } else {
            let px = 64;
            let icon = super::icons::svg(super::icons::LOGO, px)
                .and_then(|d| winit::window::Icon::from_rgba(d, px, px).ok());
            winit::platform::x11::WindowAttributesExtX11::with_name(a.with_window_icon(icon), "jarvis", "jarvis")
        };
        let fail = |e: &dyn std::fmt::Display| -> ! {
            eprintln!("jarvis: could not open a window: {e}");
            std::process::exit(1);
        };
        let win = Rc::new(el.create_window(a).unwrap_or_else(|e| fail(&e)));
        if let (Ok(RawDisplayHandle::Wayland(d)), Some(top)) =
            (win.display_handle().map(|h| h.as_raw()), winit::platform::wayland::WindowExtWayland::xdg_toplevel(&*win))
        {
            unsafe { super::winicon::set(d.display, top) };
        }
        let sc = softbuffer::Context::new(el.owned_display_handle()).unwrap_or_else(|e| fail(&e));
        let surface = softbuffer::Surface::new(&sc, win.clone()).unwrap_or_else(|e| fail(&e));
        let input = egui_winit::State::new(self.ctx.clone(), ViewportId::ROOT, &win, None, None, Some(4096));
        self.win = Some(Win { win, surface, input, shown: Vec::new(), size: (0, 0), asked: None });
        if self.app.core.on("ontop") {
            self.app.cmds.push(Cmd::Above(true));
        }
        self.ask();
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            self.repaint = None;
            self.ask();
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.commands(el);
        el.set_control_flow(match self.repaint {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
        // A redraw that never comes means the window cannot be seen.
        let late = Duration::from_millis(self.app.core.int("interval").max(500) as u64 * 3 / 2);
        let first = self.start.elapsed() < Duration::from_secs(3);
        if !first && self.app.visible && self.win.as_ref().and_then(|w| w.asked).is_some_and(|t| t.elapsed() > late) {
            self.app.visible = false;
            self.app.demand();
        }
        if self.app.pump() {
            self.ask();
        }
        // Return what start-up and dialogs needed to the system. musl does so by itself.
        self.ticks += 1;
        #[cfg(target_env = "gnu")]
        if self.ticks == 6 || self.ticks % 60 == 0 {
            unsafe { libc::malloc_trim(0) };
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        let Some(w) = &mut self.win else { return };
        match &e {
            WindowEvent::RedrawRequested => return self.draw(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::CloseRequested => return el.exit(),
            WindowEvent::Occluded(o) => {
                self.app.visible = !o;
                self.app.demand();
            }
            // Fetch the clipboard only when it is about to be pasted.
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                use winit::keyboard::{Key, NamedKey};
                let m = self.mods;
                let paste = match &event.logical_key {
                    Key::Character(c) => m.control_key() && c.eq_ignore_ascii_case("v"),
                    Key::Named(NamedKey::Insert) => m.shift_key(),
                    Key::Named(NamedKey::Paste) => true,
                    _ => false,
                };
                if paste && self.ctx.text_edit_focused() {
                    let s = self.clip.get(&w.win);
                    w.input.set_clipboard_text(s);
                }
            }
            _ => {}
        }
        if w.input.on_window_event(&w.win, &e).repaint {
            // Moving over the window changes nothing until the pointer is known.
            self.ask();
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.app.save_size();
    }
}

static QUIT: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_: libc::c_int) {
    let one = 1u64;
    unsafe { libc::write(QUIT.load(Relaxed), &one as *const u64 as *const _, 8) };
}

/// Close normally when asked to end, so that settings are saved and our
/// scripts do not stay behind in KWin.
fn watch_signals() {
    unsafe {
        let fd = libc::eventfd(0, libc::EFD_CLOEXEC);
        if fd < 0 {
            return;
        }
        QUIT.store(fd, Relaxed);
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(s, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
        let _ = std::thread::Builder::new().stack_size(64 * 1024).spawn(move || {
            let mut v = 0u64;
            while libc::read(fd, &mut v as *mut u64 as *mut _, 8) != 8 {}
            post(Msg::Quit);
        });
    }
}

/// Install fonts and measure them once, before there is a window.
pub(super) fn prepare(core: Core) -> (Context, App, Raster) {
    let ctx = Context::default();
    let mut app = App::new(&ctx, core);
    let mut raster = Raster::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(600.0));
    let input = RawInput { screen_rect: Some(screen), events: vec![Event::PointerGone], max_texture_side: Some(4096), ..Default::default() };
    let out = ctx.run_ui(input, |ui| app.theme_only(ui));
    raster.textures(&out.textures_delta);
    (ctx, app, raster)
}

pub fn run(core: Core) {
    if !desktop::claim_instance() {
        return;
    }
    let el = match EventLoop::with_user_event().build() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("jarvis: {e}");
            std::process::exit(1);
        }
    };
    let proxy = std::sync::Mutex::new(el.create_proxy());
    let _ = core::WAKE.set(Box::new(move || {
        let _ = proxy.lock().unwrap().send_event(());
    }));
    watch_signals();
    engine::start(core::wake);
    if core.on("admin.auto") {
        Helper::launch(core.on("admin.once"), core::wake);
    }
    let (ctx, app, raster) = prepare(core);
    let mut s = Shell {
        ctx,
        app,
        raster,
        win: None,
        clip: Clipboard::None,
        wayland: false,
        repaint: None,
        mods: Default::default(),
        ticks: 0,
        start: Instant::now(),
    };
    if let Err(e) = el.run_app(&mut s) {
        eprintln!("jarvis: {e}");
    }
    Helper::stop();
    Helper::stop_control();
    desktop::cleanup();
    // Skip destructors: other threads may still be running.
    unsafe { libc::_exit(0) }
}
