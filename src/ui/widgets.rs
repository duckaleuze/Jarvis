//! Buttons, menu rows and scroll bars.

use super::theme::{mix, mnemonic_galley, mnemonic_key, Theme};
use egui::{pos2, vec2, Align, Id, Key, Modifiers, Popup, Rect, Response, Sense, Stroke, Ui};

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Plain,
    /// The likely choice.
    Main,
    /// Ends or deletes something.
    Danger,
}

pub fn button(ui: &mut Ui, th: &Theme, text: &str, on: bool) -> Response {
    button_as(ui, th, text, on, 84.0, Look::Plain)
}

pub fn button_min(ui: &mut Ui, th: &Theme, text: &str, on: bool, min: f32) -> Response {
    button_as(ui, th, text, on, min, Look::Plain)
}

pub fn button_as(ui: &mut Ui, th: &Theme, text: &str, on: bool, min: f32, look: Look) -> Response {
    let red = th.danger;
    let base = match look {
        Look::Plain => mix(th.bg, th.text, 0.08),
        Look::Main => th.accent,
        Look::Danger => mix(th.bg, red, if th.dark { 0.20 } else { 0.12 }),
    };
    let ink = match look {
        Look::Plain => th.text,
        Look::Main => th.on_accent,
        Look::Danger => red,
    };
    let (base, ink) = if on { (base, ink) } else { (mix(th.bg, th.text, 0.04), mix(th.bg, th.text, 0.35)) };
    let g = mnemonic_galley(ui.painter(), text, &th.font, ink);
    let pad = if min > 60.0 { 28.0 } else { 14.0 };
    let size = vec2((g.size().x + pad).max(min).round(), th.fh + 12.0);
    let (r, resp) = ui.allocate_exact_size(size, if on { Sense::click() } else { Sense::hover() });
    let lift = match (on && resp.is_pointer_button_down_on(), on && resp.hovered()) {
        (true, _) => 0.20,
        (_, true) => 0.10,
        _ => 0.0,
    };
    th.round(ui.painter(), r, 7.0, mix(base, th.text, lift));
    if on && resp.has_focus() {
        th.outline(ui.painter(), r, 7.0, if look == Look::Main { th.text } else { th.accent });
    }
    ui.painter().galley(r.center() - g.size() / 2.0, g, ink);
    if on && alt(ui, text) {
        ui.memory_mut(|m| m.request_focus(resp.id));
        return fake_click(resp);
    }
    resp
}

/// Square button with one of our own icons.
pub fn icon_button(ui: &mut Ui, th: &Theme, icon: &str, tip: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(th.fh + 12.0, th.fh + 12.0), Sense::click());
    if resp.hovered() || resp.has_focus() {
        th.round(ui.painter(), r, 7.0, mix(th.bg, th.text, 0.08));
    }
    let i = Rect::from_center_size(r.center(), vec2(16.0, 16.0));
    super::icons::line_icon(ui.painter(), i, icon, if resp.hovered() { th.text } else { th.dim });
    resp.on_hover_text(tip)
}

/// A row of choices of which one is active. Returns the newly chosen one.
pub fn segments(ui: &mut Ui, th: &Theme, names: &[&str], now: usize) -> Option<usize> {
    let w: Vec<f32> = names.iter().map(|n| (th.width(ui.painter(), n, &th.font) + 22.0).round()).collect();
    let (r, _) = ui.allocate_exact_size(vec2(w.iter().sum::<f32>() + 6.0, th.fh + 12.0), Sense::hover());
    th.round(ui.painter(), r, 8.0, mix(th.bg, th.text, 0.07));
    let mut x = r.min.x + 3.0;
    let mut hit = None;
    for (i, n) in names.iter().enumerate() {
        let c = Rect::from_min_size(pos2(x, r.min.y + 3.0), vec2(w[i], r.height() - 6.0));
        x += w[i];
        let resp = ui.interact(c, ui.scope_id().with(("segment", *n)), Sense::click());
        if i == now {
            th.round(ui.painter(), c, 6.0, mix(th.bg, th.accent, if th.dark { 0.36 } else { 0.24 }));
        }
        if resp.has_focus() {
            th.outline(ui.painter(), c, 6.0, th.accent);
        }
        let ink = if i == now || resp.hovered() { th.text } else { th.dim };
        th.put(ui.painter(), c, Align::Center, n, &th.font, ink);
        if resp.clicked() && i != now {
            hit = Some(i);
        }
    }
    hit
}

/// On/off switch with a label.
pub fn switch(ui: &mut Ui, th: &Theme, on: &mut bool, text: &str) -> Response {
    let g = mnemonic_galley(ui.painter(), text, &th.font, th.text);
    let (w, h) = (32.0, 18.0);
    let (r, mut resp) = ui.allocate_exact_size(vec2(w + 10.0 + g.size().x, th.fh + 6.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let p = ui.painter();
    let b = Rect::from_min_size(pos2(r.min.x, (r.center().y - h / 2.0).round()), vec2(w, h));
    let c = if *on { th.accent } else { mix(th.bg, th.text, if resp.hovered() { 0.30 } else { 0.22 }) };
    th.round(p, b, h / 2.0, c);
    let x = if *on { b.max.x - h / 2.0 } else { b.min.x + h / 2.0 };
    let knob = Rect::from_center_size(pos2(x, b.center().y), vec2(h - 7.0, h - 7.0));
    th.round(p, knob, knob.width() / 2.0, if *on { th.on_accent } else { th.text });
    if resp.has_focus() {
        th.outline(p, b.expand(2.0), h / 2.0 + 2.0, th.accent);
    }
    p.galley(pos2(b.max.x + 10.0, r.center().y - g.size().y / 2.0), g, th.text);
    resp
}

fn alt(ui: &Ui, text: &str) -> bool {
    mnemonic_key(text).is_some_and(|k| ui.input_mut(|i| i.consume_key(Modifiers::ALT, k)))
}

fn fake_click(mut r: Response) -> Response {
    r.flags |= egui::response::Flags::FAKE_PRIMARY_CLICKED;
    r
}

/// Text that acts as a button. `arrow` adds a round chevron: 1 up, -1 down.
pub fn link(ui: &mut Ui, th: &Theme, text: &str, arrow: i32) -> Response {
    let g = mnemonic_galley(ui.painter(), text, &th.font, th.section);
    let w = g.size().x + if arrow != 0 { 34.0 } else { 12.0 };
    let (r, resp) = ui.allocate_exact_size(vec2(w, th.fh + 10.0), Sense::click());
    let p = ui.painter();
    let mut x = 6.0;
    if arrow != 0 {
        let c = pos2(r.min.x + 15.0, r.center().y);
        p.circle_stroke(c, 8.0, Stroke::new(1.0, if resp.hovered() { th.accent } else { th.dim }));
        th.chevron(p, c, vec2(3.5, arrow as f32 * 2.0), Stroke::new(1.5, th.text));
        x = 28.0;
    }
    let col = if resp.hovered() { th.text } else { th.section };
    let g = if resp.hovered() { mnemonic_galley(p, text, &th.font, col) } else { g };
    p.galley(pos2(r.min.x + x, r.center().y - g.size().y / 2.0), g, col);
    if resp.has_focus() {
        th.outline(p, r.shrink(1.0), 6.0, th.accent);
    }
    if alt(ui, text) {
        return fake_click(resp);
    }
    resp
}

pub struct Item<'a> {
    pub text: &'a str,
    pub on: bool,
    pub check: Option<bool>,
    pub key: &'a str,
    pub sub: bool,
}

/// Draws one row of a menu.
pub fn row(ui: &mut Ui, th: &Theme, m: Item) -> Response {
    ui.spacing_mut().item_spacing.y = 0.0;
    let col = if m.on { th.text } else { mix(th.bg, th.text, 0.38) };
    let g = mnemonic_galley(ui.painter(), m.text, &th.font, col);
    let kw = if m.key.is_empty() { 0.0 } else { th.width(ui.painter(), m.key, &th.font) + 24.0 };
    let want = vec2(30.0 + g.size().x + kw + 28.0, th.fh + 11.0);
    let (r, resp) = ui.allocate_at_least(want, if m.on { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let open = m.sub && Popup::is_id_open(ui.ctx(), egui::containers::menu::SubMenu::id_from_widget_id(resp.id));
    if m.on && (resp.hovered() || resp.has_focus() || open) {
        th.round(p, r, 6.0, mix(th.bg, th.accent, if th.dark { 0.28 } else { 0.18 }));
    }
    if m.check == Some(true) {
        let c = pos2(r.min.x + 14.0, r.center().y);
        p.line(vec![c + vec2(-4.0, 0.0), c + vec2(-1.2, 3.0), c + vec2(4.5, -3.5)], Stroke::new(1.6, th.accent));
    }
    p.galley(pos2(r.min.x + 28.0, r.center().y - g.size().y / 2.0), g, col);
    th.put(p, r.with_max_x(r.max.x - 14.0), Align::Max, m.key, &th.font, th.dim);
    if m.sub {
        th.chevron(p, pos2(r.max.x - 12.0, r.center().y), vec2(1.8, 3.5), Stroke::new(1.3, col));
    }
    resp
}

/// Menu row with a letter key. Returns true when chosen.
pub fn item(ui: &mut Ui, th: &Theme, text: &str, on: bool, check: Option<bool>, key: &str) -> bool {
    let r = row(ui, th, Item { text, on, check, key, sub: false });
    let hit = on && mnemonic_key(text).is_some_and(|k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k)));
    if hit {
        ui.close();
    }
    r.clicked() || hit
}

pub fn act(ui: &mut Ui, th: &Theme, text: &str, on: bool) -> bool {
    item(ui, th, text, on, None, "")
}

pub fn separator(ui: &mut Ui, th: &Theme) {
    let (r, _) = ui.allocate_at_least(vec2(10.0, 7.0), Sense::hover());
    th.fill(ui.painter(), Rect::from_min_max(pos2(r.min.x + 28.0, r.center().y), pos2(r.max.x - 4.0, r.center().y + 1.0)), th.line);
}

pub const BAR: f32 = 12.0;

/// Scroll bar for hand drawn lists. `pos` counts in pixels.
pub fn scroll_bar(ui: &Ui, th: &Theme, id: Id, r: Rect, vertical: bool, total: f32, page: f32, pos: &mut f32) {
    let max = (total - page).max(0.0);
    *pos = pos.clamp(0.0, max);
    if max <= 0.0 {
        return;
    }
    let p = ui.painter();
    let len = if vertical { r.height() } else { r.width() };
    let size = (len * page / total).max(24.0).min(len);
    let resp = ui.interact(r, id, Sense::CLICK | Sense::DRAG);
    if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()) {
        let at = if vertical { at.y - r.min.y } else { at.x - r.min.x };
        let top = *pos / max * (len - size);
        // Remember where the handle was grabbed; elsewhere it jumps there.
        // Asked first: egui has one lock, and `data_mut` holds it. Asking inside
        // would wait for ourselves forever.
        let pressed = resp.contains_pointer() && ui.input(|i| i.pointer.any_pressed());
        let grab = ui.data_mut(|d| {
            if pressed {
                let g = if at >= top && at < top + size { at - top } else { size / 2.0 };
                d.insert_temp(id, g);
            }
            d.get_temp::<f32>(id).unwrap_or(size / 2.0)
        });
        *pos = ((at - grab) / (len - size).max(1.0) * max).clamp(0.0, max);
    }
    let top = *pos / max * (len - size);
    let h = if vertical {
        Rect::from_min_size(r.min + vec2(3.0, top), vec2(6.0, size))
    } else {
        Rect::from_min_size(r.min + vec2(top, 3.0), vec2(size, 6.0))
    };
    let f = if resp.is_pointer_button_down_on() { 0.45 } else if resp.hovered() { 0.34 } else { 0.17 };
    th.round(p, h, 3.0, mix(th.bg, th.text, f));
}

pub fn key(ui: &Ui, k: Key) -> bool {
    ui.input_mut(|i| i.consume_key(Modifiers::NONE, k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, RawInput};

    /// Dragging a scroll bar moves the list, and does not lock up.
    #[test]
    fn scroll_bar_drags() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let ctx = egui::Context::default();
            let mut pos = 0.0;
            let mut frame = |events: Vec<Event>| {
                let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(100.0, 100.0));
                let input = RawInput { screen_rect: Some(screen), events, ..Default::default() };
                let _ = ctx.run_ui(input, |ui| {
                    let r = Rect::from_min_size(pos2(80.0, 0.0), vec2(BAR, 100.0));
                    scroll_bar(ui, &Theme::default(), Id::unique("bar"), r, true, 1000.0, 100.0, &mut pos);
                });
            };
            let button = |y: f32, pressed| Event::PointerButton {
                pos: pos2(85.0, y),
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos2(85.0, 5.0))]);
            frame(vec![button(5.0, true)]);
            frame(vec![Event::PointerMoved(pos2(85.0, 60.0))]);
            frame(vec![button(60.0, false)]);
            let _ = tx.send(pos);
        });
        let pos = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the scroll bar locked up");
        assert!(pos > 300.0, "{pos}");
    }
}
