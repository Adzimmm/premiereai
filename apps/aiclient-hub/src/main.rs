//! AiClient: the window clients open first. It lists the apps installed beside it (PremiereAI (Client), VectorAI
//! (Client): every folder with an `adzim\build.json` that says `"client": true`), opens them through their own
//! launchers, and checks the release repo's latest.json: when a newer AiClient is out, "Update now" downloads the
//! installer, checks its SHA-256, closes this window and installs it (/SILENT), then opens AiClient again.
//!
//! Installed as `AiClient.exe` at the top of the install folder (adzim/build-client.ps1). `AICLIENT_ROOT` points it
//! at another folder (to try it on a Mac).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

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

struct Hub {
    root: PathBuf,
    apps: Vec<App>,
    update_url: String,
    check: Option<Check>,
    checked_at: f64,
    install: Option<Arc<Mutex<Install>>>,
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

/// The apps beside AiClient, PremiereAI first.
fn find_apps(root: &Path) -> (Vec<App>, String) {
    let mut apps = Vec::new();
    let mut url = String::new();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let dir = entry.path();
        let Some(b) = std::fs::read_to_string(dir.join("adzim/build.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else {
            continue;
        };
        if b["client"] != true {
            continue;
        }
        let name = b["app_name"].as_str().unwrap_or_default().to_string();
        if name.is_empty() {
            continue;
        }
        if url.is_empty() {
            url = b["update_url"].as_str().unwrap_or_default().to_string();
        }
        let version = b["pai_version"].as_str().filter(|v| !v.is_empty()).or_else(|| b["version"].as_str()).unwrap_or("?").to_string();
        let color = if name.starts_with("Vector") { Color32::from_rgb(0x3b, 0x82, 0xf6) } else { ACCENT };
        apps.push(App { name, dir, version, color });
    }
    apps.sort_by_key(|a| (!a.name.starts_with("Premiere"), a.name.clone()));
    (apps, url)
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
    Ok(Latest { version: s("version"), notes: s("notes"), installer: s("installer"), sha256: s("sha256"), size: v["size"].as_u64().unwrap_or(0), page: s("url") })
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
        let (apps, update_url) = find_apps(&root);
        let mut hub = Self { root, apps, update_url, check: None, checked_at: 0.0, install: None, note: String::new() };
        hub.start_check();
        hub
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
        self.apps.iter().map(|a| a.version.clone()).min_by(|a, b| if newer(a, b) { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Less }).unwrap_or_default()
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

fn button(ui: &mut egui::Ui, text: &str, fill: Option<Color32>) -> egui::Response {
    let mut b = egui::Button::new(RichText::new(text).font(FontId::proportional(14.0)).color(Color32::WHITE)).corner_radius(CornerRadius::same(8)).min_size(vec2(96.0, 34.0));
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
        if !matches!(self.check, Some(Check::Checking(_))) && now() - self.checked_at > CHECK_EVERY {
            self.start_check();
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(if self.install.is_some() || matches!(self.check, Some(Check::Checking(_))) { 250 } else { 5000 }));

        egui::Frame::new().fill(BG).inner_margin(Margin::same(22)).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            // ---- header
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 20.0, ACCENT);
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "A", FontId::proportional(22.0), Color32::WHITE);
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("AiClient").font(FontId::proportional(22.0)).strong().color(Color32::WHITE));
                    let v = self.installed();
                    ui.label(RichText::new(if v.is_empty() { "No apps found".to_string() } else { format!("Version {v}") }).font(FontId::proportional(13.0)).color(DIM));
                });
            });
            ui.add_space(14.0);

            // ---- update status
            let installed = self.installed();
            let mut install_now = None;
            let mut check_again = false;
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
                                ui.label(RichText::new(format!("AiClient {} is available", l.version)).font(FontId::proportional(15.0)).strong().color(Color32::WHITE));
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
            if let Some(l) = install_now {
                self.install = Some(start_install(l));
            }
            if check_again {
                self.start_check();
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
                ui.label(RichText::new(format!("No AiClient apps in {}", self.root.display())).color(DIM));
            }
            if !self.note.is_empty() {
                ui.label(RichText::new(&self.note).font(FontId::proportional(12.0)).color(DIM));
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.label(RichText::new("Each app signs in to your own ChatGPT account.").font(FontId::proportional(11.5)).color(DIM));
            });
        });
    }
}

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../adzim/brand/premiereai-client-256.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("AiClient").with_inner_size([560.0, 440.0]).with_min_inner_size([460.0, 380.0]).with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "AiClient",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(Hub::new()))
        }),
    )
}
