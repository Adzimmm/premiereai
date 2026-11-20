//! Adzim panel (VideoKraf, fork-only, not in upstream FilmCraft): a chat with Adzim, the AI assistant that
//! edits this project. The panel has no AI in it. The assistant ("the brain") is a separate
//! program that talks to FilmCraft through the token-protected control channel
//! (`--control <port>`, `FILMCRAFT_CONTROL_TOKEN`), the same channel it uses to edit:
//!
//! - `adzim.inbox`  {}                       -> `{"messages": [{"id", "text", "t"}]}`: the editor's messages
//!   not yet taken, then cleared (each message is handed out once)
//! - `adzim.reply`  {"text"}                 -> adds the assistant's answer to the chat
//! - `adzim.status` {"busy"?, "line"?}       -> the status line under the title ("Sedang buat: …")
//! - `adzim.history` {}                      -> the whole chat, for a brain that restarted
//! - `adzim.settings` {"brain"?}             -> `{"brain": "claude"|"chatgpt"}`: which brain the editor picked in
//!   the panel (the brain program reads it before each message; it may also set it, e.g. the choice it saved)
//!
//! Nothing here opens a network port of its own, so only a program holding the control token can
//! read or answer the chat. Automation ids: `adzim.input`, `adzim.send`.

use egui::{Align, Color32, Layout, Rect, RichText, vec2};
use serde_json::{Value, json};

use crate::FilmcraftApp;

/// Chat lines kept in memory (oldest dropped first).
const MAX_LINES: usize = 200;
/// Longest message accepted from the editor or the brain (characters).
const MAX_CHARS: usize = 8000;

#[derive(Clone, Debug)]
pub struct Line {
    pub id: u64,
    pub from_editor: bool,
    pub text: String,
    /// Seconds since the Unix epoch.
    pub t: f64,
}

/// The chat state, kept on the app (not in the project file).
#[derive(Debug, Default)]
pub struct Chat {
    pub lines: Vec<Line>,
    /// Ids of the editor's messages the brain has not taken yet.
    pending: Vec<u64>,
    next_id: u64,
    draft: String,
    pub busy: bool,
    pub status: String,
    /// When the brain last called the control channel (seconds since the epoch), 0 = never.
    last_contact: f64,
    /// The brain the editor picked: "claude" (Claude Code) or "chatgpt" (Codex). Empty = claude.
    pub brain: String,
}

/// The brains the panel offers: (id, label).
pub const BRAINS: [(&str, &str); 2] = [("claude", "Claude"), ("chatgpt", "ChatGPT")];

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn clip(s: &str) -> String {
    s.trim().chars().take(MAX_CHARS).collect()
}

impl Chat {
    fn push(&mut self, from_editor: bool, text: String) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.lines.push(Line { id, from_editor, text, t: now() });
        if self.lines.len() > MAX_LINES {
            let drop = self.lines.len() - MAX_LINES;
            self.lines.drain(..drop);
        }
        id
    }

    pub fn brain_id(&self) -> &str {
        if self.brain.is_empty() { "claude" } else { &self.brain }
    }

    fn brain_label(&self) -> &'static str {
        BRAINS.iter().find(|(id, _)| *id == self.brain_id()).map_or("Claude", |(_, l)| *l)
    }

    fn brain_connected(&self) -> bool {
        self.last_contact > 0.0 && now() - self.last_contact < 15.0
    }

    /// One control request for the panel (`adzim.*`), or None when the method is not ours.
    pub fn control(&mut self, method: &str, p: &Value) -> Option<Result<Value, String>> {
        let r = match method {
            "adzim.inbox" => {
                let ids = std::mem::take(&mut self.pending);
                let messages: Vec<Value> = self
                    .lines
                    .iter()
                    .filter(|l| ids.contains(&l.id))
                    .map(|l| json!({"id": l.id, "text": l.text, "t": l.t}))
                    .collect();
                if !messages.is_empty() {
                    self.busy = true;
                }
                Ok(json!({ "messages": messages }))
            }
            "adzim.reply" => match p.get("text").and_then(Value::as_str).map(clip) {
                Some(text) if !text.is_empty() => {
                    let id = self.push(false, text);
                    if p.get("done").and_then(Value::as_bool).unwrap_or(true) {
                        self.busy = false;
                        self.status.clear();
                    }
                    Ok(json!({ "id": id }))
                }
                _ => Err("adzim.reply needs a non-empty `text`".to_string()),
            },
            "adzim.status" => {
                if let Some(b) = p.get("busy").and_then(Value::as_bool) {
                    self.busy = b;
                }
                if let Some(l) = p.get("line").and_then(Value::as_str) {
                    self.status = l.chars().take(200).collect();
                }
                Ok(Value::Null)
            }
            "adzim.settings" => {
                if let Some(b) = p.get("brain").and_then(Value::as_str) {
                    if !BRAINS.iter().any(|(id, _)| *id == b) {
                        return Some(Err(format!("unknown brain `{b}` (claude, chatgpt)")));
                    }
                    self.brain = b.to_string();
                }
                Ok(json!({ "brain": self.brain_id() }))
            }
            "adzim.history" => Ok(json!({
                "messages": self.lines.iter().map(|l| json!({
                    "id": l.id, "from": if l.from_editor { "editor" } else { "ai" }, "text": l.text, "t": l.t
                })).collect::<Vec<_>>()
            })),
            _ => return None,
        };
        self.last_contact = now();
        Some(r)
    }
}

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let t = app.tokens;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 8.0))));
    let ui = &mut child;
    let chat = &mut app.adzim;

    // title and status
    ui.horizontal(|ui| {
        ui.label(RichText::new("Adzim").strong().color(t.accent).size(15.0));
        let (dot, words) = if chat.busy {
            (t.accent, if chat.status.is_empty() { "Sedang buat…".to_string() } else { chat.status.clone() })
        } else if chat.brain_connected() {
            (Color32::from_rgb(0x3f, 0xb9, 0x50), format!("{} · Sedia", chat.brain_label()))
        } else {
            (t.text_faint, "Otak AI belum bersambung".to_string())
        };
        ui.label(RichText::new("●").color(dot));
        ui.label(RichText::new(words).color(t.text_dim));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let before = chat.brain_id().to_string();
            let mut pick = before.clone();
            egui::ComboBox::from_id_salt("adzim-brain")
                .selected_text(format!("Otak: {}", chat.brain_label()))
                .show_ui(ui, |ui| {
                    for (id, label) in BRAINS {
                        ui.selectable_value(&mut pick, id.to_string(), label);
                    }
                });
            if pick != before {
                chat.brain = pick;
            }
        });
    });
    ui.separator();

    // the conversation
    let input_h = 74.0;
    let list_h = (ui.available_height() - input_h).max(40.0);
    egui::ScrollArea::vertical()
        .id_salt("adzim-chat-scroll")
        .max_height(list_h)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            if chat.lines.is_empty() {
                ui.add_space(12.0);
                ui.label(RichText::new("Taip apa yang awak nak buat pada video ni.").color(t.text_faint));
            }
            for l in &chat.lines {
                let layout = if l.from_editor { Layout::top_down(Align::Max) } else { Layout::top_down(Align::Min) };
                ui.with_layout(layout, |ui| {
                    let who = if l.from_editor { "Awak" } else { "Adzim" };
                    ui.label(RichText::new(who).small().color(if l.from_editor { t.text_dim } else { t.accent }));
                    egui::Frame::new()
                        .fill(if l.from_editor { t.row_selected } else { t.field_bg })
                        .corner_radius(8.0)
                        .inner_margin(egui::Margin::symmetric(9, 6))
                        .show(ui, |ui| {
                            ui.set_max_width(ui.available_width() * 0.85);
                            ui.label(RichText::new(&l.text).color(t.text));
                        });
                });
                ui.add_space(6.0);
            }
        });

    // the input
    ui.separator();
    let mut send = false;
    ui.horizontal(|ui| {
        let edit = ui.add_sized(
            [ui.available_width() - 70.0, 48.0],
            egui::TextEdit::multiline(&mut chat.draft).id_salt("adzim-input").hint_text("Tulis kepada Adzim…  (Enter hantar, Shift+Enter baris baru)"),
        );
        if edit.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift) {
            // the Enter itself already went into the text: take it out again
            if chat.draft.ends_with('\n') {
                chat.draft.pop();
            }
            send = true;
        }
        let btn = ui.add_enabled(!chat.draft.trim().is_empty(), egui::Button::new("Hantar"));
        if btn.clicked() {
            send = true;
        }
        app.auto.add_response("adzim.input", &edit, "Adzim input");
        app.auto.add_response("adzim.send", &btn, "Hantar");
    });
    let chat = &mut app.adzim;
    if send {
        let text = clip(&chat.draft);
        if !text.is_empty() {
            let id = chat.push(true, text);
            chat.pending.push(id);
            chat.draft.clear();
        }
    }
    // the brain's answers arrive through the control channel: keep drawing while waiting
    if chat.busy || !chat.pending.is_empty() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
}
