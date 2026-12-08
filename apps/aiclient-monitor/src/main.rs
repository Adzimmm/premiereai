//! AiClient Monitor: the owner's own Mac app. It lists every computer running an AiClient app (PremiereAI (Client),
//! VectorAI (Client)), how much each used Adzim today and this week, and what it did lately. For each computer it can
//! pause access, set a daily message limit and a daily motion-graphics (Claude) limit, and show a note to its user.
//!
//! The backend is the Supabase project `aiclient-monitor`. Its tables are closed; everything goes through its
//! functions. The client apps call `client_*` with their own device secret; this app calls `admin_*` with the admin
//! passcode it made on its first run (kept in `~/Library/Application Support/AiClient Monitor/admin.json`, mode 600;
//! the backend keeps only its SHA-256). HTTP goes through the system's curl, so the app needs nothing else.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{Align, Color32, FontId, Layout, Margin, RichText, Sense, vec2};
use serde_json::{Value, json};

const RPC: &str = "https://htxcdfsyxzmcextxtjgv.supabase.co/rest/v1/rpc/";
const KEY: &str = "sb_publishable_7i02X_a9BsrLzCGXoHu95w_K85eKb9K";
const REFRESH_EVERY: f64 = 30.0;
const ONLINE_FOR: f64 = 10.0 * 60.0; // a computer seen this recently counts as online (they check in every 5 min)

const ACCENT: Color32 = Color32::from_rgb(0xe8, 0x44, 0x5f);
const BG: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1d);
const CARD: Color32 = Color32::from_rgb(0x25, 0x25, 0x28);
const CARD_ON: Color32 = Color32::from_rgb(0x33, 0x2a, 0x2d);
const WELL: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x22);
const TEXT: Color32 = Color32::from_rgb(0xee, 0xee, 0xee);
const DIM: Color32 = Color32::from_rgb(0x9a, 0x9a, 0xa0);
const GREEN: Color32 = Color32::from_rgb(0x3f, 0xd0, 0x8a);
const AMBER: Color32 = Color32::from_rgb(0xff, 0xb0, 0x20);
const RED: Color32 = Color32::from_rgb(0xff, 0x4d, 0x5e);
const CLAUDE: Color32 = Color32::from_rgb(0xd9, 0x77, 0x57);
const CHATGPT: Color32 = Color32::from_rgb(0x4a, 0xa8, 0x8f);

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn data_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    if cfg!(windows) {
        std::env::var_os("APPDATA").map_or(home, PathBuf::from).join("AiClient Monitor")
    } else {
        home.join("Library/Application Support/AiClient Monitor")
    }
}

/// The admin passcode: read, or made once (48 random characters).
fn passcode() -> Result<(String, bool), String> {
    let f = data_dir().join("admin.json");
    if let Some(p) = std::fs::read_to_string(&f).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v["pass"].as_str().map(str::to_string)) {
        return Ok((p, false));
    }
    let mut bytes = [0u8; 36];
    std::fs::File::open("/dev/urandom").and_then(|mut r| std::io::Read::read_exact(&mut r, &mut bytes)).map_err(|e| format!("no random source: {e}"))?;
    const ABC: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789-_";
    let pass: String = bytes.iter().chain(bytes.iter().rev()).take(48).map(|b| ABC[*b as usize % ABC.len()] as char).collect();
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    std::fs::write(&f, json!({ "pass": pass }).to_string()).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600));
    }
    Ok((pass, true))
}

/// One call to a backend function, through curl.
fn rpc(name: &str, body: &Value) -> Result<Value, String> {
    let out = std::process::Command::new("curl")
        .args(["-sS", "--max-time", "15", "-X", "POST", &format!("{RPC}{name}")])
        .args(["-H", &format!("apikey: {KEY}"), "-H", "Content-Type: application/json", "--data-binary", "@-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            if let Some(mut i) = c.stdin.take() {
                std::io::Write::write_all(&mut i, body.to_string().as_bytes())?;
            }
            c.wait_with_output()
        })
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("No connection ({})", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| String::from_utf8_lossy(&out.stdout).chars().take(200).collect::<String>())?;
    if let Some(m) = v.get("message").and_then(Value::as_str).filter(|_| v.get("code").is_some()) {
        return Err(m.to_string());
    }
    Ok(v)
}

/// Seconds since the epoch of a Postgres timestamp ("2026-12-08T01:02:03.456+00:00").
fn parse_time(s: &str) -> Option<f64> {
    let n = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let (y, m, d, hh, mm, ss) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    // days from civil (Howard Hinnant)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let mut t = (days * 86400 + hh * 3600 + mm * 60 + ss) as f64;
    if let Some(i) = s.get(19..).and_then(|r| r.find(['+', '-'])) {
        let z = &s[19 + i..];
        let sign = if z.starts_with('-') { -1.0 } else { 1.0 };
        let zh = z.get(1..3).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
        let zm = z.get(4..6).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
        t -= sign * (zh * 3600.0 + zm * 60.0);
    }
    Some(t)
}

fn ago(t: Option<f64>) -> String {
    let Some(t) = t else { return "never".into() };
    let s = (now() - t).max(0.0);
    if s < 90.0 {
        "just now".into()
    } else if s < 3600.0 {
        format!("{:.0} min ago", s / 60.0)
    } else if s < 86400.0 {
        format!("{:.0} h ago", s / 3600.0)
    } else {
        format!("{:.0} days ago", s / 86400.0)
    }
}

/// Local clock time of a timestamp (the Mac's time zone, from `date`): "08:14", or "7 Dec 08:14" when not today.
fn clock(t: Option<f64>) -> String {
    let Some(t) = t else { return String::new() };
    let fmt = if now() - t < 20.0 * 3600.0 { "+%H:%M" } else { "+%-d %b %H:%M" };
    std::process::Command::new("date")
        .args(["-r", &format!("{t:.0}"), fmt])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn minutes(sec: i64) -> String {
    if sec < 60 {
        format!("{sec} s")
    } else if sec < 3600 {
        format!("{} min", sec / 60)
    } else {
        format!("{} h {} min", sec / 3600, (sec % 3600) / 60)
    }
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

enum Reply {
    Claimed(Result<bool, String>),
    Devices(Result<Value, String>),
    Usage(String, Result<Value, String>),
    Saved(Result<Value, String>),
    Forgot(Result<Value, String>),
}

/// The editable copy of the selected computer's settings.
#[derive(Default, Clone, PartialEq)]
struct Edit {
    id: String,
    name: String,
    limit_on: bool,
    limit: i64,
    claude_on: bool,
    claude: i64,
    note: String,
}

impl Edit {
    fn of(d: &Value) -> Self {
        Self {
            id: d["id"].as_str().unwrap_or_default().to_string(),
            name: d["name"].as_str().unwrap_or_default().to_string(),
            limit_on: d["dailyLimit"].is_i64(),
            limit: d["dailyLimit"].as_i64().unwrap_or(50),
            claude_on: d["claudeLimit"].is_i64(),
            claude: d["claudeLimit"].as_i64().unwrap_or(10),
            note: d["note"].as_str().unwrap_or_default().to_string(),
        }
    }
}

struct Monitor {
    pass: String,
    admin_ok: Option<bool>,
    error: String,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    devices: Vec<Value>,
    loading: bool,
    loaded_at: f64,
    selected: Option<String>,
    usage: Option<(String, Value)>,
    edit: Edit,
    edit_from: Edit,
    saving: bool,
    confirm_forget: bool,
    toast: Option<(String, f64)>,
    /// AICLIENT_MONITOR_SHOT=<file.bmp>: saves one picture of the window once the data is in (for checking the layout)
    shot: Option<String>,
}

impl Monitor {
    fn new() -> Self {
        let (tx, rx) = channel();
        let mut m = Self {
            pass: String::new(),
            admin_ok: None,
            error: String::new(),
            tx,
            rx,
            devices: Vec::new(),
            loading: false,
            loaded_at: 0.0,
            selected: None,
            usage: None,
            edit: Edit::default(),
            edit_from: Edit::default(),
            saving: false,
            confirm_forget: false,
            toast: None,
            shot: std::env::var("AICLIENT_MONITOR_SHOT").ok(),
        };
        match passcode() {
            Ok((p, _)) => {
                m.pass = p.clone();
                let tx = m.tx.clone();
                std::thread::spawn(move || {
                    let r = rpc("admin_claim", &json!({ "p_pass": p })).map(|v| v.as_bool().unwrap_or(false));
                    let _ = tx.send(Reply::Claimed(r));
                });
            }
            Err(e) => m.error = e,
        }
        m
    }

    fn spawn(&self, f: impl FnOnce() -> Reply + Send + 'static) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
    }

    fn refresh(&mut self) {
        if self.loading || self.admin_ok != Some(true) {
            return;
        }
        self.loading = true;
        self.loaded_at = now();
        let p = self.pass.clone();
        self.spawn(move || Reply::Devices(rpc("admin_devices", &json!({ "p_pass": p }))));
        if let Some(id) = self.selected.clone() {
            self.load_usage(id);
        }
    }

    fn load_usage(&self, id: String) {
        let p = self.pass.clone();
        self.spawn(move || {
            let r = rpc("admin_usage", &json!({ "p_pass": p, "p_device": id, "p_days": 14 }));
            Reply::Usage(id, r)
        });
    }

    fn select(&mut self, id: &str) {
        if self.selected.as_deref() == Some(id) {
            return;
        }
        self.selected = Some(id.to_string());
        self.usage = None;
        self.confirm_forget = false;
        if let Some(d) = self.devices.iter().find(|d| d["id"].as_str() == Some(id)) {
            self.edit = Edit::of(d);
            self.edit_from = self.edit.clone();
        }
        self.load_usage(id.to_string());
    }

    fn save(&mut self, enabled: Option<bool>) {
        let e = self.edit.clone();
        let p = self.pass.clone();
        self.saving = true;
        self.spawn(move || {
            let body = json!({
                "p_pass": p, "p_device": e.id, "p_enabled": enabled,
                "p_limit": if e.limit_on { e.limit.max(0) } else { -1 },
                "p_claude_limit": if e.claude_on { e.claude.max(0) } else { -1 },
                "p_name": e.name.trim(), "p_note": e.note.trim(),
            });
            Reply::Saved(rpc("admin_set", &body))
        });
    }

    fn forget(&mut self, id: String) {
        let p = self.pass.clone();
        self.spawn(move || Reply::Forgot(rpc("admin_forget", &json!({ "p_pass": p, "p_device": id }))));
    }

    fn take_replies(&mut self) {
        while let Ok(r) = self.rx.try_recv() {
            match r {
                Reply::Claimed(Ok(ok)) => {
                    self.admin_ok = Some(ok);
                    if ok {
                        self.refresh();
                    } else {
                        self.error = "Another AiClient Monitor already owns this backend. Copy its admin.json here.".into();
                    }
                }
                Reply::Claimed(Err(e)) => {
                    self.error = e;
                    self.admin_ok = None;
                }
                Reply::Devices(r) => {
                    self.loading = false;
                    match r {
                        Ok(Value::Array(a)) => {
                            self.devices = a;
                            self.error.clear();
                            let sel = self.selected.clone();
                            if let Some(d) = sel.and_then(|id| self.devices.iter().find(|d| d["id"].as_str() == Some(&id)).cloned()) {
                                // keep what is being typed; take the backend's values when nothing was changed
                                if self.edit == self.edit_from {
                                    self.edit = Edit::of(&d);
                                    self.edit_from = self.edit.clone();
                                }
                            } else if let Some(id) = self.devices.first().and_then(|d| d["id"].as_str()).map(str::to_string) {
                                self.selected = None;
                                self.select(&id);
                            }
                        }
                        Ok(_) => {}
                        Err(e) => self.error = e,
                    }
                }
                Reply::Usage(id, Ok(v)) => {
                    if self.selected.as_deref() == Some(&id) {
                        self.usage = Some((id, v));
                    }
                }
                Reply::Usage(_, Err(e)) => self.error = e,
                Reply::Saved(r) => {
                    self.saving = false;
                    match r {
                        Ok(_) => {
                            self.edit_from = self.edit.clone();
                            self.toast = Some(("Saved. The computer gets it within 5 minutes, or at its next message.".into(), now()));
                            self.loading = false;
                            self.refresh();
                        }
                        Err(e) => self.error = e,
                    }
                }
                Reply::Forgot(r) => match r {
                    Ok(_) => {
                        self.selected = None;
                        self.usage = None;
                        self.toast = Some(("Removed. If it opens an AiClient app again, it shows up as new.".into(), now()));
                        self.refresh();
                    }
                    Err(e) => self.error = e,
                },
            }
        }
    }
}

fn card(fill: Color32) -> egui::Frame {
    egui::Frame::new().fill(fill).corner_radius(12.0).inner_margin(Margin::symmetric(14, 12))
}

fn dot(ui: &mut egui::Ui, c: Color32, r: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(r * 2.0 + 2.0, r * 2.0 + 2.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), r, c);
}

fn small(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).font(FontId::proportional(12.0)).color(DIM)
}

fn switch(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    let k = ui.ctx().animate_bool(resp.id, on);
    let p = ui.painter();
    p.rect_filled(rect, 12.0, if on { GREEN } else { Color32::from_gray(0x55) });
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, k);
    p.circle_filled(egui::pos2(x, rect.center().y), 9.0, Color32::WHITE);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// One computer in the left list.
fn device_row(ui: &mut egui::Ui, d: &Value, selected: bool) -> bool {
    let seen = parse_time(d["lastSeen"].as_str().unwrap_or_default());
    let online = seen.is_some_and(|t| now() - t < ONLINE_FOR);
    let enabled = d["enabled"].as_bool().unwrap_or(true);
    let used = int(&d["today"]["messages"]);
    let lim = d["dailyLimit"].as_i64();
    let name = d["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("Unnamed computer");
    let r = card(if selected { CARD_ON } else { CARD })
        .stroke(if selected { egui::Stroke::new(1.0, ACCENT) } else { egui::Stroke::NONE })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                dot(ui, if !enabled { RED } else if online { GREEN } else { Color32::from_gray(0x66) }, 4.5);
                ui.label(RichText::new(name).font(FontId::proportional(14.0)).color(TEXT).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !enabled {
                        ui.label(RichText::new("PAUSED").font(FontId::proportional(10.5)).color(RED).strong());
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.add_space(13.0);
                let today = match lim {
                    Some(l) => format!("{used} / {l} today"),
                    None => format!("{used} today"),
                };
                ui.label(small(today));
                ui.label(small("·"));
                ui.label(small(if online { "online".to_string() } else { ago(seen) }));
            });
        })
        .response
        .interact(Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    r.clicked()
}

fn stat(ui: &mut egui::Ui, w: f32, label: &str, value: String, color: Color32) {
    card(WELL).show(ui, |ui| {
        ui.vertical(|ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(small(label));
            ui.label(RichText::new(value).font(FontId::proportional(20.0)).color(color).strong());
        });
    });
}

/// The last 14 days: one bar a day, Claude on top of ChatGPT.
fn chart(ui: &mut egui::Ui, days: &[Value]) {
    let today = days.iter().filter_map(|d| d["day"].as_str()).max().map(str::to_string);
    let mut per: Vec<(String, i64, i64, i64)> = Vec::new(); // day, claude, chatgpt, blocked
    for d in days {
        let day = d["day"].as_str().unwrap_or_default().to_string();
        let (c, g, b) = (int(&d["claude"]), int(&d["chatgpt"]), int(&d["blocked"]));
        match per.iter_mut().find(|p| p.0 == day) {
            Some(p) => {
                p.1 += c;
                p.2 += g;
                p.3 += b;
            }
            None => per.push((day, c, g, b)),
        }
    }
    per.sort_by(|a, b| a.0.cmp(&b.0));
    let max = per.iter().map(|p| p.1 + p.2).max().unwrap_or(0).max(5) as f32;
    let h = 110.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h + 18.0), Sense::hover());
    let p = ui.painter();
    p.line_segment([egui::pos2(rect.left(), rect.top() + h), egui::pos2(rect.right(), rect.top() + h)], egui::Stroke::new(1.0, Color32::from_gray(0x3a)));
    if per.is_empty() {
        p.text(rect.center(), egui::Align2::CENTER_CENTER, "No use in the last 14 days", FontId::proportional(12.0), DIM);
        return;
    }
    let n = 14.0;
    let slot = rect.width() / n;
    let start = per.len().saturating_sub(14);
    let offset = n as usize - (per.len() - start);
    for (i, (day, c, g, _)) in per[start..].iter().enumerate() {
        let x = rect.left() + slot * (i + offset) as f32 + slot * 0.2;
        let w = slot * 0.6;
        let gh = h * (*g as f32 / max);
        let ch = h * (*c as f32 / max);
        let base = rect.top() + h;
        p.rect_filled(egui::Rect::from_min_max(egui::pos2(x, base - gh), egui::pos2(x + w, base)), 3.0, CHATGPT);
        p.rect_filled(egui::Rect::from_min_max(egui::pos2(x, base - gh - ch), egui::pos2(x + w, base - gh)), 3.0, CLAUDE);
        if c + g > 0 {
            p.text(egui::pos2(x + w / 2.0, base - gh - ch - 2.0), egui::Align2::CENTER_BOTTOM, (c + g).to_string(), FontId::proportional(10.0), DIM);
        }
        let label = if Some(day) == today.as_ref() { "today".to_string() } else { day.get(8..10).unwrap_or_default().trim_start_matches('0').to_string() };
        p.text(egui::pos2(x + w / 2.0, base + 4.0), egui::Align2::CENTER_TOP, label, FontId::proportional(10.0), DIM);
    }
}

impl eframe::App for Monitor {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.take_replies();
        if now() - self.loaded_at > REFRESH_EVERY {
            self.refresh();
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        if self.usage.is_some() && now() - self.loaded_at > 2.0
            && let Some(path) = self.shot.take()
        {
            ctx.request_screenshot(move |img| save_bmp(&path, &img));
        }

        egui::Panel::top("top").frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(18, 14))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("AiClient Monitor").font(FontId::proportional(19.0)).color(TEXT).strong());
                let online = self.devices.iter().filter(|d| parse_time(d["lastSeen"].as_str().unwrap_or_default()).is_some_and(|t| now() - t < ONLINE_FOR)).count();
                ui.add_space(8.0);
                ui.label(small(format!("{} computers · {online} online", self.devices.len())));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let b = egui::Button::new(RichText::new(if self.loading { "Refreshing…" } else { "Refresh" }).font(FontId::proportional(12.5))).corner_radius(8.0).min_size(vec2(90.0, 28.0));
                    if ui.add_enabled(!self.loading, b).clicked() {
                        self.refresh();
                    }
                    if self.loaded_at > 0.0 {
                        ui.label(small(format!("updated {}", ago(Some(self.loaded_at)))));
                    }
                });
            });
            if !self.error.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(&self.error).font(FontId::proportional(12.0)).color(RED));
            }
            if let Some((t, at)) = &self.toast {
                if now() - at < 6.0 {
                    ui.add_space(6.0);
                    ui.label(RichText::new(t).font(FontId::proportional(12.0)).color(GREEN));
                }
            }
        });

        egui::Panel::left("list").resizable(false).exact_size(290.0).frame(egui::Frame::new().fill(BG).inner_margin(Margin { left: 18, right: 8, top: 4, bottom: 14 })).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if self.devices.is_empty() {
                    ui.add_space(20.0);
                    ui.label(small(if self.admin_ok == Some(true) {
                        "No computers yet. Each one appears here the first time an AiClient app on it opens."
                    } else {
                        "Connecting…"
                    }));
                }
                let mut pick = None;
                for d in &self.devices {
                    let id = d["id"].as_str().unwrap_or_default();
                    if device_row(ui, d, self.selected.as_deref() == Some(id)) {
                        pick = Some(id.to_string());
                    }
                    ui.add_space(6.0);
                }
                if let Some(id) = pick {
                    self.select(&id);
                }
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(Margin { left: 10, right: 18, top: 4, bottom: 14 })).show(ui, |ui| {
            let Some(d) = self.selected.as_ref().and_then(|id| self.devices.iter().find(|d| d["id"].as_str() == Some(id.as_str()))).cloned() else {
                ui.centered_and_justified(|ui| ui.label(small("Pick a computer on the left")));
                return;
            };
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(ui.available_width());
                self.detail(ui, &d);
            });
        });
    }
}

impl Monitor {
    fn detail(&mut self, ui: &mut egui::Ui, d: &Value) {
        let enabled = d["enabled"].as_bool().unwrap_or(true);
        let seen = parse_time(d["lastSeen"].as_str().unwrap_or_default());
        let online = seen.is_some_and(|t| now() - t < ONLINE_FOR);
        // ---- header: name, what it runs, and the access switch
        card(CARD).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let name = d["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("Unnamed computer");
                    ui.label(RichText::new(name).font(FontId::proportional(18.0)).color(TEXT).strong());
                    let apps = d["apps"].as_object().map(|m| m.iter().map(|(k, v)| format!("{k} {}", v.as_str().unwrap_or_default())).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                    ui.label(small(format!("{} · {}", d["os"].as_str().unwrap_or_default(), apps)));
                    ui.horizontal(|ui| {
                        dot(ui, if online { GREEN } else { Color32::from_gray(0x66) }, 4.0);
                        ui.label(small(if online { format!("Online · last seen {}", ago(seen)) } else { format!("Offline · last seen {}", ago(seen)) }));
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let r = switch(ui, enabled).on_hover_text(if enabled { "Pause Adzim on this computer" } else { "Let this computer use Adzim again" });
                    ui.label(RichText::new(if enabled { "Access on" } else { "Paused" }).font(FontId::proportional(13.0)).color(if enabled { GREEN } else { RED }).strong());
                    if r.clicked() && !self.saving {
                        self.save(Some(!enabled));
                    }
                });
            });
        });
        ui.add_space(10.0);
        // ---- today
        let today = &d["today"];
        ui.horizontal(|ui| {
            let n = if int(&today["blocked"]) > 0 { 5.0 } else { 4.0 };
            let gap = ui.spacing().item_spacing.x;
            let w = ((ui.available_width() - gap * (n - 1.0)) / n - 28.0).max(60.0);
            let lim = d["dailyLimit"].as_i64().map_or(String::new(), |l| format!(" / {l}"));
            stat(ui, w, "Messages today", format!("{}{lim}", int(&today["messages"])), TEXT);
            let cl = d["claudeLimit"].as_i64().map_or(String::new(), |l| format!(" / {l}"));
            stat(ui, w, "Claude (motion)", format!("{}{cl}", int(&today["claude"])), CLAUDE);
            stat(ui, w, "ChatGPT", int(&today["chatgpt"]).to_string(), CHATGPT);
            stat(ui, w, "AI time today", minutes(int(&today["seconds"])), TEXT);
            if int(&today["blocked"]) > 0 {
                stat(ui, w, "Blocked today", int(&today["blocked"]).to_string(), AMBER);
            }
        });
        ui.add_space(4.0);
        let week = &d["week"];
        ui.label(small(format!(
            "Last 7 days: {} message{} ({} Claude, {} ChatGPT), {} of AI time",
            int(&week["messages"]),
            if int(&week["messages"]) == 1 { "" } else { "s" },
            int(&week["claude"]),
            int(&week["chatgpt"]),
            minutes(int(&week["seconds"]))
        )));
        ui.add_space(10.0);
        // ---- the last 14 days
        card(CARD).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Last 14 days").font(FontId::proportional(13.5)).color(TEXT).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(small("ChatGPT"));
                    dot(ui, CHATGPT, 4.0);
                    ui.add_space(6.0);
                    ui.label(small("Claude"));
                    dot(ui, CLAUDE, 4.0);
                });
            });
            ui.add_space(6.0);
            match &self.usage {
                Some((_, v)) => chart(ui, v["days"].as_array().map_or(&[][..], Vec::as_slice)),
                None => {
                    ui.add_space(40.0);
                    ui.label(small("Loading…"));
                }
            }
        });
        ui.add_space(10.0);
        self.limits(ui);
        ui.add_space(10.0);
        self.activity(ui);
        ui.add_space(10.0);
        // ---- forget
        ui.horizontal(|ui| {
            if self.confirm_forget {
                ui.label(small("Remove this computer and all its history?"));
                if ui.add(egui::Button::new(RichText::new("Remove").color(Color32::WHITE)).fill(RED).corner_radius(8.0)).clicked() {
                    self.confirm_forget = false;
                    self.forget(self.edit.id.clone());
                }
                if ui.button("Cancel").clicked() {
                    self.confirm_forget = false;
                }
            } else if ui.add(egui::Button::new(RichText::new("Remove this computer…").font(FontId::proportional(12.0)).color(DIM)).frame(false)).clicked() {
                self.confirm_forget = true;
            }
        });
    }

    fn limits(&mut self, ui: &mut egui::Ui) {
        card(CARD).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Limits and name").font(FontId::proportional(13.5)).color(TEXT).strong());
            ui.add_space(8.0);
            egui::Grid::new("limits").num_columns(2).spacing(vec2(14.0, 10.0)).show(ui, |ui| {
                ui.label(small("Name"));
                ui.add(egui::TextEdit::singleline(&mut self.edit.name).desired_width(260.0).hint_text("e.g. Windows PC"));
                ui.end_row();
                ui.label(small("Messages a day"));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.edit.limit_on, "");
                    if self.edit.limit_on {
                        ui.add(egui::DragValue::new(&mut self.edit.limit).range(0..=10_000).speed(1.0));
                    } else {
                        ui.label(small("no limit"));
                    }
                });
                ui.end_row();
                ui.label(small("Motion graphics a day"));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.edit.claude_on, "");
                    if self.edit.claude_on {
                        ui.add(egui::DragValue::new(&mut self.edit.claude).range(0..=10_000).speed(1.0));
                    } else {
                        ui.label(small("no limit"));
                    }
                    ui.label(small("(Claude Opus)"));
                });
                ui.end_row();
                ui.label(small("Note when paused"));
                ui.add(egui::TextEdit::singleline(&mut self.edit.note).desired_width(260.0).hint_text("Shown in Adzim's chat when it can't answer"));
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let changed = self.edit != self.edit_from;
                let b = egui::Button::new(RichText::new(if self.saving { "Saving…" } else { "Save" }).color(Color32::WHITE)).fill(if changed { ACCENT } else { Color32::from_gray(0x44) }).corner_radius(8.0).min_size(vec2(90.0, 28.0));
                if ui.add_enabled(changed && !self.saving, b).clicked() {
                    self.save(None);
                }
                if changed && ui.button("Undo").clicked() {
                    self.edit = self.edit_from.clone();
                }
            });
        });
    }

    fn activity(&self, ui: &mut egui::Ui) {
        card(CARD).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Recent activity").font(FontId::proportional(13.5)).color(TEXT).strong());
            ui.add_space(6.0);
            let events = self.usage.as_ref().and_then(|(_, v)| v["events"].as_array().cloned()).unwrap_or_default();
            if events.is_empty() {
                ui.label(small("Nothing yet."));
            }
            for e in events.iter().take(25) {
                ui.horizontal(|ui| {
                    let at = parse_time(e["at"].as_str().unwrap_or_default());
                    ui.add_sized(vec2(96.0, 16.0), egui::Label::new(small(clock(at))));
                    let brain = e["brain"].as_str().unwrap_or_default();
                    let (c, b) = match brain {
                        "claude" => (CLAUDE, "Claude"),
                        "chatgpt" => (CHATGPT, "ChatGPT"),
                        _ => (DIM, "—"),
                    };
                    dot(ui, c, 3.5);
                    ui.add_sized(vec2(64.0, 16.0), egui::Label::new(RichText::new(b).font(FontId::proportional(12.0)).color(TEXT)));
                    if e["kind"].as_str() == Some("blocked") {
                        ui.label(RichText::new("blocked").font(FontId::proportional(12.0)).color(AMBER));
                    } else {
                        ui.label(small(format!("{} · {}", e["app"].as_str().unwrap_or_default(), minutes(int(&e["seconds"])))));
                    }
                });
            }
        });
    }
}

/// A 32-bit BMP (no encoder needed).
fn save_bmp(path: &str, img: &egui::ColorImage) {
    let (w, h) = (img.size[0] as u32, img.size[1] as u32);
    let mut b = Vec::with_capacity(54 + (w * h * 4) as usize);
    let size = 54 + w * h * 4;
    b.extend_from_slice(b"BM");
    for v in [size, 0, 54, 40] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&(w as i32).to_le_bytes());
    b.extend_from_slice(&(-(h as i32)).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    for v in [0u32, w * h * 4, 2835, 2835, 0, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for c in &img.pixels {
        b.extend_from_slice(&[c.b(), c.g(), c.r(), 255]);
    }
    let _ = std::fs::write(path, b);
}

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../adzim/brand/aiclient-monitor-256.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("AiClient Monitor").with_inner_size([980.0, 720.0]).with_min_inner_size([760.0, 520.0]).with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "AiClient Monitor",
        options,
        Box::new(|cc| {
            let mut v = egui::Visuals::dark();
            v.panel_fill = BG;
            v.window_fill = BG;
            v.extreme_bg_color = WELL;
            v.selection.bg_fill = ACCENT;
            cc.egui_ctx.set_visuals(v);
            Ok(Box::new(Monitor::new()))
        }),
    )
}
