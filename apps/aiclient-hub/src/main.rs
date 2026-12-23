//! AI Suite: one window that opens the editor's own apps installed beside it (PremiereAI, VectorAI, WordAI, EffectAI, GridAI, PhotoAI, AudioAI:
//! every folder with an `adzim\build.json`), through their own launchers. Installed as `AI Suite.exe` at the top of
//! the install folder (adzim/build-windows.ps1). `AICLIENT_ROOT` points it at another folder (to try it on a Mac).
//!
//! Every app on a computer shares that computer's Claude Code and ChatGPT (Codex) sign-ins, in the user's profile: the
//! hub shows both, signs in to either (`claude auth login`, `codex login`, run here with no window: the tool opens its
//! own sign-in page in the browser; Claude Code is installed first when the computer has none), and signs out of both at
//! once (`claude auth logout`, `codex logout`), for every app.
//!
//! It also lists the apps' last projects (recent.rs), says which apps are open (running.rs), and updates each app on its
//! own (update.rs).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod recent;
mod running;
mod update;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use egui::{Align, Color32, CornerRadius, FontId, Layout, Margin, RichText, vec2};

const TITLE: &str = "AI Suite";
/// The logo's coral and violet.
const ACCENT: Color32 = Color32::from_rgb(0xff, 0x5c, 0x7a);
const VIOLET: Color32 = Color32::from_rgb(0x9d, 0x8c, 0xff);
const BG: Color32 = Color32::from_rgb(0x0c, 0x0c, 0x10);
const CARD: Color32 = Color32::from_rgb(0x12, 0x12, 0x18);
/// Hairlines, an outlined button's edge, and what the mouse is on.
const LINE: Color32 = Color32::from_rgb(0x26, 0x26, 0x2e);
const EDGE: Color32 = Color32::from_rgb(0x6a, 0x6a, 0x76);
const LIT: Color32 = Color32::from_rgb(0x20, 0x20, 0x28);
/// Text: main, on cards, and quiet.
const TEXT: Color32 = Color32::from_rgb(0xf0, 0xf0, 0xf5);
const SOFT: Color32 = Color32::from_rgb(0xb9, 0xb8, 0xc4);
const DIM: Color32 = Color32::from_rgb(0x90, 0x8f, 0x9c);
const GREEN: Color32 = Color32::from_rgb(0x3f, 0xd0, 0x8a);
const ERR: Color32 = Color32::from_rgb(0xff, 0x7a, 0x8c);
const BAR_H: f32 = 40.0;
const FOOT_H: f32 = 36.0;
const PAD: f32 = 16.0;
const CARD_MIN_W: f32 = 270.0;
const CARD_H: f32 = 222.0;

/// One app installed beside AI Suite.
struct App {
    name: String,
    dir: PathBuf,
    version: String,
    color: Color32,
    /// Its own logo (`adzim\icon.png`), once loaded; without one, its first letter on `color`.
    icon: Option<egui::TextureHandle>,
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
            Self::Unknown => ("Unknown", ERR),
        }
    }
}

/// The two brains every app uses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Brain {
    Claude,
    ChatGpt,
}

impl Brain {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::ChatGpt => "ChatGPT",
        }
    }
}

/// A sign-in under way, run here with no window (`claude auth login`, `codex login`): the tool opens its own sign-in
/// page in the browser and waits for it; the sign-in lands in the user's profile, for every app on this computer.
struct Login {
    brain: Brain,
    started: f64,
    state: Arc<Mutex<LoginState>>,
}

#[derive(Default)]
struct LoginState {
    /// What the row says while it runs.
    step: String,
    /// The sign-in page the tool opened, for "Open page".
    url: String,
    /// The tool (or Claude Code's installer), so Cancel can end it.
    child: Option<std::process::Child>,
    cancelled: bool,
    /// The end: the brain's sign-in after it, and why it did not finish ("" when it did, or was cancelled).
    done: Option<(SignIn, String)>,
    /// When the page was opened: the time to sign in counts from here, not from the install before it.
    page_at: Option<f64>,
}

impl Login {
    /// Ends the tool: Cancel (`cancelled`: nothing to report), or the time is up (reported as not finished).
    fn stop(&self, cancelled: bool) {
        if let Ok(mut s) = self.state.lock() {
            s.cancelled |= cancelled;
            if let Some(c) = s.child.as_mut() {
                let _ = c.kill();
            }
        }
    }
}

impl Drop for Login {
    /// A sign-in still waiting when the window closes is ended with it.
    fn drop(&mut self) {
        self.stop(true);
    }
}

/// A sign-in is given up after this long (Claude Code's download, up to [`INSTALL_MAX`], comes before it).
const LOGIN_MAX: f64 = 10.0 * 60.0;
/// Claude Code's download is about 300 MB: enough for a slow connection.
const INSTALL_MAX: f64 = 30.0 * 60.0;

/// Claude's and ChatGPT's sign-ins, shared by every app on this computer.
struct Accounts {
    claude: SignIn,
    chatgpt: SignIn,
    /// Who is signed in, for each brain: the account's email and plan ("" when nobody, or it can't be read).
    who: [String; 2],
    /// A check or a sign-out under way: its answer (Claude, ChatGPT).
    rx: Option<Receiver<[(SignIn, String); 2]>>,
    signing_out: bool,
    confirm: bool,
    checked_at: f64,
    note: String,
    /// A sign-in under way (one at a time).
    login: Option<Login>,
    /// Why the last sign-in did not finish, or why the brain did not answer after it.
    failed: Option<(Brain, String)>,
    /// A sign-in the service no longer takes, by when its file was written: signed out here until another one is made.
    refused: [Option<std::time::SystemTime>; 2],
}

impl Accounts {
    fn status(&self, b: Brain) -> SignIn {
        match b {
            Brain::Claude => self.claude,
            Brain::ChatGpt => self.chatgpt,
        }
    }

    fn set_status(&mut self, b: Brain, s: SignIn) {
        match b {
            Brain::Claude => self.claude = s,
            Brain::ChatGpt => self.chatgpt = s,
        }
    }
}

const ACCOUNTS_EVERY: f64 = 2.0 * 60.0;
const UPDATES_EVERY: f64 = 6.0 * 3600.0;
/// An app that was opened from here shows "Opening…" until it is seen running, at most this long.
const OPENING_MAX: f64 = 20.0;
const RECENT_H: f32 = 52.0;

/// The apps' updates: what is there to get, and the one being installed.
#[derive(Default)]
struct Updates {
    found: Vec<update::Update>,
    rx: Option<Receiver<Result<Vec<update::Update>, String>>>,
    checked_at: f64,
    /// Asked for with the button, so its answer is said even when there is nothing new.
    asked: bool,
    /// The update being installed: its app, its version, and the work.
    job: Option<(String, String, update::Job)>,
    failed: String,
}

impl Updates {
    fn of(&self, name: &str) -> Option<&update::Update> {
        self.found.iter().find(|u| u.name == name)
    }

    fn progress(&self, name: &str) -> Option<update::Progress> {
        self.job.as_ref().filter(|(n, ..)| n == name).map(|(.., j)| j.progress())
    }
}

struct Hub {
    /// The logo, once loaded.
    robot: Option<egui::TextureHandle>,
    root: PathBuf,
    apps: Vec<App>,
    accounts: Accounts,
    note: String,
    updates: Updates,
    recent: Vec<recent::Recent>,
    recent_rx: Option<Receiver<Vec<recent::Recent>>>,
    running: running::Running,
    open_now: std::collections::BTreeSet<String>,
    /// The app being opened from here, and since when.
    opening: Option<(String, f64)>,
    /// The app whose window is being brought to the front.
    focusing: Option<(String, Receiver<bool>)>,
    focused: bool,
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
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

/// The apps beside the hub, PremiereAI first.
fn find_apps(root: &Path) -> Vec<App> {
    let mut apps = Vec::new();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let dir = entry.path();
        let Some(b) = std::fs::read_to_string(dir.join("adzim/build.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else {
            continue;
        };
        let name = b["app_name"].as_str().unwrap_or_default().to_string();
        if name.is_empty() || (cfg!(windows) && !dir.join(format!("{name}.exe")).is_file()) {
            continue;
        }
        let version = b["pai_version"].as_str().filter(|v| !v.is_empty()).or_else(|| b["version"].as_str()).unwrap_or("?").to_string();
        // each logo's own colour, light enough to read on the dark cards
        let color = if name.starts_with("Premiere") {
            Color32::from_rgb(0xa5, 0x7d, 0xff)
        } else if name.starts_with("Vector") {
            Color32::from_rgb(0xff, 0x9a, 0x3d)
        } else if name.starts_with("Word") {
            Color32::from_rgb(0x5b, 0x9d, 0xff)
        } else if name.starts_with("Effect") {
            Color32::from_rgb(0xd4, 0x7a, 0xff)
        } else if name.starts_with("Grid") {
            Color32::from_rgb(0x35, 0xc9, 0x86)
        } else if name.starts_with("Photo") {
            Color32::from_rgb(0x3f, 0xa9, 0xff)
        } else if name.starts_with("Audio") {
            Color32::from_rgb(0x2f, 0xcf, 0xa4)
        } else {
            ACCENT
        };
        apps.push(App { name, dir, version, color, icon: None });
    }
    apps.sort_by_key(|a| (!a.name.starts_with("Premiere"), a.name.clone()));
    apps
}

fn places(apps: &[App]) -> Vec<(String, PathBuf)> {
    apps.iter().map(|a| (a.name.clone(), a.dir.clone())).collect()
}

/// A tool the brains use: an app's own `tools\` or the one all apps share beside them first, then Claude Code's installer's `~/.local/bin`, then the PATH
/// (as the brains' `exe()` finds it).
fn tool_path(apps: &[App], name: &str) -> PathBuf {
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    let own = apps.iter().map(|a| a.dir.join("tools"));
    let shared = apps.iter().filter_map(|a| a.dir.parent()).map(|d| d.join("tools"));
    if let Some(p) = own.chain(shared).map(|d| d.join(&file)).find(|p| p.is_file()) {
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

/// "email · Pro plan", or what of it is known.
fn account_line(email: &str, plan: &str) -> String {
    let mut plan = plan.trim().to_string();
    if let Some(c) = plan.get(..1) {
        plan = format!("{}{} plan", c.to_uppercase(), &plan[1..]);
    }
    [email.trim().to_string(), plan].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// Claude's sign-in and its account (`claude auth status --json`: loggedIn, email, subscriptionType).
fn claude_account(exe: &Path) -> (SignIn, String) {
    let mut c = std::process::Command::new(exe);
    c.args(["auth", "status", "--json"]);
    let out = match quiet(&mut c).stderr(std::process::Stdio::null()).output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (SignIn::Missing, String::new()),
        Err(_) => return (SignIn::Unknown, String::new()),
    };
    let j = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap_or_default();
    let signed = j["loggedIn"].as_bool().unwrap_or(out.status.success());
    if !signed {
        return (SignIn::Out, String::new());
    }
    (SignIn::In, account_line(j["email"].as_str().unwrap_or_default(), j["subscriptionType"].as_str().unwrap_or_default()))
}

/// Base64url (a JWT's parts), padding or not; None on anything else.
fn base64url(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in s.trim_end_matches('=').bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

/// ChatGPT's account, from Codex's own sign-in file (`CODEX_HOME` or ~/.codex, `auth.json`): the email and plan in its
/// ID token. Only those two are read; nothing is sent anywhere.
fn chatgpt_account() -> String {
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join(".codex")));
    let Some(auth) = home.and_then(|h| std::fs::read_to_string(h.join("auth.json")).ok()) else { return String::new() };
    let j = serde_json::from_str::<serde_json::Value>(&auth).unwrap_or_default();
    let claims = j["tokens"]["id_token"]
        .as_str()
        .and_then(|t| t.split('.').nth(1))
        .and_then(base64url)
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .unwrap_or_default();
    account_line(claims["email"].as_str().unwrap_or_default(), claims["https://api.openai.com/auth"]["chatgpt_plan_type"].as_str().unwrap_or_default())
}

/// Signs out of both when `sign_out`, then reads both sign-ins and their accounts, in a thread: [Claude, ChatGPT].
fn accounts_job(apps: &[App], sign_out: bool) -> Option<Receiver<[(SignIn, String); 2]>> {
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
            let c = claude_account(&claude);
            let g = sign_in(&codex, &["login", "status"]);
            let g = (g, if g == SignIn::In { chatgpt_account() } else { String::new() });
            let _ = tx.send([c, g]);
        })
        .ok()?;
    Some(rx)
}

/// Starts a sign-in in a thread; with `test`, only asks the brain that is signed in for a word.
fn start_login(apps: &[App], brain: Brain, test: bool) -> Login {
    let state = Arc::new(Mutex::new(LoginState { step: "Starting…".into(), ..LoginState::default() }));
    let st = state.clone();
    let (claude, codex) = (tool_path(apps, "claude"), tool_path(apps, "codex"));
    let spawned = std::thread::Builder::new().name("hub-login".into()).spawn(move || {
        let (status, why) = if test {
            let exe = if brain == Brain::Claude { &claude } else { &codex };
            (SignIn::In, brain_answers(&st, brain, exe))
        } else {
            run_login(&st, brain, claude, &codex)
        };
        if let Ok(mut s) = st.lock() {
            s.child = None;
            let why = if s.cancelled { String::new() } else { why };
            s.done = Some((status, why));
        }
    });
    if spawned.is_err()
        && let Ok(mut s) = state.lock()
    {
        s.done = Some((SignIn::Unknown, "Could not start the sign-in.".into()));
    }
    Login { brain, started: now(), state }
}

/// Whether a tool runs at all on this computer.
fn runs(exe: &Path) -> bool {
    let mut c = std::process::Command::new(exe);
    quiet(c.arg("--version")).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// The first https address in a line of a tool's output: its sign-in page.
fn page_url(line: &str) -> Option<&str> {
    let i = line.find("https://")?;
    let url = line[i..].split_whitespace().next()?;
    Some(url.trim_end_matches(['.', ',', ')', '"', '\'']))
}

/// Waits for the tool in `st` to end, at most `max`, then ends it.
fn wait_child(st: &Arc<Mutex<LoginState>>, max: std::time::Duration) {
    let until = std::time::Instant::now() + max;
    loop {
        let ended = match st.lock() {
            Ok(mut s) => match s.child.as_mut() {
                Some(c) => match c.try_wait() {
                    Ok(None) if std::time::Instant::now() < until => false,
                    Ok(None) => {
                        let _ = c.kill();
                        let _ = c.wait();
                        true
                    }
                    _ => true,
                },
                None => true,
            },
            Err(_) => true,
        };
        if ended {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Runs a tool whose Cancel is `st`'s child, and gives back all it said (its output and errors).
fn tool_output(st: &Arc<Mutex<LoginState>>, mut c: std::process::Command) -> std::io::Result<String> {
    let (mut reader, writer) = std::io::pipe()?;
    quiet(&mut c).stdout(writer.try_clone()?).stderr(writer);
    let child = c.spawn()?;
    drop(c); // this side's ends of the pipe: closed, so reading ends when the tool does
    if let Ok(mut s) = st.lock() {
        s.child = Some(child);
        if s.cancelled
            && let Some(c) = s.child.as_mut()
        {
            let _ = c.kill();
        }
    }
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut reader, &mut out)?;
    wait_child(st, std::time::Duration::from_secs(5));
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Claude Code, installed when this computer has none, with Anthropic's own installer (into ~/.local/bin).
fn install_claude(st: &Arc<Mutex<LoginState>>) -> Result<PathBuf, String> {
    let c = if cfg!(windows) {
        let mut c = std::process::Command::new("powershell.exe");
        // its progress bar makes Windows PowerShell 5's downloads many times slower; an old Windows 10 has TLS 1.2 off
        let script = "$ProgressPreference='SilentlyContinue'; [Net.ServicePointManager]::SecurityProtocol = \
                      [Net.ServicePointManager]::SecurityProtocol -bor 3072; irm https://claude.ai/install.ps1 | iex";
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script]);
        c
    } else {
        let mut c = std::process::Command::new("bash");
        c.args(["-c", "curl -fsSL https://claude.ai/install.sh | bash"]);
        c
    };
    let said = tool_output(st, c).unwrap_or_else(|e| e.to_string());
    let claude = tool_path(&[], "claude");
    if runs(&claude) {
        return Ok(claude);
    }
    let last = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("the installer said nothing").to_string();
    Err(format!("Claude Code could not be installed. Check the internet connection, then try again. ({last})"))
}

/// Asks a brain for one word, as the apps do: "" when it answers, else why it does not (signed in is not yet usable:
/// the plan may leave Claude Code out, a limit may be reached, the sign-in may have been taken back).
fn brain_answers(st: &Arc<Mutex<LoginState>>, brain: Brain, exe: &Path) -> String {
    if let Ok(mut s) = st.lock() {
        s.step = format!("Checking that {} answers…", brain.name());
        s.url.clear();
    }
    let mut c = std::process::Command::new(exe);
    c.current_dir(std::env::temp_dir());
    let prompt = "Reply with just: ok";
    match brain {
        Brain::Claude => c.args(["-p", prompt, "--model", "haiku", "--output-format", "json", "--strict-mcp-config"]).args([
            "--settings",
            "{\"disableAllHooks\":true}",
            "--disable-slash-commands",
        ]),
        Brain::ChatGpt => c.args(["exec", "--json", "--ignore-user-config", "--skip-git-repo-check", "-c", "model_reasoning_effort=\"low\"", prompt]),
    };
    match tool_output(st, c) {
        Ok(out) => answer_error(&out),
        Err(e) => e.to_string(),
    }
}

/// What a brain's JSON lines say went wrong ("" when it answered).
fn answer_error(out: &str) -> String {
    let mut why = String::new();
    for m in out.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok()) {
        let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
        match m["type"].as_str() {
            Some("result") if m["is_error"].as_bool() == Some(true) => why = text(&m["result"]),
            Some("result" | "turn.completed") => return String::new(),
            Some("error") => why = text(&m["message"]),
            Some("turn.failed") => why = text(&m["error"]["message"]),
            _ => {}
        }
    }
    if why.is_empty() {
        why = out.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no answer").to_string();
    }
    why.chars().take(220).collect()
}

/// Whether an answer means the service no longer takes this computer's sign-in.
fn sign_in_ended(why: &str) -> bool {
    let w = why.to_lowercase();
    ["not logged in", "/login", "401", "unauthorized", "invalid authentication", "expired", "refresh token", "log in again", "sign in again"]
        .iter()
        .any(|k| w.contains(k))
}

/// When a brain's sign-in file was last written (none on a Mac for Claude, whose sign-in is in the Keychain).
fn signed_at(brain: Brain) -> Option<std::time::SystemTime> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)?;
    let dir = |var: &str, name: &str| std::env::var_os(var).map_or_else(|| home.join(name), PathBuf::from);
    let file = match brain {
        Brain::Claude => dir("CLAUDE_CONFIG_DIR", ".claude").join(".credentials.json"),
        Brain::ChatGpt => dir("CODEX_HOME", ".codex").join("auth.json"),
    };
    std::fs::metadata(file).and_then(|m| m.modified()).ok()
}

/// One sign-in, start to end: (the brain's sign-in after it, what went wrong). Claude Code is installed first when this
/// computer has none, and at the end the brain is asked for a word.
fn run_login(st: &Arc<Mutex<LoginState>>, brain: Brain, mut claude: PathBuf, codex: &Path) -> (SignIn, String) {
    let step = |t: &str| {
        if let Ok(mut s) = st.lock() {
            s.step = t.to_string();
        }
    };
    let cancelled = || st.lock().map(|s| s.cancelled).unwrap_or(true);
    if brain == Brain::Claude && !runs(&claude) {
        step("Installing Claude Code (about 300 MB)…");
        match install_claude(st) {
            _ if cancelled() => return (SignIn::Missing, String::new()),
            Ok(c) => claude = c,
            Err(why) => return (SignIn::Missing, why),
        }
    }
    let (exe, args, status): (&Path, &[&str], &[&str]) = match brain {
        Brain::Claude => (&claude, &["auth", "login", "--claudeai"], &["auth", "status", "--text"]),
        Brain::ChatGpt => (codex, &["login"], &["login", "status"]),
    };
    step("Opening the sign-in page in your browser…");
    // the tool's output and errors in one pipe: each tool prints its page's address on one or the other
    let Ok((reader, writer)) = std::io::pipe() else { return (SignIn::Out, "Could not start the sign-in.".into()) };
    let Ok(writer2) = writer.try_clone() else { return (SignIn::Out, "Could not start the sign-in.".into()) };
    let mut c = std::process::Command::new(exe);
    quiet(c.args(args)).stdout(writer).stderr(writer2);
    if brain == Brain::Claude {
        // Claude Code waits on its input for a pasted code when the browser can't reach it: kept open (and empty)
        c.stdin(std::process::Stdio::piped());
    }
    let child = match c.spawn() {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let tool = if brain == Brain::Claude { "Claude Code" } else { "Codex (the ChatGPT helper)" };
            return (SignIn::Missing, format!("{tool} is not on this computer."));
        }
        Err(e) => return (SignIn::Unknown, format!("Could not start the sign-in: {e}")),
    };
    // the pipe's ends this side holds: closed, so reading ends when the tool does
    drop(c);
    if let Ok(mut s) = st.lock() {
        s.child = Some(child);
        s.step = "Finish signing in in your browser.".into();
        s.page_at = Some(now());
    }
    let mut out = std::io::BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        if !matches!(std::io::BufRead::read_until(&mut out, b'\n', &mut line), Ok(n) if n > 0) {
            break;
        }
        let text = String::from_utf8_lossy(&line);
        if let Some(url) = page_url(&text)
            && let Ok(mut s) = st.lock()
            && s.url.is_empty()
        {
            s.url = url.to_string();
        }
        let low = text.to_lowercase();
        if low.contains("login successful") || low.contains("successfully logged in") {
            break;
        }
    }
    // the tool ends by itself after a sign-in (Claude Code may still wait on its input: 5 s, then it is ended)
    wait_child(st, std::time::Duration::from_secs(5));
    let after = sign_in(exe, status);
    if after != SignIn::In || cancelled() {
        return (after, "The sign-in was not finished. Try again.".into());
    }
    (after, brain_answers(st, brain, exe))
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
        let apps = find_apps(&root);
        let accounts = Accounts {
            claude: SignIn::Checking,
            chatgpt: SignIn::Checking,
            rx: accounts_job(&apps, false),
            signing_out: false,
            confirm: false,
            checked_at: now(),
            note: String::new(),
            login: None,
            failed: None,
            refused: [None; 2],
            who: Default::default(),
        };
        let updates = Updates { rx: Some(update::check(&root, env!("CARGO_PKG_VERSION"))), checked_at: now(), ..Updates::default() };
        Self {
            recent_rx: recent::start(places(&apps), 8),
            running: running::Running::new(places(&apps)),
            root,
            apps,
            accounts,
            updates,
            note: String::new(),
            robot: None,
            recent: Vec::new(),
            open_now: Default::default(),
            opening: None,
            focusing: None,
            focused: true,
        }
    }

    /// Takes what the threads found: updates, recent projects, open apps, and a window brought to the front.
    fn poll_apps(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        if focused && !self.focused {
            // back from an app: its last project and whether it still runs may have changed
            self.running.soon();
            if self.recent_rx.is_none() {
                self.recent_rx = recent::start(places(&self.apps), 8);
            }
        }
        self.focused = focused;
        if let Some(list) = self.recent_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.recent = list;
            self.recent_rx = None;
        }
        let wake = ctx.clone();
        self.open_now = self.running.poll(focused || self.opening.is_some(), move || wake.request_repaint()).clone();
        if self.opening.as_ref().is_some_and(|(n, at)| self.open_now.contains(n) || now() - at > OPENING_MAX) {
            self.opening = None;
            self.note.clear();
        }
        if let Some((name, front)) = self.focusing.as_ref().and_then(|(n, rx)| rx.try_recv().ok().map(|f| (n.clone(), f))) {
            self.focusing = None;
            self.note = if front { String::new() } else { format!("{name} is open, but its window is not ready yet.") };
        }
        self.poll_updates(ctx);
    }

    fn poll_updates(&mut self, ctx: &egui::Context) {
        let up = &mut self.updates;
        if let Some(answer) = up.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            up.rx = None;
            let asked = std::mem::take(&mut up.asked);
            match answer {
                Ok(list) => {
                    if asked {
                        self.note = if list.is_empty() { "Every app is up to date.".into() } else { String::new() };
                    }
                    up.found = list;
                }
                // offline, or nothing published: only worth saying to someone who asked
                Err(e) if !asked && (e == update::OFFLINE || e == update::NOT_PUBLISHED) => {}
                Err(e) => self.note = e,
            }
        }
        let end = up.job.as_ref().map(|(.., j)| j.progress());
        match end {
            Some(update::Progress::Done) => {
                if let Some((name, version, _)) = up.job.take() {
                    self.note = if name == "tools" { "The Agent's tools are updated.".into() } else { format!("{name} is updated to version {version}.") };
                }
                self.apps = find_apps(&self.root);
                self.load_icons(ctx);
                self.running = running::Running::new(places(&self.apps));
                self.check_updates(false);
            }
            Some(update::Progress::Failed(why)) => {
                let cancelled = up.job.take().is_none() || why == update::CANCELLED;
                up.failed = if cancelled { String::new() } else { why };
            }
            Some(_) => {}
            None if up.rx.is_none() && now() - up.checked_at > UPDATES_EVERY => self.check_updates(false),
            None => {}
        }
    }

    fn check_updates(&mut self, asked: bool) {
        let up = &mut self.updates;
        up.asked = asked;
        up.failed.clear();
        up.checked_at = now();
        up.rx = Some(update::check(&self.root, env!("CARGO_PKG_VERSION")));
        if asked {
            self.note = "Checking for updates…".into();
        }
    }

    fn install(&mut self, name: &str) {
        let up = &mut self.updates;
        let Some(u) = up.of(name).cloned() else { return };
        match &u.page {
            Some(page) => open_url(page),
            None if up.job.is_none() => {
                up.failed.clear();
                self.note.clear();
                up.job = Some((u.name.clone(), u.version.clone(), update::start(self.root.clone(), u)));
            }
            None => {}
        }
    }

    /// Takes a finished check, sign-out or sign-in; checks again now and then (a sign-in made in an app shows here too).
    fn poll_accounts(&mut self) {
        let a = &mut self.accounts;
        let ended = a.login.as_ref().and_then(|l| l.state.lock().ok().and_then(|mut s| s.done.take()).map(|d| (l.brain, d)));
        if let Some((brain, (status, why))) = ended {
            a.login = None;
            a.set_status(brain, status);
            let n = brain.name();
            let ended = status == SignIn::In && sign_in_ended(&why);
            a.refused[brain as usize] = if ended { signed_at(brain) } else { None };
            let answers = status == SignIn::In && why.is_empty();
            a.note = if answers { format!("{n} answered: it is ready in every app on this computer.") } else { String::new() };
            a.failed = (!why.is_empty()).then(|| {
                let why = match status {
                    _ if ended => format!("Your {n} sign-in has ended. Sign in again."),
                    SignIn::In => format!("{n} is signed in but did not answer: {why}"),
                    _ => why,
                };
                (brain, why)
            });
            // both again, fresh (a check started before the sign-in ended would show it signed out)
            a.rx = accounts_job(&self.apps, false);
            a.checked_at = now();
        } else if let Some(l) = &a.login
            && match l.state.lock().ok().and_then(|s| s.page_at) {
                Some(at) => now() - at > LOGIN_MAX,
                None => now() - l.started > INSTALL_MAX,
            }
        {
            l.stop(false);
        }
        if let Some(rx) = &a.rx
            && let Ok([(c, cw), (g, gw)]) = rx.try_recv()
        {
            a.who = [cw, gw];
            for (b, s) in [(Brain::Claude, c), (Brain::ChatGpt, g)] {
                // a sign-in the service refused still looks fine to the tool itself
                let refused = s == SignIn::In && a.refused[b as usize].is_some_and(|at| signed_at(b) == Some(at));
                a.set_status(b, if refused { SignIn::Out } else { s });
            }
            a.rx = None;
            a.checked_at = now();
            if a.signing_out {
                a.signing_out = false;
                let still: Vec<&str> = [("Claude", c), ("ChatGPT", g)].into_iter().filter(|(_, s)| *s == SignIn::In).map(|(n, _)| n).collect();
                a.note = if still.is_empty() {
                    "Signed out of Claude and ChatGPT for every app on this computer.".into()
                } else {
                    format!("Could not sign out of {}. Try again, or sign out in that app's Agent panel.", still.join(" and "))
                };
            }
        }
        // (not during an update: a check runs Codex, and the shared tools could not be replaced)
        if a.rx.is_none() && a.login.is_none() && self.updates.job.is_none() && now() - a.checked_at > ACCOUNTS_EVERY {
            a.rx = accounts_job(&self.apps, false);
            a.checked_at = now();
        }
    }

    /// Signs in to a brain, or (`test`) asks the one that is signed in for a word.
    fn sign_in_to(&mut self, brain: Brain, test: bool) {
        let a = &mut self.accounts;
        if a.login.is_some() || a.signing_out {
            return;
        }
        a.confirm = false;
        a.note.clear();
        a.failed = None;
        a.login = Some(start_login(&self.apps, brain, test));
    }

    fn sign_out(&mut self) {
        let a = &mut self.accounts;
        a.confirm = false;
        a.note.clear();
        a.failed = None;
        a.rx = accounts_job(&self.apps, true);
        a.signing_out = a.rx.is_some();
        if a.signing_out {
            a.claude = SignIn::Checking;
            a.chatgpt = SignIn::Checking;
            a.who = Default::default();
        } else {
            a.note = "Could not start the sign-out.".into();
        }
    }

    /// Opens an app, with one of its files or empty. An app that is open already comes to the front instead of opening
    /// twice; with a file its launcher runs all the same, and decides what becomes of it.
    fn open(&mut self, name: &str, file: Option<&Path>) {
        let Some(a) = self.apps.iter().find(|a| a.name == name) else { return };
        if self.opening.as_ref().is_some_and(|(n, _)| n == name) || self.updates.progress(name).is_some() {
            return;
        }
        if file.is_none() && self.open_now.contains(name) {
            self.focusing = running::focus(&a.dir).map(|rx| (a.name.clone(), rx));
            return;
        }
        let mut c = std::process::Command::new(a.dir.join(format!("{}.exe", a.name)));
        c.current_dir(&a.dir).args(file);
        self.note = match c.spawn() {
            Ok(_) => {
                if !self.open_now.contains(name) {
                    self.opening = Some((a.name.clone(), now()));
                }
                self.running.soon();
                format!("Opening {}…", a.name)
            }
            Err(e) => format!("Could not open {}: {e}", a.name),
        };
    }
}

/// The logo (examples/robot3d.rs draws it).
const ROBOT: &[u8] = include_bytes!("../art/robot.png");

/// The window's and the taskbar's icon: the logo at a quarter of its size (each pixel the average of 4 by 4).
fn window_icon() -> egui::IconData {
    let Ok(big) = eframe::icon_data::from_png_bytes(ROBOT) else { return egui::IconData::default() };
    let (w, n) = (big.width as usize, big.width as usize / 4);
    let mut rgba = Vec::with_capacity(n * n * 4);
    for i in 0..n * n {
        let (x, y) = (i % n * 4, i / n * 4);
        for c in 0..4 {
            let sum: u32 = (0..16).filter_map(|k| big.rgba.get(((y + k / 4) * w + x + k % 4) * 4 + c)).map(|v| u32::from(*v)).sum();
            rgba.push((sum / 16) as u8);
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}

fn texture(ctx: &egui::Context, name: &str, png: &[u8]) -> Option<egui::TextureHandle> {
    let d = eframe::icon_data::from_png_bytes(png).ok()?;
    let img = egui::ColorImage::from_rgba_unmultiplied([d.width as usize, d.height as usize], &d.rgba);
    // shown much smaller than they are: mipmaps keep the edges smooth
    let options = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    Some(ctx.load_texture(name, img, options))
}

/// Windows' own fonts, read from this PC (none is carried in the exe); without them egui's stay in use.
fn set_fonts(ctx: &egui::Context) {
    let dir = std::env::var_os("WINDIR").map(|w| PathBuf::from(w).join("Fonts")).unwrap_or_default();
    let mut fonts = egui::FontDefinitions::default();
    let title = egui::FontFamily::Name("title".into());
    let plain = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    fonts.families.insert(title.clone(), plain);
    for (family, files) in [
        (egui::FontFamily::Proportional, &["segoeui.ttf"][..]),
        (title, &["segoeuib.ttf", "seguisb.ttf"][..]),
        (egui::FontFamily::Monospace, &["CascadiaMono.ttf", "consola.ttf"][..]),
    ] {
        if let Some((name, bytes)) = files.iter().find_map(|f| std::fs::read(dir.join(f)).ok().map(|b| (f.to_string(), b))) {
            fonts.font_data.insert(name.clone(), Arc::new(egui::FontData::from_owned(bytes)));
            fonts.families.entry(family).or_default().insert(0, name);
        }
    }
    ctx.set_fonts(fonts);
}

fn title_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("title".into()))
}

/// A small label in spaced capitals (versions, sections, states).
fn caps(text: &str, color: Color32) -> RichText {
    RichText::new(text.to_uppercase()).font(FontId::monospace(10.5)).extra_letter_spacing(1.2).color(color)
}

/// A name in two tones: "Premiere" in white, "AI" in the app's colour.
fn two_tone(name: &str, size: f32, color: Color32) -> egui::text::LayoutJob {
    let split = name.strip_suffix("AI").map_or(name.len(), str::len);
    let mut job = egui::text::LayoutJob::default();
    for (part, c) in [(&name[..split], TEXT), (&name[split..], color)] {
        job.append(part, 0.0, egui::TextFormat::simple(title_font(size), c));
    }
    job
}

/// A rectangle shaded between its four corners' colours.
fn gradient(p: &egui::Painter, r: egui::Rect, corners: [Color32; 4]) {
    let mut m = egui::Mesh::default();
    for (at, c) in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()].into_iter().zip(corners) {
        m.colored_vertex(at, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 3, 2);
    p.add(egui::Shape::mesh(m));
}

fn image(p: &egui::Painter, t: &egui::TextureHandle, r: egui::Rect) {
    p.image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

/// A button in spaced capitals: `primary` is the white one, the rest an outline. `name` is what screen readers say (it
/// says what the button acts on: "Open WordAI"), and starts with the label.
fn btn(ui: &mut egui::Ui, text: &str, primary: bool, width: f32, name: &str) -> egui::Response {
    let h = if width > 120.0 { 36.0 } else { 28.0 };
    let label = caps(text, if primary { BG } else { TEXT });
    let galley = egui::WidgetText::from(if primary { label.strong() } else { label }).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let (r, resp) = ui.allocate_exact_size(vec2(width.max(galley.size().x + 22.0), h), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    let lit = resp.hovered() || resp.has_focus();
    let (fill, line) = match (primary, lit) {
        (true, false) => (TEXT, TEXT),
        (true, true) => (Color32::WHITE, Color32::WHITE),
        (false, false) => (Color32::TRANSPARENT, EDGE),
        (false, true) => (LIT, DIM),
    };
    let p = ui.painter();
    p.rect(r, CornerRadius::same(3), fill, egui::Stroke::new(1.0, line), egui::StrokeKind::Inside);
    let tint = if primary { BG } else { TEXT };
    p.galley(egui::Align2::CENTER_CENTER.align_size_within_rect(galley.size(), r).min, galley, tint);
    focus_ring(ui, &resp);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The keyboard's place: a ring round the control that has it.
fn focus_ring(ui: &egui::Ui, resp: &egui::Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.expand(2.0), CornerRadius::same(4), egui::Stroke::new(1.5, VIOLET), egui::StrokeKind::Outside);
    }
}

/// A button drawn as spaced capitals only.
fn text_btn(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let resp = ui.add(egui::Button::new(caps(text, DIM)).frame(false));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    focus_ring(ui, &resp);
    if resp.hovered() {
        ui.painter().hline(resp.rect.x_range(), resp.rect.bottom(), egui::Stroke::new(1.0, DIM));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The window's own buttons (it has no title bar of Windows' own).
#[derive(Clone, Copy, PartialEq)]
enum WinBtn {
    Close,
    Maximize,
    Minimize,
}
fn window_button(ui: &mut egui::Ui, kind: WinBtn) -> egui::Response {
    let name = match kind {
        WinBtn::Close => "Close",
        WinBtn::Maximize => "Maximize",
        WinBtn::Minimize => "Minimize",
    };
    let (r, resp) = ui.allocate_exact_size(vec2(44.0, BAR_H - 1.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let lit = resp.hovered() || resp.has_focus();
    let p = ui.painter();
    if lit {
        p.rect_filled(r, CornerRadius::ZERO, if kind == WinBtn::Close { Color32::from_rgb(0xc4, 0x2b, 0x3c) } else { LIT });
    }
    let (k, s, st) = (r.center(), 4.5, egui::Stroke::new(1.2, if lit { TEXT } else { DIM }));
    match kind {
        WinBtn::Close => {
            p.line_segment([k + vec2(-s, -s), k + vec2(s, s)], st);
            p.line_segment([k + vec2(-s, s), k + vec2(s, -s)], st);
        }
        WinBtn::Maximize => {
            p.rect_stroke(egui::Rect::from_center_size(k, vec2(s * 2.0, s * 2.0)), CornerRadius::same(1), st, egui::StrokeKind::Middle);
        }
        WinBtn::Minimize => {
            p.line_segment([k + vec2(-s, 0.0), k + vec2(s, 0.0)], st);
        }
    }
    resp
}

/// The setup's uninstaller beside the hub (Inno Setup's `unins000.exe`), if it was installed with the setup.
fn uninstaller(root: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            n.starts_with("unins") && n.ends_with(".exe")
        })
        .collect();
    found.sort();
    found.pop()
}

/// What each app is for: a few words under its name, and a line on its card.
fn app_kind(name: &str) -> (&'static str, &'static str) {
    if name.starts_with("Premiere") {
        ("Video editing", "Cut, colour and finish your videos, with an Agent that edits beside you.")
    } else if name.starts_with("Vector") {
        ("Vector design", "Logos, icons and illustrations that stay sharp at any size.")
    } else if name.starts_with("Word") {
        ("Documents", "Write, format and finish your documents.")
    } else if name.starts_with("Effect") {
        ("Motion graphics", "Animated titles, effects and compositing for your videos.")
    } else if name.starts_with("Grid") {
        ("Spreadsheets", "Tables, formulas and charts for your numbers.")
    } else if name.starts_with("Photo") {
        ("Photo editing", "Retouch, combine and finish your pictures.")
    } else if name.starts_with("Audio") {
        ("Audio editing", "Record, clean up and mix your sound.")
    } else {
        ("App", "")
    }
}

/// What was clicked in a frame, done once the frame is drawn.
#[derive(Default)]
struct Clicks {
    open: Option<String>,
    recent: Option<usize>,
    update: Option<String>,
    cancel_update: bool,
    check_updates: bool,
    /// A brain to sign in to, or (true) to test.
    sign_in: Option<(Brain, bool)>,
    cancel_sign_in: bool,
    sign_out: bool,
    folder: bool,
    uninstall: bool,
    close: bool,
}

/// How many cards fit side by side, and how wide each is.
fn columns(width: f32, cards: usize) -> (usize, f32) {
    let n = ((width / CARD_MIN_W) as usize).clamp(1, cards.max(1));
    (n, width / n as f32)
}

/// A card's frame: a hairline box with a header strip; `color` lights it (the mouse is on it). Returns header and body.
fn card_frame(p: &egui::Painter, r: egui::Rect, color: Option<Color32>) -> (egui::Rect, egui::Rect) {
    let head = egui::Rect::from_min_size(r.min, vec2(r.width(), 34.0));
    if let Some(c) = color {
        p.rect_filled(r, CornerRadius::ZERO, CARD);
        gradient(p, r, [c.gamma_multiply(0.16), c.gamma_multiply(0.05), Color32::TRANSPARENT, Color32::TRANSPARENT]);
    }
    p.rect_stroke(r, CornerRadius::ZERO, egui::Stroke::new(1.0, LINE), egui::StrokeKind::Middle);
    p.hline(r.x_range(), head.bottom(), egui::Stroke::new(1.0, LINE));
    if let Some(c) = color {
        p.hline(r.x_range(), r.top(), egui::Stroke::new(2.0, c));
    }
    (head.shrink2(vec2(PAD, 0.0)), egui::Rect::from_min_max(head.left_bottom(), r.max).shrink(PAD))
}

fn across(ui: &mut egui::Ui, r: egui::Rect, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut egui::Ui)) {
    ui.scope_builder(egui::UiBuilder::new().id_salt(id).max_rect(r).layout(Layout::left_to_right(Align::Center)), add);
}

impl Hub {
    /// The logo, and each app's own: `adzim\icon.png` in its folder (adzim/build-windows.ps1 puts it there).
    fn load_icons(&mut self, ctx: &egui::Context) {
        self.robot = texture(ctx, "robot", ROBOT);
        for a in &mut self.apps {
            a.icon = std::fs::read(a.dir.join("adzim/icon.png")).ok().and_then(|b| texture(ctx, &a.name, &b));
        }
    }

    /// The bar along the top: logo, name, version, and the window's buttons. It moves the window.
    fn top_bar(&self, ui: &mut egui::Ui, bar: egui::Rect, clicks: &mut Clicks) {
        let ctx = ui.ctx().clone();
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let grab = ui.interact(bar, ui.scope_id().with("move"), egui::Sense::click_and_drag());
        // the window's own edges resize it instead
        let on_edge = ui.input(|i| i.pointer.press_origin()).is_some_and(|at| !max && resize_edge(ui.ctx().content_rect(), at).is_some());
        if grab.drag_started() && !on_edge {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if grab.double_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        across(ui, bar, "bar", |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(PAD);
            ui.label(RichText::new("AI SUITE").font(title_font(14.0)).extra_letter_spacing(2.0).color(TEXT));
            ui.add_space(PAD);
            ui.painter().vline(ui.cursor().left(), bar.y_range(), egui::Stroke::new(1.0, LINE));
            ui.add_space(PAD);
            ui.label(caps(concat!("v", env!("CARGO_PKG_VERSION")), DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                clicks.close |= window_button(ui, WinBtn::Close).clicked();
                if window_button(ui, WinBtn::Maximize).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
                }
                if window_button(ui, WinBtn::Minimize).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
            });
        });
        ui.painter().hline(bar.x_range(), bar.bottom(), egui::Stroke::new(1.0, LINE));
    }

    /// The robot, the name, and what this window is for.
    fn hero(&self, ui: &mut egui::Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 116.0), egui::Sense::hover());
        across(ui, r, "hero", |ui| {
            let (logo, resp) = ui.allocate_exact_size(vec2(92.0, 92.0), egui::Sense::hover());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "AI Suite's robot"));
            if let Some(t) = &self.robot {
                image(ui.painter(), t, logo);
            }
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.add_space(24.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(two_tone_front("AI", " Suite", 32.0));
                ui.label(RichText::new("Your AI apps in one place. Pick one and start creating.").font(FontId::proportional(14.0)).color(DIM));
            });
        });
    }

    fn app_card(&self, ui: &mut egui::Ui, r: egui::Rect, i: usize, a: &App, clicks: &mut Clicks) {
        let hot = ui.rect_contains_pointer(r);
        let (head, body) = card_frame(ui.painter(), r, hot.then_some(a.color));
        let (kind, about) = app_kind(&a.name);
        let open = self.open_now.contains(&a.name);
        let opening = self.opening.as_ref().is_some_and(|(n, _)| *n == a.name);
        let update = self.updates.of(&a.name);
        let work = self.updates.progress(&a.name);
        across(ui, head, ("head", i), |ui| {
            ui.label(caps(&format!("v{}", a.version), if hot { TEXT } else { DIM }));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if open {
                    ui.label(caps("Open now", GREEN));
                    let (dot, _) = ui.allocate_exact_size(vec2(7.0, 7.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.5, GREEN);
                } else if update.is_some() && work.is_none() {
                    ui.label(caps("Update ready", a.color));
                }
            });
        });
        ui.scope_builder(egui::UiBuilder::new().id_salt(("app", i)).max_rect(body), |ui| {
            ui.horizontal(|ui| {
                let (tile, _) = ui.allocate_exact_size(vec2(48.0, 48.0), egui::Sense::hover());
                if let Some(t) = &a.icon {
                    image(ui.painter(), t, tile.expand(4.0)); // the logos carry a margin
                } else {
                    let letter = a.name.chars().next().unwrap_or('?');
                    ui.painter().rect_filled(tile, CornerRadius::same(11), a.color);
                    ui.painter().text(tile.center(), egui::Align2::CENTER_CENTER, letter, title_font(22.0), Color32::WHITE);
                }
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.add_space(3.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(two_tone(&a.name, 19.0, a.color));
                    ui.label(RichText::new(kind).font(FontId::proportional(12.5)).color(DIM));
                });
            });
            ui.add_space(8.0);
            ui.label(RichText::new(about).font(FontId::proportional(13.0)).color(SOFT));
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                if let Some(p) = &work {
                    clicks.cancel_update |= update_row(ui, p, a.color, &a.name);
                    return;
                }
                let label = if opening {
                    "Opening…"
                } else if open {
                    "Show window"
                } else {
                    "Open"
                };
                // an update takes the right of the row; one at a time
                let update = update.filter(|_| self.updates.job.is_none());
                let w = if update.is_some() { (body.width() - 8.0) / 2.0 } else { body.width() };
                ui.allocate_ui_with_layout(vec2(body.width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui.add_enabled_ui(!opening, |ui| btn(ui, label, true, w, &format!("{label} {}", a.name))).inner.clicked() {
                        clicks.open = Some(a.name.clone());
                    }
                    if let Some(u) = update {
                        let b = btn(ui, "Update", false, w, &format!("Update {} to version {}", a.name, u.version));
                        if b.on_hover_text(format!("Version {}: {} to download, {} on the disk", u.version, megabytes(u.size), megabytes(u.unpacked))).clicked()
                        {
                            clicks.update = Some(a.name.clone());
                        }
                    }
                });
            });
        });
    }

    /// Claude's and ChatGPT's sign-ins, as one more card: every app on this computer uses them.
    fn accounts_card(&mut self, ui: &mut egui::Ui, r: egui::Rect, clicks: &mut Clicks) {
        let (head, body) = card_frame(ui.painter(), r, None);
        let a = &mut self.accounts;
        let idle = a.login.is_none() && !a.signing_out;
        let any_in = [a.claude, a.chatgpt].iter().any(|s| matches!(s, SignIn::In | SignIn::Unknown));
        across(ui, head, "accounts-head", |ui| {
            ui.label(caps("Accounts", DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if any_in
                    && idle
                    && !a.confirm
                    && text_btn(ui, "Sign out").on_hover_text("Sign out of Claude and ChatGPT, for every app on this computer").clicked()
                {
                    a.confirm = true;
                }
            });
        });
        ui.scope_builder(egui::UiBuilder::new().id_salt("accounts").max_rect(body), |ui| {
            if a.confirm {
                ui.label(RichText::new("Sign out of both?").font(title_font(17.0)).color(TEXT));
                ui.label(RichText::new("Claude and ChatGPT, for every app on this computer.").font(FontId::proportional(13.0)).color(SOFT));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    clicks.sign_out |= btn(ui, "Sign out", true, 0.0, "Sign out of Claude and ChatGPT").clicked();
                    if btn(ui, "Cancel", false, 0.0, "Cancel signing out").clicked() {
                        a.confirm = false;
                    }
                });
                return;
            }
            let h = body.height() / 2.0;
            for (i, b) in [Brain::Claude, Brain::ChatGpt].into_iter().enumerate() {
                let line = egui::Rect::from_min_size(body.min + vec2(0.0, h * i as f32), vec2(body.width(), h));
                if i > 0 {
                    ui.painter().hline(line.x_range(), line.top(), egui::Stroke::new(1.0, LINE));
                }
                ui.scope_builder(egui::UiBuilder::new().id_salt(("brain", i)).max_rect(line.shrink2(vec2(0.0, 6.0))), |ui| {
                    account_row(ui, a, b, i, idle, clicks)
                });
            }
        });
    }

    /// The last projects, each a click from being open in its app.
    fn recent_row(&self, ui: &mut egui::Ui, clicks: &mut Clicks) {
        if self.recent.is_empty() {
            return;
        }
        ui.add_space(8.0);
        ui.label(caps("Recent projects", DIM));
        ui.add_space(6.0);
        let (cols, w) = columns(ui.available_width() - 1.0, self.apps.len() + 1);
        let shown = self.recent.len().min(if cols == 1 { 3 } else { cols });
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), RECENT_H * shown.div_ceil(cols) as f32 + 1.0), egui::Sense::hover());
        for (i, f) in self.recent.iter().take(shown).enumerate() {
            let at = all.min + vec2((i % cols) as f32 * w + 0.5, (i / cols) as f32 * RECENT_H + 0.5);
            let r = egui::Rect::from_min_size(at, vec2(w, RECENT_H));
            let resp = ui.interact(r, ui.scope_id().with(("recent", i)), egui::Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}, open in {}", f.title, f.app)));
            let app = self.apps.iter().find(|a| a.name == f.app);
            let color = app.map_or(ACCENT, |a| a.color);
            let p = ui.painter();
            if resp.hovered() || resp.has_focus() {
                p.rect_filled(r, CornerRadius::ZERO, CARD);
                gradient(p, r, [color.gamma_multiply(0.16), Color32::TRANSPARENT, color.gamma_multiply(0.05), Color32::TRANSPARENT]);
            }
            p.rect_stroke(r, CornerRadius::ZERO, egui::Stroke::new(1.0, LINE), egui::StrokeKind::Middle);
            let tile = egui::Rect::from_center_size(egui::pos2(r.left() + PAD + 14.0, r.center().y), vec2(30.0, 30.0));
            match app.and_then(|a| a.icon.as_ref()) {
                Some(t) => image(p, t, tile),
                None => {
                    p.rect_filled(tile.shrink(3.0), CornerRadius::same(6), color);
                }
            }
            let text = egui::Rect::from_min_max(egui::pos2(tile.right() + 10.0, r.top() + 8.0), r.max - vec2(12.0, 6.0));
            ui.scope_builder(egui::UiBuilder::new().id_salt(("recent-text", i)).max_rect(text), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(egui::Label::new(RichText::new(&f.title).font(FontId::proportional(13.5)).color(TEXT)).truncate());
                ui.add(egui::Label::new(RichText::new(&f.app).font(FontId::proportional(11.5)).color(DIM)).truncate());
            });
            focus_ring(ui, &resp);
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(f.path.to_string_lossy());
            if resp.clicked() {
                clicks.recent = Some(i);
            }
        }
        ui.add_space(14.0);
    }

    /// Updates with no card of their own: AI Suite itself, and the tools all apps share.
    fn suite_updates(&self, ui: &mut egui::Ui, clicks: &mut Clicks) {
        for u in self.updates.found.iter().filter(|u| !self.apps.iter().any(|a| a.name == u.name)) {
            let (what, verb) =
                if u.page.is_some() { (format!("AI Suite {} is out.", u.version), "Get it") } else { ("The Agent's tools have an update.".into(), "Update") };
            ui.add_space(12.0);
            if let Some(p) = self.updates.progress(&u.name) {
                clicks.cancel_update |= update_row(ui, &p, VIOLET, "the Agent's tools");
                continue;
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{what} {} to download.", megabytes(u.size))).font(FontId::proportional(13.0)).color(SOFT));
                if (u.page.is_some() || self.updates.job.is_none()) && btn(ui, verb, false, 0.0, &format!("{verb}: {what}")).clicked() {
                    clicks.update = Some(u.name.clone());
                }
            });
        }
    }

    /// The apps' cards and the accounts' card, as many across as fit.
    fn cards(&mut self, ui: &mut egui::Ui, clicks: &mut Clicks) {
        let n = self.apps.len() + 1;
        let (cols, w) = columns(ui.available_width() - 1.0, n);
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD_H * n.div_ceil(cols) as f32 + 1.0), egui::Sense::hover());
        let place = |i: usize| egui::Rect::from_min_size(all.min + vec2((i % cols) as f32 * w + 0.5, (i / cols) as f32 * CARD_H + 0.5), vec2(w, CARD_H));
        for (i, a) in self.apps.iter().enumerate() {
            self.app_card(ui, place(i), i, a, clicks);
        }
        self.accounts_card(ui, place(n - 1), clicks);
        // the cards' own contents left the cursor inside the last one: what follows goes under them all
        ui.advance_cursor_after_rect(all);
    }

    /// The bar along the bottom.
    fn foot_bar(ui: &mut egui::Ui, foot: egui::Rect, clicks: &mut Clicks) {
        ui.painter().hline(foot.x_range(), foot.top(), egui::Stroke::new(1.0, LINE));
        across(ui, foot.shrink2(vec2(PAD, 0.0)), "foot", |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // a narrow window has room for the buttons only
            if foot.width() > 560.0 {
                ui.label(caps("Developed by ", DIM));
                ui.label(caps("Adzim", VIOLET));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                clicks.uninstall |= text_btn(ui, "Uninstall…").clicked();
                clicks.folder |= text_btn(ui, "Open folder").clicked();
                clicks.check_updates |= text_btn(ui, "Check for updates").clicked();
            });
        });
    }

    fn act(&mut self, clicks: Clicks, ctx: &egui::Context) {
        let mut close = clicks.close;
        // the setup's own uninstaller asks first and takes everything away (this window closes, so its files can go)
        if clicks.uninstall {
            match uninstaller(&self.root) {
                Some(exe) => match std::process::Command::new(&exe).current_dir(&self.root).spawn() {
                    Ok(_) => close = true,
                    Err(e) => self.note = format!("Could not start the uninstaller: {e}"),
                },
                None => {
                    self.note =
                        "This copy was not installed with the setup, so there is no uninstaller. To remove it, close AI Suite and delete its folder.".into();
                }
            }
        }
        if clicks.sign_out {
            self.sign_out();
        }
        if let Some((b, test)) = clicks.sign_in {
            self.sign_in_to(b, test);
        }
        if clicks.cancel_sign_in
            && let Some(l) = &self.accounts.login
        {
            l.stop(true);
        }
        if let Some(name) = clicks.open {
            self.open(&name, None);
        }
        if let Some(f) = clicks.recent.and_then(|i| self.recent.get(i)).cloned() {
            self.open(&f.app, Some(&f.path));
        }
        if let Some(name) = clicks.update {
            self.install(&name);
        }
        if clicks.cancel_update
            && let Some((.., job)) = &self.updates.job
        {
            job.cancel();
        }
        if clicks.check_updates && self.updates.rx.is_none() && self.updates.job.is_none() {
            self.check_updates(true);
        }
        if clicks.folder {
            open_url(&self.root.to_string_lossy());
        }
        if close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1_000_000))
}

/// An update under way: what it is doing, how far it is, and Cancel (true when clicked).
fn update_row(ui: &mut egui::Ui, p: &update::Progress, color: Color32, name: &str) -> bool {
    use update::Progress as P;
    let (text, part) = match p {
        P::Downloading { done, total } => {
            let part = *done as f32 / (*total).max(1) as f32;
            (format!("Downloading {:.0}% of {}", part * 100.0, megabytes(*total)), part)
        }
        P::Verifying => ("Checking the download…".into(), 1.0),
        P::Installing => ("Installing…".into(), 1.0),
        P::Done | P::Failed(_) => (String::new(), 1.0),
    };
    let mut cancel = false;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| {
        cancel = btn(ui, "Cancel", false, 0.0, &format!("Cancel updating {name}")).clicked();
        ui.add_space(4.0);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), egui::Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, format!("{name}: {text}")));
        let p = ui.painter();
        p.text(r.left_top(), egui::Align2::LEFT_TOP, &text, FontId::proportional(12.5), SOFT);
        let bar = egui::Rect::from_min_max(egui::pos2(r.left(), r.bottom() - 5.0), r.max);
        p.rect_filled(bar, CornerRadius::same(2), LINE);
        p.rect_filled(egui::Rect::from_min_size(bar.min, vec2(bar.width() * part.clamp(0.0, 1.0), bar.height())), CornerRadius::same(2), color);
    });
    cancel
}

/// "AI Suite" with its first word in the logo's colour.
fn two_tone_front(first: &str, rest: &str, size: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(first, 0.0, egui::TextFormat::simple(title_font(size), ACCENT));
    job.append(rest, 0.0, egui::TextFormat::simple(title_font(size), TEXT));
    job
}

/// One brain's row in the accounts' card: its name, who is signed in, and the button that fits.
fn account_row(ui: &mut egui::Ui, a: &Accounts, b: Brain, i: usize, idle: bool, clicks: &mut Clicks) {
    let s = a.status(b);
    let login = a.login.as_ref().filter(|l| l.brain == b);
    let (step, url) = login.and_then(|l| l.state.lock().ok()).map(|s| (s.step.clone(), s.url.clone())).unwrap_or_default();
    let (text, color) = s.label();
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        ui.label(RichText::new(b.name()).font(title_font(15.0)).color(TEXT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Claude Code comes with its first sign-in; Codex is in the apps' tools
            let can_sign_in = s == SignIn::Out || (b == Brain::Claude && s == SignIn::Missing);
            if login.is_some() {
                clicks.cancel_sign_in |= btn(ui, "Cancel", false, 0.0, &format!("Cancel signing in to {}", b.name())).clicked();
                if !url.is_empty() && btn(ui, "Open page", false, 0.0, &format!("Open page to sign in to {}", b.name())).clicked() {
                    open_url(&url);
                }
            } else if s == SignIn::Checking {
                ui.add(egui::Spinner::new().size(14.0).color(DIM));
            } else if idle && can_sign_in {
                if btn(ui, "Sign in", true, 0.0, &format!("Sign in to {}", b.name())).clicked() {
                    clicks.sign_in = Some((b, false));
                }
            } else {
                ui.label(caps(text, color));
                let tip = format!("Ask {} for one word, to see that it works in the apps", b.name());
                if idle && s == SignIn::In && text_btn(ui, "Test").on_hover_text(tip).clicked() {
                    clicks.sign_in = Some((b, true));
                }
            }
        });
    });
    let who = &a.who[i];
    let line = match &a.failed {
        _ if login.is_some() => step,
        Some((f, _)) if *f == b && s != SignIn::In => "The sign-in did not finish (see below).".into(),
        _ if s == SignIn::In && !who.is_empty() => who.clone(),
        _ if b == Brain::Claude && s == SignIn::Missing => "Not on this computer yet: signing in installs it.".into(),
        _ if s == SignIn::Missing => "Codex is missing: run the AI Suite setup again.".into(),
        _ if s == SignIn::Out => "Signed out".into(),
        _ => String::new(),
    };
    ui.add(egui::Label::new(RichText::new(&line).font(FontId::proportional(12.5)).color(DIM)).truncate());
}

/// The window has no frame of Windows' own, so its edges are ours: which way a press at `at` resizes it, if any.
fn resize_edge(full: egui::Rect, at: egui::Pos2) -> Option<egui::ResizeDirection> {
    use egui::ResizeDirection as D;
    let near = |d: f32, reach: f32| (0.0..reach).contains(&d);
    // an edge is thin, so it takes nothing from the buttons beside it; a corner reaches further along the edges
    let (l, r) = (at.x - full.left(), full.right() - at.x);
    let (t, b) = (at.y - full.top(), full.bottom() - at.y);
    if ![l, r, t, b].iter().any(|d| near(*d, 5.0)) || !full.contains(at) {
        return None;
    }
    Some(match (near(l, 14.0), near(r, 14.0), near(t, 14.0), near(b, 14.0)) {
        (true, _, true, _) => D::NorthWest,
        (true, _, _, true) => D::SouthWest,
        (_, true, true, _) => D::NorthEast,
        (_, true, _, true) => D::SouthEast,
        (true, ..) => D::West,
        (_, true, ..) => D::East,
        (_, _, true, _) => D::North,
        _ => D::South,
    })
}

/// Resizes the window from its edges, with the cursor that says so. Drawn last, so the cursor wins over what is under it.
fn resize_edges(ui: &egui::Ui, full: egui::Rect) {
    use egui::{CursorIcon as C, ResizeDirection as D};
    // a press says itself where it was: the pointer may have left the window by the end of the frame
    let (at, press, max) = ui.input(|i| {
        let press = i.events.iter().find_map(|e| match e {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(*pos),
            _ => None,
        });
        (i.pointer.latest_pos(), press, i.viewport().maximized.unwrap_or(false))
    });
    let Some(edge) = press.or(at).filter(|_| !max).and_then(|at| resize_edge(full, at)) else { return };
    ui.ctx().set_cursor_icon(match edge {
        D::North | D::South => C::ResizeVertical,
        D::East | D::West => C::ResizeHorizontal,
        D::NorthEast | D::SouthWest => C::ResizeNeSw,
        D::NorthWest | D::SouthEast => C::ResizeNwSe,
    });
    if press.is_some() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(edge));
    }
}

/// What just happened, under the cards; screen readers say it when it changes.
fn notice(ui: &mut egui::Ui, text: &str, color: Color32) {
    if text.is_empty() {
        return;
    }
    ui.add_space(12.0);
    let resp = ui.label(RichText::new(text).font(FontId::proportional(13.0)).color(color));
    ui.ctx().accesskit_node_builder(resp.id, |n| n.set_live(egui::accesskit::Live::Polite));
}

impl eframe::App for Hub {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_accounts();
        self.poll_apps(&ctx);
        let busy = self.accounts.rx.is_some() || self.accounts.login.is_some() || self.recent_rx.is_some() || self.updates.rx.is_some();
        let wait = if self.updates.job.is_some() || self.focusing.is_some() {
            std::time::Duration::from_millis(150)
        } else if busy {
            std::time::Duration::from_millis(250)
        } else if self.focused || self.opening.is_some() {
            running::EVERY
        } else {
            std::time::Duration::from_secs(60)
        };
        ctx.request_repaint_after(wait);

        // Esc backs out of what is open first, and closes the window only when nothing is
        let mut clicks = Clicks::default();
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.accounts.confirm {
                self.accounts.confirm = false;
            } else if self.accounts.login.is_some() {
                clicks.cancel_sign_in = true;
            } else if self.updates.job.is_some() {
                clicks.cancel_update = true;
            } else {
                clicks.close = true;
            }
        }
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::ZERO, BG);
        let bar = egui::Rect::from_min_size(full.min, vec2(full.width(), BAR_H));
        let foot = egui::Rect::from_min_max(egui::pos2(full.left(), full.bottom() - FOOT_H), full.max);
        let body = egui::Rect::from_min_max(bar.left_bottom(), foot.right_top());
        // the logo's violet and coral, as a glow behind the robot
        let glow = egui::Rect::from_min_size(body.min, vec2(full.width(), 190.0));
        gradient(&p, glow, [VIOLET.gamma_multiply(0.26), ACCENT.gamma_multiply(0.10), Color32::TRANSPARENT, Color32::TRANSPARENT]);

        self.top_bar(ui, bar, &mut clicks);
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin { left: 20, right: 20, top: 0, bottom: 18 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.hero(ui);
                    self.recent_row(ui, &mut clicks);
                    self.cards(ui, &mut clicks);
                    self.suite_updates(ui, &mut clicks);
                    if self.apps.is_empty() {
                        notice(ui, &format!("No apps found in {}", self.root.display()), SOFT);
                    }
                    notice(ui, &self.note, SOFT);
                    notice(ui, &self.updates.failed, ERR);
                    notice(ui, &self.accounts.note, SOFT);
                    if let Some((_, why)) = &self.accounts.failed {
                        notice(ui, why, ERR);
                    }
                });
            });
        });
        Self::foot_bar(ui, foot, &mut clicks);
        p.rect_stroke(full, CornerRadius::ZERO, egui::Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
        resize_edges(ui, full);
        self.act(clicks, &ctx);
    }
}

fn main() -> eframe::Result {
    // the setup: Claude Code on a computer that has none, with no window (exit code 1 when it could not be installed)
    if std::env::args().nth(1).as_deref() == Some("--install-claude") {
        let ok = runs(&tool_path(&[], "claude")) || install_claude(&Arc::default()).is_ok();
        std::process::exit(i32::from(!ok));
    }
    let hub = Hub::new();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([1200.0, 740.0])
            .with_min_inner_size([400.0, 420.0])
            .with_decorations(false)
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            set_fonts(&cc.egui_ctx);
            // the top bar moves the window, so its text is not for selecting
            cc.egui_ctx.all_styles_mut(|s| s.interaction.selectable_labels = false);
            let mut hub = hub;
            hub.load_icons(&cc.egui_ctx);
            Ok(Box::new(hub))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::{answer_error, sign_in_ended};

    #[test]
    fn a_brain_is_ready_only_when_it_answered() {
        assert_eq!(answer_error(r#"{"type":"result","is_error":false,"result":"ok"}"#), "");
        assert_eq!(answer_error("{\"type\":\"thread.started\"}\n{\"type\":\"turn.completed\"}"), "");
        let ended = answer_error(r#"{"type":"result","is_error":true,"result":"Failed to authenticate. API Error: 401"}"#);
        assert!(sign_in_ended(&ended), "{ended}");
        let limit = answer_error(r#"{"type":"turn.failed","error":{"message":"You've hit your usage limit."}}"#);
        assert!(limit.contains("usage limit") && !sign_in_ended(&limit), "{limit}");
        assert!(!answer_error("").is_empty(), "silence is not an answer");
    }
}
