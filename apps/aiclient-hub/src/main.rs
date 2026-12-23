//! AI Suite: one window that installs, opens, updates and uninstalls the editor's own apps. What there is to install comes
//! from the app list on GitHub (catalog.rs); what is installed is every folder beside it with an `adzim\build.json`
//! (PremiereAI, WordAI, …), opened through its own launcher. Installed as `AI Suite.exe` at the top of the install folder
//! (adzim/build-windows.ps1); on the Mac `AI Suite.app` (adzim/suite-mac), with the apps in the Applications folder.
//! `AICLIENT_ROOT` points it at another folder.
//!
//! Every app on a computer shares that computer's Claude Code and ChatGPT (Codex) sign-ins, in the user's profile: the
//! hub shows both, signs in to either (`claude auth login`, `codex login`, run here with no window: the tool opens its
//! own sign-in page in the browser; Claude Code is installed first when the computer has none), and signs out of both at
//! once (`claude auth logout`, `codex logout`), for every app.
//!
//! It also lists the apps' last projects (recent.rs), says which apps are open (running.rs), and installs, updates
//! (update.rs) and uninstalls (remove.rs) each app on its own. cli.rs does the same without the window.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod catalog;
mod cli;
mod keep;
mod mac;
mod platform;
mod recent;
mod remove;
mod running;
mod shortcut;
mod update;

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use platform::{MAC, open as open_url, quiet};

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
/// On the Mac as high as its own title bar, whose round buttons are in it.
const BAR_H: f32 = if MAC { 28.0 } else { 40.0 };
/// The room those three buttons take.
const MAC_BUTTONS: f32 = 78.0;
const FOOT_H: f32 = 36.0;
const PAD: f32 = 16.0;
const CARD_MIN_W: f32 = 270.0;
const CARD_H: f32 = 222.0;

/// One app installed beside AI Suite.
struct App {
    name: String,
    dir: PathBuf,
    version: String,
}

/// One app as its card shows it, whether it is installed or only in the app list.
struct Card {
    name: String,
    title: String,
    /// A few words under the title, and a line or two on the card.
    kind: String,
    about: String,
    /// The installed version, or the listed one when it is not installed.
    version: String,
    installed: bool,
    /// Whether the listed one runs on this computer.
    runs_here: bool,
    order: i64,
    color: Color32,
    /// Its own logo (`adzim\icon.png`), or the app list's; without one, its first letter on `color`.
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
            Self::Unknown => ("Not checked", ERR),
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
                platform::end(c);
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

/// Why ChatGPT can't be used yet: Codex is in the tools the apps share on Windows, and the Mac's owner gets it himself.
const NO_CODEX: &str =
    if MAC { "Codex is not on this Mac. Install it to use ChatGPT." } else { "Signing in to ChatGPT works after you install your first app." };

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
/// Without the internet, the app list is asked for again this often.
const OFFLINE_EVERY: f64 = 60.0;
/// An app that was opened from here shows "Opening…" until it is seen running, at most this long.
const OPENING_MAX: f64 = 20.0;
const RECENT_H: f32 = 52.0;

/// The app list, what it has for this computer, and the app being installed or updated.
#[derive(Default)]
struct Updates {
    /// GitHub's list, or the one from last time.
    list: Option<catalog::Catalog>,
    /// Why GitHub's list did not come at the last check.
    problem: Option<String>,
    found: Vec<update::Update>,
    rx: Option<Receiver<catalog::News>>,
    checked_at: f64,
    /// Asked for with the button, so its answer is said even when there is nothing new.
    asked: bool,
    /// The app being installed or updated, and the work.
    job: Option<(update::Update, update::Job)>,
    /// The apps to do after it.
    waiting: VecDeque<String>,
    /// Why an app's last install, update or uninstall did not work.
    failed: BTreeMap<String, String>,
}

impl Updates {
    fn of(&self, name: &str) -> Option<&update::Update> {
        self.found.iter().find(|u| u.name == name)
    }

    fn progress(&self, name: &str) -> Option<update::Progress> {
        self.job.as_ref().filter(|(u, _)| u.name == name).map(|(_, j)| j.progress())
    }

    /// Being installed or updated, or about to be.
    fn has(&self, name: &str) -> bool {
        self.waiting.iter().any(|n| n == name) || self.job.as_ref().is_some_and(|(u, _)| u.name == name)
    }
}

struct Hub {
    /// The logo, once loaded.
    robot: Option<egui::TextureHandle>,
    root: PathBuf,
    /// The installed apps, and the cards: those and the listed ones.
    apps: Vec<App>,
    cards: Vec<Card>,
    accounts: Accounts,
    note: String,
    updates: Updates,
    /// The app to uninstall once that is confirmed, and whether that was asked in this very frame.
    confirm_remove: Option<(String, bool)>,
    removing: Option<(String, Receiver<Result<String, String>>)>,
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

/// Seconds since the start, whatever happens to the computer's clock.
fn now() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}

/// The apps installed beside the hub; on the Mac those of ours in the Applications folder.
fn find_apps(root: &Path) -> Vec<App> {
    // one is an app when its folder has its name: what is done with an app goes by that, and somebody's copy beside it
    // ("WordAI - Copy") is not it
    let named = |dir: &Path, name: &str| dir.file_name().and_then(|f| f.to_str()).and_then(platform::app_name).is_some_and(|f| f.eq_ignore_ascii_case(name));
    // among everyone's apps on the Mac; AI Suite is not one of them
    let ours = |name: &str| update::valid_name(name) && name != update::SUITE;
    let mut apps = Vec::new();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let dir = entry.path();
        let Some(b) =
            std::fs::read_to_string(platform::adzim_dir(&dir).join("build.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            continue;
        };
        let name = b["app_name"].as_str().unwrap_or_default().to_string();
        if name.is_empty() || !platform::program(&dir, &name).is_file() || !named(&dir, &name) || (MAC && !ours(&name)) {
            continue;
        }
        let version = b["pai_version"].as_str().filter(|v| !v.is_empty()).or_else(|| b["version"].as_str()).unwrap_or("?").to_string();
        apps.push(App { name, dir, version });
    }
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    apps
}

/// Each logo's own colour, light enough to read on the dark cards.
fn app_color(name: &str) -> Color32 {
    if name.starts_with("Premiere") {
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
    }
}

/// The cards, without their icons: the installed apps first, then those in the list that are not; each in the list's
/// order. An installed app the list does not name (or without a list) has the words this window knows for it.
fn make_cards(apps: &[App], list: Option<&catalog::Catalog>) -> Vec<Card> {
    let listed: Vec<&update::Package> = list.into_iter().flat_map(|l| l.apps()).collect();
    let card = |name: &str, version: &str, installed: bool| {
        let p = listed.iter().find(|p| p.name == name);
        let (kind, about) = app_kind(name);
        let or = |text: Option<&String>, other: &str| text.filter(|t| !t.is_empty()).map_or(other, |t| t).to_string();
        Card {
            name: name.to_string(),
            title: or(p.map(|p| &p.title), name),
            kind: or(p.map(|p| &p.tagline), kind),
            about: or(p.map(|p| &p.description), about),
            version: version.to_string(),
            installed,
            runs_here: p.is_none_or(|p| p.runs_here),
            order: p.map_or(1000, |p| p.order),
            color: app_color(name),
            icon: None,
        }
    };
    let more = listed.iter().filter(|p| !apps.iter().any(|a| a.name.eq_ignore_ascii_case(&p.name)));
    let mut cards: Vec<Card> = apps.iter().map(|a| card(&a.name, &a.version, true)).chain(more.map(|p| card(&p.name, &p.version, false))).collect();
    cards.sort_by_key(|c| (!c.installed, c.order, !c.name.starts_with("Premiere"), c.title.clone()));
    cards
}

fn places(apps: &[App]) -> Vec<(String, PathBuf)> {
    apps.iter().map(|a| (a.name.clone(), a.dir.clone())).collect()
}

/// A tool the brains use: an app's own `tools\` or the one all apps share in `root` first (it comes with the first app, and
/// stays), then Claude Code's installer's `~/.local/bin`, then the PATH (as the brains' `exe()` finds it). On the Mac where
/// the Mac apps look for it: they bring no tools.
fn tool_path(root: Option<&Path>, apps: &[App], name: &str) -> PathBuf {
    let file = platform::exe(name);
    if MAC {
        let path = platform::home().and_then(|h| mac::path(&h, std::env::var_os("PATH")));
        let found = path.and_then(|p| std::env::split_paths(&p).map(|d| d.join(&file)).find(|p| p.is_file()));
        return found.unwrap_or_else(|| PathBuf::from(name));
    }
    let own = apps.iter().map(|a| a.dir.join("tools"));
    let shared = root.map(|r| r.join("tools"));
    if let Some(p) = own.chain(shared).map(|d| d.join(&file)).find(|p| p.is_file()) {
        return p;
    }
    if let Some(p) = platform::home().map(|h| h.join(".local").join("bin").join(&file)).filter(|p| p.is_file()) {
        return p;
    }
    PathBuf::from(name)
}

/// A sign-in tool that says nothing for this long is ended.
const STATUS_MAX: std::time::Duration = std::time::Duration::from_secs(20);

/// Runs a program to its end, at most `max`: whether it went well, and its output.
fn output_within(mut c: std::process::Command, max: std::time::Duration) -> std::io::Result<(bool, Vec<u8>)> {
    let until = std::time::Instant::now() + max;
    let mut child = quiet(&mut c).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()?;
    let (tx, rx) = channel();
    if let Some(mut out) = child.stdout.take() {
        // (never waited for: something the program started may hold on to its output)
        std::thread::Builder::new().name("hub-status".into()).spawn(move || {
            let mut all = Vec::new();
            let _ = std::io::Read::read_to_end(&mut out, &mut all);
            let _ = tx.send(all);
        })?;
    }
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((status.success(), rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or_default()));
        }
        if std::time::Instant::now() >= until {
            platform::end(&mut child);
            let _ = child.wait();
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A status command's answer: exit 0 is signed in.
fn sign_in(exe: &Path, args: &[&str], max: std::time::Duration) -> SignIn {
    let mut c = std::process::Command::new(exe);
    c.args(args);
    match output_within(c, max) {
        Ok((true, _)) => SignIn::In,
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
    let (went_well, out) = match output_within(c, STATUS_MAX) {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (SignIn::Missing, String::new()),
        Err(_) => return (SignIn::Unknown, String::new()),
    };
    let j = serde_json::from_slice::<serde_json::Value>(&out).unwrap_or_default();
    let signed = j["loggedIn"].as_bool().unwrap_or(went_well);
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
    let home = std::env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| platform::home().map(|h| h.join(".codex")));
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
fn accounts_job(root: &Path, apps: &[App], sign_out: bool) -> Option<Receiver<[(SignIn, String); 2]>> {
    let claude = tool_path(Some(root), apps, "claude");
    let codex = tool_path(Some(root), apps, "codex");
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("hub-accounts".into())
        .spawn(move || {
            if sign_out {
                // an answer other than 0 (already signed out, not installed) is fine: the status below is what counts
                let _ = sign_in(&claude, &["auth", "logout"], STATUS_MAX);
                let _ = sign_in(&codex, &["logout"], STATUS_MAX);
            }
            let c = claude_account(&claude);
            let g = sign_in(&codex, &["login", "status"], STATUS_MAX);
            let g = (g, if g == SignIn::In { chatgpt_account() } else { String::new() });
            let _ = tx.send([c, g]);
        })
        .ok()?;
    Some(rx)
}

/// Starts a sign-in in a thread; with `test`, only asks the brain that is signed in for a word.
fn start_login(root: &Path, apps: &[App], brain: Brain, test: bool) -> Login {
    let state = Arc::new(Mutex::new(LoginState { step: "Starting…".into(), ..LoginState::default() }));
    let st = state.clone();
    let (claude, codex) = (tool_path(Some(root), apps, "claude"), tool_path(Some(root), apps, "codex"));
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
                        platform::end(c);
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
            platform::end(c);
        }
    }
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut reader, &mut out)?;
    wait_child(st, std::time::Duration::from_secs(5));
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Claude Code, installed when this computer has none, with Anthropic's own installer (into ~/.local/bin).
fn install_claude(st: &Arc<Mutex<LoginState>>) -> Result<PathBuf, String> {
    let c = if !MAC {
        let mut c = std::process::Command::new("powershell.exe");
        // its progress bar makes Windows PowerShell 5's downloads many times slower; an old Windows 10 has TLS 1.2 off
        let script = "$ProgressPreference='SilentlyContinue'; [Net.ServicePointManager]::SecurityProtocol = \
                      [Net.ServicePointManager]::SecurityProtocol -bor 3072; irm https://claude.ai/install.ps1 | iex";
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script]);
        c
    } else {
        let mut c = std::process::Command::new("/bin/bash");
        c.args(["-c", "set -o pipefail; curl -fsSL https://claude.ai/install.sh | bash"]);
        c
    };
    let said = tool_output(st, c).unwrap_or_else(|e| e.to_string());
    let claude = tool_path(None, &[], "claude");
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
    let home = platform::home()?;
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
            let why = if brain == Brain::Claude { "Claude Code is not on this computer." } else { NO_CODEX };
            return (SignIn::Missing, why.into());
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
    let after = sign_in(exe, status, STATUS_MAX);
    if after != SignIn::In || cancelled() {
        return (after, "The sign-in was not finished. Try again.".into());
    }
    (after, brain_answers(st, brain, exe))
}

impl Hub {
    fn new(root: PathBuf) -> Self {
        let apps = find_apps(&root);
        let accounts = Accounts {
            claude: SignIn::Checking,
            chatgpt: SignIn::Checking,
            rx: accounts_job(&root, &apps, false),
            signing_out: false,
            confirm: false,
            checked_at: now(),
            note: String::new(),
            login: None,
            failed: None,
            refused: [None; 2],
            who: Default::default(),
        };
        let updates = Updates { rx: Some(catalog::check(&root)), checked_at: now(), ..Updates::default() };
        Self {
            recent_rx: recent::start(places(&apps), 8),
            running: running::Running::new(places(&apps)),
            root,
            apps,
            cards: Vec::new(),
            accounts,
            updates,
            confirm_remove: None,
            removing: None,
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
        self.poll_list(ctx);
        self.poll_job(ctx);
        self.poll_remove(ctx);
    }

    /// Looks again at what is installed and what the list has for it, after either changed.
    fn refresh(&mut self, ctx: &egui::Context) {
        let before = places(&self.apps);
        self.apps = find_apps(&self.root);
        if places(&self.apps) != before {
            self.running = running::Running::new(places(&self.apps));
            self.recent_rx = recent::start(places(&self.apps), 8);
        }
        self.updates.found = self.updates.list.as_ref().map(|l| l.offers(&self.root, env!("CARGO_PKG_VERSION"))).unwrap_or_default();
        self.cards = make_cards(&self.apps, self.updates.list.as_ref());
        self.load_icons(ctx);
    }

    /// Takes what a check of the app list found.
    fn poll_list(&mut self, ctx: &egui::Context) {
        while let Some(answer) = self.updates.rx.as_ref().map(Receiver::try_recv) {
            match answer {
                Ok(catalog::News::Saved(list)) if self.updates.list.is_none() => {
                    self.updates.list = Some(list);
                    self.refresh(ctx);
                }
                Ok(catalog::News::Saved(_)) => {}
                Ok(catalog::News::List(answer)) => {
                    let asked = std::mem::take(&mut self.updates.asked);
                    self.updates.problem = answer.as_ref().err().cloned();
                    if let Ok(list) = answer {
                        self.updates.list = Some(list);
                    }
                    // a repair may have brought an app back, whatever the answer
                    self.refresh(ctx);
                    if asked {
                        let none = self.updates.problem.is_none() && self.updates.found.iter().all(|u| u.fresh);
                        self.note = if none { "Every app is up to date.".into() } else { String::new() };
                    }
                }
                Ok(catalog::News::Icon) => self.load_icons(ctx),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.updates.rx = None,
            }
        }
        let offline = self.updates.problem.as_deref() == Some(update::OFFLINE);
        let every = if offline { OFFLINE_EVERY } else { UPDATES_EVERY };
        if self.updates.job.is_none() && now() - self.updates.checked_at > every {
            self.check_updates(false);
        }
    }

    fn check_updates(&mut self, asked: bool) {
        let up = &mut self.updates;
        up.asked = asked;
        up.checked_at = now();
        up.rx = Some(catalog::check(&self.root));
        if asked {
            up.failed.clear();
            self.note = "Checking for updates…".into();
        }
    }

    /// Takes the end of an install or update, and starts the next one.
    fn poll_job(&mut self, ctx: &egui::Context) {
        match self.updates.job.as_ref().map(|(_, j)| j.progress()) {
            Some(update::Progress::Done) => {
                if let Some((u, job)) = self.updates.job.take() {
                    let title = self.title(&u.name);
                    let done = if u.fresh { "installed.".to_string() } else { format!("updated to version {}.", u.version) };
                    self.note = match u.name.as_str() {
                        update::TOOLS => "The Agent's tools are ready.".into(),
                        _ => format!("{title} is {done} {}", job.note()).trim_end().to_string(),
                    };
                    self.refresh(ctx);
                    // Codex, for ChatGPT, comes with the tools
                    if (u.brings_tools() || u.name == update::TOOLS) && self.accounts.rx.is_none() && self.accounts.login.is_none() {
                        self.accounts.rx = accounts_job(&self.root, &self.apps, false);
                        self.accounts.checked_at = now();
                    }
                }
            }
            Some(update::Progress::Failed(why)) => {
                if let Some((u, _)) = self.updates.job.take()
                    && why != update::CANCELLED
                {
                    if update::stops_all(&why) {
                        self.updates.waiting.clear();
                    }
                    if why == update::GONE && self.updates.rx.is_none() {
                        self.check_updates(false);
                    }
                    self.updates.failed.insert(u.name, why);
                }
            }
            Some(_) => return,
            None => {}
        }
        if let Some(next) = self.updates.waiting.pop_front() {
            self.install(&next);
        }
    }

    fn title(&self, name: &str) -> String {
        self.cards.iter().find(|c| c.name == name).map_or(name, |c| &c.title).to_string()
    }

    /// Installs or updates an app, after the one that is being done; for AI Suite itself, opens its page.
    fn install(&mut self, name: &str) {
        let up = &mut self.updates;
        let Some(u) = up.of(name).cloned() else { return };
        if u.page.is_some() || u.old_suite {
            open_url(update::PAGE);
        } else if up.job.is_none() {
            up.failed.remove(name);
            self.note.clear();
            up.job = Some((u.clone(), update::start(self.root.clone(), u)));
        } else if !up.has(name) {
            up.failed.remove(name);
            up.waiting.push_back(u.name);
        }
    }

    fn poll_remove(&mut self, ctx: &egui::Context) {
        let Some((name, end)) = self.removing.as_ref().and_then(|(n, rx)| rx.try_recv().ok().map(|e| (n.clone(), e))) else { return };
        self.removing = None;
        match end {
            Ok(note) => {
                let note = if note.is_empty() { "Your projects and files are still there." } else { &note };
                self.note = format!("{} is uninstalled. {note}", self.title(&name));
                self.refresh(ctx);
            }
            Err(why) => {
                self.updates.failed.insert(name, why);
            }
        }
    }

    /// Asks before an app is uninstalled; one that is open must be closed first.
    fn ask_remove(&mut self, name: String) {
        self.updates.failed.remove(&name);
        if self.open_now.contains(&name) {
            self.updates.failed.insert(name.clone(), update::close_first(&name));
        } else {
            self.confirm_remove = Some((name, true));
        }
    }

    fn remove(&mut self, name: String) {
        self.confirm_remove = None;
        if self.removing.is_none() && !self.updates.has(&name) {
            self.removing = Some((name.clone(), remove::start(&self.root, &name)));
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
            a.rx = accounts_job(&self.root, &self.apps, false);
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
                let still: Vec<&str> =
                    [("Claude", c), ("ChatGPT", g)].into_iter().filter(|(_, s)| matches!(s, SignIn::In | SignIn::Unknown)).map(|(n, _)| n).collect();
                a.note = if still.is_empty() {
                    "Signed out of Claude and ChatGPT for every app on this computer.".into()
                } else {
                    format!("Could not sign out of {}. Try again, or sign out in that app's Agent panel.", still.join(" and "))
                };
            }
        }
        // (not during an update: a check runs Codex, and the shared tools could not be replaced)
        if a.rx.is_none() && a.login.is_none() && self.updates.job.is_none() && now() - a.checked_at > ACCOUNTS_EVERY {
            a.rx = accounts_job(&self.root, &self.apps, false);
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
        a.login = Some(start_login(&self.root, &self.apps, brain, test));
    }

    fn sign_out(&mut self) {
        let a = &mut self.accounts;
        a.confirm = false;
        a.note.clear();
        a.failed = None;
        a.rx = accounts_job(&self.root, &self.apps, true);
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
        if self.opening.as_ref().is_some_and(|(n, _)| n == name)
            || self.updates.progress(name).is_some()
            || self.removing.as_ref().is_some_and(|(n, _)| n == name)
        {
            return;
        }
        if file.is_none() && self.open_now.contains(name) {
            self.focusing = running::focus(&a.dir).map(|rx| (a.name.clone(), rx));
            return;
        }
        let takes = (MAC && self.open_now.contains(name)).then(|| recent::takes(&a.dir));
        if takes == Some(platform::Takes::Nothing) {
            self.focusing = None;
            let _ = running::focus(&a.dir);
            self.note = format!("{} is open already. Open the file from its own File menu.", a.name);
            return;
        }
        self.note = match platform::start(platform::launch(&a.dir, &a.name, file, takes)) {
            Ok(()) => {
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

/// A font of the system's own: its file, the font in it (a `.ttc` has several), and how bold (a font of today's Mac has
/// every weight in one file).
type SystemFont = (&'static str, u32, Option<f32>);

/// The folder and the first choices for text, titles and capitals.
const FONTS: (&str, [&[SystemFont]; 3]) = if MAC {
    (
        "/System/Library/Fonts",
        [
            &[("SFNS.ttf", 0, None), ("HelveticaNeue.ttc", 0, None), ("Helvetica.ttc", 0, None)],
            &[("SFNS.ttf", 0, Some(700.0)), ("HelveticaNeue.ttc", 1, None), ("Helvetica.ttc", 1, None)],
            &[("SFNSMono.ttf", 0, None), ("Menlo.ttc", 0, None)],
        ],
    )
} else {
    ("Fonts", [&[("segoeui.ttf", 0, None)], &[("segoeuib.ttf", 0, None), ("seguisb.ttf", 0, None)], &[("CascadiaMono.ttf", 0, None), ("consola.ttf", 0, None)]])
};

/// The system's own fonts, read from this computer (none is carried in the program); without them egui's stay in use.
fn set_fonts(ctx: &egui::Context) {
    // (the Mac's folder is a whole path, which stands on its own)
    let dir = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_default().join(FONTS.0);
    let mut fonts = egui::FontDefinitions::default();
    let title = egui::FontFamily::Name("title".into());
    let plain = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    fonts.families.insert(title.clone(), plain);
    for (family, files) in [egui::FontFamily::Proportional, title, egui::FontFamily::Monospace].into_iter().zip(FONTS.1) {
        let read = |(file, index, weight): &SystemFont| std::fs::read(dir.join(file)).ok().map(|b| (format!("{file} {index} {weight:?}"), b, *index, *weight));
        if let Some((name, bytes, index, weight)) = files.iter().find_map(read) {
            let mut font = egui::FontData::from_owned(bytes);
            font.index = index;
            if let Some(w) = weight {
                font.tweak.coords.push(b"wght", w);
            }
            fonts.font_data.insert(name.clone(), Arc::new(font));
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
    named_text_btn(ui, text, text)
}

/// One whose name for screen readers says more than its label.
fn named_text_btn(ui: &mut egui::Ui, text: &str, name: &str) -> egui::Response {
    let resp = ui.add(egui::Button::new(caps(text, DIM)).frame(false));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    focus_ring(ui, &resp);
    if resp.hovered() {
        ui.painter().hline(resp.rect.x_range(), resp.rect.bottom(), egui::Stroke::new(1.0, DIM));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The window's own buttons on Windows (it has no title bar of Windows' own; on the Mac the system draws them).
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
    if MAC {
        return None;
    }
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

/// What the first seven apps are for, when no app list says it: a few words under the name, and a line on the card.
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
    /// An app to install or update.
    update: Option<String>,
    /// The one being installed, and one that only waits for its turn.
    cancel_update: bool,
    cancel_waiting: Option<String>,
    ask_remove: Option<String>,
    remove: Option<String>,
    keep: bool,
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
    /// The logo, and each app's own: `adzim\icon.png` in its folder (adzim/build-windows.ps1 puts it there; on the Mac
    /// its `.icns`), or the app list's.
    fn load_icons(&mut self, ctx: &egui::Context) {
        if self.robot.is_none() {
            self.robot = texture(ctx, "robot", ROBOT);
        }
        let data = catalog::data_dir();
        for c in self.cards.iter_mut().filter(|c| c.icon.is_none()) {
            let own = self.apps.iter().find(|a| a.name == c.name).and_then(|a| platform::icon(&a.dir, &a.name));
            let listed = || {
                let p = self.updates.list.as_ref()?.apps().find(|p| p.name == c.name)?;
                texture(ctx, &c.name, &catalog::icon(data.as_deref()?, p)?)
            };
            c.icon = own.and_then(|b| texture(ctx, &c.name, &b)).or_else(listed);
        }
    }

    /// The bar along the top: logo, name, version, and the window's buttons. It moves the window.
    fn top_bar(&self, ui: &mut egui::Ui, bar: egui::Rect, clicks: &mut Clicks) {
        let ctx = ui.ctx().clone();
        let (max, whole) = ui.input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
        let grab = ui.interact(bar, ui.scope_id().with("move"), egui::Sense::click_and_drag());
        // the window's own edges resize it instead
        let on_edge = !MAC && ui.input(|i| i.pointer.press_origin()).is_some_and(|at| !max && resize_edge(ui.ctx().content_rect(), at).is_some());
        if grab.drag_started() && !on_edge {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if grab.double_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        across(ui, bar, "bar", |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // (the whole screen has no title bar)
            ui.add_space(if MAC && !whole { MAC_BUTTONS } else { PAD });
            ui.label(RichText::new("AI SUITE").font(title_font(14.0)).extra_letter_spacing(2.0).color(TEXT));
            ui.add_space(PAD);
            ui.painter().vline(ui.cursor().left(), bar.y_range(), egui::Stroke::new(1.0, LINE));
            ui.add_space(PAD);
            ui.label(caps(concat!("v", env!("CARGO_PKG_VERSION")), DIM));
            if MAC {
                return;
            }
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

    fn app_card(&self, ui: &mut egui::Ui, r: egui::Rect, c: &Card, clicks: &mut Clicks) {
        let hot = ui.rect_contains_pointer(r);
        let (head, body) = card_frame(ui.painter(), r, hot.then_some(c.color));
        let open = self.open_now.contains(&c.name);
        let offer = self.updates.of(&c.name);
        let busy = self.updates.has(&c.name);
        across(ui, head, ("head", &c.name), |ui| {
            ui.label(caps(&format!("v{}", c.version), if hot { TEXT } else { DIM }));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if open {
                    ui.label(caps("Open now", GREEN));
                    let (dot, _) = ui.allocate_exact_size(vec2(7.0, 7.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.5, GREEN);
                } else if !c.installed && !c.runs_here {
                    ui.label(caps("Not for this Mac", DIM));
                } else if !c.installed {
                    ui.label(caps("Not installed", DIM));
                } else if offer.is_some() && !busy {
                    ui.label(caps("Update ready", c.color));
                }
            });
        });
        ui.scope_builder(egui::UiBuilder::new().id_salt(("app", &c.name)).max_rect(body), |ui| {
            if let Some((_, first)) = self.confirm_remove.as_ref().filter(|(n, _)| *n == c.name) {
                confirm_remove(ui, c, *first, clicks);
                return;
            }
            ui.horizontal(|ui| {
                let (tile, _) = ui.allocate_exact_size(vec2(48.0, 48.0), egui::Sense::hover());
                if let Some(t) = &c.icon {
                    image(ui.painter(), t, tile.expand(4.0)); // the logos carry a margin
                } else {
                    let letter = c.title.chars().next().unwrap_or('?');
                    ui.painter().rect_filled(tile, CornerRadius::same(11), c.color);
                    ui.painter().text(tile.center(), egui::Align2::CENTER_CENTER, letter, title_font(22.0), Color32::WHITE);
                }
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.add_space(3.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(two_tone(&c.title, 19.0, c.color)).truncate());
                    ui.add(egui::Label::new(RichText::new(&c.kind).font(FontId::proportional(12.5)).color(DIM)).truncate());
                });
            });
            ui.add_space(8.0);
            match self.updates.failed.get(&c.name) {
                Some(why) => {
                    // an installed app's card has a line more under it
                    let resp = rows(ui, why, if c.installed { 2 } else { 3 }, ERR);
                    ui.ctx().accesskit_node_builder(resp.id, |n| n.set_live(egui::accesskit::Live::Polite));
                }
                None => {
                    rows(ui, &c.about, 2, SOFT);
                }
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| self.card_actions(ui, c, offer, clicks));
        });
    }

    /// The foot of an app's card, from the bottom up: its buttons or the work under way, then a line about the app.
    fn card_actions(&self, ui: &mut egui::Ui, c: &Card, offer: Option<&update::Update>, clicks: &mut Clicks) {
        if let Some(p) = self.updates.progress(&c.name) {
            clicks.cancel_update |= update_row(ui, &p, c.color, &c.title);
            return;
        }
        let removing = self.removing.as_ref().is_some_and(|(n, _)| *n == c.name);
        if removing || self.updates.has(&c.name) {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| {
                if !removing && btn(ui, "Cancel", false, 0.0, &format!("Cancel installing {}", c.title)).clicked() {
                    clicks.cancel_waiting = Some(c.name.clone());
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new(if removing { "Uninstalling…" } else { "Waiting for its turn…" }).font(FontId::proportional(12.5)).color(SOFT));
                });
            });
            return;
        }
        let full = ui.available_width();
        if !c.installed {
            let Some(u) = offer else {
                if !c.runs_here {
                    ui.add_enabled_ui(false, |ui| btn(ui, update::NOT_THIS_MAC, false, full, &format!("{}: {}", update::NOT_THIS_MAC, c.title)));
                    ui.add(
                        egui::Label::new(RichText::new("It needs a Mac with Apple silicon (M1 or newer).").font(FontId::proportional(12.0)).color(DIM))
                            .truncate(),
                    );
                }
                return;
            };
            let failed = self.updates.failed.contains_key(&c.name);
            let label = if u.old_suite {
                update::OLD_SUITE
            } else if failed {
                "Try again"
            } else {
                "Install"
            };
            let name =
                if u.old_suite { format!("{label}, to install {}", c.title) } else { format!("{label}: {}, {} to download", c.title, megabytes(u.size)) };
            if btn(ui, label, true, full, &name).on_hover_text(sizes(u)).clicked() {
                clicks.update = Some(c.name.clone());
            }
            if !failed {
                let with = if u.brings_tools() { "shared tools included".to_string() } else { format!("{} on the disk", megabytes(u.unpacked)) };
                let line = format!("{} to download, {with}", megabytes(u.size));
                ui.add(egui::Label::new(RichText::new(line).font(FontId::proportional(12.0)).color(DIM)).truncate()).on_hover_text(sizes(u));
            }
            return;
        }
        let opening = self.opening.as_ref().is_some_and(|(n, _)| *n == c.name);
        let label = if opening {
            "Opening…"
        } else if self.open_now.contains(&c.name) {
            "Show window"
        } else {
            "Open"
        };
        // an update takes the right of the row
        let update = offer.filter(|u| !u.old_suite);
        let w = if update.is_some() { (full - 8.0) / 2.0 } else { full };
        ui.allocate_ui_with_layout(vec2(full, 36.0), Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if ui.add_enabled_ui(!opening, |ui| btn(ui, label, true, w, &format!("{label} {}", c.title))).inner.clicked() {
                clicks.open = Some(c.name.clone());
            }
            if let Some(u) = update
                && btn(ui, "Update", false, w, &format!("Update {} to version {}", c.title, u.version)).on_hover_text(sizes(u)).clicked()
            {
                clicks.update = Some(c.name.clone());
            }
        });
        ui.allocate_ui_with_layout(vec2(full, 18.0), Layout::right_to_left(Align::Center), |ui| {
            if named_text_btn(ui, "Uninstall", &format!("Uninstall {}", c.title)).clicked() {
                clicks.ask_remove = Some(c.name.clone());
            }
            if offer.is_some_and(|u| u.old_suite) {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let b = named_text_btn(ui, update::OLD_SUITE, &format!("{}, to update {}", update::OLD_SUITE, c.title));
                    if b.on_hover_text("The new version needs a newer AI Suite").clicked() {
                        clicks.update = Some(c.name.clone());
                    }
                });
            }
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
        let (cols, w) = columns(ui.available_width() - 1.0, self.cards.len() + 1);
        let shown = self.recent.len().min(if cols == 1 { 3 } else { cols });
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), RECENT_H * shown.div_ceil(cols) as f32 + 1.0), egui::Sense::hover());
        for (i, f) in self.recent.iter().take(shown).enumerate() {
            let at = all.min + vec2((i % cols) as f32 * w + 0.5, (i / cols) as f32 * RECENT_H + 0.5);
            let r = egui::Rect::from_min_size(at, vec2(w, RECENT_H));
            let resp = ui.interact(r, ui.scope_id().with(("recent", i)), egui::Sense::click());
            let app = self.cards.iter().find(|a| a.name == f.app);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}, open in {}", f.title, app.map_or(&f.app, |a| &a.title))));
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
                ui.add(egui::Label::new(RichText::new(app.map_or(&f.app, |a| &a.title)).font(FontId::proportional(11.5)).color(DIM)).truncate());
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
        for u in self.updates.found.iter().filter(|u| !self.cards.iter().any(|c| c.name == u.name)) {
            let (what, verb) = if u.page.is_some() {
                (format!("AI Suite {} is out.", u.version), "Get it")
            } else if u.old_suite {
                ("The Agent's tools have an update.".into(), update::OLD_SUITE)
            } else if u.fresh {
                ("The Agent's tools are missing.".into(), "Install")
            } else {
                ("The Agent's tools have an update.".into(), "Update")
            };
            ui.add_space(12.0);
            if let Some(p) = self.updates.progress(&u.name) {
                clicks.cancel_update |= update_row(ui, &p, VIOLET, "the Agent's tools");
                continue;
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{what} {} to download.", megabytes(u.size))).font(FontId::proportional(13.0)).color(SOFT));
                if !self.updates.has(&u.name) && btn(ui, verb, false, 0.0, &format!("{verb}: {what}")).clicked() {
                    clicks.update = Some(u.name.clone());
                }
            });
            notice(ui, self.updates.failed.get(&u.name).map_or("", |w| w), ERR);
        }
    }

    /// One line above the cards while the app list is not GitHub's own: it is being loaded, or it could not be.
    fn list_line(&self, ui: &mut egui::Ui, clicks: &mut Clicks) {
        let up = &self.updates;
        let checking = up.rx.is_some();
        let (text, color) = match (&up.problem, &up.list) {
            (Some(why), Some(_)) => (format!("{why} This is the app list saved last time."), SOFT),
            (Some(why), None) => (format!("The list of apps to install could not be loaded. {why}"), ERR),
            (None, None) => ("Loading the list of apps…".to_string(), DIM),
            (None, Some(_)) => return,
        };
        ui.horizontal(|ui| {
            let resp = ui.label(RichText::new(text).font(FontId::proportional(13.0)).color(color));
            ui.ctx().accesskit_node_builder(resp.id, |n| n.set_live(egui::accesskit::Live::Polite));
            if checking {
                ui.add(egui::Spinner::new().size(14.0).color(DIM));
            } else if btn(ui, "Retry", false, 0.0, "Retry loading the app list").clicked() {
                clicks.check_updates = true;
            }
        });
        ui.add_space(8.0);
    }

    /// The apps' cards and the accounts' card, as many across as fit.
    fn cards(&mut self, ui: &mut egui::Ui, clicks: &mut Clicks) {
        let n = self.cards.len() + 1;
        let (cols, w) = columns(ui.available_width() - 1.0, n);
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD_H * n.div_ceil(cols) as f32 + 1.0), egui::Sense::hover());
        let place = |i: usize| egui::Rect::from_min_size(all.min + vec2((i % cols) as f32 * w + 0.5, (i / cols) as f32 * CARD_H + 0.5), vec2(w, CARD_H));
        for (i, c) in self.cards.iter().enumerate() {
            self.app_card(ui, place(i), c, clicks);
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
                let what = if MAC { "Uninstall AI Suite: how to" } else { "Uninstall AI Suite and every app" };
                clicks.uninstall |= named_text_btn(ui, "Uninstall…", what).on_hover_text(what).clicked();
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
                None if MAC => {
                    self.note =
                        "To remove AI Suite: uninstall the apps here first, then quit AI Suite and move it from Applications to the Trash. Your files stay."
                            .into();
                }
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
        if let Some(name) = clicks.cancel_waiting {
            self.updates.waiting.retain(|n| *n != name);
        }
        if let Some((_, first)) = &mut self.confirm_remove {
            *first = false;
        }
        if clicks.keep {
            self.confirm_remove = None;
        }
        if let Some(name) = clicks.ask_remove {
            self.ask_remove(name);
        }
        if let Some(name) = clicks.remove {
            self.remove(name);
        }
        if clicks.cancel_update
            && let Some((_, job)) = &self.updates.job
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

fn sizes(u: &update::Update) -> String {
    let with = if u.brings_tools() { ", with the tools all the apps share" } else { "" };
    format!("Version {}: {} to download, {} on the disk{with}", u.version, megabytes(u.size), megabytes(u.unpacked))
}

/// A text of at most `max` lines; a longer one is cut with "…", and whole when the mouse is on it.
fn rows(ui: &mut egui::Ui, text: &str, max: usize, color: Color32) -> egui::Response {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), FontId::proportional(13.0), color, ui.available_width());
    job.wrap.max_rows = max;
    ui.add(egui::Label::new(job).wrap())
}

/// The question on an app's card before it is uninstalled. `first`: it was asked just now, so the keyboard goes to Cancel.
fn confirm_remove(ui: &mut egui::Ui, c: &Card, first: bool, clicks: &mut Clicks) {
    ui.label(RichText::new(format!("Uninstall {}?", c.title)).font(title_font(17.0)).color(TEXT));
    ui.label(
        RichText::new("Only the app is removed. Your projects, files and settings stay; any file of yours in its folder goes to Adzim in your user folder.")
            .font(FontId::proportional(13.0))
            .color(SOFT),
    );
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if btn(ui, "Uninstall", true, 0.0, &format!("Uninstall {}", c.title)).clicked() {
            clicks.remove = Some(c.name.clone());
        }
        let cancel = btn(ui, "Cancel", false, 0.0, &format!("Cancel uninstalling {}", c.title));
        if first {
            cancel.request_focus();
        }
        clicks.keep |= cancel.clicked();
    });
}

/// An update under way: what it is doing, how far it is, and Cancel (true when clicked).
fn update_row(ui: &mut egui::Ui, p: &update::Progress, color: Color32, name: &str) -> bool {
    use update::Progress as P;
    let (text, part) = match p {
        P::Downloading { done, total } => {
            let part = *done as f32 / (*total).max(1) as f32;
            (format!("{:.0}%: {} of {}", part * 100.0, done / 1_000_000, megabytes(*total)), part)
        }
        P::Waiting { done, total } => ("Waiting for the internet…".into(), *done as f32 / (*total).max(1) as f32),
        P::Verifying => ("Checking the download…".into(), 1.0),
        P::Installing => ("Installing…".into(), 1.0),
        P::Done | P::Failed(_) => (String::new(), 1.0),
    };
    let mut cancel = false;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| {
        cancel = btn(ui, "Cancel", false, 0.0, &format!("Cancel installing {name}")).clicked();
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
        _ if s == SignIn::Missing => if MAC { NO_CODEX } else { "Ready after you install your first app." }.into(),
        _ if s == SignIn::Out => "Signed out".into(),
        _ if s == SignIn::Unknown => "Could not be checked. It is tried again by itself.".into(),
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
        let wait = if self.updates.job.is_some() || self.focusing.is_some() || self.removing.is_some() {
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
            } else if self.confirm_remove.is_some() {
                clicks.keep = true;
            } else if self.accounts.login.is_some() {
                clicks.cancel_sign_in = true;
            } else if self.updates.job.is_some() {
                self.updates.waiting.clear();
                clicks.cancel_update = true;
            } else {
                // (on a Mac Esc never closes a window)
                clicks.close = !MAC;
            }
        }
        if MAC {
            // Cmd+Q is in the menu bar, which macOS and winit make
            let pressed = |key| ui.input(|i| i.modifiers.mac_cmd && i.key_pressed(key));
            clicks.close |= pressed(egui::Key::W);
            if pressed(egui::Key::M) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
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
                    self.list_line(ui, &mut clicks);
                    self.cards(ui, &mut clicks);
                    self.suite_updates(ui, &mut clicks);
                    notice(ui, &self.note, SOFT);
                    notice(ui, &self.accounts.note, SOFT);
                    if let Some((_, why)) = &self.accounts.failed {
                        notice(ui, why, ERR);
                    }
                });
            });
        });
        Self::foot_bar(ui, foot, &mut clicks);
        if !MAC {
            p.rect_stroke(full, CornerRadius::ZERO, egui::Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
            resize_edges(ui, full);
        }
        self.act(clicks, &ctx);
    }
}

fn main() -> eframe::Result {
    let root = platform::install_root();
    if let Some(code) = cli::run(&root) {
        std::process::exit(code);
    }
    let hub = Hub::new(root);
    let window = egui::ViewportBuilder::default().with_title(TITLE).with_inner_size([1200.0, 740.0]).with_min_inner_size([400.0, 420.0]);
    let window = if MAC {
        // its own round buttons, over this window's top bar; its icon is the app's (an empty one here changes nothing)
        window.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false).with_icon(egui::IconData::default())
    } else {
        window.with_decorations(false).with_icon(window_icon())
    };
    let options = eframe::NativeOptions { viewport: window, ..Default::default() };
    eframe::run_native(
        TITLE,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            set_fonts(&cc.egui_ctx);
            // the top bar moves the window, so its text is not for selecting
            cc.egui_ctx.all_styles_mut(|s| s.interaction.selectable_labels = false);
            let mut hub = hub;
            hub.refresh(&cc.egui_ctx);
            Ok(Box::new(hub))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(name: &str) -> App {
        App { name: name.into(), dir: PathBuf::from(name), version: "1.0".into() }
    }

    #[test]
    fn an_installed_app_keeps_its_card_without_a_list() {
        let cards = make_cards(&[installed("MineAI"), installed("WordAI")], None);
        assert_eq!(cards.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["MineAI", "WordAI"]);
        assert!(cards.iter().all(|c| c.installed) && !cards[1].about.is_empty(), "the words known for WordAI");
    }

    #[cfg(windows)]
    #[test]
    fn codex_is_found_in_the_shared_tools_with_no_app_left() {
        let root = std::env::temp_dir().join(format!("hub tools {}", std::process::id()));
        let codex = root.join("tools").join(platform::exe("codex"));
        std::fs::create_dir_all(root.join("tools")).unwrap();
        std::fs::write(&codex, "").unwrap();
        let found = tool_path(Some(&root), &[], "codex");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(found, codex);
    }

    #[cfg(windows)]
    #[test]
    fn a_copy_of_an_apps_folder_is_not_the_app() {
        let root = std::env::temp_dir().join(format!("hub copies {}", std::process::id()));
        for (folder, name) in [("WordAI", "WordAI"), ("WordAI - Copy", "WordAI"), ("gridai", "GridAI")] {
            std::fs::create_dir_all(root.join(folder).join("adzim")).unwrap();
            std::fs::write(root.join(folder).join("adzim").join("build.json"), format!(r#"{{"app_name": "{name}"}}"#)).unwrap();
            std::fs::write(root.join(folder).join(platform::exe(name)), "").unwrap();
        }
        let found = places(&find_apps(&root));
        let _ = std::fs::remove_dir_all(&root);
        // its Uninstall would take the real one away
        assert_eq!(found, [("GridAI".to_string(), root.join("gridai")), ("WordAI".to_string(), root.join("WordAI"))]);
    }

    #[cfg(windows)]
    #[test]
    fn a_sign_in_check_that_never_ends_is_given_up() {
        let ping = platform::system_tool("ping");
        let asked = std::time::Instant::now();
        assert!(sign_in(&ping, &["-n", "60", "127.0.0.1"], std::time::Duration::from_millis(300)) == SignIn::Unknown);
        assert!(asked.elapsed().as_secs() < 30);
        assert!(sign_in(&ping, &["-n", "1", "127.0.0.1"], STATUS_MAX) == SignIn::In);
    }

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
