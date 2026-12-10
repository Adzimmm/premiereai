//! AiClient: the window clients open first. It lists the apps installed beside it (PremiereAI (Client), VectorAI
//! (Client): every folder with an `adzim\build.json` that says `"client": true`), opens them through their own
//! launchers, and checks the release repo's latest.json: when a newer AiClient is out, "Update now" downloads the
//! installer, checks its SHA-256, closes this window and installs it (/SILENT), then opens AiClient again.
//!
//! Installed as `AiClient.exe` at the top of the install folder (adzim/build-client.ps1). `AICLIENT_ROOT` points it
//! at another folder (to try it on a Mac).
//!
//! The editor's own apps use it too, as `AILauncher.exe` (adzim/build-windows.ps1): with no client app beside it, it lists
//! the apps whose `build.json` says `"client": false` (PremiereAI, VectorAI, WordAI, EffectAI) and has no update check.
//!
//! Every app on a computer shares that computer's Claude Code and ChatGPT (Codex) sign-ins, in the user's profile: the
//! hub shows both, signs in to either (`claude auth login`, `codex login`, run here with no window: the tool opens its
//! own sign-in page in the browser; Claude Code is installed first when the computer has none), and signs out of both at
//! once (`claude auth logout`, `codex logout`), for every app.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

mod robot_rgba;

use egui::{Align, Color32, CornerRadius, FontId, Layout, Margin, RichText, vec2};

/// The logo's red (the robot's tile, the exe's icon).
const ACCENT: Color32 = Color32::from_rgb(0xe8, 0x44, 0x5f);
const BG: Color32 = Color32::from_rgb(0x1b, 0x1a, 0x21);
const CARD: Color32 = Color32::from_rgb(0x23, 0x22, 0x29);
const LINE: Color32 = Color32::from_rgb(0x30, 0x2f, 0x38);
const BTN: Color32 = Color32::from_rgb(0x2d, 0x2c, 0x34);
const TEXT: Color32 = Color32::from_rgb(0xec, 0xec, 0xf1);
const DIM: Color32 = Color32::from_rgb(0x8f, 0x8e, 0x99);
const GREEN: Color32 = Color32::from_rgb(0x3f, 0xd0, 0x8a);
/// Problems, as text (lighter than ACCENT, for contrast on the cards).
const ERR: Color32 = Color32::from_rgb(0xff, 0x7a, 0x8c);
/// The buttons; PURPLE_TEXT is the same colour light enough for text on BG.
const PURPLE: Color32 = Color32::from_rgb(0x6d, 0x5c, 0xf6);
const PURPLE_TEXT: Color32 = Color32::from_rgb(0x9d, 0x8c, 0xff);
/// The header's glow, left and right.
const HEAD_L: Color32 = Color32::from_rgb(0x26, 0x21, 0x40);
const HEAD_R: Color32 = Color32::from_rgb(0x3d, 0x20, 0x46);
const HEAD_H: f32 = 112.0;
const FOOT_H: f32 = 68.0;
const CHECK_EVERY: f64 = 30.0 * 60.0;

/// One app installed beside AiClient.
struct App {
    name: String,
    dir: PathBuf,
    version: String,
    color: Color32,
    /// Its own logo (`adzim\icon.png`), once loaded; without one, its first letter on `color`.
    icon: Option<egui::TextureHandle>,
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

/// A sign-in is given up after this long.
const LOGIN_MAX: f64 = 10.0 * 60.0;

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
    /// Why the last sign-in did not finish, shown in that brain's row.
    failed: Option<(Brain, String)>,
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
        } else if name.starts_with("Effect") {
            Color32::from_rgb(0xa8, 0x55, 0xf7)
        } else {
            ACCENT
        };
        if is_client { &mut client } else { &mut own }.push(App { name, dir, version, color, icon: None });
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

/// Starts a sign-in in a thread.
fn start_login(apps: &[App], brain: Brain) -> Login {
    let state = Arc::new(Mutex::new(LoginState { step: "Starting…".into(), ..LoginState::default() }));
    let st = state.clone();
    let (claude, codex) = (tool_path(apps, "claude"), tool_path(apps, "codex"));
    let spawned = std::thread::Builder::new().name("hub-login".into()).spawn(move || {
        let (status, why) = run_login(&st, brain, claude, &codex);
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
    quiet(c.arg("--version")).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok()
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

/// One sign-in, start to end: (the brain's sign-in after it, why it did not finish). Claude Code is installed first
/// when this computer has none, with Anthropic's own installer (into ~/.local/bin), as the apps' Agent panel does.
fn run_login(st: &Arc<Mutex<LoginState>>, brain: Brain, mut claude: PathBuf, codex: &Path) -> (SignIn, String) {
    let step = |t: &str| {
        if let Ok(mut s) = st.lock() {
            s.step = t.to_string();
        }
    };
    let cancelled = || st.lock().map(|s| s.cancelled).unwrap_or(true);
    if brain == Brain::Claude && !runs(&claude) {
        step("Installing Claude Code (the first time only, about a minute)…");
        let mut c = if cfg!(windows) {
            let mut c = std::process::Command::new("powershell.exe");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", "irm https://claude.ai/install.ps1 | iex"]);
            c
        } else {
            let mut c = std::process::Command::new("bash");
            c.args(["-c", "curl -fsSL https://claude.ai/install.sh | bash"]);
            c
        };
        match quiet(&mut c).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
            Ok(child) => {
                if let Ok(mut s) = st.lock() {
                    s.child = Some(child);
                }
                wait_child(st, std::time::Duration::from_secs(600));
            }
            Err(e) => return (SignIn::Missing, format!("Could not start Claude Code's installer: {e}")),
        }
        claude = tool_path(&[], "claude");
        if cancelled() {
            return (SignIn::Missing, String::new());
        }
        if !runs(&claude) {
            return (SignIn::Missing, "Claude Code could not be installed. Check the internet connection, then try again.".into());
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
    let why = if after == SignIn::In { String::new() } else { "The sign-in was not finished. Try again.".into() };
    (after, why)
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
            login: None,
            failed: None,
            who: Default::default(),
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

    /// Takes a finished check, sign-out or sign-in; checks again now and then (a sign-in made in an app shows here too).
    fn poll_accounts(&mut self) {
        let a = &mut self.accounts;
        let ended = a.login.as_ref().and_then(|l| l.state.lock().ok().and_then(|mut s| s.done.take()).map(|d| (l.brain, d)));
        if let Some((brain, (status, why))) = ended {
            a.login = None;
            a.set_status(brain, status);
            a.note = if status == SignIn::In { format!("Signed in to {} for every app on this computer.", brain.name()) } else { String::new() };
            a.failed = (!why.is_empty()).then_some((brain, why));
            // both again, fresh (a check started before the sign-in ended would show it signed out)
            a.rx = accounts_job(&self.apps, false);
            a.checked_at = now();
        } else if let Some(l) = &a.login
            && now() - l.started > LOGIN_MAX
        {
            l.stop(false);
        }
        if let Some(rx) = &a.rx
            && let Ok([(c, cw), (g, gw)]) = rx.try_recv()
        {
            a.claude = c;
            a.chatgpt = g;
            a.who = [cw, gw];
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
        if a.rx.is_none() && a.login.is_none() && now() - a.checked_at > ACCOUNTS_EVERY {
            a.rx = accounts_job(&self.apps, false);
            a.checked_at = now();
        }
    }

    fn sign_in_to(&mut self, brain: Brain) {
        let a = &mut self.accounts;
        if a.login.is_some() || a.signing_out {
            return;
        }
        a.confirm = false;
        a.note.clear();
        a.failed = None;
        a.login = Some(start_login(&self.apps, brain));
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

/// A rectangle shaded from `left` to `right` along its top, fading to `bottom` (the header's glow).
fn gradient(p: &egui::Painter, r: egui::Rect, left: Color32, right: Color32, bottom: Color32) {
    let mut m = egui::Mesh::default();
    m.colored_vertex(r.left_top(), left);
    m.colored_vertex(r.right_top(), right);
    m.colored_vertex(r.left_bottom(), bottom);
    m.colored_vertex(r.right_bottom(), bottom);
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 3, 2);
    p.add(egui::Shape::mesh(m));
}

/// A button: `primary` is the purple one, the rest are quiet.
fn btn(ui: &mut egui::Ui, text: &str, primary: bool) -> egui::Response {
    let (fill, stroke) = if primary { (PURPLE, egui::Stroke::NONE) } else { (BTN, egui::Stroke::new(1.0, LINE)) };
    ui.add(
        egui::Button::new(RichText::new(text).font(FontId::proportional(13.5)).color(TEXT))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(80.0, 34.0)),
    )
}

/// A button whose name for screen readers says what it acts on ("Open" → "Open WordAI"): the rows repeat their labels.
fn btn_for(ui: &mut egui::Ui, text: &str, primary: bool, name: &str) -> egui::Response {
    let resp = btn(ui, text, primary);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    resp
}

/// A button drawn as text only.
fn text_btn(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).font(FontId::proportional(13.5)).color(DIM)).frame(false))
}

/// A small grey tag (the version).
fn pill(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(BTN)
        .stroke(egui::Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| ui.label(RichText::new(text).font(FontId::proportional(11.5)).color(DIM)));
}

/// The window's ✕ (`close`) or – (minimize): it has no title bar of its own.
fn window_button(ui: &mut egui::Ui, close: bool) -> egui::Response {
    let name = if close { "Close" } else { "Minimize" };
    let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let lit = resp.hovered() || resp.has_focus();
    if lit {
        ui.painter().rect_filled(r, CornerRadius::same(7), BTN);
    }
    let (k, s) = (r.center(), 5.5);
    let st = egui::Stroke::new(1.5, if lit { TEXT } else { DIM });
    if close {
        ui.painter().line_segment([k + vec2(-s, -s), k + vec2(s, s)], st);
        ui.painter().line_segment([k + vec2(-s, s), k + vec2(s, -s)], st);
    } else {
        ui.painter().line_segment([k + vec2(-s, 0.0), k + vec2(s, 0.0)], st);
    }
    resp.on_hover_text(name)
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

/// A section's name, in capitals over its card.
fn section(ui: &mut egui::Ui, text: &str) {
    ui.add_space(18.0);
    ui.label(RichText::new(text.to_uppercase()).font(FontId::proportional(11.5)).strong().color(DIM));
    ui.add_space(8.0);
}

/// A rounded card that holds rows.
fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// The line between two rows of a card, across the whole card.
fn divider(ui: &mut egui::Ui) {
    let x = ui.max_rect().x_range();
    ui.painter().hline(egui::Rangef::new(x.min - 16.0, x.max + 16.0), ui.cursor().top(), egui::Stroke::new(1.0, LINE));
}

/// One row of a card: a picture if any, a title over a grey line, and the row's controls on the right.
fn row(ui: &mut egui::Ui, tile: Option<&dyn Fn(&egui::Painter, egui::Rect)>, title: &str, desc: RichText, right: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(12.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 40.0), Layout::left_to_right(Align::Center), |ui| {
        if let Some(paint) = tile {
            let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
            paint(ui.painter(), r);
            ui.add_space(6.0);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(title).font(FontId::proportional(14.5)).color(TEXT));
            ui.label(desc.font(FontId::proportional(12.0)));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    ui.add_space(12.0);
}

/// A short grey note under a card.
fn note(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).font(FontId::proportional(12.0)).color(DIM));
}

/// What each app is for, under its name.
fn app_kind(name: &str) -> &'static str {
    if name.starts_with("Premiere") {
        "Video editing"
    } else if name.starts_with("Vector") {
        "Vector design"
    } else if name.starts_with("Word") {
        "Documents"
    } else if name.starts_with("Effect") {
        "Motion graphics"
    } else {
        "App"
    }
}

impl Hub {
    /// Each app's own logo, `adzim\icon.png` in its folder (adzim/build-windows.ps1 puts it there).
    fn load_icons(&mut self, ctx: &egui::Context) {
        for a in &mut self.apps {
            let Some(d) = std::fs::read(a.dir.join("adzim/icon.png")).ok().and_then(|b| eframe::icon_data::from_png_bytes(&b).ok()) else {
                continue;
            };
            let img = egui::ColorImage::from_rgba_unmultiplied([d.width as usize, d.height as usize], &d.rgba);
            a.icon = Some(ctx.load_texture(format!("app-icon-{}", a.name), img, egui::TextureOptions::LINEAR));
        }
    }

    fn update_rows(&self, ui: &mut egui::Ui, install_now: &mut Option<Latest>, check_again: &mut bool) {
        let installed = self.installed();
        if let Some(st) = &self.install {
            let (pct, ready, error) = st.lock().map(|s| (s.pct, s.ready, s.error.clone())).unwrap_or((None, false, String::new()));
            if !error.is_empty() {
                row(ui, None, "The update did not finish", RichText::new(error).color(ERR), |_| {});
            } else if ready {
                row(ui, None, "Installing…", RichText::new("AiClient opens again when it's done.").color(DIM), |_| {});
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                let p = pct.unwrap_or(0.0);
                row(ui, None, "Downloading the update…", RichText::new(format!("{:.0}%", p * 100.0)).color(DIM), |ui| {
                    ui.add(egui::Spinner::new().size(16.0));
                });
                ui.add(egui::ProgressBar::new(p).fill(PURPLE).desired_height(6.0));
                ui.add_space(14.0);
            }
            return;
        }
        match &self.check {
            None | Some(Check::Checking(_)) => {
                row(ui, None, "Checking for updates…", RichText::new(format!("Installed: version {installed}")).color(DIM), |ui| {
                    ui.add(egui::Spinner::new().size(16.0));
                });
            }
            Some(Check::Failed(e)) => {
                row(ui, None, "Couldn't check for updates", RichText::new(e).color(DIM), |ui| *check_again = btn(ui, "Try again", false).clicked());
            }
            Some(Check::Done(l)) if newer(&l.version, &installed) => {
                let desc = if l.notes.is_empty() { format!("You have version {installed}.") } else { l.notes.clone() };
                row(ui, None, &format!("AiClient {} is available", l.version), RichText::new(desc).color(DIM), |ui| {
                    if cfg!(windows) && l.installer.starts_with("https://") {
                        if btn(ui, "Update now", true).clicked() {
                            *install_now = Some(l.clone());
                        }
                    } else if btn(ui, "Download", true).clicked() {
                        open_url(&l.page);
                    }
                });
            }
            Some(Check::Done(_)) => {
                row(ui, None, "Up to date", RichText::new(format!("• Version {installed}")).color(GREEN), |ui| {
                    *check_again = btn(ui, "Check again", false).clicked();
                });
            }
        }
    }

    fn apps_rows(&self, ui: &mut egui::Ui, open: &mut Option<usize>) {
        if self.apps.is_empty() {
            row(ui, None, "No apps found", RichText::new(format!("Nothing to open in {}", self.root.display())).color(DIM), |_| {});
        }
        let latest = match &self.check {
            Some(Check::Done(l)) => Some(l.version.clone()),
            _ => None,
        };
        for (i, a) in self.apps.iter().enumerate() {
            if i > 0 {
                divider(ui);
            }
            let letter = a.name.chars().next().unwrap_or('?').to_string();
            let paint = |p: &egui::Painter, r: egui::Rect| match &a.icon {
                Some(t) => {
                    p.image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    p.rect_filled(r, CornerRadius::same(10), a.color);
                    p.text(r.center(), egui::Align2::CENTER_CENTER, &letter, FontId::proportional(19.0), Color32::WHITE);
                }
            };
            let kind = app_kind(&a.name);
            let desc = match &latest {
                Some(v) if newer(v, &a.version) => RichText::new(format!("{kind} · version {} · {v} available", a.version)).color(ERR),
                Some(_) => RichText::new(format!("{kind} · version {} · up to date", a.version)).color(GREEN),
                None => RichText::new(format!("{kind} · version {}", a.version)).color(DIM),
            };
            row(ui, Some(&paint), &a.name, desc, |ui| {
                if btn_for(ui, "Open", true, &format!("Open {}", a.name)).clicked() {
                    *open = Some(i);
                }
            });
        }
    }

    /// Claude's and ChatGPT's rows (each signs in on its own), then "Sign out of both".
    fn accounts_rows(&mut self, ui: &mut egui::Ui, sign_out: &mut bool, want_sign_in: &mut Option<Brain>, cancel_sign_in: &mut bool) {
        let a = &mut self.accounts;
        let idle = a.login.is_none() && !a.signing_out;
        for (i, b) in [Brain::Claude, Brain::ChatGpt].into_iter().enumerate() {
            if i > 0 {
                divider(ui);
            }
            let s = a.status(b);
            if let Some(l) = a.login.as_ref().filter(|l| l.brain == b) {
                // signing in: what is happening, the page again, and Cancel
                let (step, url) = l.state.lock().map(|s| (s.step.clone(), s.url.clone())).unwrap_or_default();
                row(ui, None, b.name(), RichText::new(step).color(DIM), |ui| {
                    if btn_for(ui, "Cancel", false, &format!("Cancel signing in to {}", b.name())).clicked() {
                        *cancel_sign_in = true;
                    }
                    if !url.is_empty()
                        && btn_for(ui, "Open page", false, &format!("Open page to sign in to {}", b.name()))
                            .on_hover_text("Open the sign-in page in your browser again")
                            .clicked()
                    {
                        open_url(&url);
                    }
                    ui.add(egui::Spinner::new().size(14.0));
                });
                continue;
            }
            let (text, color) = s.label();
            let who = &a.who[i];
            let desc = match &a.failed {
                Some((f, why)) if *f == b && s != SignIn::In => RichText::new(why.as_str()).color(ERR),
                // who: the account every app on this computer uses for this brain
                _ if s == SignIn::In && !who.is_empty() => RichText::new(format!("• {text} · {who}")).color(color),
                _ if b == Brain::Claude && s == SignIn::Missing => RichText::new(format!("• {text}: Sign in installs Claude Code")).color(color),
                _ => RichText::new(format!("• {text}")).color(color),
            };
            // Claude Code comes with its first sign-in; Codex is in the apps' tools
            let can_sign_in = s == SignIn::Out || (b == Brain::Claude && s == SignIn::Missing);
            row(ui, None, b.name(), desc, |ui| {
                if s == SignIn::Checking {
                    ui.add(egui::Spinner::new().size(14.0));
                } else if idle && can_sign_in && btn_for(ui, "Sign in", true, &format!("Sign in to {}", b.name())).clicked() {
                    *want_sign_in = Some(b);
                }
            });
        }
        divider(ui);
        let any_in = matches!(a.claude, SignIn::In | SignIn::Unknown) || matches!(a.chatgpt, SignIn::In | SignIn::Unknown);
        if a.confirm {
            row(ui, None, "Sign out of both?", RichText::new("Claude and ChatGPT, for every app on this computer.").color(DIM), |ui| {
                if btn(ui, "Sign out", true).clicked() {
                    *sign_out = true;
                }
                if btn(ui, "Cancel", false).clicked() {
                    a.confirm = false;
                }
            });
        } else {
            let desc = if a.signing_out {
                "Signing out…"
            } else if any_in {
                "Signs out every app on this computer at once."
            } else {
                "Nobody is signed in on this computer."
            };
            row(ui, None, "Sign out of both", RichText::new(desc).color(DIM), |ui| {
                if a.signing_out {
                    ui.add(egui::Spinner::new().size(14.0));
                } else if any_in && idle && btn(ui, "Sign out…", false).clicked() {
                    a.confirm = true;
                }
            });
        }
    }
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
        let busy = self.install.is_some() || matches!(self.check, Some(Check::Checking(_))) || self.accounts.rx.is_some() || self.accounts.login.is_some();
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(if busy { 250 } else { 5000 }));

        let ctx = ui.ctx().clone();
        let mut close = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::ZERO, BG);
        let head = egui::Rect::from_min_size(full.min, vec2(full.width(), HEAD_H));
        gradient(&p, head, HEAD_L, HEAD_R, BG);
        let foot = egui::Rect::from_min_max(egui::pos2(full.left(), full.bottom() - FOOT_H), full.max);
        p.hline(foot.x_range(), foot.top(), egui::Stroke::new(1.0, LINE));
        let body = egui::Rect::from_min_max(egui::pos2(full.left(), head.bottom()), egui::pos2(full.right(), foot.top()));

        // the window has no title bar: its header moves it
        if ui.interact(head, ui.scope_id().with("move"), egui::Sense::drag()).drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        // ---- header: logo, name and version, what it is for, ✕
        ui.scope_builder(egui::UiBuilder::new().max_rect(head.shrink2(vec2(24.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(58.0, 58.0), egui::Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(15), ACCENT);
            if self.owner {
                robot(ui.painter(), r.center(), 24.0, ACCENT);
            } else {
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "A", FontId::proportional(28.0), Color32::WHITE);
            }
            ui.add_space(8.0);
            // the name and the line under it, as tall as the logo and level with it (– and ✕ keep 76 px)
            ui.allocate_ui_with_layout(vec2(ui.available_width() - 76.0, 58.0), Layout::top_down(Align::Min), |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.title()).font(FontId::proportional(22.0)).strong().color(TEXT));
                    let v = if self.owner { env!("CARGO_PKG_VERSION").to_string() } else { self.installed() };
                    if !v.is_empty() {
                        pill(ui, &format!("v{v}"));
                    }
                });
                let sub =
                    if self.owner { "Your apps in one place: open one, or sign in to Claude and ChatGPT." } else { "Your apps in one place, kept up to date." };
                ui.label(RichText::new(sub).font(FontId::proportional(13.0)).color(DIM));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if window_button(ui, true).clicked() {
                    close = true;
                }
                if window_button(ui, false).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
            });
        });

        // ---- the cards
        let (mut open, mut sign_out, mut install_now, mut check_again) = (None, false, None, false);
        let (mut want_sign_in, mut cancel_sign_in) = (None, false);
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin { left: 24, right: 24, top: 0, bottom: 18 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if !self.owner {
                        section(ui, "Updates");
                        card(ui, |ui| self.update_rows(ui, &mut install_now, &mut check_again));
                    }
                    section(ui, "Apps");
                    card(ui, |ui| self.apps_rows(ui, &mut open));
                    if !self.note.is_empty() {
                        note(ui, &self.note);
                    }
                    section(ui, "Claude and ChatGPT");
                    card(ui, |ui| self.accounts_rows(ui, &mut sign_out, &mut want_sign_in, &mut cancel_sign_in));
                    if !self.accounts.note.is_empty() {
                        note(ui, &self.accounts.note);
                    }
                });
            });
        });

        // ---- footer
        let (mut open_folder, mut uninstall) = (false, false);
        ui.scope_builder(egui::UiBuilder::new().max_rect(foot.shrink2(vec2(24.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
            if self.owner {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new("Developed by").font(FontId::proportional(13.0)).color(DIM));
                ui.label(RichText::new("Adzim").font(FontId::proportional(13.0)).color(PURPLE_TEXT));
            } else {
                ui.label(RichText::new("Each app signs in to your own ChatGPT account.").font(FontId::proportional(12.0)).color(DIM));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if btn(ui, "Done", true).clicked() {
                    close = true;
                }
                if text_btn(ui, "Open folder…").clicked() {
                    open_folder = true;
                }
                if text_btn(ui, "Uninstall…").clicked() {
                    uninstall = true;
                }
            });
        });

        // the setup's own uninstaller asks first and takes everything away (this window closes, so its files can go)
        if uninstall {
            match uninstaller(&self.root) {
                Some(exe) => match std::process::Command::new(&exe).current_dir(&self.root).spawn() {
                    Ok(_) => close = true,
                    Err(e) => self.note = format!("Could not start the uninstaller: {e}"),
                },
                None => {
                    self.note = format!(
                        "This copy was not installed with the setup, so there is no uninstaller. To remove it, close {} and delete its folder.",
                        self.title()
                    );
                }
            }
        }

        if let Some(l) = install_now {
            self.install = Some(start_install(l));
        }
        if check_again {
            self.start_check();
        }
        if sign_out {
            self.sign_out();
        }
        if let Some(b) = want_sign_in {
            self.sign_in_to(b);
        }
        if cancel_sign_in && let Some(l) = &self.accounts.login {
            l.stop(true);
        }
        if let Some(i) = open {
            self.open(i);
        }
        if open_folder {
            open_url(&self.root.to_string_lossy());
        }
        if close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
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
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([600.0, 720.0])
            .with_min_inner_size([520.0, 560.0])
            .with_decorations(false)
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            // the header moves the window, so its text is not for selecting
            cc.egui_ctx.all_styles_mut(|s| s.interaction.selectable_labels = false);
            let mut hub = hub;
            hub.load_icons(&cc.egui_ctx);
            Ok(Box::new(hub))
        }),
    )
}
