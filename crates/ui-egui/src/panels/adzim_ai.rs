//! Adzim panel (VideoKraf, fork-only, not in upstream FilmCraft): a chat with Adzim, the AI assistant that
//! edits this project. The panel has no AI in it. The assistant ("the brain") is a separate program that talks
//! to VideoKraf through the token-protected control channel (`--control <port>`, `FILMCRAFT_CONTROL_TOKEN`),
//! the same channel it uses to edit:
//!
//! - `adzim.inbox`   {}                 -> `{"messages": [{"id", "text", "files", "t"}]}`: the editor's messages not
//!   yet taken (with the media they attached as references), then cleared (each one is handed out once)
//! - `adzim.reply`   {"text"}           -> adds the assistant's answer to the chat
//! - `adzim.status`  {"busy"?, "line"?} -> the status line under the name ("Working: …")
//! - `adzim.history` {}                 -> the whole chat, for a brain that restarted
//! - `adzim.settings` {"brain"?, "model"?, "effort"?, "catalog"?} -> `{"brain", "model", "effort"}`: the brain the
//!   editor picked and its model and effort ("" = the brain's default). The brain program sends `catalog`, the models
//!   and effort levels each brain offers (`{"claude": [{"id", "label", "efforts": [...]}], "chatgpt": [...]}`), so
//!   the lists stay current without a new VideoKraf
//! - `adzim.attach`  {"paths": [...]}   -> references for the message being written, as "+" or a drop
//! - `adzim.usage`   {"brain", "windows": [{"label", "used" 0..1, "resets" epoch s}], "context": {"used", "limit"},
//!   "plan"?, "updated"?} -> the brain's plan usage, drawn as the small ring in the header (the fullest window);
//!   a click on the ring opens the details with a Refresh button, which `adzim.settings` reports once as `"refresh"`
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
const SUGGESTIONS: &[&str] = &["Remove silent pauses", "Add a title at the start", "Cut the first 5 seconds", "Make subtitles"];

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
    /// What each brain offers (from the brain program), and the editor's pick per brain ("" = its default).
    catalog: std::collections::HashMap<String, Vec<ModelOpt>>,
    model: std::collections::HashMap<String, String>,
    effort: std::collections::HashMap<String, String>,
    /// Each brain's plan usage (the header's ring).
    usage: std::collections::HashMap<String, Usage>,
    /// The usage details are open (a click on the ring); Refresh was pressed and the brain has not seen it yet.
    usage_open: bool,
    refresh: bool,
}

/// One model a brain offers, as the brain program reports it (`adzim.settings` "catalog").
#[derive(Clone, Debug, Default)]
pub struct ModelOpt {
    pub id: String,
    pub label: String,
    pub efforts: Vec<String>,
}

/// One usage window of a brain's plan (a 5-hour or 7-day limit): how much is used and when it resets.
#[derive(Clone, Debug, Default)]
pub struct UsageWindow {
    pub label: String,
    pub used: f32,
    pub resets: Option<f64>,
}

/// A brain's plan usage as the brain program last reported it (`adzim.usage`).
#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub windows: Vec<UsageWindow>,
    pub ctx_used: u64,
    pub ctx_limit: u64,
    pub plan: String,
    pub updated: f64,
}

impl Usage {
    fn from_json(p: &Value) -> Self {
        let windows = p
            .get("windows")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|w| UsageWindow {
                        label: w.get("label").and_then(Value::as_str).unwrap_or("limit").to_string(),
                        used: w.get("used").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0) as f32,
                        resets: w.get("resets").and_then(Value::as_f64),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let ctx = p.get("context");
        Usage {
            windows,
            ctx_used: ctx.and_then(|c| c.get("used")).and_then(Value::as_u64).unwrap_or(0),
            ctx_limit: ctx.and_then(|c| c.get("limit")).and_then(Value::as_u64).unwrap_or(0),
            plan: p.get("plan").and_then(Value::as_str).unwrap_or("").to_string(),
            updated: p.get("updated").and_then(Value::as_f64).unwrap_or_else(now),
        }
    }

    /// What the ring shows: the fullest plan window (the one that will stop work first), else the context in use.
    fn fraction(&self) -> Option<f32> {
        if let Some(w) = self.windows.iter().map(|w| w.used).reduce(f32::max) {
            return Some(w);
        }
        (self.ctx_limit > 0).then(|| (self.ctx_used as f32 / self.ctx_limit as f32).clamp(0.0, 1.0))
    }
}

/// "in 3 h 20 min", "in 2 d 4 h" from now to `at` (epoch seconds).
fn until(at: f64) -> String {
    let s = (at - now()).max(0.0) as u64;
    let (d, h, m) = (s / 86_400, (s % 86_400) / 3600, (s % 3600) / 60);
    if d > 0 { format!("in {d} d {h} h") } else if h > 0 { format!("in {h} h {m} min") } else { format!("in {m} min") }
}

/// 31k, 1.2M tokens.
fn tokens(n: u64) -> String {
    if n >= 1_000_000 { format!("{:.1}M", n as f64 / 1e6) } else if n >= 1000 { format!("{}k", n / 1000) } else { n.to_string() }
}

/// The usage ring's colour: calm, then a warning, then red as the limit nears.
fn usage_colour(f: f32) -> Color32 {
    if f >= 0.85 { Color32::from_rgb(0xff, 0x4d, 0x5e) } else if f >= 0.6 { Color32::from_rgb(0xff, 0xb3, 0x40) } else { Color32::from_rgb(0x3f, 0xd0, 0x8a) }
}

/// The small ring: a track and the used part drawn clockwise from the top.
fn ring(p: &egui::Painter, c: Pos2, r: f32, f: Option<f32>, t: &Tokens) {
    p.circle_stroke(c, r, Stroke::new(2.5, t.field_border));
    let Some(f) = f.filter(|f| *f > 0.0) else { return };
    let n = (48.0 * f).ceil().max(2.0) as usize;
    let pts: Vec<Pos2> = (0..=n)
        .map(|k| {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * f * k as f32 / n as f32;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(2.5, usage_colour(f))));
}

/// An effort level in the editor's words.
fn effort_label(e: &str) -> &str {
    match e {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra high",
        "max" => "Max",
        other => other,
    }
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

    fn model_id(&self) -> String {
        self.model.get(self.brain_id()).cloned().unwrap_or_default()
    }

    fn effort_id(&self) -> String {
        self.effort.get(self.brain_id()).cloned().unwrap_or_default()
    }

    /// The models of the brain picked now.
    fn models(&self) -> &[ModelOpt] {
        self.catalog.get(self.brain_id()).map_or(&[], Vec::as_slice)
    }

    /// The effort levels of the model picked now (its brain's first model while none is picked).
    fn efforts(&self) -> Vec<String> {
        let m = self.model_id();
        self.models().iter().find(|o| o.id == m).or_else(|| self.models().first()).map(|o| o.efforts.clone()).unwrap_or_default()
    }

    fn set_model(&mut self, id: String) {
        let b = self.brain_id().to_string();
        self.model.insert(b.clone(), id);
        // an effort the new model doesn't have goes back to the default
        let e = self.effort_id();
        if !e.is_empty() && !self.efforts().contains(&e) {
            self.effort.insert(b, String::new());
        }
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
            text = "(references attached)".to_string();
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
                if let Some(c) = p.get("catalog").and_then(Value::as_object) {
                    for (brain, list) in c {
                        let models = list
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|m| {
                                        let id = m.get("id")?.as_str()?.to_string();
                                        let label = m.get("label").and_then(Value::as_str).unwrap_or(&id).to_string();
                                        let efforts = m.get("efforts").and_then(Value::as_array).map(|e| e.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                                        Some(ModelOpt { id, label, efforts })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        self.catalog.insert(brain.clone(), models);
                    }
                }
                if let Some(m) = p.get("model").and_then(Value::as_str) {
                    self.set_model(m.to_string());
                }
                if let Some(e) = p.get("effort").and_then(Value::as_str) {
                    let b = self.brain_id().to_string();
                    self.effort.insert(b, e.to_string());
                }
                // every brain's picks too, so the brain program saves a change made while another brain was on
                let picks: serde_json::Map<String, Value> = BRAINS
                    .iter()
                    .map(|(b, _)| {
                        let m = self.model.get(*b).cloned().unwrap_or_default();
                        let e = self.effort.get(*b).cloned().unwrap_or_default();
                        ((*b).to_string(), json!({ "model": m, "effort": e }))
                    })
                    .collect();
                // a Refresh pressed in the usage details, handed to the brain program once
                let refresh = std::mem::take(&mut self.refresh);
                Ok(json!({ "brain": self.brain_id(), "model": self.model_id(), "effort": self.effort_id(), "picks": picks, "refresh": refresh }))
            }
            "adzim.usage" => {
                let Some(b) = p.get("brain").and_then(Value::as_str).filter(|b| BRAINS.iter().any(|(id, _)| id == b)) else {
                    return Some(Err("adzim.usage needs `brain` (claude, chatgpt)".to_string()));
                };
                self.usage.insert(b.to_string(), Usage::from_json(p));
                Ok(Value::Null)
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
        (t.accent_hover, if chat.status.is_empty() { "Working…".to_string() } else { chat.status.clone() })
    } else if chat.brain_connected() {
        (Color32::from_rgb(0x3f, 0xd0, 0x8a), format!("{} · Ready", chat.brain_label()))
    } else {
        (t.text_faint, "AI brain not connected".to_string())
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
        let resp = ui.interact(r, ui.scope_id().with(("adzim-brain", id)), Sense::click()).on_hover_text(format!("Adzim's brain: {label}"));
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
    // the plan's usage: a small ring and its %, left of the switch (at the right of the name row when stacked)
    let usage = chat.usage.get(chat.brain_id()).cloned();
    let frac = usage.as_ref().and_then(Usage::fraction);
    let pct = frac.map_or("–".to_string(), |f| format!("{:.0}%", f * 100.0));
    let pg = ui.painter().layout_no_wrap(pct, Tokens::semibold(11.0), frac.map_or(t.text_faint, usage_colour));
    let ring_w = 16.0 + 4.0 + pg.size().x;
    let ring_right = if stacked { head.max.x } else { pill.min.x - 10.0 };
    let ring_r = Rect::from_min_size(pos2(ring_right - ring_w, head.center().y - 9.0), vec2(ring_w, 18.0));
    ring(ui.painter(), pos2(ring_r.min.x + 8.0, ring_r.center().y), 7.0, frac, &t);
    ui.painter().galley(pos2(ring_r.min.x + 20.0, ring_r.center().y - pg.size().y / 2.0), pg, t.text);
    let brain_name = chat.brain_label();
    let ring_resp = ui.interact(ring_r.expand(3.0), ui.scope_id().with("adzim-usage"), Sense::click());
    if ring_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let opened_now = ring_resp.clicked() && !chat.usage_open;
    if ring_resp.clicked() {
        chat.usage_open = !chat.usage_open;
    }
    app.auto.add_response("adzim.usage", &ring_resp, "Usage");
    // the hover details, while the card is closed
    if !chat.usage_open { ring_resp.on_hover_ui(|ui| {
        ui.label(RichText::new(format!("{brain_name} usage")).font(Tokens::semibold(12.5)));
        match &usage {
            None => {
                ui.label(format!("Shows after the first message with {brain_name}."));
            }
            Some(u) => {
                for w in &u.windows {
                    let reset = w.resets.map_or(String::new(), |r| format!(" · resets {}", until(r)));
                    ui.label(RichText::new(format!("{} limit: {:.0}% used{reset}", w.label, w.used * 100.0)).color(usage_colour(w.used)));
                }
                if u.ctx_limit > 0 {
                    ui.label(format!("Context: {} of {} tokens", tokens(u.ctx_used), tokens(u.ctx_limit)));
                }
                if !u.plan.is_empty() {
                    ui.label(format!("Plan: {}", u.plan));
                }
                let ago = ((now() - u.updated).max(0.0) / 60.0).round() as u64;
                ui.label(RichText::new(if ago == 0 { "Updated just now".to_string() } else { format!("Updated {ago} min ago") }).color(t.text_faint));
            }
        }
        ui.label(RichText::new("Click for details").color(t.text_faint));
    }); }
    // the details: a card under the ring with a bar per limit, the context, the plan and Refresh
    let mut refresh_resp = None;
    if chat.usage_open {
        let area = egui::Area::new(egui::Id::unique("adzim-usage-card"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2((ring_r.max.x - 250.0).max(rect.min.x + 6.0), ring_r.max.y + 8.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).corner_radius(12.0).inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.set_width(236.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{brain_name} usage")).font(Tokens::semibold(13.0)).color(t.text));
                        if let Some(plan) = usage.as_ref().map(|u| u.plan.clone()).filter(|p| !p.is_empty()) {
                            ui.label(RichText::new(plan).font(Tokens::ui(11.0)).color(t.text_dim));
                        }
                    });
                    ui.add_space(6.0);
                    // one bar: its label and %, the bar, and a line under it
                    let bar = |ui: &mut egui::Ui, label: &str, f: f32, note: String, colour: Color32| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).font(Tokens::ui(12.0)).color(t.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(format!("{:.0}%", f * 100.0)).font(Tokens::semibold(12.0)).color(colour));
                            });
                        });
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
                        ui.painter().rect_filled(r, 3.0, t.control_well);
                        ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * f.clamp(0.0, 1.0), r.height())), 3.0, colour);
                        ui.label(RichText::new(note).font(Tokens::ui(11.0)).color(t.text_dim));
                        ui.add_space(6.0);
                    };
                    match &usage {
                        None => {
                            ui.label(RichText::new(format!("Shows after the first message with {brain_name}, or press Refresh.")).font(Tokens::ui(12.0)).color(t.text_dim));
                            ui.add_space(6.0);
                        }
                        Some(u) => {
                            for w in &u.windows {
                                let note = w.resets.map_or(String::new(), |r| format!("Resets {}", until(r)));
                                bar(ui, &format!("{} limit", w.label), w.used, note, usage_colour(w.used));
                            }
                            if u.ctx_limit > 0 {
                                let f = u.ctx_used as f32 / u.ctx_limit as f32;
                                bar(ui, "Context", f, format!("{} of {} tokens", tokens(u.ctx_used), tokens(u.ctx_limit)), t.accent_hover);
                            }
                            let ago = ((now() - u.updated).max(0.0) / 60.0).round() as u64;
                            ui.label(RichText::new(if ago == 0 { "Updated just now".to_string() } else { format!("Updated {ago} min ago") }).font(Tokens::ui(11.0)).color(t.text_faint));
                        }
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let waiting = chat.refresh || chat.busy;
                        let b = ui.add_enabled(!waiting, egui::Button::new(RichText::new(if waiting { "Refreshing…" } else { "Refresh" }).font(Tokens::ui(12.0))).corner_radius(8.0));
                        let tip = if chat.brain_id() == "claude" { "Asks Claude for its current limits (one tiny request)" } else { "Reads ChatGPT's current limits (no request)" };
                        let b = b.on_hover_text(tip);
                        let pressed = b.clicked();
                        refresh_resp = Some(b);
                        if pressed {
                            chat.refresh = true;
                            chat.busy = true;
                            chat.status = "Refreshing usage…".to_string();
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new("Close").font(Tokens::ui(12.0))).frame(false)).clicked() {
                                chat.usage_open = false;
                            }
                        });
                    });
                });
            });
        // a click elsewhere (by where it was, never the click that opened it), or Escape, closes it
        let at = ui.input(|i| if i.pointer.any_click() { i.pointer.interact_pos() } else { None });
        let outside = !opened_now && at.is_some_and(|p| !area.response.rect.contains(p) && !ring_r.expand(3.0).contains(p));
        if outside || ui.input(|i| i.key_pressed(Key::Escape)) {
            chat.usage_open = false;
        }
    }
    if let Some(r) = &refresh_resp {
        app.auto.add_response("adzim.usage.refresh", r, "Refresh usage");
    }
    let text_x = head.min.x + 42.0;
    let clip_r = Rect::from_min_max(pos2(text_x, head.min.y), pos2(ring_r.min.x - 8.0, head.max.y));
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
                    ui.label(RichText::new("Hi, I'm Adzim").font(Tokens::semibold(16.0)).color(t.text));
                    ui.add_space(2.0);
                    ui.label(RichText::new("Tell me what to do with this video,\nor attach pictures, video or audio as references.").font(Tokens::ui(12.0)).color(t.text_dim));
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
                    // the bubble as wide as its text (wrapped at bubble_w), never the whole row
                    let text_w = ui.painter().layout(l.text.clone(), Tokens::ui(13.0), t.text, bubble_w).size().x.ceil() + 1.0;
                    let want = if l.files.is_empty() { text_w } else { text_w.max(180.0) }.min(bubble_w);
                    egui::Frame::new().fill(fill).corner_radius(radius).inner_margin(Margin::symmetric(11, 8)).show(ui, |ui| {
                        // exactly `want` wide: in the right-to-left row of the editor's message it sits at the right
                        ui.allocate_ui_with_layout(vec2(want, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_max_width(want);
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
                            let s = if chat.status.is_empty() { "Thinking…" } else { chat.status.as_str() };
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
    // plain Enter sends; Shift+Enter is a new line. egui's consume_key ignores an extra Shift, so the modifiers
    // are checked first: otherwise Shift+Enter would send too
    let plain = ui.input(|i| !i.modifiers.shift && !i.modifiers.alt);
    let mut send = false;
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
        // the input, the full width of the composer (it grows to INPUT_MAX_LINES, then scrolls)
        let edit_w = ui.available_width();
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
                                // Shift+Enter is the new line (a plain Enter is left for sending, below)
                                .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                                .frame(egui::Frame::NONE)
                                .font(Tokens::ui(13.0))
                                .text_color(t.text)
                                .desired_rows(lines)
                                .desired_width(edit_w)
                                .hint_text("Message Adzim…  (Shift+Enter for a new line)"),
                        )
                    })
                    .inner
            })
            .inner;
        chat.input_focused = r.has_focus();
        // the input takes only Shift+Enter (its return key), so a plain Enter is still there to take: send
        if r.has_focus() && plain && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            send = true;
        }
        edit_resp = Some(r);
        ui.add_space(4.0);
        // the toolbar: "+", the model, the effort, and send at the right; the pickers share what room there is
        ui.horizontal(|ui| {
            let add = round_button(ui, "adzim-attach", Icon::Plus, 28.0, None, t.text, &t, true).on_hover_text("Add references: pictures, video, audio or documents (or drop files here)");
            if add.clicked() {
                want_pick = true;
            }
            add_resp = Some(add);
            let gap = ui.spacing().item_spacing.x;
            let room = (ui.available_width() - 30.0 - 3.0 * gap - 4.0).max(60.0);
            let compact = room < 220.0;
            let model_w = (room * 0.56).min(170.0);
            let effort_w = (room - model_w - gap).min(130.0).max(40.0);
            let small = |s: &str| RichText::new(s).font(Tokens::ui(11.5)).color(t.text_dim);
            // model
            let models = chat.models().to_vec();
            let cur = chat.model_id();
            let cur_label = models.iter().find(|m| m.id == cur).map_or_else(|| "Default model".to_string(), |m| m.label.clone());
            let mut pick_model = None;
            egui::ComboBox::from_id_salt(("adzim-model", chat.brain_id().to_string()))
                .selected_text(small(&short(&cur_label, if compact { 10 } else { 22 })))
                .width(model_w)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(cur.is_empty(), "Default model").clicked() {
                        pick_model = Some(String::new());
                    }
                    for m in &models {
                        if ui.selectable_label(cur == m.id, &m.label).clicked() {
                            pick_model = Some(m.id.clone());
                        }
                    }
                })
                .response
                .on_hover_text(format!("{} model for Adzim", chat.brain_label()));
            if let Some(m) = pick_model {
                chat.set_model(m);
            }
            // effort
            let efforts = chat.efforts();
            let cur_e = chat.effort_id();
            let shown = if cur_e.is_empty() { "default".to_string() } else { effort_label(&cur_e).to_string() };
            let mut pick_effort = None;
            egui::ComboBox::from_id_salt(("adzim-effort", chat.brain_id().to_string()))
                .selected_text(small(&if compact { shown.clone() } else { format!("Effort: {shown}") }))
                .width(effort_w)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(cur_e.is_empty(), "Default").clicked() {
                        pick_effort = Some(String::new());
                    }
                    for e in &efforts {
                        if ui.selectable_label(cur_e == *e, effort_label(e)).clicked() {
                            pick_effort = Some(e.clone());
                        }
                    }
                })
                .response
                .on_hover_text("Effort: how deeply Adzim thinks (higher = more careful, slower)");
            if let Some(e) = pick_effort {
                let b = chat.brain_id().to_string();
                chat.effort.insert(b, e);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can_send = !chat.draft.trim().is_empty() || !chat.attachments.is_empty();
                let s = round_button(ui, "adzim-send", Icon::ArrowUp, 30.0, Some(t.accent), Color32::WHITE, &t, can_send).on_hover_text("Send (Enter)");
                if s.clicked() {
                    send = true;
                }
                send_resp = Some(s);
            });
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
        p.text(r.center() + vec2(0.0, 14.0), Align2::CENTER_CENTER, "Drop to attach as references", Tokens::semibold(13.0), t.text);
        ui.ctx().request_repaint();
    }

    if let Some(r) = &edit_resp {
        app.auto.add_response("adzim.input", r, "Adzim input");
    }
    if let Some(r) = &send_resp {
        app.auto.add_response("adzim.send", r, "Send");
    }
    if let Some(r) = &add_resp {
        app.auto.add_response("adzim.attach", r, "Add references");
    }
    if want_pick {
        app.pick_ui(crate::native_dialogs::FileDialog::open_files(REF_EXTS), |app, paths| app.adzim.attach(paths));
    }
    // the brain's answers arrive through the control channel: keep drawing while waiting
    if app.adzim.busy || !app.adzim.pending.is_empty() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
}
