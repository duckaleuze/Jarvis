//! Message boxes and small dialogs, shown on top of the window.

use super::core::{Act, Op};
use super::theme::Theme;
use super::widgets::{button_as, button_min, Look};
use super::{desktop, settings, App};
use egui::{vec2, Align, Frame, Id, Key, Label, Layout, Margin, Modal, RichText, ScrollArea, Stroke, Ui};

#[derive(Clone)]
pub enum Yes {
    Act(Act),
    Admin(Act),
    Reset,
}

pub enum Dialog {
    Message(String),
    /// Careful questions start with "Cancel" selected.
    Ask { text: String, yes: Yes, careful: bool, fresh: bool },
    Run { cmd: String, root: bool, fresh: bool },
    Affinity { t: usize, id: u64, name: String, on: Vec<bool> },
    Properties(Vec<(&'static str, String)>),
    Settings(usize),
    Font { all: Vec<String>, filter: String, family: String, points: f32 },
}

impl Dialog {
    pub fn ask(text: String, yes: Yes, careful: bool) -> Self {
        Dialog::Ask { text, yes, careful, fresh: true }
    }

    fn title(&self) -> &'static str {
        match self {
            Dialog::Message(_) | Dialog::Ask { .. } => "Jarvis",
            Dialog::Run { .. } => "Create new task",
            Dialog::Affinity { .. } => "Processor affinity",
            Dialog::Properties(_) => "Properties",
            Dialog::Settings(_) => "Settings",
            Dialog::Font { .. } => "Font",
        }
    }
}

/// Buttons at the bottom right, first one leftmost. Returns the one pressed.
fn buttons(ui: &mut Ui, th: &Theme, names: &[(&str, bool)], focus: Option<usize>, danger: bool) -> Option<usize> {
    ui.add_space(4.0);
    let mut hit = None;
    let size = vec2(ui.available_width(), th.fh + 12.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        for (i, (n, on)) in names.iter().enumerate().rev() {
            let look = match i {
                0 if danger => Look::Danger,
                0 if names.len() > 1 => Look::Main,
                _ => Look::Plain,
            };
            let r = button_as(ui, th, n, *on, 84.0, look);
            if focus == Some(i) {
                r.request_focus();
            }
            if r.clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

impl App {
    pub(super) fn show_dialogs(&mut self, ui: &Ui) {
        if self.dialogs.is_empty() {
            return;
        }
        let mut stack = std::mem::take(&mut self.dialogs);
        let n = stack.len();
        let th = self.theme.clone();
        let screen = ui.max_rect().size();
        // Escape closes an open drop-down first.
        let popup = egui::Popup::is_any_open(ui.ctx());
        let mut i = 0;
        stack.retain_mut(|d| {
            i += 1;
            let top = i == n;
            let frame = Frame::new().fill(th.bg).corner_radius(th.radius(12.0)).stroke(Stroke::new(1.0, super::theme::mix(th.bg, th.text, 0.16)));
            let title = d.title();
            let keep = Modal::new(Id::unique(("dialog", i)))
                .frame(frame)
                .backdrop_color(egui::Color32::from_black_alpha(if th.dark { 130 } else { 80 }))
                .show(ui.ctx(), |ui| {
                    ui.set_max_width((screen.x - 40.0).min(600.0));
                    Frame::new().inner_margin(Margin::symmetric(20, 16)).show(ui, |ui| {
                        ui.label(RichText::new(title).size(th.font.size * 1.3));
                        ui.add_space(4.0);
                        self.dialog(ui, &th, d, screen.y - 130.0)
                    }).inner
                })
                .inner;
            keep && !(top && ui.input(|i| i.key_pressed(Key::Escape)) && !popup)
        });
        let closed = stack.len() < n;
        stack.append(&mut self.dialogs);
        self.dialogs = stack;
        if closed {
            // Give the keyboard back to the list.
            self.ctx.memory_mut(|m| {
                if let Some(f) = m.focused() {
                    m.surrender_focus(f);
                }
            });
            self.ctx.request_repaint();
        }
    }

    /// Returns false when the dialog is done.
    fn dialog(&mut self, ui: &mut Ui, th: &Theme, d: &mut Dialog, max: f32) -> bool {
        let area = || ScrollArea::vertical().max_height(max.max(60.0));
        match d {
            Dialog::Message(s) => {
                ui.add(Label::new(s.as_str()).wrap());
                buttons(ui, th, &[("OK", true)], Some(0), false).is_none()
            }
            Dialog::Ask { text, yes, careful, fresh } => {
                ui.add(Label::new(text.as_str()).wrap());
                let first = std::mem::take(fresh).then_some(*careful as usize);
                match buttons(ui, th, &[("&Yes", true), ("&Cancel", true)], first, *careful) {
                    None => true,
                    Some(0) => {
                        match yes.clone() {
                            Yes::Act(a) => self.perform(a),
                            Yes::Admin(a) => self.need_admin(a),
                            Yes::Reset => {
                                self.core.view.reset();
                                self.core.apply();
                                self.refresh_style();
                            }
                        }
                        false
                    }
                    _ => false,
                }
            }
            Dialog::Run { cmd, root, fresh } => {
                ui.label("Type the name of a program or a command to run it.");
                ui.horizontal(|ui| {
                    ui.label("Open:");
                    let w = (ui.available_width() - 120.0).clamp(100.0, 340.0);
                    let e = ui.add(egui::TextEdit::singleline(cmd).desired_width(w).margin(vec2(6.0, 4.0)));
                    if std::mem::take(fresh) {
                        e.request_focus();
                    }
                    if button_min(ui, th, "&Browse...", true, 84.0).clicked() {
                        desktop::pick_file();
                    }
                });
                ui.checkbox(root, "Create this task with administrator privileges.");
                let some = !cmd.trim().is_empty();
                let enter = some && ui.input(|i| i.key_pressed(Key::Enter));
                match buttons(ui, th, &[("OK", some), ("Cancel", true)], None, false) {
                    Some(1) => false,
                    x if enter || x == Some(0) => {
                        if cfg!(feature = "shots") {
                            eprintln!("not run: {cmd} (root: {root})");
                        } else if let Err(e) = jarvis_core::actions::run(cmd.trim(), *root) {
                            self.message(e);
                        }
                        false
                    }
                    _ => true,
                }
            }
            Dialog::Affinity { t, id, name, on } => {
                ui.add(Label::new(format!("Which processors may run \"{name}\"?")).wrap());
                let mut all = on.iter().all(|x| *x);
                if ui.checkbox(&mut all, "All processors").changed() {
                    on.fill(all);
                }
                let rows = on.len().div_ceil(4).max(4);
                area().show(ui, |ui| {
                    egui::Grid::new("cpus").spacing(vec2(22.0, 7.0)).show(ui, |ui| {
                        for r in 0..rows {
                            for i in (r..on.len()).step_by(rows) {
                                ui.checkbox(&mut on[i], format!("CPU {i}"));
                            }
                            ui.end_row();
                        }
                    });
                });
                match buttons(ui, th, &[("OK", on.iter().any(|x| *x)), ("Cancel", true)], None, false) {
                    None => true,
                    Some(0) => {
                        let v = on.iter().enumerate().filter(|x| *x.1).map(|x| x.0).collect();
                        self.perform(Act { t: *t, id: *id, op: Op::Affinity(v), label: "Changing the affinity".into() });
                        false
                    }
                    _ => false,
                }
            }
            Dialog::Properties(v) => {
                area().show(ui, |ui| {
                    let lw = v.iter().map(|x| th.width(ui.painter(), x.0, &th.font)).fold(0.0, f32::max).ceil();
                    for (a, b) in v.iter() {
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(vec2(lw + 8.0, th.fh), Layout::left_to_right(Align::Min), |ui| {
                                ui.set_min_width(lw + 8.0);
                                ui.add(Label::new(*a).extend());
                            });
                            let b = if b.is_empty() { "\u{2014}" } else { b };
                            ui.add(Label::new(b).wrap().selectable(true));
                        });
                    }
                });
                buttons(ui, th, &[("Close", true)], None, false).is_none()
            }
            Dialog::Settings(page) => {
                let changed = settings::show(self, ui, th, page, max);
                if changed {
                    self.refresh_style();
                }
                match buttons(ui, th, &[("Reset everything", true), ("Close", true)], None, true) {
                    Some(0) => {
                        let s = "Reset all settings, including columns and colors?".to_string();
                        self.dialogs.push(Dialog::ask(s, Yes::Reset, true));
                        true
                    }
                    Some(_) => false,
                    None => true,
                }
            }
            Dialog::Font { all, filter, family, points } => {
                let w = (ui.available_width()).min(360.0);
                ui.set_width(w);
                ui.add(egui::TextEdit::singleline(filter).hint_text("Search fonts").desired_width(w).margin(vec2(6.0, 4.0)));
                let f = filter.to_lowercase();
                let list: Vec<&String> = all.iter().filter(|x| x.to_lowercase().contains(&f)).collect();
                let h = th.fh + 7.0;
                Frame::new().corner_radius(th.radius(8.0)).inner_margin(4.0).fill(th.card).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let s = ScrollArea::vertical().auto_shrink(false).max_height((max - 90.0).clamp(80.0, 260.0));
                    s.show_rows(ui, h, list.len(), |ui, range| {
                        for x in &list[range] {
                            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), egui::Sense::click());
                            if *x == family || resp.hovered() {
                                th.round(ui.painter(), r, 5.0, if *x == family { th.select } else { th.hover });
                            }
                            th.put(ui.painter(), r.shrink2(vec2(8.0, 0.0)), Align::Min, x, &th.font, th.text);
                            if resp.clicked() {
                                *family = x.to_string();
                            }
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.label("Size:");
                    if button_min(ui, th, "\u{2212}", *points > 6.0, 28.0).clicked() {
                        *points -= 1.0;
                    }
                    ui.label(format!("{points} pt"));
                    if button_min(ui, th, "+", *points < 30.0, 28.0).clicked() {
                        *points += 1.0;
                    }
                });
                match buttons(ui, th, &[("OK", !family.is_empty()), ("Cancel", true)], None, false) {
                    Some(0) => {
                        self.core.set("font", &format!("{family},{points}"));
                        self.refresh_style();
                        false
                    }
                    Some(_) => false,
                    None => true,
                }
            }
        }
    }
}
