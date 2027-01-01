//! Contents of the Settings dialog. Every change takes effect at once.

use super::dialogs::Dialog;
use super::presets::PRESETS;
use super::theme::{hex, parse, mix, system_font, Theme};
use super::widgets::{button, button_min, segments, switch};
use super::{fonts, App, IDS, TITLES};
use egui::{pos2, vec2, Align, ComboBox, Grid, Rect, ScrollArea, Sense, Ui};

const PAGES: [&str; 4] = ["General", "Appearance", "Readings", "Graphs"];

fn check(a: &mut App, ui: &mut Ui, text: &str, key: &str, tip: &str) -> bool {
    let mut on = a.core.on(key);
    let mut r = switch(ui, &a.theme, &mut on, text);
    if !tip.is_empty() {
        r = r.on_hover_text(tip);
    }
    if r.changed() {
        a.core.set(key, if on { "1" } else { "0" });
    }
    r.changed()
}

fn combo(a: &mut App, ui: &mut Ui, key: &str, opts: &[(&str, &str)], tip: &str) -> bool {
    let now = a.core.get(key).to_string();
    let text = opts.iter().find(|o| o.1 == now).unwrap_or(&opts[0]).0;
    let w = opts.iter().map(|o| a.theme.width(ui.painter(), o.0, &a.theme.font)).fold(0.0, f32::max) + 40.0;
    let mut new = None;
    let r = ComboBox::from_id_salt(key).selected_text(text).width(w.min(ui.available_width())).truncate().show_ui(ui, |ui| {
        for (t, v) in opts {
            if ui.selectable_label(*v == now, *t).clicked() {
                new = Some(*v);
            }
        }
    });
    if !tip.is_empty() {
        r.response.on_hover_text(tip);
    }
    if let Some(v) = new {
        a.core.set(key, v);
    }
    new.is_some()
}

/// Number with minus and plus buttons; click it to type.
fn spin(a: &mut App, ui: &mut Ui, th: &Theme, key: &str, range: std::ops::RangeInclusive<i64>, step: i64, unit: &str) -> bool {
    let old = a.core.int(key);
    let mut v = old;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if button_min(ui, th, "\u{2212}", v > *range.start(), 28.0).clicked() {
            v -= step;
        }
        let zero = key == "interval";
        let suffix = format!(" {unit}");
        let d = egui::DragValue::new(&mut v)
            .range(range.clone())
            .speed(step as f64 / 4.0)
            .update_while_editing(false)
            .custom_formatter(move |n, _| if zero && n == 0.0 { "Paused".into() } else { format!("{n}{suffix}") })
            .custom_parser(|s| s.chars().filter(char::is_ascii_digit).collect::<String>().parse().ok());
        ui.add_sized(vec2(96.0, th.fh + 10.0), d);
        if button_min(ui, th, "+", v < *range.end(), 28.0).clicked() {
            v += step;
        }
    });
    let v = v.clamp(*range.start(), *range.end());
    if v != old {
        a.core.set(key, &v.to_string());
    }
    v != old
}

/// Colour picker, with a button to go back to the theme's own colour.
fn color(a: &mut App, ui: &mut Ui, th: &Theme, key: &str) -> bool {
    let own = parse(a.core.get(key));
    let gpu = || a.core.perf.pages.iter().find(|p| p.kind == 4).map_or(0, |p| p.vendor);
    let mut c = own.unwrap_or_else(|| match key {
        "accent" => th.accent,
        "heat" => th.heat,
        "color.memory" => th.graph[1],
        "color.disk" => th.graph[2],
        "color.net" => th.graph[3],
        "color.gpu" => th.readable(th.maker(gpu())),
        _ => th.graph[0],
    });
    ui.horizontal(|ui| {
        let r = egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque);
        if r.changed() {
            a.core.set(key, &hex(c));
        }
        let brand = matches!(key, "color.cpu" | "color.gpu");
        let mut reset = false;
        if own.is_some() {
            let r = button_min(ui, th, if brand { "Use brand color" } else { "Use theme color" }, true, 40.0);
            reset = if brand { r.on_hover_text("Red for AMD, green for NVIDIA, blue for Intel") } else { r }.clicked();
            if reset {
                a.core.set(key, "");
            }
        }
        r.changed() || reset
    })
    .inner
}

pub fn show(a: &mut App, ui: &mut Ui, th: &Theme, page: &mut usize, max: f32) -> bool {
    let mut ch = false;
    if let Some(i) = segments(ui, th, &PAGES, *page) {
        *page = i;
    }
    ui.add_space(6.0);
    let h = (max - th.fh * 2.0).clamp(80.0, 430.0);
    // The same size on every page, so that the dialog does not jump.
    ScrollArea::vertical().max_height(h).min_scrolled_height(h).auto_shrink([false, false]).id_salt(*page).show(ui, |ui| {
        Grid::new(PAGES[*page]).num_columns(2).spacing(vec2(18.0, 9.0)).show(ui, |ui| match *page {
            0 => ch |= general(a, ui, th),
            1 => ch |= appearance(a, ui, th),
            2 => ch |= readings(a, ui),
            _ => ch |= graphs(a, ui, th),
        });
    });
    ch
}

fn general(a: &mut App, ui: &mut Ui, th: &Theme) -> bool {
    let mut ch = false;
    ui.label("Update every:");
    ch |= spin(a, ui, th, "interval", 0..=60000, 100, "ms");
    ui.end_row();
    ui.label("Open on:");
    let mut tabs: Vec<(&str, &str)> = TITLES.iter().copied().zip(IDS).collect();
    tabs.push(("Last used page", "last"));
    ch |= combo(a, ui, "start.tab", &tabs, "");
    ui.end_row();
    ui.with_layout(egui::Layout::top_down(Align::Min), |ui| ui.label("Pages:"));
    ch |= tab_list(a, ui, th);
    ui.end_row();
    for (text, key, tip) in [
        ("Ask before ending system processes", "confirm.system", ""),
        ("Ask before ending any process", "confirm.all", ""),
        ("Turn on administrator readings at startup", "admin.auto", ""),
        ("Ask for the password only once for administrator readings", "admin.once", "Ending or changing a system process still asks.\nOnly for the installed version: an AppImage asks every time."),
    ] {
        ui.label("");
        let hit = check(a, ui, text, key, tip);
        if hit && key == "admin.once" && !a.core.on(key) && !cfg!(feature = "shots") {
            jarvis_core::engine::Helper::forget();
        }
        ch |= hit;
        ui.end_row();
    }
    ch
}

/// Which tabs to show, and in what order.
fn tab_list(a: &mut App, ui: &mut Ui, th: &Theme) -> bool {
    let on: Vec<usize> = a.tabs.clone();
    let mut all = on.clone();
    all.extend((0..IDS.len()).filter(|i| !on.contains(i)));
    let mut keep: Vec<bool> = all.iter().map(|i| on.contains(i)).collect();
    let mut moved = None;
    let mut ch = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (n, &t) in all.iter().enumerate() {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(170.0, th.fh + 5.0), Sense::hover());
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(Align::Center)));
                ch |= c.checkbox(&mut keep[n], TITLES[t]).changed();
                for (up, ok) in [(true, n > 0 && n < on.len()), (false, n + 1 < on.len())] {
                    let (r, resp) = ui.allocate_exact_size(vec2(24.0, th.fh + 5.0), if ok { Sense::click() } else { Sense::hover() });
                    if ok && resp.hovered() {
                        th.round(ui.painter(), r, 5.0, th.hover);
                    }
                    let c = if ok { th.text } else { mix(th.bg, th.text, 0.25) };
                    th.chevron(ui.painter(), pos2(r.center().x, r.center().y), vec2(4.0, if up { 2.0 } else { -2.0 }), egui::Stroke::new(1.4, c));
                    if resp.on_hover_text(if up { "Move up" } else { "Move down" }).clicked() {
                        moved = Some((n, if up { n - 1 } else { n + 1 }));
                    }
                }
            });
        }
    });
    if let Some((x, y)) = moved {
        all.swap(x, y);
        ch = true;
    }
    if ch {
        let v: Vec<&str> = all.iter().zip(&keep).filter(|x| *x.1).map(|x| IDS[*x.0]).collect();
        a.core.set("tabs", &if v.is_empty() { "processes".to_string() } else { v.join(",") });
    }
    ch
}

fn appearance(a: &mut App, ui: &mut Ui, th: &Theme) -> bool {
    let mut ch = false;
    ui.label("Theme:");
    let mut themes = vec![("Follow system", "system"), ("Light", "light"), ("Dark", "dark"), ("Desktop colors (KDE)", "desktop")];
    themes.extend(PRESETS.iter().map(|p| (p.name, p.id)));
    ch |= combo(a, ui, "theme", &themes, "");
    ui.end_row();
    ui.label("Row height:");
    ch |= combo(a, ui, "density", &[("Compact", "0"), ("Normal", "1"), ("Comfortable", "2")], "");
    ui.end_row();
    ui.label("Font:");
    ui.horizontal(|ui| {
        let own = a.core.get("font").to_string();
        let mut f = own.split(',');
        let text = if own.is_empty() { "System font".to_string() } else { format!("{} {}", f.next().unwrap_or(""), f.next().unwrap_or("")) };
        if button(ui, th, &text, true).clicked() {
            let (family, px) = if own.is_empty() { system_font() } else { (th.family.clone(), th.font.size) };
            let points = (px * 72.0 / 96.0).round();
            a.dialogs.push(Dialog::Font { all: fonts::families(), filter: String::new(), family, points });
        }
        if button(ui, th, "Use system font", !own.is_empty()).clicked() {
            a.core.set("font", "");
            ch = true;
        }
    });
    ui.end_row();
    ui.label("Accent color:");
    ch |= color(a, ui, th, "accent");
    ui.end_row();
    ui.label("Heat map color:");
    ch |= color(a, ui, th, "heat");
    ui.end_row();
    ui.label("");
    ch |= check(a, ui, "Rounded corners", "corners", "");
    ui.end_row();
    ui.label("");
    ch |= check(a, ui, "Color cells by usage", "heatmap", "");
    ui.end_row();
    ui.label("");
    ch |= check(a, ui, "Group by type", "group.type", "Apps, background processes and system processes.");
    ui.end_row();
    ui.label("");
    ui.weak("Right-click a column title to choose columns, drag titles to\nreorder them, and drag their edges to resize.");
    ui.end_row();
    ch
}

fn readings(a: &mut App, ui: &mut Ui) -> bool {
    let mut ch = false;
    for (label, key, opts, tip) in [
        (
            "Memory of a process:",
            "mem.metric",
            &[
                ("Proportional (PSS): adds up correctly", "pss"),
                ("Private (USS): freed when it ends", "private"),
                ("Resident (RSS): counts shared memory repeatedly", "rss"),
            ][..],
            "Proportional divides memory shared by several processes between them, so totals are right.\nPrivate is closest to what the Windows task manager shows.\nResident is what top shows; adding it up gives too much.",
        ),
        ("Memory in use:", "mem.inuse", &[("Total minus available (same as free)", "kernel"), ("Total minus all cache (same as htop)", "cache")], ""),
        ("Units:", "units", &[("Windows style (1 MB = 1024 KB)", "windows"), ("Binary (1 MiB = 1024 KiB)", "iec"), ("Decimal (1 MB = 1000 kB)", "si")], ""),
        ("CPU of a process:", "cpu.percore", &[("Share of the whole CPU", "0"), ("Share of one core (like top)", "1")], ""),
        ("Network speed:", "net.bits", &[("Bits per second", "1"), ("Bytes per second", "0")], ""),
    ] {
        ui.label(label);
        ch |= combo(a, ui, key, opts, tip);
        ui.end_row();
    }
    for (text, key) in [("Switch between KB, MB and GB in lists", "mem.auto"), ("Show each kernel thread in process lists", "show.kthreads")] {
        ui.label("");
        ch |= check(a, ui, text, key, "");
        ui.end_row();
    }
    ch
}

fn graphs(a: &mut App, ui: &mut Ui, th: &Theme) -> bool {
    let mut ch = false;
    ui.label("Time shown:");
    ch |= spin(a, ui, th, "history", 10..=600, 10, "s");
    ui.end_row();
    ui.label("Line width:");
    ch |= spin(a, ui, th, "graph.width", 1..=4, 1, "px");
    ui.end_row();
    for (text, key) in [
        ("Fill the area below the line", "graph.fill"),
        ("Show grid", "graph.grid"),
        ("Small graphs in the side list", "side.graphs"),
        ("Show virtual disks and network adapters", "show.virtual"),
    ] {
        ui.label("");
        ch |= check(a, ui, text, key, "");
        ui.end_row();
    }
    ui.with_layout(egui::Layout::top_down(Align::Min), |ui| ui.label("Devices and colors:"));
    ui.vertical(|ui| {
        for (text, k) in [("CPU", "cpu"), ("Memory", "memory"), ("Disks", "disk"), ("Network", "net"), ("GPU", "gpu")] {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(110.0, th.fh + 6.0), Sense::hover());
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(r.min, r.size())).layout(egui::Layout::left_to_right(Align::Center)));
                ch |= check(a, &mut c, text, &format!("show.{k}"), "");
                let key = format!("color.{k}");
                ch |= color(a, ui, th, &key);
            });
        }
    });
    ui.end_row();
    ch
}
