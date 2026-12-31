//! Runs the interface without a window, for testing. Commands in JARVIS_SCRIPT,
//! separated by semicolons: wait MS; size W H; shot FILE; move X Y; click X Y;
//! right X Y; double X Y; drag X Y X Y; wheel DY; key [CTRL+|ALT+|SHIFT+]NAME;
//! type TEXT; set KEY VALUE; tab N; monkey SEED COUNT (random input, to find
//! crashes and lock-ups)

use super::core::{self, Core};
use super::raster::Target;
use super::shell::prepare;
use egui::{pos2, vec2, Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, TouchPhase};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static LAST: Mutex<String> = Mutex::new(String::new());
static ALIVE: AtomicU32 = AtomicU32::new(0);

/// Says what was being done when the interface stopped answering.
fn watchdog() {
    let mut old = 0;
    loop {
        std::thread::sleep(Duration::from_secs(5));
        let now = ALIVE.load(Relaxed);
        if now != 0 && now == old {
            eprintln!("LOCKED UP at {}", LAST.lock().unwrap());
            std::process::abort();
        }
        old = now;
    }
}

fn random_input(seed: &mut u64, size: egui::Vec2) -> (String, Vec<Vec<Event>>, Modifiers) {
    let mut r = |n: u64| {
        // xorshift
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed % n
    };
    let mut at = || {
        let mut p = pos2(r(size.x as u64) as f32, r(size.y as u64) as f32);
        // Edges have the scroll bars and the sidebar.
        match r(6) {
            0 => p.x = size.x - 8.0 - r(16) as f32,
            1 => p.y = size.y - 8.0 - r(16) as f32,
            2 => p.x = r(170) as f32,
            _ => {}
        }
        p
    };
    let (a, b) = (at(), at());
    let m = [Modifiers::NONE, Modifiers::NONE, Modifiers::NONE, Modifiers::ALT, Modifiers::SHIFT, Modifiers::CTRL | Modifiers::COMMAND][r(6) as usize];
    let press = |pos, button, pressed| vec![Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }];
    let (left, right) = (PointerButton::Primary, PointerButton::Secondary);
    match r(20) {
        0..=7 => (format!("click {a:?}"), vec![vec![Event::PointerMoved(a)], press(a, left, true), press(a, left, false)], Modifiers::NONE),
        8 => {
            let c = [press(a, left, true), press(a, left, false)];
            (format!("double {a:?}"), [vec![vec![Event::PointerMoved(a)]], c.to_vec(), c.to_vec()].concat(), Modifiers::NONE)
        }
        9 | 10 => (format!("right {a:?}"), vec![vec![Event::PointerMoved(a)], press(a, right, true), press(a, right, false)], Modifiers::NONE),
        11..=14 => {
            let v = vec![vec![Event::PointerMoved(a)], press(a, left, true), vec![Event::PointerMoved(a.lerp(b, 0.5))], vec![Event::PointerMoved(b)], press(b, left, false)];
            (format!("drag {a:?} {b:?}"), v, Modifiers::NONE)
        }
        15 => {
            let e = Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, r(800) as f32 - 400.0), phase: TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: m };
            ("wheel".into(), vec![vec![Event::PointerMoved(a), e]], m)
        }
        16 => ("type".into(), vec![vec![Event::Text(["a", "sys", "1", "\u{f1}", " "][r(5) as usize].into())]], Modifiers::NONE),
        _ => {
            let key = egui::Key::ALL[r(egui::Key::ALL.len() as u64) as usize];
            let v = [true, false].map(|pressed| vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m }]);
            (format!("key {key:?} {m:?}"), v.to_vec(), m)
        }
    }
}

pub fn run(c: Core) {
    jarvis_core::engine::start(core::wake);
    super::desktop::claim_instance();
    std::thread::spawn(watchdog);
    let (ctx, mut app, mut raster) = prepare(c);
    let mut size = app.first_size().0;
    let begin = Instant::now();
    let mut px: Vec<u32> = Vec::new();
    let mut mods = Modifiers::NONE;
    let script = std::env::var("JARVIS_SCRIPT").unwrap_or_default();
    let mut frame = |app: &mut super::App, size: egui::Vec2, mods: Modifiers, events: Vec<Event>| {
        app.pump();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(begin.elapsed().as_secs_f64()),
            max_texture_side: Some(4096),
            focused: true,
            events: std::iter::once(Event::ModifiersChanged(mods)).chain(events).collect(),
            ..Default::default()
        };
        let out = ctx.run_ui(input, |ui| app.frame(ui));
        for c in &out.platform_output.commands {
            eprintln!("command: {c:?}");
        }
        raster.textures(&out.textures_delta);
        let (w, h) = (size.x as usize, size.y as usize);
        px.clear();
        px.resize(w * h, 0xff00ff);
        let t = Instant::now();
        let prims = ctx.tessellate(out.shapes, 1.0);
        let t1 = t.elapsed();
        raster.draw(&mut Target { px: &mut px, w, h }, &prims, 1.0);
        raster.free(&out.textures_delta);
        (px.clone(), w, h, t1, t.elapsed())
    };
    for cmd in script.split(';') {
        let w: Vec<&str> = cmd.split_whitespace().collect();
        let n = |i: usize| w.get(i).and_then(|x| x.parse::<f32>().ok()).unwrap_or(0.0);
        let button = |p: Pos2, button, pressed| Event::PointerButton { pos: p, button, pressed, modifiers: mods };
        let at = pos2(n(1), n(2));
        let mut steps: Vec<Vec<Event>> = Vec::new();
        match w.first().copied().unwrap_or("") {
            "wait" => {
                let end = Instant::now() + Duration::from_millis(n(1) as u64);
                while Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(30));
                    frame(&mut app, size, mods, vec![]);
                }
            }
            "size" => size = vec2(n(1), n(2)),
            "shot" => {
                let (px, x, y, t1, t2) = frame(&mut app, size, mods, vec![]);
                let mut p = tiny_skia::Pixmap::new(x as u32, y as u32).unwrap();
                for (d, s) in p.data_mut().chunks_exact_mut(4).zip(&px) {
                    d.copy_from_slice(&[(s >> 16) as u8, (s >> 8) as u8, *s as u8, 255]);
                }
                p.save_png(w[1]).unwrap();
                eprintln!("{} tessellate {t1:?} draw {:?}", w[1], t2 - t1);
            }
            "move" => steps.push(vec![Event::PointerMoved(at)]),
            "click" | "right" | "double" => {
                let b = if w[0] == "right" { PointerButton::Secondary } else { PointerButton::Primary };
                steps.push(vec![Event::PointerMoved(at)]);
                for _ in 0..if w[0] == "double" { 2 } else { 1 } {
                    steps.push(vec![button(at, b, true)]);
                    steps.push(vec![button(at, b, false)]);
                }
            }
            "drag" => {
                let to = pos2(n(3), n(4));
                steps.push(vec![Event::PointerMoved(at)]);
                steps.push(vec![button(at, PointerButton::Primary, true)]);
                steps.push(vec![Event::PointerMoved(at.lerp(to, 0.5))]);
                steps.push(vec![Event::PointerMoved(to)]);
                steps.push(vec![button(to, PointerButton::Primary, false)]);
            }
            "wheel" => steps.push(vec![Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0.0, n(1)),
                phase: TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: mods,
            }]),
            "key" => {
                let mut k = w[1];
                let mut m = Modifiers::NONE;
                for (name, x) in [("CTRL+", Modifiers::CTRL | Modifiers::COMMAND), ("ALT+", Modifiers::ALT), ("SHIFT+", Modifiers::SHIFT)] {
                    if let Some(r) = k.strip_prefix(name) {
                        k = r;
                        m |= x;
                    }
                }
                let key = egui::Key::from_name(k).expect("key");
                mods = m;
                for pressed in [true, false] {
                    steps.push(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m }]);
                }
            }
            "type" => steps.push(vec![Event::Text(w[1..].join(" "))]),
            "set" => {
                app.core.set(w[1], &w[2..].join(" "));
                app.refresh_style();
            }
            "tab" => app.open_tab(n(1) as usize),
            "monkey" => {
                let mut seed = n(1) as u64 * 2 + 1;
                let first = size;
                for i in 0..n(2) as u32 {
                    if i % 25 == 0 {
                        // Do not stay in one dialog or view for long.
                        app.dialogs.clear();
                        app.summary = false;
                        app.set_compact(i % 200 == 0);
                        size = first;
                        if !app.compact {
                            app.open_tab(app.tabs[seed as usize % app.tabs.len()]);
                        }
                    }
                    let (what, steps, m) = random_input(&mut seed, size);
                    *LAST.lock().unwrap() = format!("{i}: {what}");
                    ALIVE.fetch_add(1, Relaxed);
                    for s in steps {
                        frame(&mut app, size, m, s);
                    }
                    frame(&mut app, size, Modifiers::NONE, vec![]);
                    for c in std::mem::take(&mut app.cmds) {
                        if let super::Cmd::Size(s) = c {
                            size = s;
                        }
                    }
                }
                eprintln!("monkey {} did {} things", n(1), n(2));
            }
            _ => {}
        }
        for s in steps {
            frame(&mut app, size, mods, s);
        }
        mods = Modifiers::NONE;
        frame(&mut app, size, mods, vec![]);
        for c in std::mem::take(&mut app.cmds) {
            if let super::Cmd::Size(s) = c {
                size = s;
            }
        }
    }
    super::desktop::cleanup();
    unsafe { libc::_exit(0) }
}
