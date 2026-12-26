//! Installs and updates each app on its own from GitHub: `suite.json` in the suite's release (adzim/SUITE-FORMAT.md, read
//! by catalog.rs) says what there is, and a package is a zip of one app's folder, in a release of the app's own repo. The system's own curl and tar (on the
//! Mac ditto and codesign too) do the work, with no window. Everything runs in threads; the window polls `catalog::check`'s receiver and `Job::progress`.
//!
//! An installed app stays whole whatever happens: a package is checked (size, SHA-256, names, its `build.json`) in
//! `<root>\.updates\` before the app is touched, then two renames swap the folders. A failed second rename is undone,
//! and a crash between the two is repaired by the next `check`. Nothing outside `<root>` is changed, but for a new app's
//! shortcut in the Start menu.
//!
//! AI Suite itself can't replace its own running program: its package is its setup, which is checked the same way, then run
//! without questions while this window closes. The setup opens AI Suite again ([`run_setup`], [`came_back`]).
//!
//! On the Mac an app is `<App>.app` in the Applications folder, the list is `suite-mac.json`, and an unpacked app must
//! also have a signature that holds (an ad hoc one does) before it is swapped in. Nothing is changed about quarantine:
//! what curl downloads has no such mark.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::platform::{self, MAC, ROOT_NAME, adzim_dir, app_dir, system_tool};
use crate::{keep, mac, running, shortcut};

/// `check`'s errors that call for nothing on screen: no connection, and no manifest in the latest release.
pub const OFFLINE: &str = "No internet connection.";
pub const NOT_PUBLISHED: &str = "No updates are published yet.";

/// How a cancelled update ends.
pub const CANCELLED: &str = "Cancelled.";
const STOPPED: &str = "The download stopped. Check the internet connection, then try again: it goes on from where it stopped.";
/// The list on this computer is older than the release: the window reads it again.
pub const GONE: &str = "This version is no longer on GitHub. Check for updates, then try again.";
pub const OLD_SUITE: &str = "Update AI Suite first";
const NO_ROOM: &str = "There is not enough free disk space.";
/// The part of the list that is for another kind of Mac.
pub const NOT_THIS_MAC: &str = "Not available for this Mac";
const BASE: &str = "https://github.com/Adzimmm/AI-Suite/releases/latest/download";
/// Whose repos an app may come from: the list names the repo, never the owner.
const OWNER: &str = "https://github.com/Adzimmm";
pub const PAGE: &str = "https://github.com/Adzimmm/AI-Suite/releases/latest";
pub const SUITE: &str = "AI Suite";
pub const TOOLS: &str = "tools";
/// GitHub's limit for a release's file, and more than any app unpacks to.
const MAX_SIZE: u64 = 2 << 30;
const MAX_UNPACKED: u64 = 8 << 30;
/// Tries in a row that brought nothing before a download is given up, and the longest wait between two (as a power of two
/// of [`Source::wait`]): more than a minute without the internet.
const TRIES: u32 = 9;
const LONGEST_WAIT: u32 = 5;
/// A half-finished download nobody went on with for this long is deleted.
const PART_KEPT: Duration = Duration::from_secs(14 * 24 * 3600);
/// The most packages read from a list: each more one makes [`offers`], which the window waits for, slower.
const MAX_PACKAGES: usize = 100;

pub fn no_write() -> String {
    format!("Could not write to the {ROOT_NAME}.")
}

/// Whether the next download would end the same way: no internet, or no room.
pub fn stops_all(why: &str) -> bool {
    why == STOPPED || why.starts_with(NO_ROOM)
}

/// One thing to get: an app that is not installed, or a newer app (or the shared tools, or AI Suite itself).
#[derive(Clone, Debug)]
pub struct Update {
    pub name: String,
    pub version: String,
    /// Bytes to download, and on the disk once installed, with what the app needs and this computer has not.
    pub size: u64,
    pub unpacked: u64,
    /// Not on this computer yet.
    pub fresh: bool,
    /// This AI Suite is too old to install it, so `start` refuses it.
    pub old_suite: bool,
    /// AI Suite itself only, where it can't update itself (a Mac, or a copy without its setup's uninstaller): the page to
    /// open. `start` refuses it.
    pub page: Option<String>,
    package: Package,
    /// Also when this very version is there.
    again: bool,
    /// The packages it needs that this computer has not (the shared tools, with the first app), first to install first.
    needs: Vec<Package>,
}

impl Update {
    /// Whether it brings the shared tools with it.
    pub fn brings_tools(&self) -> bool {
        self.needs.iter().any(|p| p.name == TOOLS)
    }
}

/// What an update is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Downloading {
        done: u64,
        total: u64,
    },
    /// The internet is gone; it tries again by itself.
    Waiting {
        done: u64,
        total: u64,
    },
    Verifying,
    Installing,
    Done,
    Failed(String),
}

/// What a package is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    App,
    Tools,
    Suite,
}

/// One package in the manifest. Its texts are for showing: short, on one line, with nothing invisible in them.
#[derive(Clone, Debug)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub kind: Kind,
    pub title: String,
    pub tagline: String,
    pub description: String,
    /// The icon's file in the release, and its SHA-256.
    pub icon: Option<(String, String)>,
    pub order: i64,
    needs: Vec<String>,
    /// "" when any AI Suite can install it.
    min_suite: String,
    /// Whether this computer can run it: a Mac's package may be for Apple silicon only.
    pub runs_here: bool,
    commit: String,
    built: String,
    /// The repo and the release's tag its files are in; None is the suite's own release.
    place: Option<(String, String)>,
    file: String,
    size: u64,
    unpacked: u64,
    sha256: String,
}

/// Where the manifest and packages are, and how to get them.
#[derive(Clone)]
pub struct Source {
    pub base: String,
    /// What a repo's name comes after.
    pub owner: String,
    /// The only protocol curl may use.
    pub proto: &'static str,
    /// The first wait after a try that brought nothing; each next one is twice as long.
    pub wait: Duration,
    /// The Start menu's folder, for a new app's shortcut; None makes none.
    pub menu: Option<PathBuf>,
    /// The user's own folder, for files of theirs that were in an app's (keep.rs).
    pub home: Option<PathBuf>,
}

impl Source {
    /// The suite's release. Only a debug build can be pointed elsewhere, to try the window with a server of its own:
    /// `AISUITE_TEST_SOURCE=http://127.0.0.1:<port>`. A release build does not have this code.
    pub fn github() -> Self {
        let (menu, home) = (shortcut::menu(), platform::home());
        #[cfg(debug_assertions)]
        if let Some(base) = std::env::var("AISUITE_TEST_SOURCE").ok().filter(|b| b.starts_with("http://127.0.0.1:")) {
            return Self { owner: base.clone(), base, proto: "=http", wait: Duration::from_millis(500), menu, home };
        }
        Self { base: BASE.into(), owner: OWNER.into(), proto: "=https", wait: Duration::from_millis(500), menu, home }
    }

    /// Where a file of `p` is.
    fn address(&self, p: &Package, file: &str) -> String {
        match &p.place {
            Some((repo, tag)) => format!("{}/{repo}/releases/download/{tag}/{file}", self.owner),
            None => format!("{}/{file}", self.base),
        }
    }
}

struct State {
    progress: Progress,
    /// The curl or tar at work, so Cancel can end it.
    child: Option<std::process::Child>,
    cancelled: bool,
    /// What to say beside the update itself: where the user's files went, or that there is no Start menu shortcut.
    note: String,
}

struct Shared {
    state: Mutex<State>,
    /// Held during the two renames: a dropped job waits for them.
    swap: Mutex<()>,
}

impl Shared {
    fn new(progress: Progress) -> Self {
        Self { state: Mutex::new(State { progress, child: None, cancelled: false, note: String::new() }), swap: Mutex::new(()) }
    }

    fn set(&self, p: Progress) {
        hold(&self.state).progress = p;
    }

    fn going(&self) -> Result<(), String> {
        if hold(&self.state).cancelled { Err(CANCELLED.into()) } else { Ok(()) }
    }

    fn cancel(&self) {
        let mut s = hold(&self.state);
        s.cancelled = true;
        if let Some(c) = s.child.as_mut() {
            platform::end(c);
        }
    }

    /// Waits, unless cancelled.
    fn pause(&self, time: Duration) -> Result<(), String> {
        let until = std::time::Instant::now() + time;
        while std::time::Instant::now() < until {
            self.going()?;
            std::thread::sleep(Duration::from_millis(50));
        }
        self.going()
    }
}

/// One update under way. Dropping it cancels it, and the installed app stays as it was.
pub struct Job {
    shared: Arc<Shared>,
}

impl Job {
    pub fn progress(&self) -> Progress {
        hold(&self.shared.state).progress.clone()
    }

    /// "", or what to say beside `Done`.
    pub fn note(&self) -> String {
        hold(&self.shared.state).note.clone()
    }

    /// Ends in `Failed("Cancelled.")`, or in `Done` when the new version was already going in.
    pub fn cancel(&self) {
        self.shared.cancel();
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.shared.cancel();
        drop(hold(&self.shared.swap));
    }
}

/// Downloads and installs one update. Jobs for the same folder take turns.
pub fn start(root: PathBuf, u: Update) -> Job {
    start_from(root, u, Source::github())
}

pub fn start_from(root: PathBuf, u: Update, src: Source) -> Job {
    let shared = Arc::new(Shared::new(Progress::Downloading { done: 0, total: u.size }));
    let sh = shared.clone();
    let spawned = std::thread::Builder::new().name("hub-update".into()).spawn(move || {
        let end = match install(&sh, &root, &u, &src) {
            Ok(()) => {
                if u.fresh
                    && u.package.kind == Kind::App
                    && let Some(menu) = &src.menu
                    && !shortcut::make(menu, &root, &u.name)
                {
                    let mut s = hold(&sh.state);
                    s.note = format!("{} Its shortcut could not be added to the Start menu.", s.note).trim_start().to_string();
                }
                Progress::Done
            }
            Err(e) => Progress::Failed(e),
        };
        sh.set(end);
    });
    if spawned.is_err() {
        shared.set(Progress::Failed("Could not start the update.".into()));
    }
    Job { shared }
}

fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- what is installed, and what is newer

/// Puts right what a crash left in `root` (see [`tidy`]); needs no connection.
pub fn repair(root: &Path) {
    if updates_dir(root).is_dir()
        && let Ok(Some(_lock)) = try_lock(root)
    {
        tidy(root);
    }
}

/// What the listed packages have for this computer: the apps it has not, and newer versions of what it has.
pub fn offers(root: &Path, suite_version: &str, packages: &[Package]) -> Vec<Update> {
    let mut offers = Vec::new();
    for p in packages {
        let fresh = match (p.kind, whole(root, &p.name)) {
            (Kind::Suite, _) if version_parts(&p.version) > version_parts(suite_version) => false,
            (Kind::App | Kind::Tools, Some((commit, built))) if is_newer(p, &commit, &built) => false,
            (Kind::App, None) => true,
            // not with an app yet (they hold Codex, for ChatGPT), or something took them away
            (Kind::Tools, None) if p.name == TOOLS && !present(root, TOOLS) => true,
            _ => continue,
        };
        offers.extend(offer(root, suite_version, packages, p, fresh));
    }
    offers
}

/// The shared tools once more, over what is there of them: something took a part of them away.
pub fn tools_again(root: &Path, suite_version: &str, packages: &[Package]) -> Option<Update> {
    let p = packages.iter().find(|p| p.name == TOOLS)?;
    Some(Update { again: true, ..offer(root, suite_version, packages, p, true)? })
}

/// One package to get, with what it needs; None when this computer can't run it.
fn offer(root: &Path, suite_version: &str, packages: &[Package], p: &Package, fresh: bool) -> Option<Update> {
    let mut needs = Vec::new();
    if p.kind == Kind::App {
        add_needs(root, packages, p, &mut needs);
        needs.retain(|n| n.name != p.name);
    }
    let all: Vec<&Package> = needs.iter().chain([p]).collect();
    if !all.iter().all(|p| p.runs_here) {
        return None;
    }
    let (size, unpacked) = (all.iter().map(|p| p.size).sum(), all.iter().map(|p| p.unpacked).sum());
    // (a new AI Suite replaces this one whole, so any can install it)
    let old_suite = p.kind != Kind::Suite && all.iter().any(|p| version_parts(&p.min_suite) > version_parts(suite_version));
    Some(Update {
        name: p.name.clone(),
        version: p.version.clone(),
        size,
        unpacked,
        fresh,
        old_suite,
        page: (p.kind == Kind::Suite && !updates_itself(root, p)).then(|| PAGE.to_string()),
        package: p.clone(),
        again: false,
        needs,
    })
}

/// Adds what `p` needs and `root` has not to `out`, each once, what those need before them.
fn add_needs(root: &Path, packages: &[Package], p: &Package, out: &mut Vec<Package>) {
    for name in p.needs.iter().filter(|n| **n != p.name && !present(root, n)) {
        if let Some(n) = packages.iter().find(|q| q.name == *name && q.kind != Kind::Suite)
            && !out.iter().any(|o| o.name == n.name)
        {
            // in its place already while its own needs are looked up, so two that need each other end
            let at = out.len();
            out.push(n.clone());
            add_needs(root, packages, n, out);
            if let Some(needed_first) = out.get_mut(at..) {
                needed_first.rotate_left(1);
            }
        }
    }
}

/// The program a package's folder `dir` must have.
fn program(dir: &Path, name: &str) -> PathBuf {
    platform::program(dir, if name == TOOLS { "uv" } else { name })
}

/// Whether the package's folder is there with its program, whichever version it is.
fn present(root: &Path, name: &str) -> bool {
    program(&app_dir(root, name), name).is_file()
}

/// Another commit, and built later: a build made on this computer after the published one is not "updated" backwards.
fn is_newer(p: &Package, commit: &str, built: &str) -> bool {
    // times of this one shape sort as text
    p.commit != commit && valid_time(built) && p.built.as_str() > built
}

fn version_parts(v: &str) -> Vec<u32> {
    v.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

/// Where a package's `build.json` is: the tools' at the top, an app's in `adzim\`.
fn build_file(dir: &Path, name: &str) -> PathBuf {
    if name == TOOLS { dir.join("build.json") } else { adzim_dir(dir).join("build.json") }
}

/// The commit and time in a folder's `build.json`, when it is really `name`'s.
fn read_build(dir: &Path, name: &str) -> Option<(String, String)> {
    let b = serde_json::from_str::<Value>(&fs::read_to_string(build_file(dir, name)).ok()?).ok()?;
    (b["app_name"].as_str() == Some(name)).then(|| (text(&b, "commit"), text(&b, "built")))
}

pub fn installed(root: &Path, name: &str) -> Option<(String, String)> {
    read_build(&app_dir(root, name), name)
}

/// [`installed`], when its program is there too: a virus scanner may have taken that away.
fn whole(root: &Path, name: &str) -> Option<(String, String)> {
    installed(root, name).filter(|_| present(root, name))
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

// ---- the manifest

pub fn fetch_manifest(root: &Path, src: &Source) -> Result<String, String> {
    fetch_list(root, src, platform::LIST_FILE)
}

/// A list file in the suite's release, `suite.json` or `suite-mac.json`.
pub fn fetch_list(root: &Path, src: &Source, file: &str) -> Result<String, String> {
    let sh = Shared::new(Progress::Verifying);
    let mut c = curl(root, src);
    c.args(["--max-time", "30", "--max-filesize", "1048576"]).arg(format!("{}/{file}", src.base));
    let r = reply(&sh, c, &mut || ())?;
    match (r.exit, r.http) {
        (0, _) => String::from_utf8(r.body).map_err(|_| "The list of updates could not be read.".into()),
        (_, 404) => Err(NOT_PUBLISHED.into()),
        // no name, no connection, timed out, or cut off
        (5 | 6 | 7 | 28 | 35 | 52 | 55 | 56, _) => Err(OFFLINE.into()),
        _ => Err("Could not check for updates.".into()),
    }
}

/// A small file beside `p`'s zip, at most `max` bytes.
pub fn fetch_small(root: &Path, src: &Source, p: &Package, file: &str, max: usize) -> Option<Vec<u8>> {
    let mut c = curl(root, src);
    c.args(["--max-time", "60", "--max-filesize", &max.to_string()]).arg(src.address(p, file));
    reply(&Shared::new(Progress::Verifying), c, &mut || ()).ok().filter(|r| r.exit == 0 && r.body.len() <= max).map(|r| r.body)
}

/// The words for one app's card in a list, whatever computer that list is for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    pub name: String,
    pub title: String,
    pub tagline: String,
    pub description: String,
    /// Where its card goes among the others.
    pub order: Option<i64>,
}

/// Every app's words in a list (Windows' on the Mac, so both say the same of an app): only the names and words are
/// read, checked as [`parse_manifest`] checks them; an entry without a good name is left out.
pub fn parse_words(json: &str) -> Vec<Words> {
    let Ok(m) = serde_json::from_str::<Value>(json.trim_start_matches('\u{feff}')) else { return Vec::new() };
    if m["schema"].as_u64() != Some(1) {
        return Vec::new();
    }
    let mut out: Vec<Words> = Vec::new();
    for v in m["packages"].as_array().into_iter().flatten() {
        let name = text(v, "name");
        let app = v["kind"].as_str().is_none_or(|k| k == "app") && name != TOOLS && name != SUITE;
        if app && valid_name(&name) && out.len() < MAX_PACKAGES && !out.iter().any(|o| o.name.eq_ignore_ascii_case(&name)) {
            out.push(Words { title: shown(v, "title", 40), tagline: shown(v, "tagline", 60), description: shown(v, "description", 240), order: v["order"].as_i64(), name });
        }
    }
    out
}

/// The manifest's packages; an entry that is not exactly right is left out.
pub fn parse_manifest(json: &str) -> Result<Vec<Package>, String> {
    let m = serde_json::from_str::<Value>(json.trim_start_matches('\u{feff}')).map_err(|_| "The list of updates could not be read.".to_string())?;
    if m["schema"].as_u64() != Some(1) {
        return Err("This AI Suite is too old for the app list. Download the newest one.".into());
    }
    let mut out: Vec<Package> = Vec::new();
    let mac = MAC.then(platform::apple_silicon);
    for p in m["packages"].as_array().into_iter().flatten().filter_map(|v| package(v, mac)) {
        if out.len() < MAX_PACKAGES && !out.iter().any(|o| o.name.eq_ignore_ascii_case(&p.name)) {
            out.push(p);
        }
    }
    Ok(out)
}

/// One entry of the list; `mac`: for a Mac, and whether it has Apple silicon.
fn package(v: &Value, mac: Option<bool>) -> Option<Package> {
    let name = text(v, "name");
    let kind = match (name.as_str(), v["kind"].as_str()) {
        (TOOLS, _) => Kind::Tools,
        (SUITE, _) => Kind::Suite,
        // Windows would take these for the folder and names above
        (n, _) if n.eq_ignore_ascii_case(TOOLS) || n.eq_ignore_ascii_case(SUITE) => return None,
        (_, Some("tools")) => Kind::Tools,
        (_, Some("suite")) => return None,
        _ => Kind::App,
    };
    let or = |s: String, other: &str| if s.is_empty() { other.to_string() } else { s };
    let icon = (text(v, "icon"), text(v, "icon_sha256").to_ascii_lowercase());
    let needs = match v["needs"].as_array() {
        Some(list) => list.iter().filter_map(Value::as_str).filter(|n| valid_name(n)).map(str::to_string).collect(),
        // a Mac app carries what it needs, and the Mac has no shared tools
        None if kind == Kind::App && mac.is_none() => vec![TOOLS.to_string()],
        None => Vec::new(),
    };
    let runs_here = match mac {
        Some(_) if kind == Kind::Tools => return None,
        Some(arm) => mac::runs(v["arch"].as_str()?, arm)?,
        None => true,
    };
    // never taken for the suite's release when it is wrong: the file is not there
    let place = match (&v["repo"], &v["tag"]) {
        (Value::Null, Value::Null) => None,
        _ => Some((text(v, "repo"), text(v, "tag"))).filter(|(repo, tag)| valid_file(repo) && valid_file(tag)).map(Some)?,
    };
    let p = Package {
        kind,
        title: or(shown(v, "title", 40), &name),
        tagline: shown(v, "tagline", 60),
        description: shown(v, "description", 240),
        icon: Some(icon).filter(|(file, sum)| valid_file(file) && file.ends_with(".png") && hex(sum, 64)),
        order: v["order"].as_i64().unwrap_or(1000),
        needs,
        min_suite: Some(text(v, "min_suite")).filter(|s| valid_version(s)).unwrap_or_default(),
        runs_here,
        name,
        version: text(v, "version"),
        commit: text(v, "commit"),
        built: text(v, "built"),
        place,
        file: text(v, "file"),
        size: v["size"].as_u64()?,
        unpacked: v["unpacked"].as_u64()?,
        sha256: text(v, "sha256").to_ascii_lowercase(),
    };
    let sizes = (1..=MAX_SIZE).contains(&p.size) && p.unpacked <= MAX_UNPACKED;
    let zip = p.kind == Kind::Suite || p.file.ends_with(".zip");
    (valid_name(&p.name)
        && valid_file(&p.file)
        && valid_version(&p.version)
        && sizes
        && zip
        && hex(&p.commit, 40)
        && hex(&p.sha256, 64)
        && valid_time(&p.built))
    .then_some(p)
}

fn valid_version(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
}

/// A text of the list as it is shown: at most `max` characters on one line, without control characters and the invisible
/// ones that turn text around.
pub fn shown(v: &Value, key: &str, max: usize) -> String {
    let invisible = |c: char| matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let plain: String =
        v[key].as_str().unwrap_or_default().chars().take(4096).map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !invisible(*c)).collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect::<String>().trim_end().to_string()
}

/// Letters and single spaces inside: one folder's name, never a path (nor one of Windows' devices).
pub fn valid_name(s: &str) -> bool {
    let device = ["con", "prn", "aux", "nul"].iter().any(|d| s.eq_ignore_ascii_case(d));
    !device && s.len() <= 40 && s.split(' ').all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphabetic()))
}

/// A plain file name, which is also safe in an address and after a command's options.
fn valid_file(s: &str) -> bool {
    s.len() <= 100 && s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// A SHA-256 as the manifest writes it.
pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `2026-12-22T11:00:00Z`, and only that shape.
fn valid_time(s: &str) -> bool {
    let shape = b"0000-00-00T00:00:00Z";
    s.len() == shape.len() && s.bytes().zip(shape).all(|(b, m)| if *m == b'0' { b.is_ascii_digit() } else { b == *m })
}

// ---- the system's curl and tar

fn curl(dir: &Path, src: &Source) -> Command {
    let mut c = Command::new(system_tool("curl"));
    // -q (first): not the user's own .curlrc; the last line of the output is the answer's HTTP status
    c.args(["-q", "--silent", "--globoff", "--fail", "--location", "--max-redirs", "5", "--connect-timeout", "15"]);
    c.args(["--proto", src.proto, "--proto-redir", src.proto, "--write-out", "\n%{http_code}"]);
    // (on a new Mac ~/Applications comes with the first app)
    c.current_dir(if dir.is_dir() { dir.to_path_buf() } else { std::env::temp_dir() });
    c
}

struct Reply {
    exit: i32,
    http: u32,
    body: Vec<u8>,
}

fn reply(sh: &Shared, c: Command, tick: &mut dyn FnMut()) -> Result<Reply, String> {
    let (exit, mut body) = run(sh, c, tick)?;
    let at = body.iter().rposition(|b| *b == b'\n').unwrap_or(0);
    let http = String::from_utf8_lossy(&body.split_off(at)).trim().parse().unwrap_or(0);
    Ok(Reply { exit, http, body })
}

/// Runs a program with no window to its end: its exit code and output. `tick` is called while it works.
fn run(sh: &Shared, mut c: Command, tick: &mut dyn FnMut()) -> Result<(i32, Vec<u8>), String> {
    let system = if MAC { "The Mac's own curl, tar and ditto" } else { "Windows' own curl and tar" };
    let missing = |_| format!("{system} are needed to update, and one could not start.");
    let out = {
        // started and stored under one lock, so a Cancel either stops it from starting or ends it
        let mut s = hold(&sh.state);
        if s.cancelled {
            return Err(CANCELLED.into());
        }
        let mut child = platform::quiet(&mut c).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(missing)?;
        let out = child.stdout.take();
        s.child = Some(child);
        out
    };
    // read beside it: a full pipe would stop the program
    let reader = std::thread::Builder::new().name("hub-update-out".into()).spawn(move || {
        let mut all = Vec::new();
        if let Some(mut o) = out {
            let _ = o.read_to_end(&mut all);
        }
        all
    });
    let exit = loop {
        let ended = match hold(&sh.state).child.as_mut() {
            Some(child) => child.try_wait(),
            None => Ok(None),
        };
        match ended {
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Err(_) => break -1,
        }
        tick();
    };
    hold(&sh.state).child = None;
    let all = reader.ok().and_then(|r| r.join().ok()).unwrap_or_default();
    sh.going()?;
    Ok((exit, all))
}

// ---- one update, start to end

fn install(sh: &Shared, root: &Path, u: &Update, src: &Source) -> Result<(), String> {
    if u.page.is_some() {
        return Err("Download the new AI Suite from its page.".into());
    }
    if u.old_suite {
        return Err(format!("{OLD_SUITE}."));
    }
    let lock = loop {
        match try_lock(root) {
            Ok(Some(l)) => break l,
            Ok(None) => sh.pause(Duration::from_millis(200))?,
            Err(_) => return Err(no_write()),
        }
    };
    tidy(root);
    let dir = updates_dir(root);
    if u.package.kind == Kind::Suite {
        let end = get_setup(sh, &dir, &u.package, src);
        if end.is_err() {
            tidy(root);
        }
        return end;
    }
    // looked at again: another app may have brought them since, or another window this very app, or a later version of it
    let had = !u.again && whole(root, &u.name).is_some_and(|(commit, built)| !is_newer(&u.package, &commit, &built));
    let packages: Vec<&Package> = u.needs.iter().filter(|p| !present(root, &p.name)).chain((!had).then_some(&u.package)).collect();
    let end = install_packages(sh, root, &dir, &packages, src);
    // a cancelled or failed one keeps what it downloaded, to go on from there, but not what it unpacked: the disk may be full
    if end.is_ok() {
        for p in u.needs.iter().chain([&u.package]) {
            let _ = fs::remove_file(part(&dir, p));
        }
    } else {
        tidy(root);
    }
    drop(lock);
    end
}

// ---- AI Suite itself

/// Whether `p`, a new AI Suite, can go over this one: a setup put this one here, and `p` is a setup.
fn updates_itself(root: &Path, p: &Package) -> bool {
    !MAC && p.file.ends_with(".exe") && crate::uninstaller(root).is_some()
}

/// Where the checked setup waits to be run; [`tidy`] deletes it.
fn setup_file(dir: &Path) -> PathBuf {
    stage(dir, SUITE).join("AI Suite Setup.exe")
}

/// Names the version a setup is putting in, until AI Suite opens again.
fn coming(root: &Path) -> PathBuf {
    updates_dir(root).join("coming.txt")
}

/// Downloads the setup of a new AI Suite and checks it; [`run_setup`] is next.
fn get_setup(sh: &Shared, dir: &Path, p: &Package, src: &Source) -> Result<(), String> {
    make_sure_of_room(sh, dir, p.size.saturating_sub(file_len(&part(dir, p))) + p.unpacked)?;
    download(sh, dir, p, src, (0, p.size))?;
    sh.set(Progress::Verifying);
    verify(sh, dir, p)?;
    sh.set(Progress::Installing);
    let setup = setup_file(dir);
    fs::create_dir_all(stage(dir, SUITE)).and_then(|()| rename(&part(dir, p), &setup)).map_err(|_| no_write())
}

/// Starts the setup that a finished job for AI Suite itself left. The caller then closes AI Suite: the setup replaces it
/// and opens it again, the old one if it could not (`Reopen` in adzim/build-windows.ps1).
pub fn run_setup(root: &Path, version: &str) -> Result<(), String> {
    let failed = |_| "Could not start the setup of the new AI Suite. Nothing was changed. Try again.".to_string();
    fs::write(coming(root), version).map_err(|_| no_write())?;
    let folder = |key: &str| {
        let mut arg = std::ffi::OsString::from(key);
        arg.push(root);
        arg
    };
    let started = Command::new(setup_file(&updates_dir(root)))
        // Claude Code is not this update's business, whatever was chosen in the first setup
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NOCANCEL", "/NORESTART", "/CURRENTUSER", "/MERGETASKS=!claude"])
        .args([folder("/DIR="), folder("/REOPEN=")])
        .current_dir(std::env::temp_dir())
        .spawn();
    if started.is_err() {
        let _ = fs::remove_file(coming(root));
    }
    started.map(drop).map_err(failed)
}

/// After an update of AI Suite itself, once: what became of it. None when there was none.
pub fn came_back(root: &Path, suite_version: &str) -> Option<Result<String, String>> {
    let wanted = fs::read_to_string(coming(root)).ok()?;
    let _ = fs::remove_file(coming(root));
    if version_parts(suite_version) >= version_parts(&wanted) {
        return Some(Ok(format!("AI Suite is updated to version {suite_version}.")));
    }
    Some(Err("AI Suite could not be updated, so this is still the old one. Close its other windows, then try again.".into()))
}

fn install_packages(sh: &Shared, root: &Path, dir: &Path, packages: &[&Package], src: &Source) -> Result<(), String> {
    if packages.is_empty() {
        return Ok(());
    }
    for p in packages {
        refuse_other_folder(root, &p.name)?;
        refuse_running(root, &p.name)?;
    }
    let total = packages.iter().map(|p| p.size).sum();
    let have: u64 = packages.iter().map(|p| file_len(&part(dir, p)).min(p.size)).sum();
    make_sure_of_room(sh, dir, total - have + packages.iter().map(|p| p.unpacked).sum::<u64>())?;
    let mut before = 0;
    for p in packages {
        download(sh, dir, p, src, (before, total))?;
        before += p.size;
    }
    sh.set(Progress::Verifying);
    for p in packages {
        verify(sh, dir, p)?;
    }
    sh.set(Progress::Installing);
    for p in packages {
        unpack(sh, dir, p)?;
    }
    for p in packages {
        refuse_running(root, &p.name)?;
        let list = keep::list(&staged(dir, &p.name), &p.commit).map_err(|_| no_write())?;
        // nobody saves a file in the shared tools, and Python writes there
        let kept = if p.kind == Kind::App { keep::put_away(root, &p.name, src.home.as_deref())? } else { keep::Kept::default() };
        let swapped = {
            let _swapping = hold(&sh.swap);
            sh.going().and_then(|()| swap(root, &p.name))
        };
        if let Err(why) = swapped {
            kept.undo();
            return Err(why);
        }
        if p.kind == Kind::App {
            keep::write_list(root, &p.name, &list);
            hold(&sh.state).note = kept.note();
        }
        discard(dir, &p.name);
        // on the Mac: the folder the app was unpacked into
        let _ = fs::remove_dir_all(stage(dir, &p.name));
    }
    Ok(())
}

fn part(dir: &Path, p: &Package) -> PathBuf {
    dir.join(format!("{}.part", p.file))
}

fn file_len(p: &Path) -> u64 {
    fs::metadata(p).map_or(0, |m| m.len())
}

/// Reserves the space in a file for a moment: a full disk is found before the download, not after it. The Mac's disks
/// reserve nothing for a file that is only long, so there the disk is asked.
fn make_sure_of_room(sh: &Shared, dir: &Path, bytes: u64) -> Result<(), String> {
    if MAC {
        return match free_space(sh, dir) {
            Some(free) if free < bytes => Err(no_room(bytes, Some(free))),
            _ => sh.going(),
        };
    }
    let path = dir.join("space");
    let fits = File::create(&path).and_then(|f| f.set_len(bytes));
    let _ = fs::remove_file(&path);
    match fits {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::StorageFull => Err(no_room(bytes, free_space(sh, dir))),
        Err(_) => Err(no_write()),
    }
}

/// Why a program could not write `bytes` more: only a disk that really has less room is called full.
fn not_written(sh: &Shared, dir: &Path, bytes: u64) -> String {
    match free_space(sh, dir) {
        Some(free) if free < bytes => no_room(bytes, Some(free)),
        _ => no_write(),
    }
}

fn no_room(bytes: u64, free: Option<u64>) -> String {
    match free {
        Some(free) => format!("{NO_ROOM} This needs {}, and {} is free.", crate::megabytes(bytes), crate::megabytes(free)),
        None => format!("{NO_ROOM} This needs {}.", crate::megabytes(bytes)),
    }
}

/// What the disk of `dir` has free.
fn free_space(sh: &Shared, dir: &Path) -> Option<u64> {
    let (_, out) = run(sh, platform::free_space(dir), &mut || ()).ok()?;
    platform::read_free(&String::from_utf8_lossy(&out))
}

/// Waits while the curl of an AI Suite that was ended in the middle still writes the file: two at once would spoil it. Not
/// for one that brings nothing for a minute.
fn wait_for_other(sh: &Shared, path: &Path, (before, total): (u64, u64)) -> Result<(), String> {
    let (mut size, mut quiet) = (file_len(path), 0);
    while quiet < 240 && platform::held_open(path) {
        sh.set(Progress::Downloading { done: (before + size).min(total), total });
        sh.pause(Duration::from_millis(250))?;
        let now = file_len(path);
        quiet = if now > size { 0 } else { quiet + 1 };
        size = now;
    }
    Ok(())
}

/// Downloads a package into its `.part`, going on from what is already there. `(before, total)` places it in the
/// whole update's progress.
fn download(sh: &Shared, dir: &Path, p: &Package, src: &Source, (before, total): (u64, u64)) -> Result<(), String> {
    let path = part(dir, p);
    wait_for_other(sh, &path, (before, total))?;
    // the furthest it came: getting there again from the start is no progress, or it could go on for ever
    let (mut idle, mut best) = (0, file_len(&path));
    while idle < TRIES {
        let have = file_len(&path);
        sh.set(Progress::Downloading { done: before + have.min(p.size), total });
        if have == p.size {
            return Ok(());
        }
        if have > p.size {
            let _ = fs::remove_file(&path);
            return Err(damaged(&p.name));
        }
        let mut c = curl(dir, src);
        // under 1 KB/s for 30 s is a stall: ended, then tried again
        c.args(["--speed-limit", "1024", "--speed-time", "30", "--max-filesize", &p.size.to_string()]);
        if have > 0 {
            c.args(["--continue-at", &have.to_string()]);
        }
        c.args(["--output", &format!("{}.part", p.file)]).arg(src.address(p, &p.file));
        let r = reply(sh, c, &mut || sh.set(Progress::Downloading { done: before + file_len(&path).min(p.size), total }))?;
        let now = file_len(&path);
        match (r.exit, r.http) {
            (0, _) if now == p.size => return Ok(()),
            // the whole file came, and it is not the one the manifest means
            (0 | 63, _) => {
                let _ = fs::remove_file(&path);
                return Err(damaged(&p.name));
            }
            (_, 404) => return Err(GONE.into()),
            (23, _) => return Err(not_written(sh, dir, p.size.saturating_sub(now))),
            // it can't go on from the middle: from the start
            (33 | 36, _) | (_, 416) => {
                let _ = fs::remove_file(&path);
                idle += 1;
            }
            _ => {
                idle = if now > best { 0 } else { idle + 1 };
                best = best.max(now);
                if idle > 0 {
                    sh.set(Progress::Waiting { done: before + now.min(p.size), total });
                }
                if idle < TRIES {
                    sh.pause(src.wait * (1 << idle.min(LONGEST_WAIT)))?;
                }
            }
        }
    }
    Err(STOPPED.into())
}

fn damaged(name: &str) -> String {
    format!("The download of {name} is damaged. Nothing was changed. Try again.")
}

/// The package is byte for byte the manifest's; another one is deleted.
fn verify(sh: &Shared, dir: &Path, p: &Package) -> Result<(), String> {
    let path = part(dir, p);
    let mut f = File::open(&path).map_err(|_| damaged(&p.name))?;
    let mut sum = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    let mut size = 0;
    loop {
        sh.going()?;
        let n = f.read(&mut buf).map_err(|_| damaged(&p.name))?;
        if n == 0 {
            break;
        }
        size += n as u64;
        sum.update(buf.get(..n).unwrap_or_default());
    }
    drop(f);
    let sum: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if size == p.size && sum == p.sha256 {
        return Ok(());
    }
    let _ = fs::remove_file(&path);
    Err(damaged(&p.name))
}

/// A zip entry that stays inside the folder it is unpacked into.
fn safe_entry(e: &str) -> bool {
    // Windows drops the dots and spaces at a name's end, so ".. " is ".." too
    let climbs = |part: &str| !matches!(part, "" | ".") && part.trim_end_matches(['.', ' ']).is_empty();
    !e.is_empty() && !e.starts_with(['/', '\\']) && !e.contains(':') && !e.split(['/', '\\']).any(climbs)
}

fn stage(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("stage-{name}"))
}

/// The unpacked app in its staging folder: that folder itself, or on the Mac the `<App>.app` in it.
fn staged(dir: &Path, name: &str) -> PathBuf {
    if MAC { app_dir(&stage(dir, name), name) } else { stage(dir, name) }
}

/// Unpacks a checked package into its staging folder, and checks that it is the app it should be.
fn unpack(sh: &Shared, dir: &Path, p: &Package) -> Result<(), String> {
    let wrong = || format!("The package for {} is not right. Nothing was changed.", p.name);
    // plain names from inside the folder: tar can't open every user's folder by its full path
    let tool = |name: &str, args: &[&str]| {
        let mut c = Command::new(system_tool(name));
        c.args(args).current_dir(dir);
        c
    };
    let file = format!("{}.part", p.file);
    let (exit, list) = run(sh, tool("tar", &["-tf", &file]), &mut || ())?;
    let list = String::from_utf8_lossy(&list);
    if exit != 0 || list.is_empty() || !list.lines().all(safe_entry) {
        return Err(wrong());
    }
    if MAC && mac::through_a_link(&list, &String::from_utf8_lossy(&run(sh, tool("tar", &["-tvf", &file]), &mut || ())?.1)) {
        return Err(wrong());
    }
    let into = stage(dir, &p.name);
    fs::create_dir(&into).map_err(|_| no_write())?;
    let stage = format!("stage-{}", p.name);
    // ditto keeps what a signed app needs
    let unzip = if MAC { tool("ditto", &["-x", "-k", &file, &stage]) } else { tool("tar", &["-xf", &file, "-C", &stage]) };
    let (exit, _) = run(sh, unzip, &mut || ())?;
    if exit != 0 {
        let mut there = 0;
        let _ = walk(&into, &|_| true, &mut |_, len| there += len);
        let why = not_written(sh, dir, p.unpacked.saturating_sub(there));
        return Err(if stops_all(&why) { why } else { format!("Could not unpack {}. Nothing was changed. Try again.", p.name) });
    }
    let app = staged(dir, &p.name);
    if !is_package(&app, p) {
        return Err(wrong());
    }
    if MAC {
        let mut check = tool("codesign", &["--verify", "--deep", "--strict"]);
        check.arg(&app);
        if run(sh, check, &mut || ())?.0 != 0 {
            return Err(format!("The signature of {} is not right. Nothing was changed.", p.name));
        }
    }
    Ok(())
}

fn is_package(dir: &Path, p: &Package) -> bool {
    let mut size = 0;
    let plain = walk(dir, &|link| MAC && stays(dir, link), &mut |_, len| size += len).is_ok();
    plain && size == p.unpacked && program(dir, &p.name).is_file() && read_build(dir, &p.name).is_some_and(|(commit, _)| commit == p.commit)
}

/// Whether a link in the unpacked Mac app `app` leads to something in that same app (a framework has such links).
fn stays(app: &Path, link: &Path) -> bool {
    let at = link.strip_prefix(app).ok().and_then(Path::parent);
    let written = at.is_some_and(|at| fs::read_link(link).is_ok_and(|to| mac::link_stays(at, &to)));
    // where it really leads, by way of other links too; one that leads to nothing is refused
    written && fs::canonicalize(app).is_ok_and(|a| fs::canonicalize(link).is_ok_and(|to| to.starts_with(a)))
}

/// Every file under `dir` and its size. Links are never followed: one that `fine` does not take is an error, and the
/// others count as files.
pub fn walk(dir: &Path, fine: &dyn Fn(&Path) -> bool, each: &mut dyn FnMut(&Path, u64)) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let m = entry.metadata()?;
        if m.is_symlink() && !fine(&entry.path()) {
            return Err(io::Error::other("a link"));
        }
        if m.is_dir() {
            walk(&entry.path(), fine, each)?;
        } else {
            each(&entry.path(), m.len());
        }
    }
    Ok(())
}

/// Refuses to take the place of a folder that is not the app's: a link, or files somebody else put there.
fn refuse_other_folder(root: &Path, name: &str) -> Result<(), String> {
    let dir = app_dir(root, name);
    let Ok(there) = fs::symlink_metadata(&dir) else { return Ok(()) };
    let empty = there.is_dir() && fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_none());
    // (in the Mac's folder for everyone's apps, one of the same name may be somebody else's)
    if !there.is_symlink() && (empty || installed(root, name).is_some() || (!MAC && present(root, name))) {
        return Ok(());
    }
    let what = if MAC { "app" } else { "folder" };
    Err(format!("There is already another {what} named {name} in the {ROOT_NAME}. Move it away, then try again."))
}

pub fn close_first(name: &str) -> String {
    if name == TOOLS { "Close all the apps first, then try again.".into() } else { format!("Close {name} first, then try again.") }
}

/// Why an app's folder could not be moved: something in it is open, or on the Mac the user has not allowed it.
pub fn held(name: &str, why: &io::Error) -> String {
    if MAC && why.kind() == io::ErrorKind::PermissionDenied {
        return format!("macOS did not let AI Suite change {name}. In System Settings, Privacy & Security, App Management, switch AI Suite on.");
    }
    close_first(name)
}

/// Refuses while a program runs from the folder.
pub fn refuse_running(root: &Path, name: &str) -> Result<(), String> {
    let running = || {
        let app = app_dir(root, name);
        if MAC {
            return app.exists() && running::in_use(&app);
        }
        let mut found = false;
        let _ = walk(&app, &|_| true, &mut |path, _| found |= platform::in_use(path));
        found
    };
    // a virus scan, or the hub's own look at the sign-ins (tools\codex.exe), is over in a moment
    for _ in 0..8 {
        if !running() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(close_first(name))
}

// ---- the folders in <root>\.updates: lock, <package>.part, stage-<App>, old-<App> (the app itself, between the two
// renames), trash-<App>-<n>, files-<App>.json (keep.rs)

pub fn updates_dir(root: &Path) -> PathBuf {
    // the Mac's folder is everyone's: a name that says whose it is, on the same disk as the apps
    root.join(if MAC { ".AI Suite updates" } else { ".updates" })
}

/// The right to change `root`, for one job in one AI Suite window at a time; None while another has it. The system gives
/// it back when the file closes, after a crash too.
pub fn try_lock(root: &Path) -> io::Result<Option<File>> {
    fs::create_dir_all(updates_dir(root))?;
    let f = fs::OpenOptions::new().create(true).write(true).truncate(false).open(updates_dir(root).join("lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

/// `fs::rename`, with a few more tries while something (a virus scan) holds a file in it.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(e) if tries < 15 && (e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32)) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            r => return r,
        }
    }
}

/// Puts the staged folder in the app's place; the app that was there goes to `old-<App>`, and back if that fails.
fn swap(root: &Path, name: &str) -> Result<(), String> {
    let dir = updates_dir(root);
    let (live, old) = (app_dir(root, name), dir.join(format!("old-{name}")));
    let had = live.exists();
    if had {
        rename(&live, &old).map_err(|e| held(name, &e))?;
    }
    if rename(&staged(&dir, name), &live).is_ok() {
        return Ok(());
    }
    if had && rename(&old, &live).is_err() {
        return Err(format!("Could not update {name}. Open AI Suite again to bring the old one back."));
    }
    Err(format!("Could not update {name}. Nothing was changed. Try again."))
}

/// Deletes the replaced app. It is renamed first: an `old-` folder is always a whole app, fit to be put back.
fn discard(dir: &Path, name: &str) {
    let _ = throw_away(dir, name, &dir.join(format!("old-{name}")));
}

/// Renames an app's folder away, then deletes it: what a crash leaves of it is deleted by the next [`tidy`]. An error
/// means that it is still whole and in its place.
pub fn throw_away(dir: &Path, name: &str, folder: &Path) -> io::Result<()> {
    let trash = (0..100).map(|n| dir.join(format!("trash-{name}-{n}"))).find(|p| !p.exists()).ok_or(io::ErrorKind::AlreadyExists)?;
    rename(folder, &trash)?;
    // (a link in it is deleted, never followed)
    let _ = fs::remove_dir_all(&trash);
    Ok(())
}

/// Puts back an app a crash left between the two renames, then deletes what earlier updates left (but not downloads,
/// which can go on). Only with the lock.
pub fn tidy(root: &Path) {
    let dir = updates_dir(root);
    let names = || fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
    for name in names().filter_map(|n| n.strip_prefix("old-").map(str::to_string)).filter(|n| valid_name(n)) {
        if app_dir(root, &name).exists() {
            discard(&dir, &name);
        } else {
            let _ = rename(&dir.join(format!("old-{name}")), &app_dir(root, &name));
        }
    }
    for name in names() {
        if name.starts_with("stage-") || name.starts_with("trash-") {
            let _ = fs::remove_dir_all(dir.join(&name));
        } else if name == "space" {
            let _ = fs::remove_file(dir.join(&name));
        }
    }
}

/// Deletes half-finished downloads of packages that are no longer listed, and those nobody went on with.
pub fn drop_old_parts(root: &Path, packages: &[Package]) {
    let dir = updates_dir(root);
    if !dir.is_dir() {
        return;
    }
    let Ok(Some(_lock)) = try_lock(root) else { return };
    let keep: Vec<PathBuf> = packages.iter().map(|p| part(&dir, p)).collect();
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let old = || entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > PART_KEPT));
        if path.extension().is_some_and(|e| e == "part") && (!keep.contains(&path) || old()) {
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    const OLD: &str = "1111111111111111111111111111111111111111";
    const NEW: &str = "2222222222222222222222222222222222222222";
    const THEN: &str = "2026-12-20T10:00:00Z";
    const LATER: &str = "2026-12-22T10:00:00Z";

    /// A suite with an old WordAI, and a server's folder, deleted at the end.
    struct Bench {
        top: PathBuf,
        root: PathBuf,
        web: PathBuf,
        packages: Vec<Value>,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.top);
        }
    }

    fn app(dir: &Path, name: &str, commit: &str, built: &str, body: &str) {
        let build = build_file(dir, name);
        fs::create_dir_all(build.parent().unwrap()).unwrap();
        fs::write(build, serde_json::json!({ "app_name": name, "version": "1.0", "commit": commit, "built": built }).to_string()).unwrap();
        fs::write(dir.join(if name == TOOLS { "uv.exe".into() } else { format!("{name}.exe") }), body).unwrap();
    }

    fn tar(dir: &Path, args: &[&str]) {
        assert!(Command::new(system_tool("tar")).args(args).current_dir(dir).status().unwrap().success());
    }

    impl Bench {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let top = std::env::temp_dir().join(format!("hub update test {} {}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let b = Self { root: top.join("AI Suite"), web: top.join("web"), top, packages: Vec::new() };
            fs::create_dir_all(&b.web).unwrap();
            app(&b.root.join("WordAI"), "WordAI", OLD, THEN, "old");
            fs::write(b.root.join("WordAI").join("gone.txt"), "only in the old one").unwrap();
            app(&b.root.join(TOOLS), TOOLS, OLD, THEN, "old tools");
            b
        }

        /// Adds a zip of `src` to the server and the manifest.
        fn publish(&mut self, name: &str, src: &Path) {
            let file = format!("{name}-22222222.zip");
            let zip = self.web.join(&file);
            tar(src, &["-a", "-cf", zip.to_str().unwrap(), "."]);
            let mut unpacked = 0;
            walk(src, &|_| false, &mut |_, n| unpacked += n).unwrap();
            self.list(name, &file, unpacked);
        }

        fn list(&mut self, name: &str, file: &str, unpacked: u64) {
            let bytes = fs::read(self.web.join(file)).unwrap();
            let sum: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
            self.packages.push(serde_json::json!({ "name": name, "version": "2.0", "commit": NEW, "built": LATER, "file": file,
                "size": bytes.len(), "unpacked": unpacked, "sha256": sum }));
            fs::write(self.web.join("suite.json"), serde_json::json!({ "schema": 1, "packages": self.packages }).to_string()).unwrap();
        }

        fn publish_new(&mut self, name: &str) {
            let src = self.top.join(format!("new {name}"));
            app(&src, name, NEW, LATER, "new");
            self.publish(name, &src);
        }

        /// The apps' newer versions, without the apps this computer has not.
        fn updates(&self, src: &Source) -> Vec<Update> {
            find_updates(&self.root, "1.0.0", src).unwrap()
        }

        fn word(&self) -> String {
            fs::read_to_string(self.root.join("WordAI").join("WordAI.exe")).unwrap()
        }

        /// What is left in .updates, but for the lock and the lists of the apps' files.
        fn left(&self) -> Vec<String> {
            let names = fs::read_dir(updates_dir(&self.root)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
            names.filter(|n| n != "lock" && !n.starts_with("files-")).collect()
        }
    }

    fn local(base: String) -> Source {
        Source { owner: base.clone(), base, proto: "=http", wait: Duration::from_millis(5), menu: None, home: None }
    }

    /// A check as the window makes it, then what is newer than what is installed.
    fn find_updates(root: &Path, suite_version: &str, src: &Source) -> Result<Vec<Update>, String> {
        repair(root);
        let packages = parse_manifest(&fetch_manifest(root, src)?)?;
        drop_old_parts(root, &packages);
        Ok(offers(root, suite_version, &packages).into_iter().filter(|u| !u.fresh).collect())
    }

    /// Serves a folder with byte ranges; the first `cuts` answers of a zip stop half way through.
    fn serve(web: &Path, cuts: u32) -> Source {
        serve_logged(web, cuts).0
    }

    /// What was asked for: each file, and from which byte.
    type Log = Arc<Mutex<Vec<(String, usize)>>>;

    fn zips(log: &Log) -> Vec<(String, usize)> {
        hold(log).iter().filter(|(f, _)| f.ends_with(".zip")).cloned().collect()
    }

    fn serve_logged(web: &Path, cuts: u32) -> (Source, Log) {
        let log = Log::default();
        let asked = log.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let web = web.to_path_buf();
        std::thread::spawn(move || {
            let mut cuts = cuts;
            for mut s in listener.incoming().flatten() {
                let (mut path, mut from) = (String::new(), 0);
                for line in BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()) {
                    if let Some(p) = line.strip_prefix("GET /") {
                        path = p.split(' ').next().unwrap().to_string();
                    } else if let Some(r) = line.strip_prefix("Range: bytes=") {
                        from = r.trim_end_matches('-').parse().unwrap();
                    }
                }
                // some proxies answer every call with the whole file
                if web.join("no ranges").exists() {
                    from = 0;
                }
                hold(&asked).push((path.clone(), from));
                let Ok(body) = fs::read(web.join(&path)) else {
                    let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                };
                let status =
                    if from > 0 { format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{}", body.len() - 1, body.len()) } else { "200 OK".into() };
                let rest = &body[from..];
                let cut = path.ends_with(".zip") && cuts > 0;
                cuts -= u32::from(cut);
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len());
                let _ = s.write_all(if cut { &rest[..rest.len() / 2] } else { rest });
            }
        });
        (local(base), log)
    }

    fn finish(job: &Job) -> Progress {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            match job.progress() {
                p @ (Progress::Done | Progress::Failed(_)) => return p,
                p => assert!(Instant::now() < until, "still {p:?}"),
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn failure(job: &Job) -> String {
        match finish(job) {
            Progress::Failed(e) => e,
            p => panic!("{p:?}"),
        }
    }

    #[test]
    fn only_a_later_build_of_another_commit_is_an_update() {
        let mut b = Bench::new();
        b.publish_new("WordAI");
        b.publish_new("GridAI");
        let src = serve(&b.web, 0);
        let names = |b: &Bench| b.updates(&src).iter().map(|u| u.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&b), ["WordAI"], "GridAI is not installed");
        let word = b.root.join("WordAI");
        app(&word, "WordAI", NEW, THEN, "same");
        assert!(names(&b).is_empty(), "the same commit");
        app(&word, "WordAI", OLD, "2026-12-23T10:00:00Z", "newer");
        assert!(names(&b).is_empty(), "built here after the published one");
        app(&word, "WordAI", OLD, "yesterday", "?");
        assert!(names(&b).is_empty(), "an unknown time");
    }

    #[test]
    fn a_newer_suite_is_a_page_to_open() {
        let mut b = Bench::new();
        fs::write(b.web.join("Setup.exe"), "setup").unwrap();
        b.list(SUITE, "Setup.exe", 5);
        let src = serve(&b.web, 0);
        let u = b.updates(&src).remove(0);
        assert!(u.page.is_some());
        assert_ne!(finish(&start_from(b.root.clone(), u, src.clone())), Progress::Done);
        assert!(find_updates(&b.root, "2.0", &src).unwrap().is_empty());
        assert!(find_updates(&b.root, "10.0", &src).unwrap().is_empty(), "10 is after 2");
    }

    #[test]
    fn a_suite_with_a_setup_gets_the_new_setup_ready() {
        let mut b = Bench::new();
        fs::write(b.root.join("unins000.exe"), "").unwrap();
        fs::write(b.web.join("Setup.exe"), "setup").unwrap();
        b.list(SUITE, "Setup.exe", 5);
        // a new AI Suite must not ask for itself first
        b.packages[0]["min_suite"] = "2.0".into();
        fs::write(b.web.join("suite.json"), serde_json::json!({ "schema": 1, "packages": b.packages }).to_string()).unwrap();
        let src = serve(&b.web, 0);
        let u = b.updates(&src).remove(0);
        assert!(u.page.is_none() && !u.old_suite);
        assert_eq!(finish(&start_from(b.root.clone(), u.clone(), src.clone())), Progress::Done);
        assert_eq!(fs::read_to_string(setup_file(&updates_dir(&b.root))).unwrap(), "setup");
        // what is not the listed file is never there to be run
        fs::write(b.web.join("Setup.exe"), "other").unwrap();
        assert!(failure(&start_from(b.root.clone(), u, src)).contains("damaged"));
        assert!(b.left().is_empty(), "{:?}", b.left());
    }

    #[test]
    fn the_window_says_once_whether_the_suite_was_updated() {
        let b = Bench::new();
        assert!(came_back(&b.root, "2.0").is_none());
        fs::create_dir_all(updates_dir(&b.root)).unwrap();
        for (now, updated) in [("1.9", false), ("2.0", true)] {
            fs::write(coming(&b.root), "2.0").unwrap();
            assert_eq!(came_back(&b.root, now).unwrap().is_ok(), updated);
            assert!(came_back(&b.root, now).is_none());
        }
    }

    #[test]
    fn nothing_published_and_offline_are_told_apart() {
        let b = Bench::new();
        assert_eq!(find_updates(&b.root, "1.0", &serve(&b.web, 0)).unwrap_err(), NOT_PUBLISHED);
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let nobody = local(format!("http://{free}"));
        assert_eq!(find_updates(&b.root, "1.0", &nobody).unwrap_err(), OFFLINE);
        assert!(!updates_dir(&b.root).exists(), "a check alone leaves nothing behind");
    }

    #[test]
    fn a_manifest_entry_must_be_exactly_right() {
        let good = serde_json::json!({ "name": "WordAI", "version": "2.0", "commit": NEW, "built": LATER, "file": "WordAI-2.zip",
            "size": 5, "unpacked": 9, "sha256": "a".repeat(64) });
        assert!(package(&good, None).is_some());
        for (key, bad) in [
            ("name", "../WordAI"),
            ("name", "Word\\AI"),
            ("name", ".."),
            ("name", ""),
            ("name", "WordAI "),
            ("file", "../WordAI.zip"),
            ("file", "a/b.zip"),
            ("file", "C:b.zip"),
            ("file", "-o.zip"),
            ("file", "WordAI.exe"),
            ("commit", "2222"),
            ("built", "2026-12-22 10:00"),
            ("sha256", "zz"),
            ("version", "2.0\n"),
        ] {
            let mut p = good.clone();
            p[key] = bad.into();
            assert!(package(&p, None).is_none(), "{key} {bad:?}");
        }
        for size in [0, MAX_SIZE + 1] {
            let mut p = good.clone();
            p["size"] = size.into();
            assert!(package(&p, None).is_none(), "{size} bytes");
        }
    }

    #[test]
    fn entries_that_leave_the_folder_are_unsafe() {
        for e in ["WordAI.exe", "./adzim/build.json", "adzim/", "a..b/c...txt", "..hidden"] {
            assert!(safe_entry(e), "{e}");
        }
        for e in ["../x", "a/../../x", "a\\..\\x", "..", ".. /x", ".../x", "/x", "\\x", "\\\\host\\x", "C:\\x", "C:x", "a:stream", ""] {
            assert!(!safe_entry(e), "{e}");
        }
    }

    #[test]
    fn an_update_replaces_the_whole_app_and_leaves_nothing_behind() {
        let mut b = Bench::new();
        b.publish_new("WordAI");
        let src = serve(&b.web, 0);
        let job = start_from(b.root.clone(), b.updates(&src).remove(0), src.clone());
        assert_eq!(finish(&job), Progress::Done);
        assert_eq!(b.word(), "new");
        assert!(!b.root.join("WordAI").join("gone.txt").exists());
        assert_eq!(b.left(), [""; 0]);
        assert!(b.updates(&src).is_empty());
    }

    #[test]
    fn a_cut_download_goes_on_where_it_stopped() {
        let mut b = Bench::new();
        b.publish_new("WordAI");
        let src = serve(&b.web, 2);
        assert_eq!(finish(&start_from(b.root.clone(), b.updates(&src).remove(0), src)), Progress::Done);
        assert_eq!(b.word(), "new");
    }

    #[test]
    fn the_shared_tools_come_with_the_first_app_that_needs_them() {
        let mut b = Bench::new();
        b.publish_new("WordAI");
        b.publish_new(TOOLS);
        let src = serve(&b.web, 0);
        let alone = b.updates(&src);
        assert_eq!(alone.len(), 2, "installed tools update on their own");
        fs::remove_dir_all(b.root.join(TOOLS)).unwrap();
        let mut both = b.updates(&src);
        assert_eq!(both.len(), 1);
        assert!(both[0].size > alone[0].size);
        assert_eq!(finish(&start_from(b.root.clone(), both.remove(0), src)), Progress::Done);
        assert_eq!(b.word(), "new");
        assert!(installed(&b.root, TOOLS).is_some_and(|(commit, _)| commit == NEW));
    }

    #[test]
    fn a_damaged_or_wrong_package_leaves_the_old_app() {
        // other bytes than the manifest's, of the same length
        let mut b = Bench::new();
        b.publish_new("WordAI");
        let zip = b.web.join("WordAI-22222222.zip");
        let mut bytes = fs::read(&zip).unwrap();
        bytes[40] ^= 1;
        fs::write(&zip, bytes).unwrap();
        let src = serve(&b.web, 0);
        let e = failure(&start_from(b.root.clone(), b.updates(&src).remove(0), src));
        assert_eq!(e, damaged("WordAI"));
        assert_eq!(b.word(), "old");
        assert_eq!(b.left(), [""; 0], "the bad file is not kept for the next try");

        // whole, but another app
        let mut b = Bench::new();
        let grid = b.top.join("grid");
        app(&grid, "GridAI", NEW, LATER, "grid");
        b.publish("WordAI", &grid);
        let src = serve(&b.web, 0);
        failure(&start_from(b.root.clone(), b.updates(&src).remove(0), src));
        assert_eq!(b.word(), "old");
    }

    #[test]
    fn a_package_that_climbs_out_is_not_unpacked() {
        let mut b = Bench::new();
        let src = b.top.join("evil").join("in");
        app(&src, "WordAI", NEW, LATER, "new");
        fs::write(b.top.join("evil").join("escaped.txt"), "x").unwrap();
        let zip = b.web.join("evil.zip");
        tar(&src, &["-a", "-P", "-cf", zip.to_str().unwrap(), "WordAI.exe", "adzim", "../escaped.txt"]);
        b.list("WordAI", "evil.zip", 5);
        let web = serve(&b.web, 0);
        failure(&start_from(b.root.clone(), b.updates(&web).remove(0), web));
        assert_eq!(b.word(), "old");
        assert!(!updates_dir(&b.root).join("escaped.txt").exists() && !stage(&updates_dir(&b.root), "WordAI").exists());
    }

    #[test]
    fn a_running_app_is_refused_and_updates_once_closed() {
        let mut b = Bench::new();
        b.publish_new("WordAI");
        let exe = b.root.join("WordAI").join("WordAI.exe");
        fs::copy(system_tool("ping"), &exe).unwrap();
        let mut app = Command::new(&exe).args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let src = serve(&b.web, 0);
        let u = b.updates(&src).remove(0);
        let e = failure(&start_from(b.root.clone(), u.clone(), src.clone()));
        app.kill().unwrap();
        app.wait().unwrap();
        assert_eq!(e, close_first("WordAI"));
        assert!(b.root.join("WordAI").join("gone.txt").exists());
        assert_eq!(finish(&start_from(b.root.clone(), u, src)), Progress::Done);
        assert_eq!(b.word(), "new");
    }

    #[test]
    fn a_failed_second_rename_puts_the_old_app_back() {
        let b = Bench::new();
        fs::create_dir_all(updates_dir(&b.root)).unwrap();
        assert!(swap(&b.root, "WordAI").is_err(), "nothing is staged");
        assert_eq!(b.word(), "old");
        assert_eq!(b.left(), [""; 0]);
    }

    #[test]
    fn the_next_check_repairs_a_crash_at_each_step_of_the_swap() {
        let b = Bench::new();
        let dir = updates_dir(&b.root);
        let nobody = serve(&b.web, 0);
        // between the two renames
        app(&stage(&dir, "WordAI"), "WordAI", NEW, LATER, "new");
        fs::rename(b.root.join("WordAI"), dir.join("old-WordAI")).unwrap();
        let _ = find_updates(&b.root, "1.0", &nobody);
        assert_eq!(b.word(), "old");
        assert_eq!(b.left(), [""; 0]);
        // after both
        app(&stage(&dir, "WordAI"), "WordAI", NEW, LATER, "new");
        swap(&b.root, "WordAI").unwrap();
        let _ = find_updates(&b.root, "1.0", &nobody);
        assert_eq!(b.word(), "new");
        assert_eq!(b.left(), [""; 0]);
    }

    #[test]
    fn a_check_leaves_a_job_in_another_window_alone() {
        let b = Bench::new();
        let lock = try_lock(&b.root).unwrap();
        let staged = stage(&updates_dir(&b.root), "WordAI");
        fs::create_dir_all(&staged).unwrap();
        let nobody = serve(&b.web, 0);
        let _ = find_updates(&b.root, "1.0", &nobody);
        assert!(staged.exists());
        drop(lock);
        let _ = find_updates(&b.root, "1.0", &nobody);
        assert!(!staged.exists());
    }

    #[test]
    fn a_cancelled_or_dropped_job_changes_nothing() {
        let mut b = Bench::new();
        b.publish_new("WordAI");
        let src = serve(&b.web, 0);
        let u = b.updates(&src).remove(0);
        // a server that takes the call and never answers
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let stuck = local(format!("http://{}", silent.local_addr().unwrap()));
        let job = start_from(b.root.clone(), u.clone(), stuck.clone());
        let call = silent.accept().unwrap();
        job.cancel();
        assert_eq!(failure(&job), CANCELLED);
        let shared = {
            let job = start_from(b.root.clone(), u, stuck);
            let _call = silent.accept().unwrap();
            job.shared.clone()
        };
        assert_eq!(failure(&Job { shared }), CANCELLED);
        drop(call);
        assert_eq!(b.word(), "old");
        assert_eq!(b.left(), [""; 0]);
    }

    // ---- the app list and new apps

    use crate::catalog::{self, Catalog, News};

    /// A check as the window makes it: the list it ends with, and GitHub's answer.
    fn look(b: &Bench, src: &Source) -> (Option<Catalog>, Option<Result<(), String>>) {
        let (mut list, mut answer) = (None, None);
        catalog::look(&b.root, Some(&b.top.join("data")), src, &mut |news| match news {
            News::Saved(c) => list = Some(c),
            News::List(Ok(c)) => (list, answer) = (Some(c), Some(Ok(()))),
            News::List(Err(e)) => answer = Some(Err(e)),
            News::Icon => {}
        });
        (list, answer)
    }

    fn offer(b: &Bench, src: &Source, name: &str) -> Update {
        let list = look(b, src).0.unwrap();
        list.offers(&b.root, "1.0").into_iter().find(|o| o.name == name).unwrap()
    }

    fn nobody() -> Source {
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        local(format!("http://{free}"))
    }

    impl Bench {
        /// Changes the last published entry.
        fn also(&mut self, key: &str, value: impl Into<Value>) {
            self.packages.last_mut().unwrap()[key] = value.into();
            self.relist();
        }

        fn relist(&self) {
            fs::write(self.web.join("suite.json"), serde_json::json!({ "schema": 1, "revision": 3, "packages": self.packages }).to_string()).unwrap();
        }

        fn has(&self, name: &str) -> bool {
            installed(&self.root, name).is_some()
        }
    }

    #[test]
    fn an_app_nobody_heard_of_is_listed_and_installed_with_the_tools_once() {
        let mut b = Bench::new();
        // a new computer: nothing but the launcher
        fs::remove_dir_all(b.root.join("WordAI")).unwrap();
        fs::remove_dir_all(b.root.join(TOOLS)).unwrap();
        b.publish_new("SomethingAI");
        b.publish_new("GridAI");
        b.publish_new(TOOLS);
        let (src, log) = serve_logged(&b.web, 0);
        let first = offer(&b, &src, "SomethingAI");
        assert!(first.fresh && first.brings_tools());
        assert_eq!(finish(&start_from(b.root.clone(), first.clone(), src.clone())), Progress::Done);
        assert!(b.has("SomethingAI") && b.has(TOOLS) && !b.has("GridAI"));
        // the next one brings itself only, also when its offer is from before the tools were there
        let second = offer(&b, &src, "GridAI");
        assert!(!second.brings_tools() && second.size < first.size);
        assert_eq!(finish(&start_from(b.root.clone(), second, src)), Progress::Done);
        let mut files: Vec<String> = zips(&log).into_iter().map(|(f, _)| f).collect();
        files.sort();
        assert_eq!(files, ["GridAI-22222222.zip", "SomethingAI-22222222.zip", "tools-22222222.zip"]);
        assert_eq!(b.left(), [""; 0]);
    }

    #[test]
    fn two_apps_chosen_at_once_get_the_tools_once() {
        let mut b = Bench::new();
        fs::remove_dir_all(b.root.join(TOOLS)).unwrap();
        for name in ["PhotoAI", "GridAI", TOOLS] {
            b.publish_new(name);
        }
        let (src, log) = serve_logged(&b.web, 0);
        let (one, two) = (offer(&b, &src, "PhotoAI"), offer(&b, &src, "GridAI"));
        assert!(one.brings_tools() && two.brings_tools());
        assert_eq!(finish(&start_from(b.root.clone(), one, src.clone())), Progress::Done);
        assert_eq!(finish(&start_from(b.root.clone(), two, src)), Progress::Done);
        assert_eq!(zips(&log).iter().filter(|(f, _)| f.starts_with(TOOLS)).count(), 1);
    }

    #[test]
    fn only_the_app_that_changed_is_downloaded() {
        let mut b = Bench::new();
        app(&b.root.join("GridAI"), "GridAI", NEW, LATER, "same");
        for name in ["WordAI", "GridAI", TOOLS] {
            b.publish_new(name);
        }
        app(&b.root.join(TOOLS), TOOLS, NEW, LATER, "tools");
        let (src, log) = serve_logged(&b.web, 0);
        let all = look(&b, &src).0.unwrap().offers(&b.root, "1.0");
        assert_eq!(all.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(), ["WordAI"]);
        assert_eq!(finish(&start_from(b.root.clone(), all[0].clone(), src)), Progress::Done);
        assert_eq!(zips(&log), [("WordAI-22222222.zip".to_string(), 0)]);
        assert_eq!(fs::read_to_string(b.root.join("GridAI").join("GridAI.exe")).unwrap(), "same");
    }

    /// The zip and the icon come from the app's own repo, and an address the list bends is not followed.
    #[test]
    fn an_app_in_its_own_repo_comes_from_there() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        let icon = [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10\0\0\0\x10"[..], &[0; 9]].concat();
        let release = b.web.join("photoai/releases/download/v2.0-22222222");
        fs::create_dir_all(&release).unwrap();
        fs::rename(b.web.join("PhotoAI-22222222.zip"), release.join("PhotoAI-22222222.zip")).unwrap();
        fs::write(release.join("PhotoAI-icon.png"), &icon).unwrap();
        let entry = b.packages.last_mut().unwrap();
        entry["repo"] = "photoai".into();
        entry["tag"] = "v2.0-22222222".into();
        entry["icon"] = "PhotoAI-icon.png".into();
        entry["icon_sha256"] = sha256(&icon).into();
        let entry = entry.clone();
        fs::write(b.web.join("suite.json"), serde_json::json!({ "schema": 1, "packages": b.packages }).to_string()).unwrap();

        let (src, log) = serve_logged(&b.web, 1);
        let mut icons = 0;
        crate::catalog::look(&b.root, Some(&b.top.join("data")), &src, &mut |n| icons += u32::from(matches!(n, crate::catalog::News::Icon)));
        assert_eq!(icons, 1);
        assert_eq!(finish(&start_from(b.root.clone(), offer(&b, &src, "PhotoAI"), src.clone())), Progress::Done);
        assert_eq!(fs::read_to_string(b.root.join("PhotoAI/PhotoAI.exe")).unwrap(), "new");
        assert!(zips(&log).iter().all(|(f, _)| f == "photoai/releases/download/v2.0-22222222/PhotoAI-22222222.zip"));

        for (repo, tag) in [("../other", "v1"), ("a/b", "v1"), ("photoai", ""), ("photoai", "v1/../../x"), ("", "v1"), ("photoai?", "v1")] {
            let mut bad = entry.clone();
            bad["repo"] = repo.into();
            bad["tag"] = tag.into();
            assert!(package(&bad, None).is_none(), "{repo} {tag}");
        }
    }

    #[test]
    fn a_download_given_up_goes_on_from_its_part_next_time() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        // the internet stays gone: each answer stops half way until nothing more comes
        let bad = serve(&b.web, 10_000);
        let u = offer(&b, &bad, "PhotoAI");
        let why = failure(&start_from(b.root.clone(), u.clone(), bad));
        assert!(stops_all(&why), "{why}");
        assert!(!b.root.join("PhotoAI").exists());
        let (good, log) = serve_logged(&b.web, 0);
        // a check in between (the window's next start) keeps the part
        let u = offer(&b, &good, &u.name);
        assert_eq!(finish(&start_from(b.root.clone(), u, good)), Progress::Done);
        assert!(b.has("PhotoAI"));
        assert!(zips(&log)[0].1 > 0, "it went on from the middle");
    }

    #[test]
    fn parts_the_list_no_longer_has_are_deleted() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        let dir = updates_dir(&b.root);
        fs::create_dir_all(&dir).unwrap();
        for f in ["PhotoAI-22222222.zip.part", "PhotoAI-11111111.zip.part"] {
            fs::write(dir.join(f), "x").unwrap();
        }
        look(&b, &serve(&b.web, 0));
        assert_eq!(b.left(), ["PhotoAI-22222222.zip.part"]);
    }

    #[test]
    fn without_the_internet_the_last_list_is_used() {
        let mut b = Bench::new();
        let (list, answer) = look(&b, &nobody());
        assert!(list.is_none(), "the very first start");
        assert_eq!(answer, Some(Err(OFFLINE.into())));
        assert_eq!(b.word(), "old");

        b.publish_new("PhotoAI");
        look(&b, &serve(&b.web, 0));
        let (list, answer) = look(&b, &nobody());
        assert_eq!(answer, Some(Err(OFFLINE.into())));
        assert_eq!(list.unwrap().apps().map(|p| p.name.clone()).collect::<Vec<_>>(), ["PhotoAI"]);

        // a list that makes no sense takes nothing away either
        for bad in ["", "{", "[]", r#"{"schema": 2, "packages": []}"#, r#"{"schema": 1, "packages": [{"name": "X"}]}"#, "<html>"] {
            fs::write(b.web.join("suite.json"), bad).unwrap();
            let (list, answer) = look(&b, &serve(&b.web, 0));
            assert!(matches!(answer, Some(Err(_))), "{bad}");
            assert_eq!(list.unwrap().apps().count(), 1, "{bad}");
        }
        // and a damaged copy of it is as none
        fs::write(b.top.join("data").join("suite.json"), "{").unwrap();
        assert!(look(&b, &nobody()).0.is_none());
    }

    #[test]
    fn icons_are_kept_and_only_when_they_are_the_lists() {
        const PNG: &[u8] = include_bytes!("../art/robot.png");
        let mut b = Bench::new();
        let mut huge = PNG.to_vec();
        huge[16..24].copy_from_slice(&[0, 0, 0x7f, 0xff, 0, 0, 0x7f, 0xff]);
        let icons = [
            ("PhotoAI", PNG.to_vec(), sha256(PNG)),
            ("GridAI", PNG.to_vec(), sha256(b"other")),
            ("VectorAI", huge.clone(), sha256(&huge)),
            ("AudioAI", b"no png".to_vec(), sha256(b"no png")),
        ];
        for (name, bytes, sum) in icons {
            b.publish_new(name);
            fs::write(b.web.join(format!("{name}-icon.png")), bytes).unwrap();
            b.also("icon", format!("{name}-icon.png"));
            b.also("icon_sha256", sum);
        }
        let (src, log) = serve_logged(&b.web, 0);
        look(&b, &src);
        let shown = |b: &Bench, src: &Source| {
            let list = look(b, src).0.unwrap();
            list.apps().filter(|p| catalog::icon(&b.top.join("data"), p).is_some()).map(|p| p.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(shown(&b, &src), ["PhotoAI"]);
        assert_eq!(shown(&b, &nobody()), ["PhotoAI"], "without the internet too");
        assert_eq!(hold(&log).iter().filter(|(f, _)| f == "PhotoAI-icon.png").count(), 1, "it is not downloaded again");
    }

    #[test]
    fn a_full_disk_is_told_in_numbers_before_anything_is_downloaded() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        let (src, log) = serve_logged(&b.web, 0);
        let mut u = offer(&b, &src, "PhotoAI");
        // more than any disk here
        u.package.unpacked = 1 << 43;
        let why = failure(&start_from(b.root.clone(), u, src));
        assert!(why.starts_with(NO_ROOM) && why.contains("This needs 879") && why.contains(" MB is free"), "{why}");
        assert!(zips(&log).is_empty() && !b.root.join("PhotoAI").exists());
        assert_eq!(b.left(), [""; 0]);
    }

    #[test]
    fn a_damaged_new_app_is_not_installed() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        // the right bytes in the list, but no zip
        fs::write(b.web.join("PhotoAI-22222222.zip"), "this is not a zip").unwrap();
        b.packages.clear();
        b.list("PhotoAI", "PhotoAI-22222222.zip", 5);
        let src = serve(&b.web, 0);
        failure(&start_from(b.root.clone(), offer(&b, &src, "PhotoAI"), src));
        assert!(!b.root.join("PhotoAI").exists());
    }

    #[test]
    fn a_new_app_does_not_take_the_place_of_someones_folder() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        fs::create_dir_all(b.root.join("PhotoAI")).unwrap();
        let mine = b.root.join("PhotoAI").join("mine.jpg");
        fs::write(&mine, "mine").unwrap();
        let src = serve(&b.web, 0);
        let u = offer(&b, &src, "PhotoAI");
        failure(&start_from(b.root.clone(), u.clone(), src.clone()));
        assert!(mine.exists());
        // an empty one is nobody's
        fs::remove_file(&mine).unwrap();
        assert_eq!(finish(&start_from(b.root.clone(), u, src)), Progress::Done);
    }

    #[test]
    fn an_app_for_a_newer_suite_waits_for_it() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        b.also("min_suite", "1.10");
        let src = serve(&b.web, 0);
        let list = look(&b, &src).0.unwrap();
        let old = |suite: &str| list.offers(&b.root, suite).remove(0);
        assert!(!old("1.10.0").old_suite && !old("2.0").old_suite, "new enough");
        assert!(old("1.9").old_suite);
        assert!(failure(&start_from(b.root.clone(), old("1.9"), src)).contains(OLD_SUITE));
        assert!(!b.has("PhotoAI"));
    }

    #[test]
    fn a_new_apps_shortcut_opens_it_and_an_update_makes_none() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        b.publish_new("WordAI");
        let src = Source { menu: Some(b.top.join("Start menu")), ..serve(&b.web, 0) };
        for name in ["PhotoAI", "WordAI"] {
            let job = start_from(b.root.clone(), offer(&b, &src, name), src.clone());
            assert_eq!((finish(&job), job.note()), (Progress::Done, String::new()));
        }
        let made: Vec<_> = fs::read_dir(b.top.join("Start menu")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(made, ["PhotoAI.lnk"]);
    }

    #[test]
    fn what_0_23_3_installed_is_found_and_kept() {
        let mut b = Bench::new();
        // the 0.23.3 setup's folder: apps, shared tools, its uninstaller
        for (name, commit) in [("PremiereAI", OLD), ("GridAI", NEW)] {
            app(&b.root.join(name), name, commit, THEN, "kept");
        }
        fs::write(b.root.join("unins000.exe"), "setup").unwrap();
        for name in ["PremiereAI", "GridAI", "WordAI", "PhotoAI", TOOLS] {
            b.publish_new(name);
        }
        app(&b.root.join(TOOLS), TOOLS, NEW, THEN, "kept");
        let src = serve(&b.web, 0);
        let all = look(&b, &src).0.unwrap().offers(&b.root, "1.0");
        let state: Vec<_> = all.iter().map(|u| (u.name.as_str(), u.fresh, u.brings_tools())).collect();
        assert_eq!(state, [("PremiereAI", false, false), ("WordAI", false, false), ("PhotoAI", true, false)]);
        assert!(["PremiereAI", "GridAI"].iter().all(|n| fs::read_to_string(b.root.join(n).join(format!("{n}.exe"))).unwrap() == "kept"));
        assert_eq!(b.word(), "old");
    }

    #[test]
    fn an_old_list_and_one_with_more_fields_are_both_read() {
        let old = serde_json::json!({ "name": "WordAI", "version": "2.0", "commit": NEW, "built": LATER, "file": "WordAI-2.zip",
            "size": 5, "unpacked": 9, "sha256": "a".repeat(64) });
        let p = package(&old, None).unwrap();
        assert_eq!((p.kind, p.title.as_str(), p.needs.as_slice()), (Kind::App, "WordAI", &[TOOLS.to_string()][..]));
        let mut tools = old.clone();
        tools["name"] = TOOLS.into();
        assert_eq!(package(&tools, None).unwrap().kind, Kind::Tools);

        let mut new = old.clone();
        for (key, value) in [
            ("future", serde_json::json!({ "a": [1] })),
            ("title", "Word\u{202e}\u{7}\n  AI".into()),
            ("description", "é".repeat(5000).into()),
            ("order", 3.into()),
        ] {
            new[key] = value;
        }
        let p = package(&new, None).unwrap();
        assert_eq!(p.title, "Word AI");
        assert!(p.description.chars().count() < 5000 && p.order < 1000);

        // wrong optional fields are as if they were not there
        for (key, bad) in [
            ("title", serde_json::json!(7)),
            ("title", " \n".into()),
            ("icon", "../x.png".into()),
            ("needs", "tools".into()),
            ("needs", 4.into()),
            ("min_suite", "9 9".into()),
            ("order", "first".into()),
            ("kind", 5.into()),
        ] {
            let mut q = old.clone();
            q[key] = bad.clone();
            let q = package(&q, None).unwrap_or_else(|| panic!("{key} {bad}"));
            let plain = package(&old, None).unwrap();
            assert_eq!(
                (q.title, q.icon, q.needs, q.min_suite, q.order, q.kind),
                (plain.title, plain.icon, plain.needs, plain.min_suite, plain.order, plain.kind)
            );
        }
        // names Windows takes for something else
        for name in ["Tools", "ai suite", "NUL", "con"] {
            let mut q = old.clone();
            q["name"] = name.into();
            assert!(package(&q, None).is_none(), "{name}");
        }
    }

    #[test]
    fn what_a_need_needs_comes_first_and_circles_end() {
        let make = |name: &str, needs: &[&str]| {
            let v = serde_json::json!({ "name": name, "version": "2.0", "commit": NEW, "built": LATER, "file": format!("{name}.zip"), "size": 5, "unpacked": 9,
                "sha256": "a".repeat(64), "needs": needs, "kind": if name == "A" { "app" } else { "tools" } });
            package(&v, None).unwrap()
        };
        let b = Bench::new();
        let list = [make("A", &["B", "C", "gone away"]), make("B", &["C", "A"]), make("C", &["B"])];
        let order: Vec<String> = offers(&b.root, "1.0", &list)[0].needs.iter().map(|p| p.name.clone()).collect();
        assert_eq!(order.len(), 2, "{order:?}");
        let list = [make("A", &["B", "C"]), make("B", &["C"]), make("C", &[])];
        let order: Vec<String> = offers(&b.root, "1.0", &list)[0].needs.iter().map(|p| p.name.clone()).collect();
        assert_eq!(order, ["C", "B"]);
    }

    #[test]
    fn an_app_that_lost_its_program_can_be_installed_again() {
        // a virus scanner took the exe away: build.json still says that this version is there
        let mut b = Bench::new();
        b.publish_new("WordAI");
        b.publish_new(TOOLS);
        for name in ["WordAI", TOOLS] {
            app(&b.root.join(name), name, NEW, LATER, "same");
        }
        let src = serve(&b.web, 0);
        let all = |b: &Bench| look(b, &src).0.unwrap().offers(&b.root, "1.0");
        assert!(all(&b).is_empty());
        fs::remove_file(b.root.join(TOOLS).join("uv.exe")).unwrap();
        assert_eq!(all(&b).iter().map(|u| u.name.as_str()).collect::<Vec<_>>(), [TOOLS]);
        assert_eq!(finish(&start_from(b.root.clone(), offer(&b, &src, TOOLS), src.clone())), Progress::Done);
        assert!(present(&b.root, TOOLS));
        fs::remove_file(b.root.join("WordAI").join("WordAI.exe")).unwrap();
        assert_eq!(finish(&start_from(b.root.clone(), offer(&b, &src, "WordAI"), src.clone())), Progress::Done);
        assert_eq!(b.word(), "new");
    }

    #[test]
    fn a_download_another_curl_still_writes_is_waited_for() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        let (src, log) = serve_logged(&b.web, 0);
        let u = offer(&b, &src, "PhotoAI");
        // what a killed AI Suite leaves: half of the file, and its curl, which goes on with the rest
        let whole = fs::read(b.web.join("PhotoAI-22222222.zip")).unwrap();
        let (first, rest) = whole.split_at(whole.len() / 2);
        let dir = updates_dir(&b.root);
        fs::create_dir_all(&dir).unwrap();
        let mut other = fs::OpenOptions::new().create(true).append(true).open(dir.join("PhotoAI-22222222.zip.part")).unwrap();
        other.write_all(first).unwrap();
        let job = start_from(b.root.clone(), u, src);
        std::thread::sleep(Duration::from_millis(600));
        other.write_all(rest).unwrap();
        drop(other);
        assert_eq!(finish(&job), Progress::Done);
        assert!(zips(&log).is_empty(), "a second curl wrote into the same file");
    }

    #[test]
    fn the_tools_are_to_be_had_without_an_app_and_again_when_a_part_is_gone() {
        let mut b = Bench::new();
        for name in ["WordAI", TOOLS] {
            fs::remove_dir_all(b.root.join(name)).unwrap();
        }
        b.publish_new(TOOLS);
        let src = serve(&b.web, 0);
        assert_eq!(finish(&start_from(b.root.clone(), offer(&b, &src, TOOLS), src.clone())), Progress::Done);
        assert!(present(&b.root, TOOLS));
        // the same version, but Codex was taken away
        fs::write(b.root.join(TOOLS).join("uv.exe"), "only a part").unwrap();
        let list = look(&b, &src).0.unwrap();
        assert!(list.offers(&b.root, "1.0").is_empty());
        assert_eq!(finish(&start_from(b.root.clone(), list.tools_again(&b.root, "1.0").unwrap(), src)), Progress::Done);
        assert_eq!(fs::read_to_string(b.root.join(TOOLS).join("uv.exe")).unwrap(), "new");
    }

    #[test]
    fn a_window_with_an_old_list_does_not_bring_an_old_version_back() {
        let mut b = Bench::new();
        b.publish_new("WordAI");
        let src = serve(&b.web, 0);
        let old = offer(&b, &src, "WordAI");
        // another window has installed a later one since
        app(&b.root.join("WordAI"), "WordAI", &"3".repeat(40), "2026-12-23T10:00:00Z", "later");
        assert_eq!(finish(&start_from(b.root.clone(), old, src)), Progress::Done);
        assert_eq!(b.word(), "later");
    }

    #[test]
    fn a_package_that_did_not_unpack_leaves_the_disk_as_it_was() {
        let mut b = Bench::new();
        let src = b.top.join("new");
        app(&src, "WordAI", NEW, LATER, "new");
        b.publish("WordAI", &src);
        // (as when the disk fills up: some files are there, not all)
        b.also("unpacked", 5);
        let web = serve(&b.web, 0);
        failure(&start_from(b.root.clone(), offer(&b, &web, "WordAI"), web));
        assert_eq!(b.word(), "old");
        assert_eq!(b.left(), ["WordAI-22222222.zip.part"]);
    }

    #[test]
    fn a_download_that_never_gets_further_ends() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        // each answer stops half way, and none goes on from there
        fs::write(b.web.join("no ranges"), "").unwrap();
        let (src, log) = serve_logged(&b.web, 10_000);
        let u = offer(&b, &src, "PhotoAI");
        let why = failure(&start_from(b.root.clone(), u.clone(), src));
        assert!(stops_all(&why), "{why}");
        assert!(zips(&log).len() < 50, "{}", zips(&log).len());
        // and one that is cut only once still arrives, from the start again
        let src = serve(&b.web, 1);
        assert_eq!(finish(&start_from(b.root.clone(), u, src)), Progress::Done);
    }

    #[test]
    fn a_link_in_an_apps_folder_does_not_hide_that_it_runs() {
        let b = Bench::new();
        let word = b.root.join("WordAI");
        let exe = word.join("WordAI.exe");
        fs::copy(system_tool("ping"), &exe).unwrap();
        let mut link = platform::powershell("New-Item -ItemType Junction -Path $env:L -Target $env:T");
        assert!(link.env("L", word.join("a link")).env("T", &b.web).stdout(Stdio::null()).status().unwrap().success());
        let mut app = Command::new(&exe).args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let refused = refuse_running(&b.root, "WordAI");
        app.kill().unwrap();
        app.wait().unwrap();
        assert_eq!(refused, Err(close_first("WordAI")));
    }

    #[test]
    fn a_very_long_list_does_not_stop_the_window() {
        let name = |n: usize| [n / 676, n / 26 % 26, n % 26].map(|d| char::from(b'A' + u8::try_from(d).unwrap())).iter().collect::<String>();
        let entry = |n: usize| {
            serde_json::json!({ "name": name(n), "version": "2.0", "commit": NEW, "built": LATER, "file": "a.zip", "size": 5, "unpacked": 9,
                "sha256": "a".repeat(64), "needs": [name(n + 1)] })
        };
        let list = serde_json::json!({ "schema": 1, "packages": (0..3000).map(entry).collect::<Vec<_>>() }).to_string();
        assert!(list.len() < 1 << 20);
        // (each needs the next one: all 3000 took the window more than a minute)
        assert!(offers(Path::new("nowhere"), "1.0", &parse_manifest(&list).unwrap()).len() < 300);
    }

    // ---- the user's files in an app's folder (keep.rs)

    use crate::{keep, remove};

    impl Bench {
        fn home(&self) -> PathBuf {
            self.top.join("home")
        }

        /// The server with the newer apps, for a user with a folder of their own.
        fn serve_home(&self) -> Source {
            Source { home: Some(self.home()), ..serve(&self.web, 0) }
        }

        /// A file in the installed WordAI.
        fn put(&self, file: &str, text: &str) -> PathBuf {
            let path = file.split('/').fold(self.root.join("WordAI"), |at, part| at.join(part));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }

        /// What was put away: each path under the day's folder, and its text.
        fn kept(&self) -> Vec<(String, String)> {
            let mut all = Vec::new();
            let _ = walk(&self.home(), &|_| true, &mut |p, _| {
                let parts: Vec<_> = p.strip_prefix(self.home()).unwrap().iter().map(|c| c.to_string_lossy().into_owned()).collect();
                assert!(parts[..2] == ["Adzim", "WordAI"] && parts[2].starts_with("From the app folder 20"), "{parts:?}");
                all.push((parts[3..].join("/"), fs::read_to_string(p).unwrap()));
            });
            all.sort();
            all
        }
    }

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
        all.iter().map(|(f, t)| (f.to_string(), t.to_string())).collect()
    }

    /// As a file from `minutes` ago: when it was changed, and when it came onto this disk.
    fn age(file: &Path, changed: u64, made: u64) {
        use std::os::windows::fs::FileTimesExt;
        let ago = |minutes: u64| std::time::SystemTime::now() - Duration::from_secs(minutes * 60);
        let times = fs::FileTimes::new().set_modified(ago(changed)).set_created(ago(made));
        fs::OpenOptions::new().write(true).open(file).unwrap().set_times(times).unwrap();
    }

    /// WordAI as the 0.23 setup leaves it: built two days ago, installed yesterday, with no list.
    fn old_install(b: &Bench) {
        b.put("adzim/icon.png", "icon");
        b.put("LICENSE-MIT", "terms");
        let _ = walk(&b.root.join("WordAI"), &|_| true, &mut |p, _| age(p, 2880, 1440));
    }

    #[test]
    fn an_update_keeps_the_users_files_and_only_those() {
        let mut b = Bench::new();
        // the first one, which this AI Suite installs, has a file that the next one has not
        let first = b.top.join("first");
        app(&first, "WordAI", NEW, LATER, "first");
        fs::write(first.join("Old Name.txt"), "of the first").unwrap();
        b.publish("WordAI", &first);
        let src = b.serve_home();
        assert_eq!(finish(&start_from(b.root.clone(), offer(&b, &src, "WordAI"), src.clone())), Progress::Done);
        assert_eq!(b.kept(), pairs(&[]));

        // an old file copied in, one written over the app's own, and what Python and the brain leave
        age(&b.put("projects/letter.docx", "mine"), 99_999, 99_999);
        b.put("Old Name.txt", "written over by me");
        for f in ["adzim/__pycache__/kraf.cpython-312.pyc", "adzim/otak.log"] {
            b.put(f, "x");
        }
        let second = b.top.join("new WordAI");
        app(&second, "WordAI", &"3".repeat(40), "2026-12-23T10:00:00Z", "second");
        b.packages.clear();
        b.publish("WordAI", &second);
        b.also("commit", "3".repeat(40));
        b.also("built", "2026-12-23T10:00:00Z");
        let job = start_from(b.root.clone(), offer(&b, &src, "WordAI"), src);
        assert_eq!(finish(&job), Progress::Done);
        assert_eq!(b.word(), "second");
        assert_eq!(b.kept(), pairs(&[("Old Name.txt", "written over by me"), ("projects/letter.docx", "mine")]));
        assert!(job.note().contains("From the app folder"), "{}", job.note());

        // nothing is the user's now, so nothing more comes
        assert_eq!(remove::uninstall(&b.root, "WordAI", None, Some(&b.home())), Ok(String::new()));
        assert_eq!(b.kept().len(), 2);
        assert!(!updates_dir(&b.root).join("files-WordAI.json").exists());
    }

    #[test]
    fn an_app_of_the_old_setup_is_uninstalled_without_the_users_files() {
        let b = Bench::new();
        old_install(&b);
        b.put("saved today.docx", "mine");
        // copied in an hour ago, with the time it had
        age(&b.put("photos/old.jpg", "old photo"), 99_999, 60);
        // a setup that went over an older one: these came later, and are the app's
        age(&b.put("adzim/agent_alert.py", "x"), 2880, 60);
        age(&b.put("engine.exe", "x"), 2880, 60);
        let elsewhere = b.top.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("other.txt"), "other").unwrap();
        let mut link = platform::powershell("New-Item -ItemType Junction -Path $env:L -Target $env:T");
        assert!(link.env("L", b.root.join("WordAI").join("a link")).env("T", &elsewhere).stdout(Stdio::null()).status().unwrap().success());

        let note = remove::uninstall(&b.root, "WordAI", None, Some(&b.home())).unwrap();
        assert!(!b.root.join("WordAI").exists());
        assert_eq!(b.kept(), pairs(&[("photos/old.jpg", "old photo"), ("saved today.docx", "mine")]));
        assert!(note.contains(&b.home().to_string_lossy().into_owned()), "{note}");
        assert!(elsewhere.join("other.txt").exists());
    }

    #[test]
    fn an_app_of_the_old_setup_is_updated_without_losing_a_project() {
        let mut b = Bench::new();
        old_install(&b);
        b.put("letter.docx", "mine");
        b.publish_new("WordAI");
        let src = b.serve_home();
        assert_eq!(finish(&start_from(b.root.clone(), offer(&b, &src, "WordAI"), src)), Progress::Done);
        assert_eq!((b.word().as_str(), b.kept()), ("new", pairs(&[("letter.docx", "mine")])));
    }

    #[test]
    fn a_file_put_away_never_takes_the_place_of_another() {
        let b = Bench::new();
        old_install(&b);
        for text in ["one", "two", "three"] {
            b.put("letter.docx", text);
            b.put("notes", text);
            keep::put_away(&b.root, "WordAI", Some(&b.home())).unwrap();
            // (a new file: the one put away is the same file on the disk)
            fs::remove_file(b.root.join("WordAI").join("letter.docx")).unwrap();
            fs::remove_file(b.root.join("WordAI").join("notes")).unwrap();
        }
        let names =
            [("letter (2).docx", "two"), ("letter (3).docx", "three"), ("letter.docx", "one"), ("notes", "one"), ("notes (2)", "two"), ("notes (3)", "three")];
        assert_eq!(b.kept(), pairs(&names));
    }

    #[test]
    fn when_the_users_files_can_not_be_moved_the_app_stays() {
        let mut b = Bench::new();
        old_install(&b);
        let mine = [b.put("a/letter.docx", "mine"), b.put("b.docx", "mine too")];
        b.publish_new("WordAI");
        let src = b.serve_home();
        let update = offer(&b, &src, "WordAI");
        let whole = |b: &Bench| b.word() == "old" && b.has("WordAI") && mine.iter().all(|f| f.exists());
        let folder = b.root.join("WordAI").display().to_string();
        let both = |b: &Bench| {
            [failure(&start_from(b.root.clone(), update.clone(), src.clone())), remove::uninstall(&b.root, "WordAI", None, Some(&b.home())).unwrap_err()]
        };

        // no room for the second file: something that is no folder is in its place
        let day = keep::put_away(&b.root, "WordAI", Some(&b.home())).unwrap();
        let to = day.to.clone().unwrap();
        day.undo();
        assert!(!to.exists(), "undone");
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("a"), "a file").unwrap();
        for why in both(&b) {
            assert!(why.contains(&folder) && why.contains("From the app folder"), "{why}");
            assert!(whole(&b));
            assert_eq!(b.kept(), pairs(&[("a", "a file")]), "nothing half done is left");
        }
        // nowhere to put them
        assert!(remove::uninstall(&b.root, "WordAI", None, None).is_err() && whole(&b));

        // put away, but then the folder itself is held: what was put away goes again
        fs::remove_dir_all(b.home()).unwrap();
        let open = File::open(&mine[0]).unwrap();
        for why in both(&b) {
            assert_eq!(why, close_first("WordAI"));
            assert!(whole(&b));
            assert_eq!(b.kept(), pairs(&[]));
        }
        drop(open);
        assert!(remove::uninstall(&b.root, "WordAI", None, Some(&b.home())).is_ok());
        assert_eq!(b.kept().len(), 2);
    }

    #[test]
    fn a_file_that_can_not_be_written_is_not_called_a_full_disk() {
        let mut b = Bench::new();
        b.publish_new("PhotoAI");
        let src = serve(&b.web, 0);
        let u = offer(&b, &src, "PhotoAI");
        // curl can't write to a folder
        fs::create_dir_all(updates_dir(&b.root).join("PhotoAI-22222222.zip.part")).unwrap();
        assert_eq!(failure(&start_from(b.root.clone(), u, src)), no_write());
    }

    #[test]
    fn a_mac_list_is_read_by_the_macs_rules() {
        let app = serde_json::json!({ "name": "WordAI", "version": "2.0", "commit": NEW, "built": LATER, "file": "WordAI-22222222-mac-arm64.zip",
            "size": 5, "unpacked": 9, "sha256": "a".repeat(64), "arch": "arm64" });
        let p = package(&app, Some(true)).unwrap();
        assert!(p.runs_here && p.needs.is_empty(), "a Mac app brings what it needs");
        // an Intel Mac sees it in the list, and is not offered it
        let intel = package(&app, Some(false)).unwrap();
        assert!(!intel.runs_here && offers(Path::new("nowhere"), "1.0", &[intel]).is_empty());
        assert_eq!(offers(Path::new("nowhere"), "1.0", &[p]).len(), 1);
        for (key, bad) in [("arch", serde_json::json!("x86_64")), ("arch", 7.into()), ("name", TOOLS.into())] {
            let mut q = app.clone();
            q[key] = bad.clone();
            assert!(package(&q, Some(true)).is_none(), "{key} {bad}");
        }
        let mut dmg = app.clone();
        (dmg["name"], dmg["kind"], dmg["file"]) = (SUITE.into(), "suite".into(), "AI-Suite-2.0-mac.dmg".into());
        assert_eq!(package(&dmg, Some(true)).unwrap().kind, Kind::Suite);
    }
}

/// With the Mac's own ditto, codesign, ps and df: `cargo test` on a Mac.
#[cfg(all(test, target_os = "macos"))]
mod mac_tests {
    use super::*;
    use crate::remove;
    use std::sync::atomic::{AtomicU32, Ordering};

    const OLD: &str = "1111111111111111111111111111111111111111";
    const NEW: &str = "2222222222222222222222222222222222222222";

    struct Bench {
        top: PathBuf,
        root: PathBuf,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.top);
        }
    }

    fn tool(name: &str, args: &[&Path]) {
        assert!(Command::new(system_tool(name)).args(args).status().unwrap().success(), "{name}");
    }

    fn sign(app: &Path) {
        tool("codesign", &["--force", "--sign", "-"].map(Path::new).into_iter().chain([app]).collect::<Vec<_>>());
    }

    /// A signed `<name>.app` in `dir`, with a link inside it, whose program waits a minute.
    fn app(dir: &Path, name: &str, commit: &str, built: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let app = app_dir(dir, name);
        let _ = fs::remove_dir_all(&app);
        fs::create_dir_all(adzim_dir(&app)).unwrap();
        fs::create_dir_all(mac::programs_dir(&app)).unwrap();
        let program = program(&app, name);
        fs::write(&program, "#!/bin/sh\nsleep 60\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>{name}</string>\
             <key>CFBundleIdentifier</key><string>my.adzim.test.{name}</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>"
        );
        fs::write(app.join("Contents/Info.plist"), plist).unwrap();
        let build = serde_json::json!({ "app_name": name, "version": "1.0", "commit": commit, "built": built });
        fs::write(build_file(&app, name), build.to_string()).unwrap();
        std::os::unix::fs::symlink("adzim/build.json", app.join("Contents/Resources/current")).unwrap();
        sign(&app);
        app
    }

    impl Bench {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let top = std::env::temp_dir().join(format!("hub-mac-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let b = Self { root: top.join("My Applications"), top };
            fs::create_dir_all(b.top.join("web")).unwrap();
            fs::create_dir_all(&b.root).unwrap();
            b
        }

        /// What the list offers for `app` once it is zipped, and where from.
        fn publish(&self, app: &Path, name: &str) -> (Update, Source) {
            let file = format!("{name}-22222222-mac-universal.zip");
            let zip = self.top.join("web").join(&file);
            tool("ditto", &[Path::new("-c"), Path::new("-k"), Path::new("--keepParent"), app, &zip]);
            let mut unpacked = 0;
            walk(app, &|_| true, &mut |_, n| unpacked += n).unwrap();
            let bytes = fs::read(&zip).unwrap();
            let entry = serde_json::json!({ "name": name, "version": "2.0", "commit": NEW, "built": "2026-12-22T10:00:00Z", "file": file,
                "size": bytes.len(), "unpacked": unpacked, "sha256": sha256(&bytes), "arch": "universal" });
            let list = parse_manifest(&serde_json::json!({ "schema": 1, "packages": [entry] }).to_string()).unwrap();
            let base = format!("file://{}", self.top.join("web").display());
            (offers(&self.root, "1.0", &list).remove(0), Source { owner: base.clone(), base, proto: "=file", wait: Duration::from_millis(5), menu: None, home: None })
        }

        fn run(&self, (u, src): (Update, Source)) -> Progress {
            let job = start_from(self.root.clone(), u, src);
            loop {
                match job.progress() {
                    p @ (Progress::Done | Progress::Failed(_)) => return p,
                    _ => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        }

        fn commit(&self, name: &str) -> Option<String> {
            installed(&self.root, name).map(|(commit, _)| commit)
        }
    }

    #[test]
    fn an_app_is_installed_updated_and_uninstalled() {
        let b = Bench::new();
        let new = app(&b.top.join("made"), "WordAI", NEW, "2026-12-22T10:00:00Z");
        assert_eq!(b.run(b.publish(&new, "WordAI")), Progress::Done);
        assert_eq!(b.commit("WordAI").as_deref(), Some(NEW));
        app(&b.root, "WordAI", OLD, "2026-12-20T10:00:00Z");
        assert_eq!(b.run(b.publish(&new, "WordAI")), Progress::Done);
        assert_eq!(b.commit("WordAI").as_deref(), Some(NEW));
        let live = app_dir(&b.root, "WordAI");
        assert!(live.join("Contents/Resources/current").is_symlink());
        let mut left: Vec<_> = fs::read_dir(updates_dir(&b.root)).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["files-WordAI.json", "lock"]);
        assert_eq!(remove::removable(&b.root), ["WordAI"]);
        remove::uninstall(&b.root, "WordAI", None, None).unwrap();
        assert!(!live.exists());
    }

    #[test]
    fn a_changed_app_and_one_with_a_link_out_of_it_are_refused() {
        let b = Bench::new();
        let changed = app(&b.top.join("made"), "WordAI", NEW, "2026-12-22T10:00:00Z");
        fs::write(changed.join("Contents/Resources/added after signing.txt"), "x").unwrap();
        let why = b.run(b.publish(&changed, "WordAI"));
        assert!(matches!(&why, Progress::Failed(w) if w.contains("signature")), "{why:?}");
        let linked = app(&b.top.join("made"), "WordAI", NEW, "2026-12-22T10:00:00Z");
        std::os::unix::fs::symlink("/etc/hosts", linked.join("Contents/Resources/out")).unwrap();
        assert!(matches!(b.run(b.publish(&linked, "WordAI")), Progress::Failed(_)));
        assert_eq!(b.commit("WordAI"), None);
    }

    #[test]
    fn a_running_app_and_somebody_elses_are_left_alone() {
        let b = Bench::new();
        let offer = b.publish(&app(&b.top.join("made"), "WordAI", NEW, "2026-12-22T10:00:00Z"), "WordAI");
        let live = app(&b.root, "WordAI", OLD, "2026-12-20T10:00:00Z");
        let mut c = Command::new(program(&live, "WordAI"));
        let mut open = platform::quiet(&mut c).spawn().unwrap();
        assert_eq!(b.run(offer.clone()), Progress::Failed(close_first("WordAI")));
        assert_eq!(remove::uninstall(&b.root, "WordAI", None, None), Err(close_first("WordAI")));
        platform::end(&mut open);
        open.wait().unwrap();
        assert_eq!(b.commit("WordAI").as_deref(), Some(OLD));
        // another maker's WordAI
        fs::write(build_file(&live, "WordAI"), "{}").unwrap();
        assert!(matches!(b.run(offer), Progress::Failed(_)));
        assert!(remove::uninstall(&b.root, "WordAI", None, None).is_err() && live.exists());
    }

    #[test]
    fn a_crash_between_the_two_renames_is_repaired() {
        let b = Bench::new();
        let live = app(&b.root, "WordAI", OLD, "2026-12-20T10:00:00Z");
        fs::create_dir_all(updates_dir(&b.root)).unwrap();
        fs::rename(&live, updates_dir(&b.root).join("old-WordAI")).unwrap();
        repair(&b.root);
        assert_eq!(b.commit("WordAI").as_deref(), Some(OLD));
    }

    #[test]
    fn a_full_disk_is_found_before_the_download() {
        let b = Bench::new();
        let (mut u, src) = b.publish(&app(&b.top.join("made"), "WordAI", NEW, "2026-12-22T10:00:00Z"), "WordAI");
        u.package.unpacked = 1 << 60;
        assert!(matches!(b.run((u, src)), Progress::Failed(w) if stops_all(&w)));
    }
}

#[cfg(test)]
mod words_tests {
    use super::*;

    #[test]
    fn windows_words_are_read_for_every_app_only() {
        let json = serde_json::json!({ "schema": 1, "packages": [
            { "name": "ScriptAI", "tagline": "Screenwriting", "description": "Write\u{200b} film   scripts.", "version": "0.1.3", "file": "ScriptAI.zip" },
            { "name": "tools", "kind": "tools", "tagline": "x" },
            { "name": "AI Suite", "tagline": "x" },
            { "name": "../bad", "tagline": "x" },
            { "name": "scriptai", "tagline": "a second ScriptAI" },
        ]})
        .to_string();
        let words = parse_words(&json);
        assert_eq!(words.len(), 1);
        assert_eq!((words[0].tagline.as_str(), words[0].description.as_str()), ("Screenwriting", "Write film scripts."));
        assert!(parse_words("{").is_empty() && parse_words(r#"{"schema": 2, "packages": [{"name": "WordAI"}]}"#).is_empty());
    }
}
