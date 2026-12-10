//! AiClient: the window clients open first. It lists the apps installed beside it (PremiereAI (Client), VectorAI
//! (Client): every folder with an `adzim\build.json` that says `"client": true`), opens them through their own
//! launchers, and checks the release repo's latest.json: when a newer AiClient is out, "Update now" downloads the
//! installer, checks its SHA-256, closes this window and installs it (/SILENT), then opens AiClient again.
//!
//! Installed as `AiClient.exe` at the top of the install folder (adzim/build-client.ps1). `AICLIENT_ROOT` points it
//! at another folder (to try it on a Mac).
//!
//! The editor's own apps use it too, as `AILauncher.exe` (adzim/build-windows.ps1): with no client app beside it, it lists
//! the apps whose `build.json` says `"client": false` (PremiereAI, VectorAI, WordAI) and has no update check.
//!
//! Every app on a computer shares that computer's Claude Code and ChatGPT (Codex) sign-ins, in the user's profile: the
//! hub shows both and signs out of both at once (`claude auth logout`, `codex logout`), for every app.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

mod robot_rgba;

use egui::{Align, Color32, CornerRadius, FontId, Layout, Margin, RichText, vec2};

const ACCENT: Color32 = Color32::from_rgb(0xe8, 0x44, 0x5f);
const BG: Color32 = Color32::from_rgb(0x1d, 0x1d, 0x1d);
const CARD: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
const DIM: Color32 = Color32::from_rgb(0x9a, 0x9a, 0x9a);
const GREEN: Color32 = Color32::from_rgb(0x3f, 0xd0, 0x8a);
const CHECK_EVERY: f64 = 30.0 * 60.0;

/// One app installed beside AiClient.
struct App {
    name: String,
    dir: PathBuf,
    version: String,
    color: Color32,
}

/// What the release repo says.
#[derive(Clone, Default)]
struct Latest {
    version: String,
    notes: String,
    installer: String,
    sha256: String,
    size: u64,
    page: String,
}

enum Check {
    Checking(Receiver<Result<Latest, String>>),
    Done(Latest),
    Failed(String),
}

#[derive(Default)]
struct Install {
    pct: Option<f32>,
    ready: bool,
    error: String,
}

/// One brain's sign-in on this computer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SignIn {
    Checking,
    In,
    Out,
    /// The tool is not on this computer (Claude Code comes with its first sign-in): nobody is signed in.
    Missing,
    Unknown,
}

impl SignIn {
    fn label(self) -> (&'static str, Color32) {
        match self {
            Self::Checking => ("Checking…", DIM),
            Self::In => ("Signed in", GREEN),
            Self::Out => ("Signed out", DIM),
            Self::Missing => ("Not installed", DIM),
            Self::Unknown => ("Unknown", ACCENT),
        }
    }
}

/// Claude's and ChatGPT's sign-ins, shared by every app on this computer.
struct Accounts {
    claude: SignIn,
    chatgpt: SignIn,
    /// A check or a sign-out under way: its answer (Claude, ChatGPT).
    rx: Option<Receiver<(SignIn, SignIn)>>,
    signing_out: bool,
    confirm: bool,
    checked_at: f64,
    note: String,
}

const ACCOUNTS_EVERY: f64 = 2.0 * 60.0;

struct Hub {
    root: PathBuf,
    apps: Vec<App>,
    /// The editor's own apps (`"client": false`): no update check.
    owner: bool,
    update_url: String,
    check: Option<Check>,
    checked_at: f64,
    install: Option<Arc<Mutex<Install>>>,
    accounts: Accounts,
    note: String,
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// "1.10" > "1.9": dotted numbers, part by part.
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

/// Console programs (curl, PowerShell) run without a window.
fn quiet(c: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c.stdin(std::process::Stdio::null())
}

/// The apps beside the hub, PremiereAI first: the client apps, or with none, the editor's own (`owner` true).
fn find_apps(root: &Path) -> (Vec<App>, String, bool) {
    let mut client = Vec::new();
    let mut own = Vec::new();
    let mut url = String::new();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let dir = entry.path();
        let Some(b) = std::fs::read_to_string(dir.join("adzim/build.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else {
            continue;
        };
        let name = b["app_name"].as_str().unwrap_or_default().to_string();
        if name.is_empty() || (cfg!(windows) && !dir.join(format!("{name}.exe")).is_file()) {
            continue;
        }
        let is_client = b["client"] == true;
        if is_client && url.is_empty() {
            url = b["update_url"].as_str().unwrap_or_default().to_string();
        }
        let version = b["pai_version"].as_str().filter(|v| !v.is_empty()).or_else(|| b["version"].as_str()).unwrap_or("?").to_string();
        let color = if name.starts_with("Vector") {
            Color32::from_rgb(0x3b, 0x82, 0xf6)
        } else if name.starts_with("Word") {
            Color32::from_rgb(0x8b, 0x5c, 0xf6)
        } else {
            ACCENT
        };
        if is_client { &mut client } else { &mut own }.push(App { name, dir, version, color });
    }
    let owner = client.is_empty() && !own.is_empty();
    let mut apps = if owner { own } else { client };
    apps.sort_by_key(|a| (!a.name.starts_with("Premiere"), a.name.clone()));
    (apps, url, owner)
}

/// A tool the brains use: the apps' own `tools\` first, then Claude Code's installer's `~/.local/bin`, then the PATH
/// (as the brains' `exe()` finds it).
fn tool_path(apps: &[App], name: &str) -> PathBuf {
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    if let Some(p) = apps.iter().map(|a| a.dir.join("tools").join(&file)).find(|p| p.is_file()) {
        return p;
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if let Some(p) = home.map(|h| h.join(".local").join("bin").join(&file)).filter(|p| p.is_file()) {
        return p;
    }
    PathBuf::from(name)
}

/// A status command's answer: exit 0 is signed in.
fn sign_in(exe: &Path, args: &[&str]) -> SignIn {
    let mut c = std::process::Command::new(exe);
    c.args(args);
    match quiet(&mut c).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status() {
        Ok(s) if s.success() => SignIn::In,
        Ok(_) => SignIn::Out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => SignIn::Missing,
        Err(_) => SignIn::Unknown,
    }
}

/// Signs out of both when `sign_out`, then reads both sign-ins, in a thread: the answer is (Claude, ChatGPT).
fn accounts_job(apps: &[App], sign_out: bool) -> Option<Receiver<(SignIn, SignIn)>> {
    let claude = tool_path(apps, "claude");
    let codex = tool_path(apps, "codex");
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("hub-accounts".into())
        .spawn(move || {
            if sign_out {
                // an answer other than 0 (already signed out, not installed) is fine: the status below is what counts
                let _ = sign_in(&claude, &["auth", "logout"]);
                let _ = sign_in(&codex, &["logout"]);
            }
            let c = sign_in(&claude, &["auth", "status", "--text"]);
            let g = sign_in(&codex, &["login", "status"]);
            let _ = tx.send((c, g));
        })
        .ok()?;
    Some(rx)
}

fn fetch(url: &str) -> Result<Latest, String> {
    if url.is_empty() {
        return Err("No update address in this install".into());
    }
    let out = quiet(std::process::Command::new("curl").args(["-fsSL", "--max-time", "20", url]))
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .or_else(|| quiet(&mut gh_command(url, None)?).output().ok().filter(|o| o.status.success()));
    let Some(out) = out else {
        return Err("Can't reach the release repo. Check the internet connection, and that GitHub CLI is signed in (gh auth login).".into());
    };
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| "The release info is unreadable".to_string())?;
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Ok(Latest {
        version: s("version"),
        notes: s("notes"),
        installer: s("installer"),
        sha256: s("sha256"),
        size: v["size"].as_u64().unwrap_or(0),
        page: s("url"),
    })
}

/// Downloads the installer, checks its SHA-256, and leaves a hidden PowerShell that waits for this window to close,
/// then runs it silently; the installer opens AiClient again (/HUB).
fn start_install(l: Latest) -> Arc<Mutex<Install>> {
    let state = Arc::new(Mutex::new(Install::default()));
    let st = state.clone();
    let fail = |st: &Arc<Mutex<Install>>, e: String| {
        if let Ok(mut s) = st.lock() {
            s.error = e;
        }
    };
    let _ = std::thread::Builder::new().name("aiclient-install".into()).spawn(move || {
        let safe: String = l.version.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
        let dest = std::env::temp_dir().join(format!("AiClient-Setup-{safe}.exe"));
        let _ = std::fs::remove_file(&dest);
        let mut c = std::process::Command::new("curl");
        c.args(["-fsSL", "--max-time", "1800", "-o"]).arg(&dest).arg(&l.installer).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        // curl, then the GitHub CLI (a private release repo); the % from the file's size as it grows
        let run = |c: &mut std::process::Command| -> bool {
            let Ok(mut child) = quiet(c).stdout(std::process::Stdio::null()).spawn() else { return false };
            loop {
                match child.try_wait() {
                    Ok(Some(s)) => return s.success(),
                    Ok(None) => {
                        let got = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                        if let Ok(mut s) = st.lock() {
                            s.pct = (l.size > 0).then(|| (got as f32 / l.size as f32).min(1.0));
                        }
                        std::thread::sleep(std::time::Duration::from_millis(300));
                    }
                    Err(_) => return false,
                }
            }
        };
        if !(run(&mut c) || gh_command(&l.installer, Some(&dest)).is_some_and(|mut g| run(&mut g))) {
            return fail(&st, "The download did not finish. Check the internet connection and try again.".into());
        }
        let q = |s: &str| s.replace('\'', "''");
        let path = dest.to_string_lossy().to_string();
        if !l.sha256.is_empty() {
            let mut h = std::process::Command::new("powershell.exe");
            h.args(["-NoProfile", "-Command", &format!("(Get-FileHash -LiteralPath '{}' -Algorithm SHA256).Hash", q(&path))]);
            let got = quiet(&mut h).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            if !got.eq_ignore_ascii_case(l.sha256.trim()) {
                let _ = std::fs::remove_file(&dest);
                return fail(&st, "The download did not match its checksum, so it was not installed.".into());
            }
        }
        let script = format!(
            "Wait-Process -Id {} -ErrorAction SilentlyContinue; Start-Sleep -Seconds 1; Start-Process -FilePath '{}' -ArgumentList '/SILENT','/SUPPRESSMSGBOXES','/NORESTART','/CLOSEAPPLICATIONS','/HUB=1'",
            std::process::id(),
            q(&path)
        );
        let mut w = std::process::Command::new("powershell.exe");
        w.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        match quiet(&mut w).spawn() {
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
    } else {
        let rest = url.strip_prefix("https://github.com/")?;
        let p: Vec<&str> = rest.split('/').collect();
        let [owner, repo, "releases", "download", tag, name] = p[..] else { return None };
        c.args(["release", "download", tag, "-R", &format!("{owner}/{repo}"), "-p", name, "--clobber", "-O"]).arg(dest?);
    }
    c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    Some(c)
}

fn open_url(url: &str) {
    let mut c = std::process::Command::new(if cfg!(windows) { "explorer.exe" } else { "open" });
    let _ = quiet(c.arg(url)).spawn();
}

impl Hub {
    fn new() -> Self {
        let root = std::env::var_os("AICLIENT_ROOT")
            .map(PathBuf::from)
            .or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)))
            .unwrap_or_default();
        let (apps, update_url, owner) = find_apps(&root);
        let accounts = Accounts {
            claude: SignIn::Checking,
            chatgpt: SignIn::Checking,
            rx: accounts_job(&apps, false),
            signing_out: false,
            confirm: false,
            checked_at: now(),
            note: String::new(),
        };
        let mut hub = Self { root, apps, owner, update_url, check: None, checked_at: 0.0, install: None, accounts, note: String::new() };
        if !hub.owner {
            hub.start_check();
        }
        hub
    }

    fn title(&self) -> &'static str {
        if self.owner { "AILauncher" } else { "AiClient" }
    }

    /// Takes a finished check or sign-out; checks again now and then (a sign-in made in an app shows here too).
    fn poll_accounts(&mut self) {
        let a = &mut self.accounts;
        if let Some(rx) = &a.rx
            && let Ok((c, g)) = rx.try_recv()
        {
            a.claude = c;
            a.chatgpt = g;
            a.rx = None;
            a.checked_at = now();
            if a.signing_out {
                a.signing_out = false;
                let still: Vec<&str> = [("Claude", c), ("ChatGPT", g)].into_iter().filter(|(_, s)| *s == SignIn::In).map(|(n, _)| n).collect();
                a.note = if still.is_empty() {
                    "Signed out of Claude and ChatGPT for every app on this computer. Reopen any app that is open.".into()
                } else {
                    format!("Could not sign out of {}. Try again, or sign out in that app's Agent panel.", still.join(" and "))
                };
            }
        }
        if a.rx.is_none() && now() - a.checked_at > ACCOUNTS_EVERY {
            a.rx = accounts_job(&self.apps, false);
            a.checked_at = now();
        }
    }

    fn sign_out(&mut self) {
        let a = &mut self.accounts;
        a.confirm = false;
        a.note.clear();
        a.rx = accounts_job(&self.apps, true);
        a.signing_out = a.rx.is_some();
        if a.signing_out {
            a.claude = SignIn::Checking;
            a.chatgpt = SignIn::Checking;
        } else {
            a.note = "Could not start the sign-out.".into();
        }
    }

    fn start_check(&mut self) {
        let (tx, rx) = channel();
        let url = self.update_url.clone();
        if std::thread::Builder::new().name("aiclient-check".into()).spawn(move || drop(tx.send(fetch(&url)))).is_ok() {
            self.check = Some(Check::Checking(rx));
            self.checked_at = now();
        }
    }

    /// The installed AiClient version: the oldest of its apps (one installer brings them all).
    fn installed(&self) -> String {
        self.apps
            .iter()
            .map(|a| a.version.clone())
            .min_by(|a, b| if newer(a, b) { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Less })
            .unwrap_or_default()
    }

    fn open(&mut self, i: usize) {
        let Some(a) = self.apps.get(i) else { return };
        let exe = a.dir.join(format!("{}.exe", a.name));
        let mut c = std::process::Command::new(&exe);
        c.current_dir(&a.dir);
        self.note = match c.spawn() {
            Ok(_) => format!("Opening {}…", a.name),
            Err(e) => format!("Could not open {}: {e}", a.name),
        };
    }
}

/// The agent's robot mark, as the Agent panel draws it (`crates/ui-egui/src/panels/adzim_ai.rs`, `avatar`): a disc
/// with a robot's head (antenna, ears, eyes and a smile).
fn robot(p: &egui::Painter, center: egui::Pos2, r: f32, disc: Color32) {
    let w = Color32::WHITE;
    p.circle_filled(center, r, disc);
    let c = center + vec2(0.0, r * 0.12);
    let head = egui::Rect::from_center_size(c, vec2(r * 1.06, r * 0.82));
    p.rect_filled(head, CornerRadius::same((r * 0.22).round().clamp(1.0, 255.0) as u8), w);
    for dx in [-1.0, 1.0] {
        let ear = egui::Rect::from_center_size(c + vec2(dx * r * 0.62, 0.0), vec2(r * 0.14, r * 0.34));
        p.rect_filled(ear, CornerRadius::same((r * 0.06).round().clamp(0.0, 255.0) as u8), w);
    }
    let top = head.top();
    p.line_segment([egui::pos2(c.x, top), egui::pos2(c.x, top - r * 0.2)], egui::Stroke::new((r * 0.09).max(1.0), w));
    p.circle_filled(egui::pos2(c.x, top - r * 0.26), (r * 0.1).max(1.0), w);
    for dx in [-1.0, 1.0] {
        p.circle_filled(c + vec2(dx * r * 0.22, -r * 0.08), (r * 0.11).max(1.0), disc);
    }
    let sm = r * 0.16;
    p.line_segment([c + vec2(-sm, r * 0.18), c + vec2(sm, r * 0.18)], egui::Stroke::new((r * 0.08).max(1.0), disc));
}

/// The same mark as the window's and the taskbar's icon (`build.rs` draws the exe's icon with the same code).
fn robot_icon(size: u32) -> egui::IconData {
    egui::IconData { rgba: robot_rgba::robot_rgba(size, [ACCENT.r(), ACCENT.g(), ACCENT.b()]), width: size, height: size }
}

fn button(ui: &mut egui::Ui, text: &str, fill: Option<Color32>) -> egui::Response {
    let mut b = egui::Button::new(RichText::new(text).font(FontId::proportional(14.0)).color(Color32::WHITE))
        .corner_radius(CornerRadius::same(8))
        .min_size(vec2(96.0, 34.0));
    if let Some(f) = fill {
        b = b.fill(f);
    }
    ui.add(b)
}

impl eframe::App for Hub {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(Check::Checking(rx)) = &self.check
            && let Ok(r) = rx.try_recv()
        {
            self.check = Some(match r {
                Ok(l) => Check::Done(l),
                Err(e) => Check::Failed(e),
            });
        }
        if !self.owner && !matches!(self.check, Some(Check::Checking(_))) && now() - self.checked_at > CHECK_EVERY {
            self.start_check();
        }
        self.poll_accounts();
        let busy = self.install.is_some() || matches!(self.check, Some(Check::Checking(_))) || self.accounts.rx.is_some();
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(if busy { 250 } else { 5000 }));

        egui::Frame::new().fill(BG).inner_margin(Margin::same(22)).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            // ---- header
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
                if self.owner {
                    robot(ui.painter(), r.center(), 20.0, ACCENT);
                } else {
                    ui.painter().circle_filled(r.center(), 20.0, ACCENT);
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "A", FontId::proportional(22.0), Color32::WHITE);
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(self.title()).font(FontId::proportional(22.0)).strong().color(Color32::WHITE));
                    let v = self.installed();
                    let sub = match (self.apps.len(), self.owner) {
                        (0, _) => "No apps found".to_string(),
                        (1, true) => "1 app".to_string(),
                        (n, true) => format!("{n} apps"),
                        _ => format!("Version {v}"),
                    };
                    ui.label(RichText::new(sub).font(FontId::proportional(13.0)).color(DIM));
                });
            });
            ui.add_space(14.0);

            // ---- update status (client builds only: the editor's own apps are built from source)
            let installed = self.installed();
            let mut install_now = None;
            let mut check_again = false;
            if !self.owner {
                egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let Some(st) = &self.install {
                        let s = st.lock().map(|s| (s.pct, s.ready, s.error.clone())).unwrap_or((None, false, String::new()));
                        if !s.2.is_empty() {
                            ui.label(RichText::new("The update did not finish").strong().color(ACCENT));
                            ui.label(RichText::new(&s.2).color(DIM));
                        } else if s.1 {
                            ui.label(RichText::new("Installing… AiClient opens again when it's done.").strong().color(Color32::WHITE));
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        } else {
                            ui.label(RichText::new("Downloading the update…").strong().color(Color32::WHITE));
                            ui.add(egui::ProgressBar::new(s.0.unwrap_or(0.0)).show_percentage().fill(ACCENT));
                        }
                        return;
                    }
                    match &self.check {
                        None | Some(Check::Checking(_)) => {
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(14.0));
                                ui.label(RichText::new("Checking for updates…").color(DIM));
                            });
                        }
                        Some(Check::Failed(e)) => {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("Couldn't check for updates. {e}")).color(DIM));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| check_again = button(ui, "Try again", None).clicked());
                            });
                        }
                        Some(Check::Done(l)) if newer(&l.version, &installed) => {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(format!("AiClient {} is available", l.version))
                                            .font(FontId::proportional(15.0))
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                    if !l.notes.is_empty() {
                                        ui.label(RichText::new(&l.notes).color(DIM));
                                    }
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if cfg!(windows) && l.installer.starts_with("https://") {
                                        if button(ui, "Update now", Some(ACCENT)).clicked() {
                                            install_now = Some(l.clone());
                                        }
                                    } else if button(ui, "Download", Some(ACCENT)).clicked() {
                                        open_url(&l.page);
                                    }
                                });
                            });
                        }
                        Some(Check::Done(_)) => {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("●").color(GREEN));
                                ui.label(RichText::new("Up to date").color(Color32::WHITE));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| check_again = button(ui, "Check again", None).clicked());
                            });
                        }
                    }
                });
                ui.add_space(14.0);
            }
            if let Some(l) = install_now {
                self.install = Some(start_install(l));
            }
            if check_again {
                self.start_check();
            }

            // ---- sign-ins: one for every app on this computer
            let mut sign_out = false;
            egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let a = &mut self.accounts;
                ui.label(RichText::new("Sign-ins on this computer (all apps)").font(FontId::proportional(13.0)).color(DIM));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (name, s) in [("Claude", a.claude), ("ChatGPT", a.chatgpt)] {
                        let (text, color) = s.label();
                        ui.label(RichText::new(name).strong().color(Color32::WHITE));
                        ui.label(RichText::new(format!("● {text}")).color(color));
                        ui.add_space(14.0);
                    }
                    let any_in = a.claude == SignIn::In || a.chatgpt == SignIn::In || a.claude == SignIn::Unknown || a.chatgpt == SignIn::Unknown;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if a.signing_out {
                            ui.add(egui::Spinner::new().size(14.0));
                        } else if !a.confirm && any_in && button(ui, "Sign out of both", None).clicked() {
                            a.confirm = true;
                        }
                    });
                });
                if a.confirm {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Sign out of Claude and ChatGPT for every app here?").color(Color32::WHITE));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, "Cancel", None).clicked() {
                                a.confirm = false;
                            }
                            if button(ui, "Sign out", Some(ACCENT)).clicked() {
                                sign_out = true;
                            }
                        });
                    });
                }
                if !a.note.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&a.note).font(FontId::proportional(12.0)).color(DIM));
                }
            });
            if sign_out {
                self.sign_out();
            }
            ui.add_space(14.0);

            // ---- the apps
            let latest = match &self.check {
                Some(Check::Done(l)) => Some(l.version.clone()),
                _ => None,
            };
            let mut open = None;
            for (i, a) in self.apps.iter().enumerate() {
                egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), egui::Sense::hover());
                        ui.painter().rect_filled(r, CornerRadius::same(10), a.color);
                        let letter = a.name.chars().next().unwrap_or('?').to_string();
                        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, letter, FontId::proportional(22.0), Color32::WHITE);
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&a.name).font(FontId::proportional(16.0)).strong().color(Color32::WHITE));
                            let state = match &latest {
                                Some(v) if newer(v, &a.version) => RichText::new(format!("Version {} · {v} available", a.version)).color(ACCENT),
                                Some(_) => RichText::new(format!("Version {} · up to date", a.version)).color(GREEN),
                                None => RichText::new(format!("Version {}", a.version)).color(DIM),
                            };
                            ui.label(state.font(FontId::proportional(13.0)));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, "Open", Some(a.color)).clicked() {
                                open = Some(i);
                            }
                        });
                    });
                });
                ui.add_space(10.0);
            }
            if let Some(i) = open {
                self.open(i);
            }
            if self.apps.is_empty() {
                ui.label(RichText::new(format!("No apps in {}", self.root.display())).color(DIM));
            }
            if !self.note.is_empty() {
                ui.label(RichText::new(&self.note).font(FontId::proportional(12.0)).color(DIM));
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                let foot =
                    if self.owner { "Every app uses this computer's Claude and ChatGPT sign-ins." } else { "Each app signs in to your own ChatGPT account." };
                ui.label(RichText::new(foot).font(FontId::proportional(11.5)).color(DIM));
            });
        });
    }
}

fn main() -> eframe::Result {
    let hub = Hub::new();
    let icon = if hub.owner {
        robot_icon(256)
    } else {
        eframe::icon_data::from_png_bytes(include_bytes!("../../../adzim/brand/premiereai-client-256.png")).unwrap_or_default()
    };
    let title = hub.title();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(title).with_inner_size([600.0, 560.0]).with_min_inner_size([500.0, 460.0]).with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        title,
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(hub))
        }),
    )
}
