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
//! - `adzim.load` {"messages": [{"from": "editor"|"ai", "text", "files"?, "t"?}]} -> the chat replaced by a
//!   project's own (each project keeps its conversation; the brain loads it when that project opens)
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
//!
//! Adzim's menu (a click on the robot mark): the "Smooth playback (proxies)" switch. On, it turns FilmCraft's proxies on
//! (`media.toggleProxies`) and makes a light copy of every video clip that has none (`media.createProxies`, once per
//! clip, also for clips imported later), with the jobs' progress as a % (`jobs.list`) around the mark, in the status
//! line and in the menu; export always uses full quality. Off, playback uses the originals again.
//! The menu's "Transcribe (Whisper)" asks the brain program to transcribe the project's clips in the background
//! (`adzim.settings` reports it once as `"transcribe"`); it reports its progress with `adzim.task` {"label", "pct"
//! 0..1?, "detail"?, "done"?, "error"?} and puts the words in with `transcript.set`.
//! Automation ids: `adzim.input`, `adzim.send`, `adzim.attach`, `adzim.brain.<id>`, `adzim.menu`, `adzim.proxy`, `adzim.transcribe`.

use egui::{Align, Align2, Color32, CornerRadius, Key, Layout, Margin, Modifiers, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use serde_json::{Value, json};

use crate::{FileDialog, FilmcraftApp};
use crate::icons::{self, Icon};
use crate::theme::Tokens;

/// Chat lines kept in memory (oldest dropped first).
const MAX_LINES: usize = 200;
/// History steps kept (oldest dropped first).
const MAX_ACTIVITY: usize = 2000;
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
    // a zip: Adzim unpacks it into the project's media folder and sorts its media into bins
    "zip",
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
    /// PremiereAI: this reply says the brain ("claude" or "chatgpt") must log in again: a button opens a Terminal for it.
    pub login: Option<String>,
}

/// One step Adzim took (its status line) or a message, with its time: the History window.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Activity {
    pub t: f64,
    pub line: String,
    #[serde(default)]
    pub kind: String,
}

/// One change in the release notes (`Resources/adzim/release-notes.json`, written by make_app.sh): a fork commit.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Note {
    pub commit: String,
    pub date: String,
    pub subject: String,
    #[serde(default)]
    pub body: String,
}

/// One PremiereAI build version (a day of development) and its changes, newest first.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Release {
    pub version: String,
    pub date: String,
    pub notes: Vec<Note>,
}

/// A build of PremiereAI this Mac ran (`<data>/adzim/versions.json`), newest last.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Installed {
    pub commit: String,
    pub label: String,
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
    /// Adzim's menu is open (a click on the mark).
    menu_open: bool,
    /// Proxies: the jobs started here and still running, the clips already sent (each once), the last check, the
    /// running jobs' progress (0..1), clips with a proxy / video clips, and the last refusal.
    proxy_jobs: Vec<u64>,
    proxy_queued: std::collections::HashSet<u64>,
    proxy_check: f64,
    proxy_pct: Option<f32>,
    proxy_ready: (usize, usize),
    proxy_error: String,
    /// Transcribe was pressed and the brain has not seen it yet; the brain's background task (a transcript) as it reports it.
    transcribe: bool,
    /// The transcript's language: "auto", "ms" or "en" ("" = auto).
    transcribe_lang: String,
    task: Option<Task>,
    task_note: String,
    /// The open project's media folder, where Adzim puts what it makes (as the brain reports it), and a folder
    /// chosen in the menu that the brain has not seen yet.
    media_folder: String,
    media_pick: Option<String>,
    /// Lite mode (the menu's Standard | Lite), as kept in `<data>/adzim/lite.json`; None = not read yet.
    lite: Option<bool>,
    /// The playback settings Standard goes back to (saved when Lite was turned on).
    lite_saved: Option<LiteSaved>,
    /// This build and the fork's newer commits (see [`update_tick`]).
    pub update: Update,
    /// PremiereAI: what Adzim did, with times (History), read from `<data>/adzim/activity.jsonl` once.
    activity: Vec<Activity>,
    activity_loaded: bool,
    /// Release notes: this build's notes, the builds this Mac ran, the window, and whether this build's notes were seen.
    notes: Option<Vec<Release>>,
    installed: Vec<Installed>,
    notes_open: bool,
    notes_unseen: bool,
    /// ChatGPT's login on this computer, from the brain's `<data>/adzim/login.json`: "in", "out", "waiting", "error"
    /// ("" = not known yet), what it says, OpenAI's sign-in page while waiting, and when the file was last read.
    login_state: String,
    login_detail: String,
    login_url: String,
    login_mtime: Option<std::time::SystemTime>,
    login_read: f64,
    /// AiClient: Claude's login on this computer (`claude auth status`, asked when the menu opens; None = not known)
    claude_in: Option<bool>,
    claude_rx: Option<std::sync::mpsc::Receiver<bool>>,
    /// When Claude Code's sign-in was last asked, and its Log in was pressed (the Terminal login is open).
    claude_checked: f64,
    claude_wait: bool,
}

/// The playback settings before Lite: both monitors' Playback / Paused Resolution and High Quality Playback, and proxies.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct LiteSaved {
    program: (crate::state::PlaybackRes, crate::state::PlaybackRes, bool),
    source: (crate::state::PlaybackRes, crate::state::PlaybackRes, bool),
    proxies: bool,
}

/// This build (`Contents/Resources/adzim/build.json`, written by `adzim/make_app.sh`): its version, the fork's commit
/// it was built from, and where the fork is.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Build {
    pub version: String,
    pub commit: String,
    pub repo: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub built: String,
    /// PremiereAI's own version ("1.7": one step per day of development), from make_app.sh.
    #[serde(default)]
    pub pai_version: String,
    /// AiClient: the build given to clients (ChatGPT only; new versions come from `update_url`, not from a fork).
    #[serde(default)]
    pub client: bool,
    /// The app's name as the editor sees it ("PremiereAI (Client)"); empty = PremiereAI.
    #[serde(default)]
    pub app_name: String,
    /// The client build's `latest.json` ({"version", "url", "notes"}).
    #[serde(default)]
    pub update_url: String,
}

/// Auto-update: every 10 minutes the fork (`repo`, `branch`) is asked for commits newer than this build; Update builds
/// and installs the new VideoKraf.app in the background (`adzim/update.sh`), then asks the editor to restart.
#[derive(Debug, Default)]
pub struct Update {
    pub build: Option<Build>,
    read: bool,
    checked: f64,
    rx: Option<std::sync::mpsc::Receiver<Option<Newer>>>,
    /// Newer commits in the fork than this build.
    pub newer: Option<Newer>,
    /// The update is building (the time it started); its status line; it finished (installed); it failed.
    running: Option<f64>,
    status: String,
    pub done: bool,
    error: String,
    status_check: f64,
    /// The editor closed the banner for this commit.
    dismissed: String,
    /// A client build's Update now: the installer being downloaded, then run once the app has closed; the app was
    /// asked to close for it (once).
    install: Option<InstallState>,
    closing: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Newer {
    pub head: String,
    pub count: usize,
    pub subject: String,
    /// A client build: where the new version is downloaded (the update is a download, not a build).
    pub url: String,
    /// A client build: the installer itself (Update now), its SHA-256 and its size in bytes.
    pub installer: String,
    pub sha256: String,
    pub size: u64,
}

/// A background task of the brain program (a transcript), as it reports it with `adzim.task`.
#[derive(Clone, Debug, Default)]
pub struct Task {
    pub label: String,
    pub pct: Option<f32>,
    pub detail: String,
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
    /// Reads the brain's login.json again (at most twice a second, only when it changed).
    fn login_tick(&mut self) {
        let t = now();
        if t - self.login_read < 0.5 {
            return;
        }
        self.login_read = t;
        let Some(f) = adzim_dir().map(|d| d.join("login.json")) else { return };
        let m = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
        if m == self.login_mtime {
            return;
        }
        self.login_mtime = m;
        let v: Value = std::fs::read_to_string(&f).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
        self.login_state = v["state"].as_str().unwrap_or_default().to_string();
        self.login_detail = v["detail"].as_str().unwrap_or_default().to_string();
        self.login_url = v["url"].as_str().unwrap_or_default().to_string();
    }

    /// Asks Claude Code whether it is signed in, in the background (`claude auth status`).
    fn check_claude(&mut self) {
        self.claude_checked = now();
        let (tx, rx) = std::sync::mpsc::channel();
        self.claude_rx = Some(rx);
        std::thread::spawn(move || {
            let mut c = std::process::Command::new(find_claude());
            c.args(["auth", "status"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000);
            }
            let out = c.output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
            let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
            let _ = tx.send(v["loggedIn"].as_bool().unwrap_or(false));
        });
    }

    fn claude_tick(&mut self) {
        if let Some(v) = self.claude_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.claude_in = Some(v);
            self.claude_rx = None;
            if v {
                self.claude_wait = false;
            }
        }
    }

    /// ChatGPT does the work (always, for everything but motion graphics, in an AiClient) and is not signed in on this
    /// computer: the panel shows its login screen.
    pub fn needs_login(&self) -> bool {
        self.login_for().is_some()
    }

    /// The brain the login screen is for: ChatGPT when it does the work and is not signed in; Claude when it is the
    /// owner's brain picked and Claude Code is not signed in on this computer.
    fn login_for(&self) -> Option<&'static str> {
        if (is_client() || self.brain_id() == "chatgpt") && matches!(self.login_state.as_str(), "out" | "waiting" | "error") {
            return Some("chatgpt");
        }
        (!is_client() && self.brain_id() == "claude" && self.claude_in == Some(false)).then_some("claude")
    }

    /// Asks Claude Code's sign-in again now and then: often while it is out (the Terminal login may have just finished),
    /// once a minute while it is in (a Sign out elsewhere shows).
    fn claude_poll(&mut self) {
        let every = match self.claude_in {
            None => 0.0,
            Some(false) => if self.claude_wait { 3.0 } else { 10.0 },
            Some(true) => 60.0,
        };
        if self.claude_rx.is_none() && now() - self.claude_checked >= every {
            self.check_claude();
        }
    }

    /// A flag for the brain (login, login_cancel, logout) in Adzim's folder.
    fn login_flag(&self, name: &str) {
        if let Some(d) = adzim_dir() {
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::write(d.join(name), b"1");
        }
    }

    /// Starts ChatGPT's sign-in: the brain runs `codex login` with no window, which opens OpenAI's page in the browser.
    fn start_login(&mut self) {
        self.login_flag("login");
        self.login_state = "waiting".into();
        self.login_detail = "Opening the sign-in page in your browser…".into();
        self.login_url.clear();
    }

    fn push(&mut self, from_editor: bool, text: String, files: Vec<String>) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.lines.push(Line { id, from_editor, text, files, t: now(), login: None });
        if self.lines.len() > MAX_LINES {
            let drop = self.lines.len() - MAX_LINES;
            self.lines.drain(..drop);
        }
        id
    }

    /// The brains this build offers: (id, label).
    fn brains(&self) -> &'static [(&'static str, &'static str)] {
        &BRAINS
    }

    /// Sign out of Claude on this computer (an AiClient on a PC that is not always the owner's).
    fn sign_out_claude(&mut self) {
        let mut c = std::process::Command::new(find_claude());
        c.args(["auth", "logout"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let _ = c.spawn();
        self.claude_in = Some(false);
        self.log("Signed out of Claude on this computer".into(), "step");
    }

    pub fn brain_id(&self) -> &str {
        if self.brain.is_empty() {
            "claude"
        } else {
            &self.brain
        }
    }

    fn brain_label(&self) -> &'static str {
        if is_client() {
            return "Auto";
        }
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
        self.log(format!("You: {}", short(&text, 120)), "editor");
        let id = self.push(true, text, files);
        self.pending.push(id);
        self.draft.clear();
    }

    /// Adds a step to History (and to `<data>/adzim/activity.jsonl`); the same line twice in a row is kept once.
    fn log(&mut self, line: String, kind: &str) {
        self.load_activity();
        if line.trim().is_empty() || self.activity.last().is_some_and(|a| a.line == line) {
            return;
        }
        let a = Activity { t: now(), line, kind: kind.to_string() };
        if let Some(d) = adzim_dir() {
            use std::io::Write as _;
            let _ = std::fs::create_dir_all(&d);
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join("activity.jsonl")) {
                let _ = writeln!(f, "{}", serde_json::to_string(&a).unwrap_or_default());
            }
        }
        self.activity.push(a);
        if self.activity.len() > MAX_ACTIVITY {
            let drop = self.activity.len() - MAX_ACTIVITY;
            self.activity.drain(..drop);
        }
    }

    fn load_activity(&mut self) {
        if std::mem::replace(&mut self.activity_loaded, true) {
            return;
        }
        let text = adzim_dir().and_then(|d| std::fs::read_to_string(d.join("activity.jsonl")).ok()).unwrap_or_default();
        let mut all: Vec<Activity> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        if all.len() > MAX_ACTIVITY {
            all.drain(..all.len() - MAX_ACTIVITY);
            // keep the file short too
            if let Some(d) = adzim_dir() {
                let body: String = all.iter().filter_map(|a| serde_json::to_string(a).ok()).map(|l| l + "\n").collect();
                let _ = std::fs::write(d.join("activity.jsonl"), body);
            }
        }
        self.activity = all;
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
                    let login = p.get("login").and_then(Value::as_str).map(str::to_string);
                    if login.is_some() {
                        self.log(format!("{} needs a new login", if login.as_deref() == Some("chatgpt") { "ChatGPT" } else { "Claude" }), "error");
                    } else if p.get("done").and_then(Value::as_bool).unwrap_or(true) {
                        self.log(format!("{}: {}", bot_name(), short(&text, 120)), "reply");
                    }
                    let id = self.push(false, text, Vec::new());
                    if let Some(l) = self.lines.iter_mut().find(|l| l.id == id) {
                        l.login = login;
                    }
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
                    let line = self.status.clone();
                    self.log(line, "step");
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
                if let Some(f) = p.get("mediaFolder").and_then(Value::as_str) {
                    self.media_folder = f.to_string();
                }
                let media_pick = self.media_pick.take();
                // Transcribe pressed: its language ("auto", "ms", "en"), else false
                let transcribe = if std::mem::take(&mut self.transcribe) {
                    json!(if self.transcribe_lang.is_empty() { "auto" } else { self.transcribe_lang.as_str() })
                } else {
                    json!(false)
                };
                Ok(json!({ "brain": self.brain_id(), "model": self.model_id(), "effort": self.effort_id(), "picks": picks, "refresh": refresh, "transcribe": transcribe, "lite": self.lite == Some(true), "mediaPick": media_pick, "version": self.update.build.as_ref().map(|b| b.label()) }))
            }
            "adzim.task" => {
                if p.get("done").and_then(Value::as_bool).unwrap_or(false) || p.get("error").is_some() {
                    self.task = None;
                    self.task_note = p.get("error").or_else(|| p.get("detail")).and_then(Value::as_str).unwrap_or("").to_string();
                } else {
                    self.task = Some(Task {
                        label: p.get("label").and_then(Value::as_str).unwrap_or("Working").to_string(),
                        pct: p.get("pct").and_then(Value::as_f64).map(|f| f.clamp(0.0, 1.0) as f32),
                        detail: p.get("detail").and_then(Value::as_str).unwrap_or("").to_string(),
                    });
                }
                Ok(Value::Null)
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
            "adzim.load" => {
                // the chat of the project now open; messages the brain has not taken yet stay at the end
                let waiting: Vec<Line> = self.lines.iter().filter(|l| self.pending.contains(&l.id)).cloned().collect();
                self.lines.clear();
                for m in p.get("messages").and_then(Value::as_array).into_iter().flatten() {
                    let text = m.get("text").and_then(Value::as_str).unwrap_or_default().to_string();
                    if text.is_empty() {
                        continue;
                    }
                    let files = m.get("files").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                    let id = self.push(m.get("from").and_then(Value::as_str) == Some("editor"), text, files);
                    if let (Some(t), Some(l)) = (m.get("t").and_then(Value::as_f64), self.lines.iter_mut().find(|l| l.id == id)) {
                        l.t = t;
                    }
                }
                self.lines.extend(waiting);
                Ok(json!({ "lines": self.lines.len() }))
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

/// Once a second (twice while proxies are made), from the app's frame (`app.rs`), panel open or not: the proxies' state, the running jobs' progress,
/// and (switch on) proxies for clips that have none. While there is work, the app is woken each second to look again.
/// A clip too heavy for Lite to play as it is, and the proxy it gets: bigger than 1080p, or 10-bit / 4:2:2 / 4:4:4 in a
/// long-GOP codec (H.264, HEVC…; ProRes and DNx up to 1080p play well). `h264_quarter` above twice 1080p, else `h264_half`.
fn heavy_preset(v: &filmcraft_media::VideoStreamInfo) -> Option<&'static str> {
    let px = u64::from(v.width) * u64::from(v.height);
    let full_hd = 1920 * 1080;
    let f = v.pixel_format.to_ascii_lowercase();
    let deep = ["10", "12", "16"].iter().any(|b| f.contains(&format!("{b}-bit")) || f.contains(&format!("p{b}")));
    let chroma = ["4:2:2", "4:4:4", "422", "444"].iter().any(|c| f.contains(c));
    let intra = ["prores", "dnx"].iter().any(|c| v.codec.to_ascii_lowercase().contains(c));
    let heavy = px > 0 && (px > full_hd || (!intra && (deep || chroma)));
    heavy.then_some(if px > 2 * full_hd { "h264_quarter" } else { "h264_half" })
}

pub fn proxy_tick(app: &mut FilmcraftApp, ctx: &egui::Context) {
    if app.adzim.lite.is_none() {
        load_lite(app);
    }
    update_tick(app, ctx);
    let t = now();
    // twice a second while proxies are being made (the % moves), else once a second
    let every = if app.adzim.proxy_pct.is_some() { 0.5 } else { 1.0 };
    if t - app.adzim.proxy_check < every {
        // awake only while there is proxy work (running, or clips still without one)
        if app.adzim.proxy_pct.is_some() || app.session.media.use_proxies() && app.adzim.proxy_ready.0 < app.adzim.proxy_ready.1 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((every - (t - app.adzim.proxy_check)).max(0.05)));
        }
        return;
    }
    app.adzim.proxy_check = t;
    let lite_on = lite(app);
    let clips: Vec<(u64, bool)> = app
        .session
        .project
        .items
        .iter()
        .filter_map(|(id, it)| {
            let m = it.as_media()?;
            // file media only: generated clips (the demo project's) have nothing to make a proxy from
            let file = matches!(m.media, filmcraft_project::MediaRef::File { .. });
            // and never a clip with alpha (an overlay): the proxies are ProRes 422, so it would turn black
            let alpha = m.info.video.as_ref().is_some_and(|v| v.has_alpha);
            // Lite (as VibeVideo's, 26 Nov): only the heavy clips, the ones an 8 GB Mac cannot play
            let heavy = m.info.video.as_ref().is_some_and(|v| heavy_preset(v).is_some());
            (file && !alpha && (!lite_on || heavy) && matches!(m.info.kind, filmcraft_media::MediaKind::Movie) && m.info.video.is_some())
                .then_some((id.0, m.proxy.is_some()))
        })
        .collect();
    app.adzim.proxy_ready = (clips.iter().filter(|c| c.1).count(), clips.len());
    // the progress of the jobs started here (one job per batch of clips)
    let jobs = app.session.execute("jobs.list", json!({})).unwrap_or(Value::Null);
    let (mut sum, mut alive) = (0.0, Vec::new());
    for j in jobs.as_array().into_iter().flatten() {
        if let Some(id) = j.get("id").and_then(Value::as_u64).filter(|id| app.adzim.proxy_jobs.contains(id)) {
            if !j.get("finished").and_then(Value::as_bool).unwrap_or(false) {
                sum += j.get("progress").and_then(Value::as_f64).unwrap_or(0.0);
                alive.push(id);
            }
        }
    }
    app.adzim.proxy_pct = (!alive.is_empty()).then(|| (sum / alive.len() as f64).clamp(0.0, 1.0) as f32);
    app.adzim.proxy_jobs = alive;
    // switch on: every video clip without a proxy gets one (sent once; a refusal is shown, not retried every second)
    if app.adzim.proxy_pct.is_some() || app.session.media.use_proxies() && app.adzim.proxy_ready.0 < app.adzim.proxy_ready.1 {
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
    if app.session.media.use_proxies() {
        let mut todo: Vec<u64> = clips.iter().filter(|(id, has)| !has && !app.adzim.proxy_queued.contains(id)).map(|c| c.0).collect();
        // Lite: one clip at a time, as a light H.264 (½, or ¼ above twice 1080p); Standard: all at once, FilmCraft's preset
        let mut params = json!({});
        if lite_on {
            if !app.adzim.proxy_jobs.is_empty() {
                todo.clear();
            }
            todo.truncate(1);
            let preset = todo.first().and_then(|id| {
                let it = app.session.project.items.iter().find(|(i, _)| i.0 == *id)?.1.as_media()?;
                heavy_preset(it.info.video.as_ref()?)
            });
            if let Some(p) = preset {
                params["preset"] = json!(p);
            }
        }
        if !todo.is_empty() {
            app.adzim.proxy_queued.extend(todo.iter().copied());
            params["items"] = json!(todo);
            match app.session.execute("media.createProxies", params) {
                Ok(v) => {
                    if let Some(j) = v.get("job").and_then(Value::as_u64) {
                        app.adzim.proxy_jobs.push(j);
                        app.adzim.proxy_pct.get_or_insert(0.0);
                    }
                    app.adzim.proxy_error.clear();
                }
                Err(e) => app.adzim.proxy_error = e.to_string(),
            }
        }
    }
}

/// A switch: a pill with a knob, accent when on.
// ---- Lite mode (Standard | Lite in Adzim's menu): for a Mac with little memory. Lite plays at ¼ resolution (½ when
// paused), without High Quality Playback, from proxies (light copies made of every video clip). Export is never
// touched: it always reads the originals at full resolution. Standard puts back the settings Lite replaced.

/// VideoKraf's Adzim folder (`~/Library/Application Support/VideoKraf/adzim`).
fn adzim_dir() -> Option<std::path::PathBuf> {
    filmcraft_engine::autosave::default_data_dir().map(|d| d.join("adzim"))
}

fn lite_values(app: &mut FilmcraftApp) {
    use crate::state::PlaybackRes;
    for v in [&mut app.ui.program, &mut app.ui.source] {
        v.res = PlaybackRes::Quarter;
        v.paused_res = PlaybackRes::Half;
        v.high_quality = false;
    }
}

fn save_lite(chat: &Chat) {
    if let Some(d) = adzim_dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("lite.json"), json!({ "lite": chat.lite == Some(true), "saved": chat.lite_saved }).to_string());
    }
}

/// Read Lite from its file once, and play lite again when it was on.
fn load_lite(app: &mut FilmcraftApp) {
    let v: Value = adzim_dir().and_then(|d| std::fs::read_to_string(d.join("lite.json")).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let on = v["lite"].as_bool().unwrap_or(false);
    app.adzim.lite = Some(on);
    app.adzim.lite_saved = serde_json::from_value(v["saved"].clone()).ok();
    if on {
        lite_values(app);
        if !app.session.media.use_proxies() {
            let _ = app.session.execute("media.toggleProxies", json!({ "enabled": true }));
        }
    }
}

pub fn lite(app: &FilmcraftApp) -> bool {
    app.adzim.lite == Some(true)
}

/// Turn Lite on or off (the menu, or `adzim.lite` {"on"} on the control channel).
pub fn set_lite(app: &mut FilmcraftApp, on: bool) {
    if app.adzim.lite.is_none() {
        load_lite(app);
    }
    if lite(app) == on {
        return;
    }
    if on {
        let (p, s) = (&app.ui.program, &app.ui.source);
        app.adzim.lite_saved = Some(LiteSaved {
            program: (p.res, p.paused_res, p.high_quality),
            source: (s.res, s.paused_res, s.high_quality),
            proxies: app.session.media.use_proxies(),
        });
        lite_values(app);
    } else {
        let d = crate::state::MonitorView::default();
        let saved = app.adzim.lite_saved.take().unwrap_or(LiteSaved {
            program: (d.res, d.paused_res, d.high_quality),
            source: (d.res, d.paused_res, d.high_quality),
            proxies: false,
        });
        for (v, (res, paused, hq)) in [(&mut app.ui.program, saved.program), (&mut app.ui.source, saved.source)] {
            v.res = res;
            v.paused_res = paused;
            v.high_quality = hq;
        }
        app.adzim.lite_saved = Some(saved);
    }
    let proxies = if on { true } else { app.adzim.lite_saved.as_ref().is_some_and(|x| x.proxies) };
    if !on {
        app.adzim.lite_saved = None;
    }
    match app.session.execute("media.toggleProxies", json!({ "enabled": proxies })) {
        Ok(_) => app.adzim.proxy_error.clear(),
        Err(e) => app.adzim.proxy_error = e.to_string(),
    }
    app.adzim.proxy_check = 0.0;
    app.adzim.lite = Some(on);
    save_lite(&app.adzim);
}

// ---- Version and auto-update (from the fork on this Mac)

/// This build's build.json: beside the exe in `adzim\` (Windows: `<app>\adzim\build.json`), or in the Mac bundle's
/// `Contents/Resources/adzim`. Read once.
fn read_build() -> Option<Build> {
    static B: std::sync::OnceLock<Option<Build>> = std::sync::OnceLock::new();
    B.get_or_init(|| serde_json::from_str(&std::fs::read_to_string(resource("build.json")?).ok()?).ok()).clone()
}

/// A file of this build's Adzim folder: `<app>\adzim\<name>` beside the exe (Windows), or the Mac bundle's
/// `Contents/Resources/adzim/<name>`.
fn resource(name: &str) -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let mac = dir.parent().map(|c| c.join("Resources/adzim").join(name));
    std::iter::once(dir.join("adzim").join(name)).chain(mac).find(|f| f.is_file())
}

/// An AiClient build (for clients: ChatGPT only, updates are downloads).
pub fn is_client() -> bool {
    read_build().is_some_and(|b| b.client)
}

/// The assistant's name on screen: "Bots" in a client build, "Adzim" in the owner's own app.
pub fn bot_name() -> &'static str {
    if is_client() { "Bots" } else { "Adzim" }
}

/// The app's name: "PremiereAI", or the client build's own ("PremiereAI (Client)").
pub fn app_name() -> String {
    read_build().map(|b| b.app_name).filter(|n| !n.is_empty()).unwrap_or_else(|| "PremiereAI".to_string())
}

/// Opens a web page in the default browser.
fn open_url(url: &str) {
    #[cfg(windows)]
    let mut c = {
        let mut c = std::process::Command::new("explorer.exe");
        c.arg(url);
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        let mut c = std::process::Command::new("/usr/bin/open");
        c.arg(url);
        c
    };
    let _ = c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

/// "1.10" > "1.9": dotted numbers compared part by part.
fn newer_version(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

/// A client build: the release repo's latest.json (through curl, which Windows 10+ and macOS both have), newer than
/// this build?
fn check_release(b: Build) -> Option<Newer> {
    if b.update_url.is_empty() {
        return None;
    }
    let mut c = std::process::Command::new("curl");
    c.args(["-fsSL", "--max-time", "15", &b.update_url]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up
    }
    let out = c.output().ok().filter(|o| o.status.success()).or_else(|| {
        let mut g = gh_command(&b.update_url, None)?;
        install_no_window(&mut g).output().ok().filter(|o| o.status.success())
    })?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let version = v["version"].as_str()?.to_string();
    let mine = if b.pai_version.is_empty() { &b.version } else { &b.pai_version };
    if !newer_version(&version, mine) {
        return None;
    }
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Some(Newer { head: version, count: 1, subject: s("notes"), url: s("url"), installer: s("installer"), sha256: s("sha256"), size: v["size"].as_u64().unwrap_or(0) })
}

/// The app bundle this runs from (`…/VideoKraf.app`).
fn bundle() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app")).map(|p| p.to_path_buf())
}

impl Build {
    /// "1.7 · 1a2b3c4" (FilmCraft's version for a build made before PremiereAI had its own)
    pub fn label(&self) -> String {
        let v = if self.pai_version.is_empty() { &self.version } else { &self.pai_version };
        format!("{v} · {}", &self.commit[..self.commit.len().min(7)])
    }
}

fn check_newer(b: Build) -> Option<Newer> {
    let git = |args: &[&str]| {
        std::process::Command::new("/usr/bin/git")
            .arg("-C")
            .arg(&b.repo)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let branch = if b.branch.is_empty() { "HEAD" } else { b.branch.as_str() };
    let head = git(&["rev-parse", branch])?;
    if head == b.commit {
        return None;
    }
    let count = git(&["rev-list", "--count", &format!("{}..{head}", b.commit)])?.parse().ok()?;
    let subject = git(&["log", "-1", "--format=%s", &head]).unwrap_or_default();
    Some(Newer { head, count, subject, ..Newer::default() })
}

const UPDATE_EVERY: f64 = 600.0;

/// Every frame (cheap): read this build once, ask the fork for newer commits every 10 minutes (on a thread), and follow a
/// running update's status file.
pub fn update_tick(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let u = &mut app.adzim.update;
    let t = now();
    if !u.read {
        u.read = true;
        u.build = read_build();
        u.checked = t - UPDATE_EVERY + 15.0; // the first check soon after the start
    }
    let Some(b) = u.build.clone() else { return };
    if let Some(rx) = &u.rx {
        match rx.try_recv() {
            Ok(n) => {
                u.newer = n.filter(|n| n.count > 0);
                u.rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => u.rx = None,
            Err(_) => {}
        }
    }
    if u.rx.is_none() && u.running.is_none() && !u.done && t - u.checked >= UPDATE_EVERY {
        u.checked = t;
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("videokraf-update-check".into()).spawn(move || drop(tx.send(if b.client { check_release(b) } else { check_newer(b) }))).is_ok() {
            u.rx = Some(rx);
        }
    }
    if u.running.is_some() && t - u.status_check >= 1.0 {
        u.status_check = t;
        let line = adzim_dir().and_then(|d| std::fs::read_to_string(d.join("update.status")).ok()).unwrap_or_default();
        let (state, text) = line.trim().split_once('\t').unwrap_or((line.trim(), ""));
        match state {
            "done" => {
                u.running = None;
                u.done = true;
                u.status.clear();
            }
            "failed" => {
                u.running = None;
                u.error = if text.is_empty() { "The update failed".into() } else { text.to_string() };
                u.status.clear();
            }
            _ => u.status = text.to_string(),
        }
    }
    let wait = if u.running.is_some() || u.rx.is_some() { 1.0 } else { (UPDATE_EVERY - (t - u.checked)).clamp(1.0, UPDATE_EVERY) };
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
}

/// Update: build and install the fork's newest VideoKraf.app in the background (`<repo>/adzim/update.sh`), as a launchd
/// job of its own, so it goes on if VideoKraf is closed meanwhile; the job removes itself when the script ends.
fn start_update(u: &mut Update) {
    const LABEL: &str = "my.adzim.videokraf.update";
    let (Some(b), Some(dir)) = (u.build.clone(), adzim_dir()) else { return };
    let _ = std::fs::create_dir_all(&dir);
    let status = dir.join("update.status");
    let _ = std::fs::write(&status, "building\tStarting…");
    let log = dir.join("update.log");
    let _ = std::fs::write(&log, "");
    let script = std::path::Path::new(&b.repo).join("adzim/update.sh");
    let quiet = |c: &mut std::process::Command| {
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    };
    let mut rm = std::process::Command::new("/bin/launchctl");
    rm.args(["remove", LABEL]);
    quiet(&mut rm);
    let _ = rm.status();
    let mut cmd = std::process::Command::new("/bin/launchctl");
    cmd.args(["submit", "-l", LABEL, "-o"]).arg(&log).arg("-e").arg(&log);
    cmd.args(["--", "/bin/zsh", "-c", &format!("/bin/zsh \"$0\" \"$1\"; launchctl remove {LABEL}")]).arg(&script).arg(&status);
    quiet(&mut cmd);
    match cmd.status() {
        Ok(s) if s.success() => {
            u.running = Some(now());
            u.status = "Starting…".into();
            u.error.clear();
        }
        Ok(s) => u.error = format!("Could not start the update (launchctl {s})"),
        Err(e) => u.error = format!("Could not start the update: {e}"),
    }
}

/// Restart: open a new VideoKraf at once (`open -n`, its own app, which launchd does not end with this one); its launcher
/// waits until this one has quit (`--videokraf-after <pid>`, it may ask to save first), then starts.
fn restart(ctx: &egui::Context) {
    let Some(app) = bundle() else { return };
    let ok = std::process::Command::new("/usr/bin/open")
        .arg("-n")
        .arg(app)
        .args(["--args", "--videokraf-after", &std::process::id().to_string()])
        .stdin(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// The update banner at the top of the panel: newer commits (Update / Later), the build's progress, or "restart".
fn update_banner(chat: &mut Chat, ui: &mut egui::Ui, t: &Tokens) -> Option<egui::Response> {
    let u = &mut chat.update;
    let newer = u.newer.as_ref().filter(|n| n.head != u.dismissed);
    if !(u.done || u.running.is_some() || newer.is_some() || !u.error.is_empty()) {
        return None;
    }
    let mut resp = None;
    let (mut update, mut later, mut again) = (false, false, false);
    egui::Frame::new().fill(t.control_well).corner_radius(10.0).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if u.done {
            ui.label(RichText::new("PremiereAI has been updated").font(Tokens::semibold(12.5)).color(Color32::from_rgb(0x3f, 0xd0, 0x8a)));
            ui.label(RichText::new("Restart to use the new version. Your project is kept.").font(Tokens::ui(11.0)).color(t.text_dim));
            ui.add_space(4.0);
            let r = ui.add(egui::Button::new(RichText::new("Restart now").font(Tokens::semibold(12.0))).corner_radius(8.0));
            if r.clicked() {
                restart(ui.ctx());
            }
            resp = Some(r);
        } else if let Some(at) = u.running {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0));
                ui.label(RichText::new("Updating PremiereAI…").font(Tokens::semibold(12.5)).color(t.text));
            });
            let mins = ((now() - at) / 60.0).floor();
            ui.label(RichText::new(format!("{} · {mins:.0} min. Keep editing, and keep PremiereAI open while it builds.", u.status)).font(Tokens::ui(11.0)).color(t.text_dim));
        } else if !u.error.is_empty() {
            ui.label(RichText::new("The update did not finish").font(Tokens::semibold(12.5)).color(Color32::from_rgb(0xff, 0x4d, 0x5e)));
            ui.label(RichText::new(short(&u.error, 160)).font(Tokens::ui(11.0)).color(t.text_dim));
            ui.horizontal(|ui| {
                again = ui.add(egui::Button::new(RichText::new("Try again").font(Tokens::ui(12.0))).corner_radius(8.0)).clicked();
                later = ui.add(egui::Button::new(RichText::new("Close").font(Tokens::ui(12.0))).corner_radius(8.0)).clicked();
            });
        } else if let Some(n) = newer.filter(|n| !n.url.is_empty() || !n.installer.is_empty()) {
            // a client build: Update now installs it by itself on Windows (see start_install)
            let name = app_name();
            let inst = u.install.as_ref().and_then(|i| i.lock().ok().map(|s| (s.pct, s.ready, s.error.clone())));
            match &inst {
                Some((_, true, _)) => {
                    ui.label(RichText::new(format!("Installing {name} {}…", n.head)).font(Tokens::semibold(12.5)).color(t.text));
                    ui.label(RichText::new(format!("{name} closes now and opens again when it is done.")).font(Tokens::ui(11.0)).color(t.text_dim));
                }
                Some((pct, false, e)) if e.is_empty() => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(12.0));
                        let p = pct.map_or(String::new(), |f| format!(" · {:.0}%", f * 100.0));
                        ui.label(RichText::new(format!("Downloading {name} {}{p}", n.head)).font(Tokens::semibold(12.5)).color(t.text));
                    });
                    ui.label(RichText::new("Keep editing: it installs when the download is done.").font(Tokens::ui(11.0)).color(t.text_dim));
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
                }
                _ => {
                    ui.label(RichText::new(format!("{name} {} is available", n.head)).font(Tokens::semibold(12.5)).color(t.text));
                    if let Some((_, _, e)) = &inst {
                        ui.label(RichText::new(short(e, 160)).font(Tokens::ui(11.0)).color(Color32::from_rgb(0xff, 0x4d, 0x5e)));
                    } else if !n.subject.is_empty() {
                        ui.label(RichText::new(short(&n.subject, 140)).font(Tokens::ui(11.0)).color(t.text_dim));
                    }
                    ui.add_space(4.0);
                    let mut install = false;
                    ui.horizontal(|ui| {
                        let primary = |text: &str| egui::Button::new(RichText::new(text).font(Tokens::semibold(12.0))).fill(t.accent).corner_radius(8.0);
                        let plain = |text: &str| egui::Button::new(RichText::new(text).font(Tokens::ui(12.0))).corner_radius(8.0);
                        if can_install(&n.installer) {
                            let r = ui
                                .add(primary(if inst.is_some() { "Try again" } else { "Update now" }))
                                .on_hover_text(format!("Downloads and installs {name} {}, then opens it again. Save your work first.", n.head));
                            install = r.clicked();
                            resp = Some(r);
                            if ui.add_enabled(!n.url.is_empty(), plain("Download")).on_hover_text("Opens the download page in your browser").clicked() {
                                open_url(&n.url);
                            }
                        } else {
                            let r = ui.add_enabled(!n.url.is_empty(), primary("Download"));
                            if r.clicked() {
                                open_url(&n.url);
                            }
                            resp = Some(r);
                        }
                        later = ui.add(plain("Later")).clicked();
                    });
                    if install {
                        u.install = Some(start_install(n.installer.clone(), n.sha256.clone(), n.size, n.head.clone(), name.clone()));
                    }
                }
            }
            // the installer is ready and waits for this app to end: close (the app still asks to save open work)
            if matches!(inst, Some((_, true, _))) && !u.closing {
                u.closing = true;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        } else if let Some(n) = newer {
            ui.label(RichText::new("A new PremiereAI is ready to install").font(Tokens::semibold(12.5)).color(t.text));
            let what = if n.count == 1 { "1 change".to_string() } else { format!("{} changes", n.count) };
            ui.label(RichText::new(format!("{what}: {}", short(&n.subject, 90))).font(Tokens::ui(11.0)).color(t.text_dim));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(RichText::new("Update").font(Tokens::semibold(12.0))).fill(t.accent).corner_radius(8.0));
                update = r.clicked();
                resp = Some(r);
                later = ui.add(egui::Button::new(RichText::new("Later").font(Tokens::ui(12.0))).corner_radius(8.0)).clicked();
            });
        }
    });
    if update || again {
        start_update(u);
    }
    if later {
        u.error.clear();
        if let Some(n) = &u.newer {
            u.dismissed = n.head.clone();
        }
    }
    ui.add_space(6.0);
    resp
}

fn switch(ui: &mut egui::Ui, on: bool, t: &Tokens) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    let k = ui.ctx().animate_bool(resp.id, on);
    let p = ui.painter();
    p.rect_filled(r, 10.0, if on { t.accent } else { t.control_well });
    p.rect_stroke(r, 10.0, Stroke::new(1.0, if on { t.accent } else { t.field_border }), StrokeKind::Inside);
    p.circle_filled(pos2(r.min.x + 10.0 + k * 16.0, r.center().y), 7.0, Color32::WHITE);
    resp
}

/// Adzim's round mark: the accent disc with a robot agent's head (antenna, ears, eyes and a smile).
fn avatar(p: &egui::Painter, center: Pos2, r: f32, t: &Tokens) {
    p.circle_filled(center, r, t.accent);
    let w = Color32::WHITE;
    let c = center + vec2(0.0, r * 0.12);
    // the head
    let head = Rect::from_center_size(c, vec2(r * 1.06, r * 0.82));
    p.rect_filled(head, CornerRadius::same((r * 0.22).round().clamp(1.0, 255.0) as u8), w);
    // the ears
    for dx in [-1.0, 1.0] {
        let ear = Rect::from_center_size(c + vec2(dx * r * 0.62, 0.0), vec2(r * 0.14, r * 0.34));
        p.rect_filled(ear, CornerRadius::same((r * 0.06).round().clamp(0.0, 255.0) as u8), w);
    }
    // the antenna
    let top = head.top();
    p.line_segment([pos2(c.x, top), pos2(c.x, top - r * 0.2)], Stroke::new((r * 0.09).max(1.0), w));
    p.circle_filled(pos2(c.x, top - r * 0.26), (r * 0.1).max(1.0), w);
    // the eyes and the smile, in the disc's colour
    for dx in [-1.0, 1.0] {
        p.circle_filled(c + vec2(dx * r * 0.22, -r * 0.08), (r * 0.11).max(1.0), t.accent);
    }
    let sm = r * 0.16;
    p.line_segment([c + vec2(-sm, r * 0.18), c + vec2(sm, r * 0.18)], Stroke::new((r * 0.08).max(1.0), t.accent));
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
    // AiClient: no switch in the header (the brain is picked in Adzim's menu)
    let seg: Vec<(&str, &str, std::sync::Arc<egui::Galley>)> =
        chat.brains().iter().filter(|_| !is_client()).map(|(id, l)| (*id, *l, ui.painter().layout_no_wrap((*l).to_string(), Tokens::semibold(11.5), Color32::WHITE))).collect();
    let seg_w: f32 = seg.iter().map(|(_, _, g)| g.size().x + 20.0).sum();
    // responsive: when the name, the status and the switch don't fit on one row, the switch goes under them
    let stacked = width < seg_w + 190.0;
    let (block, _) = ui.allocate_exact_size(vec2(width, if stacked { 76.0 } else { 44.0 }), Sense::hover());
    let head = Rect::from_min_size(block.min, vec2(width, 44.0));
    let mark_c = pos2(head.min.x + 17.0, head.center().y);
    avatar(ui.painter(), mark_c, 17.0, &t);
    // proxies being made or a transcript: an arc round the mark, as far as the work has got
    if let Some(f) = chat.task.as_ref().map(|t| t.pct.unwrap_or(0.0)).or(chat.proxy_pct) {
        let n = (64.0 * f).ceil().max(2.0) as usize;
        ui.painter().circle_stroke(mark_c, 20.5, Stroke::new(2.0, t.field_border));
        let pts: Vec<Pos2> = (0..=n).map(|k| { let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * f * k as f32 / n as f32; mark_c + vec2(a.cos(), a.sin()) * 20.5 }).collect();
        ui.painter().add(egui::Shape::line(pts, Stroke::new(2.0, t.accent_hover)));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
    let mark_resp = ui.interact(Rect::from_center_size(mark_c, vec2(40.0, 40.0)), ui.scope_id().with("adzim-menu"), Sense::click()).on_hover_text(format!("{} menu", bot_name()));
    if mark_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let menu_opened_now = mark_resp.clicked() && !chat.menu_open;
    if mark_resp.clicked() {
        chat.menu_open = !chat.menu_open;
        chat.usage_open = false;
    }
    app.auto.add_response("adzim.menu", &mark_resp, &format!("{} menu", bot_name()));
    chat.login_tick();
    // Claude Code's sign-in, asked each time the menu opens (its row there has Log in or Sign out, in every build) and
    // now and then
    if menu_opened_now && chat.claude_rx.is_none() {
        chat.check_claude();
    }
    chat.claude_poll();
    chat.claude_tick();
    let (dot, words) = if let Some(b) = chat.login_for() {
        let waiting = if b == "claude" { chat.claude_wait } else { chat.login_state == "waiting" };
        let n = if b == "claude" { "Claude" } else { "ChatGPT" };
        (Color32::from_rgb(0xff, 0xb0, 0x20), if waiting { format!("{n} · signing in…") } else { format!("{n} · not signed in") })
    } else if chat.busy {
        (t.accent_hover, if chat.status.is_empty() { "Working…".to_string() } else { chat.status.clone() })
    } else if let Some(k) = &chat.task {
        (t.accent_hover, k.pct.map_or_else(|| k.label.clone(), |f| format!("{} · {:.0}%", k.label, f * 100.0)))
    } else if let Some(f) = chat.proxy_pct {
        (t.accent_hover, format!("Making proxies · {:.0}%", f * 100.0))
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
    if !seg.is_empty() {
        ui.painter().rect_filled(pill, 13.0, t.control_well);
        ui.painter().rect_stroke(pill, 13.0, Stroke::new(1.0, t.field_border), StrokeKind::Inside);
    }
    let mut x = pill.min.x + 2.0;
    let current = chat.brain_id().to_string();
    for (id, label, g) in seg {
        let r = Rect::from_min_size(pos2(x, pill.min.y + 2.0), vec2(g.size().x + 20.0, 22.0));
        let resp = ui.interact(r, ui.scope_id().with(("adzim-brain", id)), Sense::click()).on_hover_text(format!("{}'s brain: {label}", bot_name()));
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
    // only while the brain is signed in on this computer: signed out, the last account's usage is not shown
    let signed = if chat.brain_id() == "claude" { chat.claude_in == Some(true) } else { chat.login_state == "in" };
    if !signed {
        chat.usage_open = false;
    }
    let usage = if signed { chat.usage.get(chat.brain_id()).cloned() } else { None };
    let frac = usage.as_ref().and_then(Usage::fraction);
    let pct = frac.map_or("–".to_string(), |f| format!("{:.0}%", f * 100.0));
    let pg = ui.painter().layout_no_wrap(pct, Tokens::semibold(11.0), frac.map_or(t.text_faint, usage_colour));
    let ring_w = if signed { 16.0 + 4.0 + pg.size().x } else { 0.0 };
    let ring_right = if stacked { head.max.x } else { pill.min.x - 10.0 };
    let ring_r = Rect::from_min_size(pos2(ring_right - ring_w, head.center().y - 9.0), vec2(ring_w, 18.0));
    if signed {
        ring(ui.painter(), pos2(ring_r.min.x + 8.0, ring_r.center().y), 7.0, frac, &t);
        ui.painter().galley(pos2(ring_r.min.x + 20.0, ring_r.center().y - pg.size().y / 2.0), pg, t.text);
    }
    let brain_name = chat.brain_label();
    let ring_resp = ui.interact(ring_r.expand(3.0), ui.scope_id().with("adzim-usage"), if signed { Sense::click() } else { Sense::hover() });
    if signed && ring_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let opened_now = ring_resp.clicked() && !chat.usage_open;
    if ring_resp.clicked() {
        chat.usage_open = !chat.usage_open;
    }
    app.auto.add_response("adzim.usage", &ring_resp, "Usage");
    // the hover details, while the card is closed
    if !chat.usage_open && signed { ring_resp.on_hover_ui(|ui| {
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
    // ---- Adzim's menu: smooth playback (proxies), with the % while proxies are made
    let mut proxy_resp = None;
    let mut transcribe_resp = None;
    let mut media_browse = false;
    let mut app_auto_media = None;
    let mut lite_pick = None;
    let mut lite_resp = None;
    let lite_now = chat.lite == Some(true);
    if chat.menu_open {
        let proxies_on = app.session.media.use_proxies();
        let mut toggle = None;
        let area = egui::Area::new(egui::Id::unique("adzim-menu-card"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(head.min.x, head.min.y + 44.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).corner_radius(12.0).inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.set_width(250.0);
                    ui.label(RichText::new(bot_name()).font(Tokens::semibold(13.0)).color(t.text));
                    ui.add_space(8.0);
                    // ---- Standard | Lite
                    ui.label(RichText::new("Performance").font(Tokens::ui(12.5)).color(t.text));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let w = (ui.available_width() - 4.0) / 2.0;
                        for (on, label) in [(false, "Standard"), (true, "Lite")] {
                            let sel = lite_now == on;
                            let b = egui::Button::new(RichText::new(label).font(Tokens::semibold(12.0)).color(if sel { Color32::WHITE } else { t.text }))
                                .fill(if sel { t.accent } else { t.control_well })
                                .corner_radius(8.0)
                                .min_size(vec2(w, 26.0));
                            let r = ui.add(b).on_hover_text(if on {
                                "For a Mac with little memory: plays at ¼ resolution from light proxies. Export stays full quality."
                            } else {
                                "Your usual playback settings"
                            });
                            if r.clicked() && !sel {
                                lite_pick = Some(on);
                            }
                            if on {
                                lite_resp = Some(r);
                            }
                        }
                    });
                    ui.label(
                        RichText::new(if lite_now { "Lite: ¼ playback; heavy clips (4K, 10-bit) get light copies, one at a time. Export always uses full quality." } else { "Standard: your own playback settings." })
                            .font(Tokens::ui(11.0))
                            .color(t.text_dim),
                    );
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(190.0);
                            ui.label(RichText::new("Smooth playback (proxies)").font(Tokens::ui(12.5)).color(t.text));
                            ui.label(RichText::new("Edits with light copies of your clips. Export always uses full quality.").font(Tokens::ui(11.0)).color(t.text_dim));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            let r = switch(ui, proxies_on, &t).on_hover_text(if proxies_on { "Turn proxies off" } else { "Turn proxies on" });
                            if r.clicked() {
                                toggle = Some(!proxies_on);
                            }
                            proxy_resp = Some(r);
                        });
                    });
                    ui.add_space(8.0);
                    let (ready, total) = chat.proxy_ready;
                    if let Some(f) = chat.proxy_pct {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Making proxies…").font(Tokens::ui(12.0)).color(t.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(format!("{:.0}%", f * 100.0)).font(Tokens::semibold(12.0)).color(t.accent_hover));
                            });
                        });
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
                        ui.painter().rect_filled(r, 3.0, t.control_well);
                        ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * f, r.height())), 3.0, t.accent_hover);
                        ui.label(RichText::new(format!("{ready} of {total} clips ready")).font(Tokens::ui(11.0)).color(t.text_dim));
                    } else if total == 0 {
                        ui.label(RichText::new("No video files in this project yet.").font(Tokens::ui(11.0)).color(t.text_dim));
                    } else if proxies_on && ready == total {
                        ui.label(RichText::new(format!("All {total} clips ready").to_string()).font(Tokens::ui(11.5)).color(Color32::from_rgb(0x3f, 0xd0, 0x8a)));
                    } else {
                        ui.label(RichText::new(format!("{ready} of {total} clips have proxies")).font(Tokens::ui(11.0)).color(t.text_dim));
                    }
                    if !chat.proxy_error.is_empty() {
                        ui.label(RichText::new(short(&chat.proxy_error, 120)).font(Tokens::ui(11.0)).color(Color32::from_rgb(0xff, 0x4d, 0x5e)));
                    }
                    // ---- Transcribe (Whisper): in the background, by the brain program
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(RichText::new("Transcribe (Whisper)").font(Tokens::ui(12.5)).color(t.text));
                    ui.label(RichText::new("Writes a transcript of every clip with speech, for text-based editing and subtitles. Runs in the background.").font(Tokens::ui(11.0)).color(t.text_dim));
                    ui.add_space(6.0);
                    if let Some(k) = &chat.task {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{}…", k.label)).font(Tokens::ui(12.0)).color(t.text));
                            if let Some(f) = k.pct {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(format!("{:.0}%", f * 100.0)).font(Tokens::semibold(12.0)).color(t.accent_hover));
                                });
                            }
                        });
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
                        ui.painter().rect_filled(r, 3.0, t.control_well);
                        ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * k.pct.unwrap_or(0.0), r.height())), 3.0, t.accent_hover);
                        if !k.detail.is_empty() {
                            ui.label(RichText::new(&k.detail).font(Tokens::ui(11.0)).color(t.text_dim));
                        }
                    } else {
                        let ready = chat.brain_connected();
                        let mut b = None;
                        ui.horizontal(|ui| {
                            b = Some(
                                ui.add_enabled(ready && !chat.transcribe, egui::Button::new(RichText::new(if chat.transcribe { "Starting…" } else { "Transcribe" }).font(Tokens::ui(12.0))).corner_radius(8.0))
                                    .on_hover_text(if ready { "Transcribe the clips that have no transcript yet".to_string() } else { format!("Needs {}'s brain to be connected", bot_name()) }),
                            );
                            // the language of the speech: auto-detect can mistake Malay for English
                            let langs = [("auto", "Auto-detect"), ("ms", "Malay"), ("en", "English")];
                            let cur = if chat.transcribe_lang.is_empty() { "auto" } else { chat.transcribe_lang.as_str() };
                            let shown = langs.iter().find(|(id, _)| *id == cur).map_or("Auto-detect", |(_, l)| *l);
                            let mut pick = None;
                            egui::ComboBox::from_id_salt("adzim-transcribe-lang").selected_text(RichText::new(shown).font(Tokens::ui(11.5))).width(110.0).show_ui(ui, |ui| {
                                for (id, l) in langs {
                                    if ui.selectable_label(cur == id, l).clicked() {
                                        pick = Some(id.to_string());
                                    }
                                }
                            });
                            if let Some(l) = pick {
                                chat.transcribe_lang = l;
                            }
                        });
                        let Some(b) = b else { return };
                        if b.clicked() {
                            chat.transcribe = true;
                            chat.task_note.clear();
                        }
                        transcribe_resp = Some(b);
                        if !chat.task_note.is_empty() {
                            ui.label(RichText::new(short(&chat.task_note, 140)).font(Tokens::ui(11.0)).color(t.text_dim));
                        }
                    }
                    // ---- Media folder: where Adzim puts what it makes for this project (motion graphics, B-roll,
                    // pictures), so the project and its media move to another computer together
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(RichText::new("Media folder").font(Tokens::ui(12.5)).color(t.text));
                    let shown = if chat.media_folder.is_empty() { "Save the project first, or choose a folder" } else { chat.media_folder.as_str() };
                    ui.label(RichText::new(short(shown, 90)).font(Tokens::ui(11.0)).color(t.text_dim)).on_hover_text(shown);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let c = ui.add_enabled(chat.brain_connected(), egui::Button::new(RichText::new("Choose…").font(Tokens::ui(12.0))).corner_radius(8.0))
                            .on_hover_text(format!("Where {} saves motion graphics, B-roll and pictures for this project", bot_name()));
                        media_browse = c.clicked();
                        app_auto_media = Some(c);
                        if !chat.media_folder.is_empty()
                            && ui.add(egui::Button::new(RichText::new(if cfg!(windows) { "Show in Explorer" } else { "Show in Finder" }).font(Tokens::ui(12.0))).corner_radius(8.0)).clicked()
                        {
                            let _ = std::fs::create_dir_all(&chat.media_folder);
                            open_url(&chat.media_folder);
                        }
                    });
                    // ---- the two brains, each with its sign-in on this computer (Log in or Sign out), in every build; an
                    // AiClient picks one by the work (its header has no switch)
                    {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("AI brains").font(Tokens::ui(12.5)).color(t.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if is_client() {
                                    ui.label(RichText::new("Automatic").font(Tokens::ui(11.0)).color(t.text_dim))
                                        .on_hover_text(format!("{} picks the brain for each message", bot_name()));
                                }
                            });
                        });
                        ui.add_space(6.0);
                        let chatgpt_in = match chat.login_state.as_str() {
                            "in" => Some(true),
                            "out" | "error" => Some(false),
                            _ => None,
                        };
                        let (names, roles) = if is_client() {
                            (["Claude Opus 5.5", "ChatGPT Sol"], ["Motion graphics", "Everything else"])
                        } else {
                            (["Claude", "ChatGPT"], ["Claude Code", "Codex"])
                        };
                        let rows = [
                            (names[0], roles[0], chat.claude_in, chat.claude_rx.is_some()),
                            (names[1], roles[1], chatgpt_in, chat.login_state == "waiting"),
                        ];
                        let mut act: Option<(usize, bool)> = None; // (row, signed in now)
                        for (i, (name, role, signed, busy)) in rows.into_iter().enumerate() {
                            egui::Frame::new().fill(t.control_well).corner_radius(10.0).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let dot = match signed {
                                        Some(true) => Color32::from_rgb(0x3f, 0xd0, 0x8a),
                                        Some(false) => Color32::from_rgb(0xff, 0xb0, 0x20),
                                        None => t.text_dim,
                                    };
                                    let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                                    ui.painter().circle_filled(r.center(), 4.0, dot);
                                    ui.add_space(2.0);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.label(RichText::new(name).font(Tokens::semibold(12.5)).color(t.text))
                                            .on_hover_text(if i == 0 { "Claude Opus 5.5, medium effort: for motion graphics" } else { "ChatGPT Sol, default effort: for every other edit" });
                                        let sub = match signed {
                                            Some(true) => format!("{role} · signed in"),
                                            Some(false) => format!("{role} · not signed in"),
                                            None => role.to_string(),
                                        };
                                        ui.label(RichText::new(sub).font(Tokens::ui(11.0)).color(t.text_dim));
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let (label, tip) = match signed {
                                            Some(true) => ("Sign out", "Sign out on this computer"),
                                            _ => ("Log in", "Sign in to your account"),
                                        };
                                        let b = egui::Button::new(RichText::new(if busy { "…" } else { label }).font(Tokens::ui(11.5))).corner_radius(8.0).min_size(vec2(64.0, 24.0));
                                        if ui.add_enabled(!busy, b).on_hover_text(tip).clicked() {
                                            act = Some((i, signed == Some(true)));
                                        }
                                    });
                                });
                            });
                            ui.add_space(4.0);
                        }
                        match act {
                            Some((0, true)) => chat.sign_out_claude(),
                            Some((0, false)) => {
                                open_login("claude");
                                chat.claude_wait = true;
                                chat.menu_open = false;
                            }
                            Some((_, true)) => {
                                chat.login_flag("logout");
                                chat.menu_open = false;
                            }
                            Some((_, false)) => {
                                chat.start_login();
                                chat.menu_open = false;
                            }
                            None => {}
                        }
                    }
                    // ---- this build
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    let u = &chat.update;
                    let ver = u.build.as_ref().map_or_else(|| "PremiereAI (dev build)".to_string(), |b| format!("{} {}", app_name(), b.label()));
                    let state = if u.done {
                        "updated, restart".to_string()
                    } else if u.running.is_some() {
                        "updating…".to_string()
                    } else if let Some(n) = u.newer.as_ref().filter(|n| !n.url.is_empty()) {
                        format!("{} available", n.head)
                    } else if let Some(n) = &u.newer {
                        format!("{} new", n.count)
                    } else if u.build.is_some() {
                        "up to date".to_string()
                    } else {
                        String::new()
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(ver).font(Tokens::ui(11.0)).color(t.text_dim));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(state).font(Tokens::ui(11.0)).color(t.text_dim));
                        });
                    });
                });
            });
        let at = ui.input(|i| if i.pointer.any_click() { i.pointer.interact_pos() } else { None });
        let outside = !menu_opened_now && at.is_some_and(|p| !area.response.rect.contains(p) && !Rect::from_center_size(mark_c, vec2(40.0, 40.0)).contains(p));
        if outside || ui.input(|i| i.key_pressed(Key::Escape)) {
            chat.menu_open = false;
        }
        if let Some(on) = toggle {
            match app.session.execute("media.toggleProxies", json!({ "enabled": on })) {
                Ok(_) => {
                    chat.proxy_error.clear();
                    chat.proxy_check = 0.0; // look again now: clips without proxies are sent at once
                }
                Err(e) => chat.proxy_error = e.to_string(),
            }
        }
    }
    if let Some(r) = &proxy_resp {
        app.auto.add_response("adzim.proxy", r, "Smooth playback (proxies)");
    }
    if let Some(r) = &transcribe_resp {
        app.auto.add_response("adzim.transcribe", r, "Transcribe (Whisper)");
    }
    if let Some(r) = &lite_resp {
        app.auto.add_response("adzim.lite", r, "Lite mode");
    }
    if let Some(r) = &app_auto_media {
        app.auto.add_response("adzim.media", r, "Media folder");
    }
    if media_browse {
        let at = (!app.adzim.media_folder.is_empty()).then(|| app.adzim.media_folder.clone());
        app.pick_ui(FileDialog::Folder { at }, |app, paths| {
            if let Some(dir) = paths.into_iter().next() {
                app.adzim.media_folder = dir.clone();
                app.adzim.media_pick = Some(dir);
            }
        });
    }
    if let Some(on) = lite_pick {
        set_lite(app, on);
    }
    let chat = &mut app.adzim;
    // the brain's task moves on its own: keep drawing while it runs
    if chat.task.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
    let text_x = head.min.x + 42.0;
    let clip_r = Rect::from_min_max(pos2(text_x, head.min.y), pos2(ring_r.min.x - 8.0, head.max.y));
    let pc = ui.painter().with_clip_rect(clip_r);
    pc.text(pos2(text_x, head.center().y - 8.0), Align2::LEFT_CENTER, bot_name(), Tokens::semibold(14.5), t.text);
    pc.circle_filled(pos2(text_x + 4.0, head.center().y + 9.0), 3.5, dot);
    pc.text(pos2(text_x + 13.0, head.center().y + 9.0), Align2::LEFT_CENTER, words, Tokens::ui(11.5), t.text_dim);
    ui.add_space(6.0);
    let sep_y = ui.cursor().min.y;
    ui.painter().hline(block.min.x..=block.max.x, sep_y, Stroke::new(1.0, t.separator));
    ui.add_space(4.0);
    if let Some(r) = update_banner(chat, ui, &t) {
        app.auto.add_response("adzim.update", &r, "Update PremiereAI");
    }
    let chat = &mut app.adzim;

    // ---- ChatGPT not signed in: the login screen takes the place of the chat
    if chat.needs_login() {
        login_screen(chat, ui, &t);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        return;
    }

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
    let mut login_now = false;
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
                    ui.label(RichText::new(format!("Hi, I'm {}", bot_name())).font(Tokens::semibold(16.0)).color(t.text));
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
                            let said = ui.label(RichText::new(&l.text).font(Tokens::ui(13.0)).color(t.text));
                            // drag over the text to select part of it (⌘C), or copy the whole message here
                            said.context_menu(|ui| {
                                if ui.button("Copy message").clicked() {
                                    ui.ctx().copy_text(l.text.clone());
                                    ui.close();
                                }
                            });
                            if !l.files.is_empty() {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                                    for f in &l.files {
                                        chip(ui, &t, f, false);
                                    }
                                });
                            }
                            if let Some(b) = &l.login {
                                ui.add_space(6.0);
                                let name = if b == "chatgpt" { "ChatGPT" } else { "Claude" };
                                let (label, tip) = if b == "chatgpt" {
                                    ("Log in with ChatGPT".to_string(), "Opens ChatGPT's sign-in page in your browser")
                                } else {
                                    (format!("Log in to {name}"), "Opens Terminal with the login command")
                                };
                                let r = ui.add(egui::Button::new(RichText::new(label).font(Tokens::semibold(12.0)).color(Color32::WHITE)).fill(t.accent).corner_radius(8.0))
                                    .on_hover_text(tip);
                                if r.clicked() {
                                    if b == "chatgpt" {
                                        login_now = true;
                                    } else {
                                        open_login(b);
                                    }
                                }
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
                                .hint_text(format!("Message {}…  (Shift+Enter for a new line)", bot_name())),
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
            let add = round_button(ui, "adzim-attach", Icon::Plus, 28.0, None, t.text, &t, true).on_hover_text("Add references: pictures, video, audio, documents, or a zip to unpack into the project (or drop files here)");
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
            // AiClient: the brain, model and effort are picked by the work (see Adzim's menu), so no pickers
            if is_client() {
                ui.label(small("Auto")).on_hover_text("Motion graphics: Claude Opus 5.5, medium effort. Everything else: ChatGPT Sol.");
            } else {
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
                    .on_hover_text(format!("{} model for {}", chat.brain_label(), bot_name()));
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
                    .on_hover_text(format!("Effort: how deeply {} thinks (higher = more careful, slower)", bot_name()));
                if let Some(e) = pick_effort {
                    let b = chat.brain_id().to_string();
                    chat.effort.insert(b, e);
                }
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
    if login_now {
        chat.start_login();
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

// ---- PremiereAI: login, History and Release notes

/// The login screen: ChatGPT is signed in to in the browser (the brain runs `codex login` with no window), and the panel
/// follows it through `login.json`. The editor never sees a terminal.
fn login_screen(chat: &mut Chat, ui: &mut egui::Ui, t: &Tokens) {
    if chat.login_for() == Some("claude") {
        return claude_login_screen(chat, ui, t);
    }
    let waiting = chat.login_state == "waiting";
    ui.add_space((ui.available_height() * 0.12).min(48.0));
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
        avatar(ui.painter(), r.center(), 28.0, t);
        ui.add_space(12.0);
        ui.label(RichText::new("Sign in to ChatGPT").font(Tokens::semibold(16.0)).color(t.text));
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("{} works with your own ChatGPT account.\nSign in once on this computer: it opens in your browser.", bot_name()))
                .font(Tokens::ui(12.0))
                .color(t.text_dim),
        );
        ui.add_space(16.0);
        if waiting {
            ui.horizontal(|ui| {
                let w = 18.0 + 8.0 + ui.painter().layout_no_wrap("Waiting for you in the browser…".into(), Tokens::ui(12.0), t.text).size().x;
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                ui.add(egui::Spinner::new().size(18.0).color(t.accent));
                ui.label(RichText::new("Waiting for you in the browser…").font(Tokens::ui(12.0)).color(t.text));
            });
            if !chat.login_detail.is_empty() {
                ui.add_space(2.0);
                ui.label(RichText::new(&chat.login_detail).font(Tokens::ui(11.0)).color(t.text_dim));
            }
            ui.add_space(12.0);
            let again = egui::Button::new(RichText::new("Open the sign-in page again").font(Tokens::ui(12.0))).corner_radius(8.0).min_size(vec2(220.0, 30.0));
            if ui.add_enabled(!chat.login_url.is_empty(), again).on_hover_text("If the browser did not open, or you closed it").clicked() {
                open_url(&chat.login_url);
            }
            ui.add_space(4.0);
            if ui.add(egui::Button::new(RichText::new("Cancel").font(Tokens::ui(12.0))).frame(false)).clicked() {
                chat.login_flag("login_cancel");
            }
        } else {
            let b = egui::Button::new(RichText::new("Log in with ChatGPT").font(Tokens::semibold(13.5)).color(Color32::WHITE))
                .fill(t.accent)
                .corner_radius(10.0)
                .min_size(vec2(220.0, 36.0));
            if ui.add(b).on_hover_text("Opens ChatGPT's sign-in page in your browser").clicked() {
                chat.start_login();
            }
            if chat.login_state == "error" || chat.login_detail.contains("Try again") {
                ui.add_space(8.0);
                ui.label(RichText::new(&chat.login_detail).font(Tokens::ui(11.5)).color(Color32::from_rgb(0xff, 0x4d, 0x5e)));
            }
        }
        ui.add_space(18.0);
        ui.label(
            RichText::new(format!("Your password goes only to OpenAI's own page.\n{}'s work counts toward your ChatGPT plan.", bot_name()))
                .font(Tokens::ui(10.5))
                .color(t.text_faint),
        );
    });
}

/// Claude Code is not signed in on this computer: its Log in opens Terminal with `claude auth login` (which opens
/// Anthropic's page in the browser); the panel asks again every few seconds until it is in.
fn claude_login_screen(chat: &mut Chat, ui: &mut egui::Ui, t: &Tokens) {
    ui.add_space((ui.available_height() * 0.12).min(48.0));
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
        avatar(ui.painter(), r.center(), 28.0, t);
        ui.add_space(12.0);
        ui.label(RichText::new("Sign in to Claude").font(Tokens::semibold(16.0)).color(t.text));
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("{} works with your own Claude account (Claude Code).\nSign in once on this computer.", bot_name()))
                .font(Tokens::ui(12.0))
                .color(t.text_dim),
        );
        ui.add_space(16.0);
        if chat.claude_wait {
            ui.horizontal(|ui| {
                let msg = "Finish signing in in Terminal and the browser…";
                let w = 18.0 + 8.0 + ui.painter().layout_no_wrap(msg.into(), Tokens::ui(12.0), t.text).size().x;
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                ui.add(egui::Spinner::new().size(18.0).color(t.accent));
                ui.label(RichText::new(msg).font(Tokens::ui(12.0)).color(t.text));
            });
            ui.add_space(12.0);
            let again = egui::Button::new(RichText::new("Open Terminal again").font(Tokens::ui(12.0))).corner_radius(8.0).min_size(vec2(220.0, 30.0));
            if ui.add(again).clicked() {
                open_login("claude");
            }
            ui.add_space(4.0);
            if ui.add(egui::Button::new(RichText::new("Cancel").font(Tokens::ui(12.0))).frame(false)).clicked() {
                chat.claude_wait = false;
            }
        } else {
            let b = egui::Button::new(RichText::new("Log in with Claude").font(Tokens::semibold(13.5)).color(Color32::WHITE))
                .fill(t.accent)
                .corner_radius(10.0)
                .min_size(vec2(220.0, 36.0));
            if ui.add(b).on_hover_text("Opens Terminal with Claude Code's login, which opens Anthropic's page in your browser").clicked() {
                open_login("claude");
                chat.claude_wait = true;
            }
            ui.add_space(6.0);
            if ui.add(egui::Button::new(RichText::new("Use ChatGPT instead").font(Tokens::ui(12.0))).frame(false)).clicked() {
                chat.brain = "chatgpt".into();
            }
        }
        ui.add_space(18.0);
        ui.label(
            RichText::new(format!("Your password goes only to Anthropic's own page.\n{}'s work counts toward your Claude plan.", bot_name()))
                .font(Tokens::ui(10.5))
                .color(t.text_faint),
        );
    });
}

/// Opens a command window with the brain's login command (Windows: the app's own tools come first on PATH).
/// Claude Code's program: on the PATH, or where its own installer puts it (`~/.local/bin`).
fn find_claude() -> std::path::PathBuf {
    let exe = if cfg!(windows) { "claude.exe" } else { "claude" };
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(std::path::PathBuf::from);
    let local = home.map(|h| h.join(".local/bin").join(exe)).filter(|p| p.is_file());
    local.unwrap_or_else(|| std::path::PathBuf::from(exe))
}

#[cfg(windows)]
fn open_login(brain: &str) {
    // Claude: Claude Code is installed first if this computer has none (Anthropic's own installer), then its login
    let cmd = if brain == "chatgpt" {
        "codex login".to_string()
    } else {
        "set \"PATH=%USERPROFILE%\\.local\\bin;%PATH%\" & (where claude >nul 2>nul || (echo Installing Claude Code... & powershell -NoProfile -ExecutionPolicy Bypass -Command \"irm https://claude.ai/install.ps1 | iex\")) & claude auth login".to_string()
    };
    use std::os::windows::process::CommandExt;
    // a console window of its own (CREATE_NEW_CONSOLE); the line goes to cmd as it is (raw), so `&` chains the two
    let line = format!("/k echo {}: log in, then go back and send your message again. & {cmd}", app_name());
    let _ = std::process::Command::new("cmd.exe").raw_arg(line).creation_flags(0x0000_0010).spawn();
}

/// Opens Terminal with the brain's login command (`claude auth login` or `codex login`).
#[cfg(not(windows))]
fn open_login(brain: &str) {
    let cmd = if brain == "chatgpt" { "codex login" } else { "claude auth login" };
    let script = format!(
        "tell application \"Terminal\"\nactivate\ndo script \"export PATH=$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH; clear; echo 'PremiereAI: log in, then go back to PremiereAI and send your message again.'; {cmd}\"\nend tell"
    );
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Reads this build's release notes and records this build in `versions.json` (once).
fn load_notes(chat: &mut Chat) {
    if chat.notes.is_some() {
        return;
    }
    let notes: Vec<Release> = resource("release-notes.json")
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    chat.notes = Some(notes);
    let Some(dir) = adzim_dir() else { return };
    let f = dir.join("versions.json");
    let v: Value = std::fs::read_to_string(&f).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    chat.installed = v.get("installed").cloned().and_then(|x| serde_json::from_value(x).ok()).unwrap_or_default();
    let seen = v.get("seen").and_then(Value::as_str).unwrap_or_default().to_string();
    if chat.update.build.is_none() {
        chat.update.build = read_build();
    }
    let Some(b) = chat.update.build.clone() else { return };
    if chat.installed.last().is_none_or(|i| i.commit != b.commit) {
        chat.installed.push(Installed { commit: b.commit.clone(), label: b.label(), t: now() });
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&f, json!({ "installed": chat.installed, "seen": seen }).to_string());
    }
    // a new build since the notes were last opened (not the very first one this Mac ran)
    chat.notes_unseen = seen != b.commit && chat.installed.len() > 1;
}

fn save_seen(chat: &Chat) {
    let (Some(dir), Some(b)) = (adzim_dir(), chat.update.build.as_ref()) else { return };
    let _ = std::fs::write(dir.join("versions.json"), json!({ "installed": chat.installed, "seen": b.commit }).to_string());
}

/// Whether a build newer than the last one whose notes were opened is running (the header's dot).
pub fn notes_unseen(app: &mut FilmcraftApp) -> bool {
    load_notes(&mut app.adzim);
    app.adzim.notes_unseen
}

/// The header's What's new: opens or closes the release notes.
pub fn toggle_notes(app: &mut FilmcraftApp) {
    let chat = &mut app.adzim;
    load_notes(chat);
    chat.notes_open = !chat.notes_open;
    if chat.notes_unseen {
        chat.notes_unseen = false;
        save_seen(chat);
    }
}

/// The release notes window: every build version since PremiereAI began, newest first, each opened with a click.
pub fn release_notes(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let t = app.tokens;
    let chat = &mut app.adzim;
    if !chat.notes_open {
        return;
    }
    let mut open = true;
    let releases = chat.notes.clone().unwrap_or_default();
    let installed = chat.installed.clone();
    let this = chat.update.build.clone();
    egui::Window::new("PremiereAI Release Notes").id(egui::Id::unique("adzim-notes-window")).open(&mut open).default_size(vec2(560.0, 520.0)).collapsible(false).show(ctx, |ui| {
        if let Some(b) = &this {
            ui.label(RichText::new(format!("You are running PremiereAI {}", b.label())).font(Tokens::semibold(12.5)).color(t.text));
        } else {
            ui.label(RichText::new("Development build").color(t.text_dim));
        }
        let total: usize = releases.iter().map(|r| r.notes.len()).sum();
        ui.label(RichText::new(format!("{} builds · {total} changes since development began. Click a build to see its changes.", releases.len())).font(Tokens::ui(11.0)).color(t.text_dim));
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if releases.is_empty() {
                ui.label(RichText::new("No release notes in this build.").color(t.text_dim));
            }
            for (k, r) in releases.iter().enumerate() {
                let current = this.as_ref().is_some_and(|b| b.pai_version == r.version);
                let ran = installed.iter().any(|i| r.notes.iter().any(|n| n.commit == i.commit));
                let mut title = format!("PremiereAI {}   ·   {}   ·   {} change{}", r.version, nice_date(&r.date), r.notes.len(), if r.notes.len() == 1 { "" } else { "s" });
                if current {
                    title.push_str("   ·   this build");
                } else if ran {
                    title.push_str("   ·   installed here");
                }
                let head = RichText::new(title).font(Tokens::semibold(12.5)).color(if current { t.accent_hover } else { t.text });
                egui::CollapsingHeader::new(head).id_salt(("release", &r.version)).default_open(k == 0).show(ui, |ui| {
                    for n in &r.notes {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("•").color(t.accent_hover));
                            ui.label(RichText::new(&n.subject).font(Tokens::ui(12.0)).color(t.text));
                        });
                        if !n.body.trim().is_empty() {
                            ui.indent(("note-body", &n.commit), |ui| {
                                ui.label(RichText::new(n.body.trim()).font(Tokens::ui(11.0)).color(t.text_dim));
                            });
                        }
                        ui.add_space(3.0);
                    }
                });
                ui.add_space(2.0);
            }
        });
    });
    chat.notes_open = open;
}

/// "2026-12-04" -> "4 Dec 2026"
fn nice_date(d: &str) -> String {
    chrono::NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d").map_or_else(|_| d.to_string(), |x| x.format("%-d %b %Y").to_string())
}

// ---- AiClient's "Update now" (Windows): the new installer is downloaded and checked here, the app closes (the editor
// can still save), and once it is gone the installer runs by itself (/SILENT: a progress window, no questions). It
// closes the other AiClient app if that is open, installs over this version and opens this app again (/RELAUNCH).

/// An update being installed: how much of the installer is here, it is ready (the app now closes), or what went wrong.
#[derive(Debug, Default)]
pub struct Install {
    pub pct: Option<f32>,
    pub ready: bool,
    pub error: String,
}

pub type InstallState = std::sync::Arc<std::sync::Mutex<Install>>;

/// Starts "Update now": downloads `installer` (`size` bytes, `sha256` from latest.json) in the background, checks it,
/// and leaves a hidden PowerShell waiting for this process to end, which then runs it and reopens `app`.
pub fn start_install(installer: String, sha256: String, size: u64, version: String, app: String) -> InstallState {
    let state: InstallState = std::sync::Arc::default();
    let st = state.clone();
    let fail = move |st: &InstallState, e: String| {
        if let Ok(mut s) = st.lock() {
            s.error = e;
        }
    };
    let _ = std::thread::Builder::new().name("aiclient-install".into()).spawn(move || {
        let safe = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect::<String>();
        let dest = std::env::temp_dir().join(format!("AiClient-Setup-{}.exe", safe(&version)));
        let _ = std::fs::remove_file(&dest);
        let mut c = std::process::Command::new("curl");
        c.args(["-fsSL", "--max-time", "1800", "-o"]).arg(&dest).arg(&installer).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        // curl, then the GitHub CLI (a private release repo); the % from the file's size as it grows
        let run = |c: &mut std::process::Command| -> bool {
            let Ok(mut child) = install_no_window(c).stdout(std::process::Stdio::null()).spawn() else { return false };
            loop {
                match child.try_wait() {
                    Ok(Some(s)) => return s.success(),
                    Ok(None) => {
                        let got = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                        if let Ok(mut s) = st.lock() {
                            s.pct = (size > 0).then(|| (got as f32 / size as f32).min(1.0));
                        }
                        std::thread::sleep(std::time::Duration::from_millis(300));
                    }
                    Err(_) => return false,
                }
            }
        };
        let ok = run(&mut c) || gh_command(&installer, Some(&dest)).is_some_and(|mut g| run(&mut g));
        if !ok {
            return fail(&st, "The download did not finish. Check the internet connection and try again.".into());
        }
        // the file is the one latest.json names (its SHA-256), not a broken or swapped download
        let q = |s: &str| s.replace('\'', "''");
        let path = dest.to_string_lossy().to_string();
        if !sha256.is_empty() {
            let mut h = std::process::Command::new("powershell.exe");
            h.args(["-NoProfile", "-Command", &format!("(Get-FileHash -LiteralPath '{}' -Algorithm SHA256).Hash", q(&path))]);
            let got = install_no_window(&mut h).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            if !got.eq_ignore_ascii_case(sha256.trim()) {
                let _ = std::fs::remove_file(&dest);
                return fail(&st, "The downloaded update did not match its checksum, so it was not installed.".into());
            }
        }
        let script = format!(
            "Wait-Process -Id {} -ErrorAction SilentlyContinue; Start-Sleep -Seconds 2; Start-Process -FilePath '{}' -ArgumentList '/SILENT','/SUPPRESSMSGBOXES','/NORESTART','/CLOSEAPPLICATIONS','/RELAUNCH=\"{}\"'",
            std::process::id(),
            q(&path),
            q(&app).replace('"', "")
        );
        let mut w = std::process::Command::new("powershell.exe");
        w.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        match install_no_window(&mut w).spawn() {
            Ok(_) => {
                if let Ok(mut s) = st.lock() {
                    s.pct = Some(1.0);
                    s.ready = true;
                }
            }
            Err(e) => fail(&st, format!("Could not start the installer: {e}")),
        }
    });
    state
}

/// Hides the console window of a program started for the update (Windows).
/// The same file through the GitHub CLI (its own sign-in) when plain curl can't reach it: the release repo is private.
/// `raw.githubusercontent.com/<owner>/<repo>/<branch>/<path>` is read with `gh api` (to stdout);
/// `github.com/<owner>/<repo>/releases/download/<tag>/<name>` is saved to `dest` with `gh release download`.
fn gh_command(url: &str, dest: Option<&std::path::Path>) -> Option<std::process::Command> {
    let gh = if cfg!(windows) && std::path::Path::new(r"C:\Program Files\GitHub CLI\gh.exe").exists() { r"C:\Program Files\GitHub CLI\gh.exe" } else { "gh" };
    let mut c = std::process::Command::new(gh);
    if let Some(rest) = url.strip_prefix("https://raw.githubusercontent.com/") {
        let p: Vec<&str> = rest.splitn(4, '/').collect();
        let [owner, repo, branch, path] = p[..] else { return None };
        c.args(["api", &format!("repos/{owner}/{repo}/contents/{path}?ref={branch}"), "-H", "Accept: application/vnd.github.raw"]);
    } else if let Some(rest) = url.strip_prefix("https://github.com/") {
        let p: Vec<&str> = rest.split('/').collect();
        let [owner, repo, "releases", "download", tag, name] = p[..] else { return None };
        c.args(["release", "download", tag, "-R", &format!("{owner}/{repo}"), "-p", name, "--clobber", "-O"]).arg(dest?);
    } else {
        return None;
    }
    c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    Some(c)
}

fn install_no_window(c: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// "Update now" is offered: Windows (the installer is a Windows program) and a latest.json that names the installer.
pub fn can_install(installer: &str) -> bool {
    cfg!(windows) && installer.starts_with("https://")
}
