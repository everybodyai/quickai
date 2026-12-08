//! Phones on the network (C236, D1 + R2): the Phone tab of Connect an app turns on the door phones come in by
//! (`quickai_runtime::phone_door`) and shows the QR code a phone scans: the address, the key and this computer's name.
//! While it is on, the door passes a phone's requests to the model running here and to the run on each computer
//! QuickAI set up, each through its port here; the window tells it which those are, frame by frame.

use std::time::{Duration, SystemTime};

use eframe::egui;
use quickai_runtime::phone_door::{self, Door, DoorTarget};

use super::icons::{self, Icon};
use super::theme;
use super::App;
use crate::events::ServerState;

/// What the window keeps of the door.
#[derive(Default)]
pub struct Phones {
    door: Option<Door>,
    /// Why it could not be opened (the port is taken), until the person tries again.
    failed: Option<String>,
    /// The key is shown in words (it is hidden until Show is clicked).
    key_shown: bool,
    /// The QR code of the link last drawn, kept so that it is not made again each frame.
    code: Option<(String, qrcode::QrCode)>,
    /// Connect an app shows its Phone tab (chosen last), not its App tab.
    pub(super) tab: bool,
}

impl App {
    /// Opens or closes the door as the settings say, and tells it which engines run now. Each frame.
    pub(super) fn poll_phones(&mut self) {
        let (on, key, port) = self.stored.phones();
        if !on || key.is_none() {
            if let Some(door) = self.phones.door.take() {
                door.close();
            }
            return;
        }
        if self.phones.door.is_none() && self.phones.failed.is_none() {
            let key = key.unwrap_or_default();
            match Door::open(
                port,
                &key,
                &phone_door::computer_name(),
                quickai_core::VERSION,
            ) {
                Ok(door) => self.phones.door = Some(door),
                Err(_) => {
                    self.phones.failed = Some(format!(
                        "Port {port} is taken by another program, so phones cannot connect. Close that program, then turn this on again."
                    ));
                }
            }
        }
        let targets = self.door_targets();
        if let Some(door) = &self.phones.door {
            door.set_targets(targets);
        }
    }

    /// The engines a phone reaches now: the one running here (or attached on another computer, through its tunnel),
    /// and the run on each computer QuickAI set up.
    fn door_targets(&self) -> Vec<DoorTarget> {
        let mut targets = Vec::new();
        if self.session.state() == ServerState::Running && self.engine_chats() {
            if let Some(port) = self.session.port() {
                let through = self.remote.tunnel.is_some();
                targets.push(DoorTarget {
                    computer: if through {
                        self.remote_label()
                    } else {
                        phone_door::computer_name()
                    },
                    through,
                    port,
                    engine: self.engine.clone(),
                });
            }
        }
        targets.extend(self.setup_door_targets());
        targets
    }

    /// Whether the engine in use here serves the chat API a phone speaks (ComfyUI does not).
    pub(super) fn engine_chats(&self) -> bool {
        self.engine_doc()
            .is_some_and(|e| e.doc.provides.apis.iter().any(|a| a == "openai.chat"))
    }

    /// Turns phones on or off: a first turn on makes the key, which is kept from then on.
    fn set_phones_on(&mut self, on: bool) {
        let (_, key, port) = self.stored.phones();
        let key = key.unwrap_or_else(phone_door::new_key);
        let mut stored = self.settings_now();
        stored.set_phones(on, &key, port);
        self.write_settings(&stored);
        self.stored = stored;
        self.phones.failed = None;
        self.phones.code = None;
    }

    /// A new key: every phone that had the old one is shut out, and scans the code again.
    fn new_phone_key(&mut self) {
        let (on, _, port) = self.stored.phones();
        let mut stored = self.settings_now();
        stored.set_phones(on, &phone_door::new_key(), port);
        self.write_settings(&stored);
        self.stored = stored;
        if let Some(door) = self.phones.door.take() {
            door.close();
        }
        self.phones.code = None;
        self.phones.key_shown = false;
    }

    /// Connect an app's two tabs, App and Phone; `true` when Phone is the one chosen.
    pub(super) fn connect_tabs(&mut self, ui: &mut egui::Ui) -> bool {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if tab(ui, "App", !self.phones.tab)
                .on_hover_text("An app on this computer, or one that works with OpenAI's API")
                .clicked()
            {
                self.phones.tab = false;
            }
            if tab(ui, "Phone", self.phones.tab)
                .on_hover_text("A phone with QuickAI, on this computer's network")
                .clicked()
            {
                self.phones.tab = true;
            }
        });
        ui.add_space(6.0);
        self.phones.tab
    }

    /// The Phone tab of Connect an app, in the panel: the switch, and once it is on, the code above its words.
    pub(super) fn show_phone_tab(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette();
        let (mut on, key, _) = self.stored.phones();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Let phones connect").color(p.text))
                .on_hover_text("Phones with QuickAI on this computer's network");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::switch(ui, &mut on, true).clicked() {
                    self.set_phones_on(on);
                }
            });
        });
        if !on {
            ui.label(theme::muted(
                "A phone with QuickAI scans a code here, and chats with the models this computer runs, also those it \
                 runs on your other computers. Off until you turn it on.",
            ));
            return;
        }
        if let Some(failed) = &self.phones.failed {
            ui.label(egui::RichText::new(failed).color(p.bad));
            return;
        }
        let (Some(door), Some(key)) = (&self.phones.door, key) else {
            return;
        };
        let Some(ip) = phone_door::lan_address() else {
            ui.label(theme::muted(
                "This computer is on no network a phone could reach it by. Connect it to your Wi-Fi or network.",
            ));
            return;
        };
        let address = format!("{ip}:{}", door.port());
        let link = phone_door::link(&address, &key, &phone_door::computer_name());
        if self.phones.code.as_ref().is_none_or(|(l, _)| *l != link) {
            self.phones.code = qrcode::QrCode::new(link.as_bytes())
                .ok()
                .map(|code| (link.clone(), code));
        }
        let phones = door.phones();
        // the door works on threads of its own: the line under the code says who came in, and since when, without
        // waiting for the pointer to move
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        ui.add_space(8.0);
        let details = |app: &mut App, ui: &mut egui::Ui| {
            ui.label(
                theme::muted("Scan it with QuickAI on the phone (Computers › Scan a code), or with its camera.")
                    .small(),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Address").color(p.muted).small());
                ui.label(
                    egui::RichText::new(&address)
                        .monospace()
                        .small()
                        .color(p.text),
                );
                icons::copy_button(ui, "address", &format!("http://{address}"));
            });
            let new_key = |app: &mut App, ui: &mut egui::Ui| {
                if ui
                    .link(egui::RichText::new("New key").small())
                    .on_hover_text(
                        "Every phone that connected is shut out, and scans the code again.",
                    )
                    .clicked()
                {
                    app.new_phone_key();
                }
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Key").color(p.muted).small());
                if app.phones.key_shown {
                    ui.label(egui::RichText::new(&key).monospace().small().color(p.text));
                    icons::copy_button(ui, "key", &key);
                } else {
                    ui.label(
                        egui::RichText::new("••••••••")
                            .monospace()
                            .small()
                            .color(p.text),
                    );
                    if ui.link(egui::RichText::new("Show").small()).clicked() {
                        app.phones.key_shown = true;
                    }
                    ui.label(theme::muted("·").small());
                    new_key(app, ui);
                }
            });
            if app.phones.key_shown {
                new_key(app, ui);
            }
        };
        if let Some((_, code)) = &self.phones.code {
            ui.vertical_centered(|ui| draw_code(ui, code, 150.0));
        }
        ui.add_space(6.0);
        details(self, ui);
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let (rect, mark) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            icons::paint(ui.painter(), rect.shrink(1.0), Icon::Info, p.faint);
            let words = match phones.as_slice() {
                [] => "No phone has connected yet.".to_string(),
                [(name, at)] => format!("1 phone connected · {name}, {}", ago(*at)),
                [(name, at), ..] => {
                    format!("{} phones connected · {name}, {}", phones.len(), ago(*at))
                }
            };
            let more = "A phone reaches this computer on your network, with the key. If it cannot, this computer's \
                        firewall may keep it out: allow QuickAI on private networks. The door speaks plain HTTP, as \
                        model servers do: the key keeps other devices out, it does not hide what is said.";
            mark.on_hover_text(more);
            ui.label(theme::muted(&words)).on_hover_text(more);
        });
    }
}

/// One of Connect an app's two tabs: its word in a small box, lit when it is the one chosen (as the example's languages
/// are, a size larger).
fn tab(ui: &mut egui::Ui, words: &str, on: bool) -> egui::Response {
    let p = theme::palette();
    let font = egui::FontId::proportional(13.0);
    let color = if on { p.accent_text } else { p.muted };
    let galley = ui.painter().layout_no_wrap(words.to_string(), font, color);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + 20.0, 26.0),
        egui::Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        if on {
            ui.painter().rect(
                rect,
                6.0,
                p.accent_soft,
                egui::Stroke::new(1.0, p.accent_text.gamma_multiply(0.4)),
                egui::StrokeKind::Inside,
            );
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 6.0, p.raised_hover);
        }
        let ink = if response.hovered() && !on {
            p.text
        } else {
            color
        };
        ui.painter()
            .galley(rect.center() - galley.size() / 2.0, galley, ink);
    }
    response
}

/// The QR code, dark on white with its quiet border, `size` points wide.
fn draw_code(ui: &mut egui::Ui, code: &qrcode::QrCode, size: f32) {
    let width = code.width();
    let colors = code.to_colors();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, egui::Color32::WHITE);
    let quiet = 3.0;
    let cell = size / (width as f32 + 2.0 * quiet);
    for (i, color) in colors.iter().enumerate() {
        if *color == qrcode::Color::Dark {
            let (x, y) = ((i % width) as f32, (i / width) as f32);
            let min = rect.min + egui::vec2((x + quiet) * cell, (y + quiet) * cell);
            painter.rect_filled(
                egui::Rect::from_min_size(min, egui::vec2(cell + 0.3, cell + 0.3)),
                0.0,
                egui::Color32::BLACK,
            );
        }
    }
}

/// When, in words (`just now`, `5 minutes ago`).
fn ago(at: SystemTime) -> String {
    let secs = SystemTime::now()
        .duration_since(at)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    match secs {
        0..=59 => "just now".to_string(),
        60..=119 => "a minute ago".to_string(),
        120..=3599 => format!("{} minutes ago", secs / 60),
        3600..=7199 => "an hour ago".to_string(),
        7200..=86399 => format!("{} hours ago", secs / 3600),
        _ => format!("{} days ago", secs / 86400),
    }
}
