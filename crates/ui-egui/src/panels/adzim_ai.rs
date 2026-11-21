//! Adzim panel (VideoKraf, fork-only, not in upstream FilmCraft): a chat with Adzim, the AI assistant that
//! edits this project. The panel has no AI in it. The assistant ("the brain") is a separate program that talks
//! to VideoKraf through the token-protected control channel (`--control <port>`, `FILMCRAFT_CONTROL_TOKEN`),
//! the same channel it uses to edit:
//!
//! - `adzim.inbox`   {}                 -> `{"messages": [{"id", "text", "files", "t"}]}`: the editor's messages not
//!   yet taken (with the media they attached as references), then cleared (each one is handed out once)
//! - `adzim.reply`   {"text"}           -> adds the assistant's answer to the chat
//! - `adzim.status`  {"busy"?, "line"?} -> the status line under the name ("Sedang buat: …")
//! - `adzim.history` {}                 -> the whole chat, for a brain that restarted
//! - `adzim.settings` {"brain"?}        -> `{"brain": "claude"|"chatgpt"}`: the brain the editor picked
//! - `adzim.attach`  {"paths": [...]}   -> references for the message being written, as "+" or a drop
//!
//! References: the "+" button (any media: pictures, video, sound, documents) or files dropped on the panel
//! (`app/input.rs` hands a drop over the panel here instead of importing it). Nothing here opens a network
//! port of its own, so only a program holding the control token can read or answer the chat.
//! Automation ids: `adzim.input`, `adzim.send`, `adzim.attach`, `adzim.brain.<id>`.

use egui::{Align, Align2, Color32, CornerRadius, Key, Layout, Margin, Modifiers, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::icons::{self, Icon};
use crate::theme::Tokens;

/// Chat lines kept in memory (oldest dropped first).
const MAX_LINES: usize = 200;
/// Longest message accepted from the editor or the brain (characters).
const MAX_CHARS: usize = 8000;
/// Files attached to one message at most.
const MAX_FILES: usize = 10;
/// Lines the input grows to before it scrolls.
const INPUT_MAX_LINES: usize = 6;
/// What the "+" button offers (a drop on the panel takes any file).
const REF_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "tif", "tiff", "bmp", "svg", "psd", "mp4", "mov", "m4v", "mkv", "webm", "avi", "mxf",
    "mts", "mp3", "wav", "m4a", "aac", "flac", "ogg", "aif", "aiff", "pdf", "txt", "md", "srt", "vtt", "docx", "pptx", "key", "pages", "fcproj",
];
/// Starting points shown in an empty chat (a click puts it in the input).
const SUGGESTIONS: &[&str] = &["Buang jeda senyap", "Tambah tajuk di awal", "Potong 5 saat pertama", "Buat sari kata"];

#[derive(Clone, Debug)]
pub struct Line {
    pub id: u64,
    pub from_editor: bool,
    pub text: String,
    /// Media the editor attached as references (absolute paths on this Mac).
    pub files: Vec<String>,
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
    /// References attached to the message being written.
    attachments: Vec<String>,
    pub busy: bool,
    pub status: String,
    /// When the brain last called the control channel (seconds since the epoch), 0 = never.
    last_contact: f64,
    /// The brain the editor picked: "claude" (Claude Code) or "chatgpt" (Codex). Empty = claude.
    pub brain: String,
    /// Where the panel was last drawn and in which frame (a drop over it attaches instead of importing).
    rect: Option<Rect>,
    shown_frame: u64,
    /// Files are being dragged over the panel (drawn as a drop target).
    pub drop_hover: bool,
    input_focused: bool,
    /// The composer's height as last drawn: the conversation gets the rest of the panel (responsive to its size).
    composer_h: f32,
}

/// The brains the panel offers: (id, label).
pub const BRAINS: [(&str, &str); 2] = [("claude", "Claude"), ("chatgpt", "ChatGPT")];

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn clip(s: &str) -> String {
    s.trim().chars().take(MAX_CHARS).collect()
}

fn file_name(p: &str) -> String {
    std::path::Path::new(p).file_name().map_or_else(|| p.to_string(), |n| n.to_string_lossy().into_owned())
}

/// The icon for a reference, from its extension.
fn kind_icon(p: &str) -> Icon {
    let ext = std::path::Path::new(p).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "tif" | "tiff" | "bmp" | "svg" | "psd" => Icon::Image,
        "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "mxf" | "mts" => Icon::Film,
        "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "aif" | "aiff" => Icon::Audio,
        _ => Icon::NewItem,
    }
}

fn short(name: &str, n: usize) -> String {
    if name.chars().count() <= n { name.to_string() } else { format!("{}…", name.chars().take(n - 1).collect::<String>()) }
}

impl Chat {
    fn push(&mut self, from_editor: bool, text: String, files: Vec<String>) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.lines.push(Line { id, from_editor, text, files, t: now() });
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

    /// References for the message being written (existing files only, each once, at most [`MAX_FILES`]).
    pub fn attach(&mut self, paths: impl IntoIterator<Item = String>) {
        for p in paths {
            if self.attachments.len() < MAX_FILES && !self.attachments.contains(&p) && std::path::Path::new(&p).exists() {
                self.attachments.push(p);
            }
        }
    }

    /// Whether a drop at `p` (window points) lands on the panel, drawn in this frame or the one before.
    pub fn wants_drop(&self, ctx: &egui::Context, p: Pos2) -> bool {
        self.rect.is_some_and(|r| r.contains(p)) && ctx.cumulative_frame_nr() <= self.shown_frame + 2
    }

    fn send(&mut self) {
        let mut text = clip(&self.draft);
        let files = std::mem::take(&mut self.attachments);
        if text.is_empty() && files.is_empty() {
            return;
        }
        if text.is_empty() {
            text = "Ini rujukan.".to_string();
        }
        let id = self.push(true, text, files);
        self.pending.push(id);
        self.draft.clear();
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
                    .map(|l| json!({"id": l.id, "text": l.text, "files": l.files, "t": l.t}))
                    .collect();
                if !messages.is_empty() {
                    self.busy = true;
                }
                Ok(json!({ "messages": messages }))
            }
            "adzim.reply" => match p.get("text").and_then(Value::as_str).map(clip) {
                Some(text) if !text.is_empty() => {
                    let id = self.push(false, text, Vec::new());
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
            // the same as "+" or a drop: references for the message being written (automation, tests)
            "adzim.attach" => {
                let paths: Vec<String> = p.get("paths").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                self.attach(paths);
                return Some(Ok(json!({ "attached": self.attachments })));
            }
            "adzim.history" => Ok(json!({
                "messages": self.lines.iter().map(|l| json!({
                    "id": l.id, "from": if l.from_editor { "editor" } else { "ai" }, "text": l.text, "files": l.files, "t": l.t
                })).collect::<Vec<_>>()
            })),
            _ => return None,
        };
        self.last_contact = now();
        Some(r)
    }
}

/// Adzim's round mark: the accent disc with an "A".
fn avatar(p: &egui::Painter, center: Pos2, r: f32, t: &Tokens) {
    p.circle_filled(center, r, t.accent);
    p.text(center, Align2::CENTER_CENTER, "A", Tokens::semibold(r * 1.05), Color32::WHITE);
}

/// A reference chip: its kind's icon and its name; `remove` draws a ✕ and returns its click.
fn chip(ui: &mut egui::Ui, t: &Tokens, path: &str, remove: bool) -> bool {
    let name = short(&file_name(path), 24);
    let g = ui.painter().layout_no_wrap(name, Tokens::ui(11.5), t.text);
    let w = g.size().x + 30.0 + if remove { 18.0 } else { 0.0 };
    let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 12.0, t.control_well);
    p.rect_stroke(r, 12.0, Stroke::new(1.0, t.field_border), StrokeKind::Inside);
    icons::paint(p, Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(13.0, 13.0)), kind_icon(path), t.accent_hover);
    p.galley(pos2(r.min.x + 24.0, r.center().y - g.size().y / 2.0), g, t.text);
    resp.on_hover_text(path);
    if remove {
        let x = Rect::from_center_size(pos2(r.max.x - 12.0, r.center().y), vec2(16.0, 16.0));
        let xr = ui.interact(x, ui.scope_id().with(("adzim-chip-x", path)), Sense::click());
        if xr.hovered() {
            ui.painter().circle_filled(x.center(), 8.0, t.hover);
        }
        icons::paint(ui.painter(), x.shrink(3.0), Icon::Close, t.text_dim);
        return xr.clicked();
    }
    false
}

/// A round icon button (the "+" and the send arrow).
fn round_button(ui: &mut egui::Ui, id: &str, icon: Icon, size: f32, fill: Option<Color32>, fg: Color32, t: &Tokens, enabled: bool) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let resp = ui.interact(r, ui.scope_id().with(id), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let bg = match fill {
        Some(c) if enabled => if resp.hovered() { t.accent_hover } else { c },
        Some(_) => t.control_well,
        None => if resp.hovered() && enabled { t.hover } else { Color32::TRANSPARENT },
    };
    p.circle_filled(r.center(), size / 2.0, bg);
    if fill.is_none() {
        p.circle_stroke(r.center(), size / 2.0 - 0.5, Stroke::new(1.0, t.field_border));
    }
    icons::paint(p, Rect::from_center_size(r.center(), vec2(size * 0.5, size * 0.5)), icon, if enabled { fg } else { t.text_faint });
    resp
}

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let t = app.tokens;
    let frame_nr = ui.ctx().cumulative_frame_nr();
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(12.0, 10.0))));
    let ui = &mut child;
    let mut want_pick = false;
    let (mut edit_resp, mut send_resp, mut add_resp) = (None, None, None);
    let chat = &mut app.adzim;
    chat.rect = Some(rect);
    chat.shown_frame = frame_nr;

    // ---- header: the mark, the name, the status, the brain switch
    let width = ui.available_width();
    let seg: Vec<(&str, &str, std::sync::Arc<egui::Galley>)> =
        BRAINS.iter().map(|(id, l)| (*id, *l, ui.painter().layout_no_wrap((*l).to_string(), Tokens::semibold(11.5), Color32::WHITE))).collect();
    let seg_w: f32 = seg.iter().map(|(_, _, g)| g.size().x + 20.0).sum();
    // responsive: when the name, the status and the switch don't fit on one row, the switch goes under them
    let stacked = width < seg_w + 190.0;
    let (block, _) = ui.allocate_exact_size(vec2(width, if stacked { 76.0 } else { 44.0 }), Sense::hover());
    let head = Rect::from_min_size(block.min, vec2(width, 44.0));
    avatar(ui.painter(), pos2(head.min.x + 17.0, head.center().y), 17.0, &t);
    let (dot, words) = if chat.busy {
        (t.accent_hover, if chat.status.is_empty() { "Sedang buat…".to_string() } else { chat.status.clone() })
    } else if chat.brain_connected() {
        (Color32::from_rgb(0x3f, 0xd0, 0x8a), format!("{} · Sedia", chat.brain_label()))
    } else {
        (t.text_faint, "Otak AI belum bersambung".to_string())
    };
    // the brain switch: one pill, the picked half filled; right of the name, or under it when stacked
    let pill = if stacked {
        Rect::from_min_size(pos2(head.min.x, head.max.y + 4.0), vec2(seg_w + 4.0, 26.0))
    } else {
        Rect::from_min_size(pos2(head.max.x - seg_w - 4.0, head.center().y - 13.0), vec2(seg_w + 4.0, 26.0))
    };
    ui.painter().rect_filled(pill, 13.0, t.control_well);
    ui.painter().rect_stroke(pill, 13.0, Stroke::new(1.0, t.field_border), StrokeKind::Inside);
    let mut x = pill.min.x + 2.0;
    let current = chat.brain_id().to_string();
    for (id, label, g) in seg {
        let r = Rect::from_min_size(pos2(x, pill.min.y + 2.0), vec2(g.size().x + 20.0, 22.0));
        let resp = ui.interact(r, ui.scope_id().with(("adzim-brain", id)), Sense::click()).on_hover_text(format!("Otak Adzim: {label}"));
        let on = current == id;
        if on {
            ui.painter().rect_filled(r, 11.0, t.accent);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 11.0, t.hover);
        }
        ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, r.center().y - g.size().y / 2.0), g, if on { Color32::WHITE } else { t.text_dim });
        app.auto.add_response(&format!("adzim.brain.{id}"), &resp, label);
        if resp.clicked() {
            chat.brain = id.to_string();
        }
        x = r.max.x;
    }
    let text_x = head.min.x + 42.0;
    let clip_r = Rect::from_min_max(pos2(text_x, head.min.y), pos2(if stacked { head.max.x } else { pill.min.x - 8.0 }, head.max.y));
    let pc = ui.painter().with_clip_rect(clip_r);
    pc.text(pos2(text_x, head.center().y - 8.0), Align2::LEFT_CENTER, "Adzim", Tokens::semibold(14.5), t.text);
    pc.circle_filled(pos2(text_x + 4.0, head.center().y + 9.0), 3.5, dot);
    pc.text(pos2(text_x + 13.0, head.center().y + 9.0), Align2::LEFT_CENTER, words, Tokens::ui(11.5), t.text_dim);
    ui.add_space(6.0);
    let sep_y = ui.cursor().min.y;
    ui.painter().hline(block.min.x..=block.max.x, sep_y, Stroke::new(1.0, t.separator));
    ui.add_space(4.0);

    // ---- the composer's height first, so the conversation takes the rest (the input never sinks below the panel)
    let lines = chat.draft.split('\n').count().clamp(1, INPUT_MAX_LINES);
    let row_h = 18.0;
    let input_h = lines as f32 * row_h + 10.0;
    let chips_h = if chat.attachments.is_empty() { 0.0 } else { 30.0 };
    // the composer as measured last frame (it grows with wrapped lines and references); a first guess before that
    let composer_h = if chat.composer_h > 0.0 { chat.composer_h } else { input_h.max(32.0) + chips_h + 18.0 };
    let list_h = (ui.available_height() - composer_h - 10.0).max(48.0);
    let roomy = list_h > 230.0;

    // ---- the conversation
    egui::ScrollArea::vertical()
        .id_salt("adzim-chat-scroll")
        .max_height(list_h)
        .min_scrolled_height(list_h)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            let full = ui.available_width();
            let bubble_w = (full * if full < 320.0 { 0.9 } else { 0.8 } - 30.0).max(80.0);
            if chat.lines.is_empty() && !chat.busy {
                // a welcome, with a few things to start from (the big mark only when there is room)
                ui.add_space((list_h * 0.06).min(24.0));
                ui.vertical_centered(|ui| {
                    if roomy {
                        let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                        avatar(ui.painter(), r.center(), 28.0, &t);
                        ui.add_space(10.0);
                    }
                    ui.label(RichText::new("Hai, saya Adzim").font(Tokens::semibold(16.0)).color(t.text));
                    ui.add_space(2.0);
                    ui.label(RichText::new("Beritahu apa nak buat pada video ni,\natau lampirkan gambar, video atau audio sebagai rujukan.").font(Tokens::ui(12.0)).color(t.text_dim));
                    ui.add_space(14.0);
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for s in SUGGESTIONS {
                        let b = egui::Button::new(RichText::new(*s).font(Tokens::ui(12.0)).color(t.text)).fill(t.control_well).stroke(Stroke::new(1.0, t.field_border)).corner_radius(14.0);
                        if ui.add(b).clicked() {
                            chat.draft = (*s).to_string();
                        }
                    }
                });
            }
            for l in &chat.lines {
                let layout = if l.from_editor { Layout::right_to_left(Align::Min) } else { Layout::left_to_right(Align::Min) };
                ui.with_layout(layout, |ui| {
                    if !l.from_editor {
                        let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        avatar(ui.painter(), r.center(), 11.0, &t);
                        ui.add_space(4.0);
                    }
                    let fill = if l.from_editor { t.accent.gamma_multiply(0.32) } else { t.control_well };
                    let radius = if l.from_editor { CornerRadius { nw: 14, ne: 4, sw: 14, se: 14 } } else { CornerRadius { nw: 4, ne: 14, sw: 14, se: 14 } };
                    egui::Frame::new().fill(fill).corner_radius(radius).inner_margin(Margin::symmetric(11, 8)).show(ui, |ui| {
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.set_max_width(bubble_w);
                            ui.label(RichText::new(&l.text).font(Tokens::ui(13.0)).color(t.text));
                            if !l.files.is_empty() {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                                    for f in &l.files {
                                        chip(ui, &t, f, false);
                                    }
                                });
                            }
                        });
                    });
                });
                ui.add_space(8.0);
            }
            if chat.busy {
                // Adzim at work: three breathing dots and what it is doing
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                    avatar(ui.painter(), r.center(), 11.0, &t);
                    ui.add_space(4.0);
                    egui::Frame::new().fill(t.control_well).corner_radius(CornerRadius { nw: 4, ne: 14, sw: 14, se: 14 }).inner_margin(Margin::symmetric(11, 8)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let tm = ui.input(|i| i.time);
                            let (r, _) = ui.allocate_exact_size(vec2(26.0, 14.0), Sense::hover());
                            for k in 0..3 {
                                let a = 0.3 + 0.7 * ((tm * 5.0 - k as f64 * 0.8).sin().max(0.0) as f32);
                                ui.painter().circle_filled(pos2(r.min.x + 5.0 + k as f32 * 8.0, r.center().y), 3.0, t.accent_hover.gamma_multiply(a));
                            }
                            let s = if chat.status.is_empty() { "Sedang berfikir…" } else { chat.status.as_str() };
                            ui.label(RichText::new(s).font(Tokens::ui(12.0)).color(t.text_dim));
                        });
                    });
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            }
        });

    // ---- the composer: references, "+", the input (grows, then scrolls), send
    ui.add_space(8.0);
    let focus_stroke = if chat.input_focused { t.accent } else { t.field_border };
    // plain Enter sends; Shift+Enter is a new line (taken before the input sees it)
    let mut send = chat.input_focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    let composer = egui::Frame::new().fill(t.field_bg).stroke(Stroke::new(1.0, focus_stroke)).corner_radius(14.0).inner_margin(Margin::symmetric(8, 7)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if !chat.attachments.is_empty() {
            let mut gone = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for (k, f) in chat.attachments.iter().enumerate() {
                    if chip(ui, &t, f, true) {
                        gone = Some(k);
                    }
                }
            });
            if let Some(k) = gone {
                chat.attachments.remove(k);
            }
            ui.add_space(4.0);
        }
        // "+" and send sit at the bottom of the input, however tall it grows
        ui.with_layout(Layout::left_to_right(Align::Max), |ui| {
            let add = round_button(ui, "adzim-attach", Icon::Plus, 28.0, None, t.text, &t, true).on_hover_text("Tambah rujukan: gambar, video, audio atau dokumen (atau seret fail ke sini)");
            if add.clicked() {
                want_pick = true;
            }
            add_resp = Some(add);
            let gap = ui.spacing().item_spacing.x;
            let edit_w = (ui.available_width() - 30.0 - 2.0 * gap - 2.0).max(40.0);
            // a fixed width for the input, so the send button always stays inside the panel
            let r = ui
                .allocate_ui_with_layout(vec2(edit_w, INPUT_MAX_LINES as f32 * row_h + 10.0), Layout::top_down(Align::Min), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("adzim-input-scroll")
                        .max_height(INPUT_MAX_LINES as f32 * row_h + 10.0)
                        .max_width(edit_w)
                        .auto_shrink([true, true])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            ui.add(
                        egui::TextEdit::multiline(&mut chat.draft)
                            .id_salt("adzim-input")
                            .frame(egui::Frame::NONE)
                            .font(Tokens::ui(13.0))
                            .text_color(t.text)
                            .desired_rows(lines)
                            .desired_width(edit_w)
                            .hint_text("Tulis kepada Adzim…  (Shift+Enter baris baru)"),
                            )
                        })
                        .inner
                })
                .inner;
            chat.input_focused = r.has_focus();
            edit_resp = Some(r);
            let can_send = !chat.draft.trim().is_empty() || !chat.attachments.is_empty();
            let s = round_button(ui, "adzim-send", Icon::ArrowUp, 30.0, Some(t.accent), Color32::WHITE, &t, can_send).on_hover_text("Hantar (Enter)");
            if s.clicked() {
                send = true;
            }
            send_resp = Some(s);
        });
    });
    let measured = composer.response.rect.height();
    if (measured - chat.composer_h).abs() > 0.5 {
        chat.composer_h = measured;
        ui.ctx().request_repaint();
    }
    if send {
        chat.send();
    }

    // ---- files dragged over the panel: it is the drop target (app/input.rs attaches them on drop)
    if chat.drop_hover {
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("adzim-drop")));
        let r = rect.shrink(4.0);
        p.rect_filled(r, 12.0, t.panel_bg.gamma_multiply(0.92));
        p.rect_stroke(r, 12.0, Stroke::new(2.0, t.accent), StrokeKind::Inside);
        icons::paint(&p, Rect::from_center_size(r.center() - vec2(0.0, 18.0), vec2(26.0, 26.0)), Icon::Plus, t.accent_hover);
        p.text(r.center() + vec2(0.0, 14.0), Align2::CENTER_CENTER, "Lepaskan untuk lampirkan sebagai rujukan", Tokens::semibold(13.0), t.text);
        ui.ctx().request_repaint();
    }

    if let Some(r) = &edit_resp {
        app.auto.add_response("adzim.input", r, "Adzim input");
    }
    if let Some(r) = &send_resp {
        app.auto.add_response("adzim.send", r, "Hantar");
    }
    if let Some(r) = &add_resp {
        app.auto.add_response("adzim.attach", r, "Tambah rujukan");
    }
    if want_pick {
        app.pick_ui(crate::native_dialogs::FileDialog::open_files(REF_EXTS), |app, paths| app.adzim.attach(paths));
    }
    // the brain's answers arrive through the control channel: keep drawing while waiting
    if app.adzim.busy || !app.adzim.pending.is_empty() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
}
