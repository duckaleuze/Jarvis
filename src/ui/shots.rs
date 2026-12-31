//! Runs the interface without a window, for testing. Commands in JARVIS_SCRIPT,
//! separated by semicolons: wait MS; size W H; shot FILE; move X Y; click X Y;
//! right X Y; double X Y; drag X Y X Y; wheel DY; key [CTRL+|ALT+|SHIFT+]NAME;
//! type TEXT; set KEY VALUE; tab N

use super::core::{self, Core};
use super::raster::Target;
use super::shell::prepare;
use egui::{pos2, vec2, Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, TouchPhase};
use std::time::{Duration, Instant};

pub fn run(c: Core) {
    jarvis_core::engine::start(core::wake);
    super::desktop::claim_instance();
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
