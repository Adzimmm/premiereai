//! Updates each installed app on its own from the suite's GitHub releases, without the whole setup: `suite.json` (made
//! by adzim/publish-apps.ps1) says what is there, and a package is a zip of one app's folder. Windows' own curl and tar
//! do the work, with no window. Everything runs in threads; the window polls `check`'s receiver and `Job::progress`.
//!
//! An installed app stays whole whatever happens: a package is checked (size, SHA-256, names, its `build.json`) in
//! `<root>\.updates\` before the app is touched, then two renames swap the folders. A failed second rename is undone,
//! and a crash between the two is repaired by the next `check`. Nothing outside `<root>` is changed.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// `check`'s errors that call for nothing on screen: no connection, and no manifest in the latest release.
pub const OFFLINE: &str = "No internet connection.";
pub const NOT_PUBLISHED: &str = "No updates are published yet.";

/// How a cancelled update ends.
pub const CANCELLED: &str = "Cancelled.";
const STOPPED: &str = "The download stopped. Check the internet connection, then try again.";
const NO_ROOM: &str = "There is not enough free disk space for this update.";
const NO_WRITE: &str = "Could not write to the AI Suite folder.";
const BASE: &str = "https://github.com/Adzimmm/AI-Suite/releases/latest/download";
const PAGE: &str = "https://github.com/Adzimmm/AI-Suite/releases/latest";
const SUITE: &str = "AI Suite";
const TOOLS: &str = "tools";
/// GitHub's limit for a release's file, and more than any app unpacks to.
const MAX_SIZE: u64 = 2 << 30;
const MAX_UNPACKED: u64 = 8 << 30;
/// Tries in a row that brought nothing before a download is given up.
const TRIES: u32 = 5;

/// One newer app (or the shared tools, or AI Suite itself).
#[derive(Clone, Debug)]
pub struct Update {
    pub name: String,
    pub version: String,
    /// Bytes to download, and on the disk once installed (with the shared tools, when the app needs them too).
    pub size: u64,
    pub unpacked: u64,
    /// AI Suite itself only: the page to open. It can't replace its own running program, so `start` refuses it.
    pub page: Option<String>,
    package: Package,
    /// The shared tools, when this computer has none: an app's package comes without its own.
    tools: Option<Package>,
}

/// What an update is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Downloading { done: u64, total: u64 },
    Verifying,
    Installing,
    Done,
    Failed(String),
}

/// One package in the manifest.
#[derive(Clone, Debug)]
struct Package {
    name: String,
    version: String,
    commit: String,
    built: String,
    file: String,
    size: u64,
    unpacked: u64,
    sha256: String,
}

/// Where the manifest and packages are, and the only protocol curl may use.
#[derive(Clone)]
struct Source {
    base: String,
    proto: &'static str,
}

impl Source {
    fn github() -> Self {
        Self { base: BASE.into(), proto: "=https" }
    }
}

struct State {
    progress: Progress,
    /// The curl or tar at work, so Cancel can end it.
    child: Option<std::process::Child>,
    cancelled: bool,
}

struct Shared {
    state: Mutex<State>,
    /// Held during the two renames: a dropped job waits for them.
    swap: Mutex<()>,
}

impl Shared {
    fn new(progress: Progress) -> Self {
        Self { state: Mutex::new(State { progress, child: None, cancelled: false }), swap: Mutex::new(()) }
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
            let _ = c.kill();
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

/// Looks for updates to what is installed in `root`; `suite_version` is this AI Suite's own (`CARGO_PKG_VERSION`).
pub fn check(root: &Path, suite_version: &str) -> Receiver<Result<Vec<Update>, String>> {
    let (tx, rx) = channel();
    let (root, version) = (root.to_path_buf(), suite_version.to_string());
    let failed = tx.clone();
    let spawned = std::thread::Builder::new().name("hub-updates".into()).spawn(move || {
        let _ = tx.send(find_updates(&root, &version, &Source::github()));
    });
    if spawned.is_err() {
        let _ = failed.send(Err("Could not check for updates.".into()));
    }
    rx
}

/// Downloads and installs one update. Jobs for the same folder take turns.
pub fn start(root: PathBuf, u: Update) -> Job {
    start_from(root, u, Source::github())
}

fn start_from(root: PathBuf, u: Update, src: Source) -> Job {
    let shared = Arc::new(Shared::new(Progress::Downloading { done: 0, total: u.size }));
    let sh = shared.clone();
    let spawned = std::thread::Builder::new().name("hub-update".into()).spawn(move || {
        let end = match install(&sh, &root, &u, &src) {
            Ok(()) => Progress::Done,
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

fn find_updates(root: &Path, suite_version: &str, src: &Source) -> Result<Vec<Update>, String> {
    // repairs come first: they need no connection
    if updates_dir(root).is_dir()
        && let Ok(Some(_lock)) = try_lock(root)
    {
        tidy(root);
    }
    let packages = parse_manifest(&fetch_manifest(root, src)?)?;
    let updates = newer_than_installed(root, suite_version, &packages);
    drop_old_parts(root, &updates);
    Ok(updates)
}

fn newer_than_installed(root: &Path, suite_version: &str, packages: &[Package]) -> Vec<Update> {
    let missing_tools = if root.join(TOOLS).join("uv.exe").is_file() { None } else { packages.iter().find(|p| p.name == TOOLS) };
    let mut updates = Vec::new();
    for p in packages {
        let newer = if p.name == SUITE {
            version_parts(&p.version) > version_parts(suite_version)
        } else {
            installed(root, &p.name).is_some_and(|(commit, built)| is_newer(p, &commit, &built))
        };
        if !newer {
            continue;
        }
        let tools = missing_tools.filter(|_| p.name != TOOLS && p.name != SUITE).cloned();
        updates.push(Update {
            name: p.name.clone(),
            version: p.version.clone(),
            size: p.size + tools.as_ref().map_or(0, |t| t.size),
            unpacked: p.unpacked + tools.as_ref().map_or(0, |t| t.unpacked),
            page: (p.name == SUITE).then(|| PAGE.to_string()),
            package: p.clone(),
            tools,
        });
    }
    updates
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
    if name == TOOLS { dir.join("build.json") } else { dir.join("adzim").join("build.json") }
}

/// The commit and time in a folder's `build.json`, when it is really `name`'s.
fn read_build(dir: &Path, name: &str) -> Option<(String, String)> {
    let b = serde_json::from_str::<Value>(&fs::read_to_string(build_file(dir, name)).ok()?).ok()?;
    (b["app_name"].as_str() == Some(name)).then(|| (text(&b, "commit"), text(&b, "built")))
}

fn installed(root: &Path, name: &str) -> Option<(String, String)> {
    read_build(&root.join(name), name)
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

// ---- the manifest

fn fetch_manifest(root: &Path, src: &Source) -> Result<String, String> {
    let sh = Shared::new(Progress::Verifying);
    let mut c = curl(root, src);
    c.args(["--max-time", "30", "--max-filesize", "1048576"]).arg(format!("{}/suite.json", src.base));
    let r = reply(&sh, c, &mut || ())?;
    match (r.exit, r.http) {
        (0, _) => String::from_utf8(r.body).map_err(|_| "The list of updates could not be read.".into()),
        (_, 404) => Err(NOT_PUBLISHED.into()),
        // no name, no connection, timed out, or cut off
        (5 | 6 | 7 | 28 | 35 | 52 | 55 | 56, _) => Err(OFFLINE.into()),
        _ => Err("Could not check for updates.".into()),
    }
}

/// The manifest's packages; an entry that is not exactly right is left out.
fn parse_manifest(json: &str) -> Result<Vec<Package>, String> {
    let m = serde_json::from_str::<Value>(json).map_err(|_| "The list of updates could not be read.".to_string())?;
    if m["schema"].as_u64() != Some(1) {
        return Err("This AI Suite is too old to update the apps. Download the newest one.".into());
    }
    let mut out: Vec<Package> = Vec::new();
    for p in m["packages"].as_array().into_iter().flatten().filter_map(package) {
        if !out.iter().any(|o| o.name.eq_ignore_ascii_case(&p.name)) {
            out.push(p);
        }
    }
    Ok(out)
}

fn package(v: &Value) -> Option<Package> {
    let p = Package {
        name: text(v, "name"),
        version: text(v, "version"),
        commit: text(v, "commit"),
        built: text(v, "built"),
        file: text(v, "file"),
        size: v["size"].as_u64()?,
        unpacked: v["unpacked"].as_u64()?,
        sha256: text(v, "sha256").to_ascii_lowercase(),
    };
    let version = (1..=32).contains(&p.version.len()) && p.version.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
    let sizes = (1..=MAX_SIZE).contains(&p.size) && p.unpacked <= MAX_UNPACKED;
    let kind = p.name == SUITE || p.file.ends_with(".zip");
    (valid_name(&p.name) && valid_file(&p.file) && version && sizes && kind && hex(&p.commit, 40) && hex(&p.sha256, 64) && valid_time(&p.built)).then_some(p)
}

/// Letters and single spaces inside: one folder's name, never a path.
fn valid_name(s: &str) -> bool {
    s.len() <= 40 && s.split(' ').all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphabetic()))
}

/// A plain file name, which is also safe in an address and after a command's options.
fn valid_file(s: &str) -> bool {
    s.len() <= 100 && s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `2026-12-22T11:00:00Z`, and only that shape.
fn valid_time(s: &str) -> bool {
    let shape = b"0000-00-00T00:00:00Z";
    s.len() == shape.len() && s.bytes().zip(shape).all(|(b, m)| if *m == b'0' { b.is_ascii_digit() } else { b == *m })
}

// ---- Windows' curl and tar

/// `System32\<name>.exe` itself, not one a PATH may hold.
fn system_tool(name: &str) -> PathBuf {
    if cfg!(windows) {
        let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        windows.join("System32").join(format!("{name}.exe"))
    } else {
        PathBuf::from(name)
    }
}

fn curl(dir: &Path, src: &Source) -> Command {
    let mut c = Command::new(system_tool("curl"));
    // -q (first): not the user's own .curlrc; the last line of the output is the answer's HTTP status
    c.args(["-q", "--silent", "--globoff", "--fail", "--location", "--max-redirs", "5", "--connect-timeout", "15"]);
    c.args(["--proto", src.proto, "--proto-redir", src.proto, "--write-out", "\n%{http_code}"]).current_dir(dir);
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
    let missing = |_| "Windows' own curl and tar are needed to update, and one could not start.".to_string();
    let out = {
        // started and stored under one lock, so a Cancel either stops it from starting or ends it
        let mut s = hold(&sh.state);
        if s.cancelled {
            return Err(CANCELLED.into());
        }
        let mut child = crate::quiet(&mut c).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(missing)?;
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
    let lock = loop {
        match try_lock(root) {
            Ok(Some(l)) => break l,
            Ok(None) => sh.pause(Duration::from_millis(200))?,
            Err(_) => return Err(NO_WRITE.into()),
        }
    };
    tidy(root);
    let dir = updates_dir(root);
    let tools = u.tools.as_ref().filter(|_| !root.join(TOOLS).join("uv.exe").is_file());
    let packages: Vec<&Package> = tools.into_iter().chain([&u.package]).collect();
    let end = install_packages(sh, root, &dir, &packages, src);
    if end.is_ok() || hold(&sh.state).cancelled {
        for p in &packages {
            let _ = fs::remove_file(part(&dir, p));
        }
    }
    drop(lock);
    end
}

fn install_packages(sh: &Shared, root: &Path, dir: &Path, packages: &[&Package], src: &Source) -> Result<(), String> {
    // another AI Suite window may have just done it
    if packages.iter().all(|p| installed(root, &p.name).is_some_and(|(commit, _)| commit == p.commit)) {
        return Ok(());
    }
    for p in packages {
        refuse_running(root, &p.name)?;
    }
    let total = packages.iter().map(|p| p.size).sum();
    let have: u64 = packages.iter().map(|p| file_len(&part(dir, p)).min(p.size)).sum();
    make_sure_of_room(dir, total - have + packages.iter().map(|p| p.unpacked).sum::<u64>())?;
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
        {
            let _swapping = hold(&sh.swap);
            sh.going()?;
            swap(root, &p.name)?;
        }
        discard(dir, &p.name);
    }
    Ok(())
}

fn part(dir: &Path, p: &Package) -> PathBuf {
    dir.join(format!("{}.part", p.file))
}

fn file_len(p: &Path) -> u64 {
    fs::metadata(p).map_or(0, |m| m.len())
}

/// Reserves the space in a file for a moment: a full disk is found before the download, not after it.
fn make_sure_of_room(dir: &Path, bytes: u64) -> Result<(), String> {
    let path = dir.join("space");
    let fits = File::create(&path).and_then(|f| f.set_len(bytes));
    let _ = fs::remove_file(&path);
    fits.map_err(|e| if e.kind() == io::ErrorKind::StorageFull { NO_ROOM.into() } else { NO_WRITE.to_string() })
}

/// Downloads a package into its `.part`, going on from what is already there. `(before, total)` places it in the
/// whole update's progress.
fn download(sh: &Shared, dir: &Path, p: &Package, src: &Source, (before, total): (u64, u64)) -> Result<(), String> {
    let path = part(dir, p);
    let mut idle = 0;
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
        c.args(["--output", &format!("{}.part", p.file)]).arg(format!("{}/{}", src.base, p.file));
        let r = reply(sh, c, &mut || sh.set(Progress::Downloading { done: before + file_len(&path).min(p.size), total }))?;
        let now = file_len(&path);
        match (r.exit, r.http) {
            (0, _) if now == p.size => return Ok(()),
            // the whole file came, and it is not the one the manifest means
            (0 | 63, _) => {
                let _ = fs::remove_file(&path);
                return Err(damaged(&p.name));
            }
            (_, 404) => return Err("This update is no longer on GitHub. Check for updates again.".into()),
            (23, _) => return Err(NO_ROOM.into()),
            // it can't go on from the middle: from the start
            (33 | 36, _) | (_, 416) => {
                let _ = fs::remove_file(&path);
                idle += 1;
            }
            _ => {
                idle = if now > have { 0 } else { idle + 1 };
                sh.pause(Duration::from_millis(500 << idle))?;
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

/// Unpacks a checked package into its staging folder, and checks that it is the app it should be.
fn unpack(sh: &Shared, dir: &Path, p: &Package) -> Result<(), String> {
    let wrong = || format!("The package for {} is not right. Nothing was changed.", p.name);
    // plain names from inside the folder: tar can't open every user's folder by its full path
    let tar = |args: &[&str]| {
        let mut c = Command::new(system_tool("tar"));
        c.args(args).current_dir(dir);
        c
    };
    let file = format!("{}.part", p.file);
    let (exit, list) = run(sh, tar(&["-tf", &file]), &mut || ())?;
    let list = String::from_utf8_lossy(&list);
    if exit != 0 || list.is_empty() || !list.lines().all(safe_entry) {
        return Err(wrong());
    }
    let into = stage(dir, &p.name);
    fs::create_dir(&into).map_err(|_| NO_WRITE.to_string())?;
    let (exit, _) = run(sh, tar(&["-xf", &file, "-C", &format!("stage-{}", p.name)]), &mut || ())?;
    if exit != 0 {
        return Err(format!("Could not unpack {}. Check the free disk space, then try again.", p.name));
    }
    if is_package(&into, p) { Ok(()) } else { Err(wrong()) }
}

fn is_package(dir: &Path, p: &Package) -> bool {
    let mut size = 0;
    let plain = walk(dir, &mut |_, len| size += len).is_ok();
    let exe = if p.name == TOOLS { "uv.exe".to_string() } else { format!("{}.exe", p.name) };
    plain && size == p.unpacked && dir.join(exe).is_file() && read_build(dir, &p.name).is_some_and(|(commit, _)| commit == p.commit)
}

/// Every file under `dir` and its size; a link anywhere is an error.
fn walk(dir: &Path, each: &mut dyn FnMut(&Path, u64)) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let m = entry.metadata()?;
        if m.is_symlink() {
            return Err(io::Error::other("a link"));
        }
        if m.is_dir() {
            walk(&entry.path(), each)?;
        } else {
            each(&entry.path(), m.len());
        }
    }
    Ok(())
}

fn close_first(name: &str) -> String {
    if name == TOOLS { "Close all the apps first, then try again.".into() } else { format!("Close {name} first, then try again.") }
}

/// Refuses while a program runs from the folder. Windows lets nobody write to a running program or a loaded library,
/// so opening each for writing (nothing is written) tells, without a list of the computer's processes.
fn refuse_running(root: &Path, name: &str) -> Result<(), String> {
    const SHARING_VIOLATION: i32 = 32;
    let running = || {
        let mut found = false;
        let _ = walk(&root.join(name), &mut |path, _| {
            let program = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("dll"));
            found |= program && fs::OpenOptions::new().write(true).open(path).is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION));
        });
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
// renames), trash-<App>-<n>

fn updates_dir(root: &Path) -> PathBuf {
    root.join(".updates")
}

/// The right to change `root`, for one job in one AI Suite window at a time; None while another has it. Windows gives
/// it back when the file closes, after a crash too.
fn try_lock(root: &Path) -> io::Result<Option<File>> {
    fs::create_dir_all(updates_dir(root))?;
    let f = fs::OpenOptions::new().create(true).write(true).truncate(false).open(updates_dir(root).join("lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

/// `fs::rename`, with a few more tries while something (a virus scan) holds a file in it.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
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
    let (live, old) = (root.join(name), dir.join(format!("old-{name}")));
    let had = live.exists();
    if had {
        rename(&live, &old).map_err(|_| close_first(name))?;
    }
    if rename(&stage(&dir, name), &live).is_ok() {
        return Ok(());
    }
    if had && rename(&old, &live).is_err() {
        return Err(format!("Could not update {name}. Open AI Suite again to bring the old one back."));
    }
    Err(format!("Could not update {name}. Nothing was changed. Try again."))
}

/// Deletes the replaced app. It is renamed first: an `old-` folder is always a whole app, fit to be put back.
fn discard(dir: &Path, name: &str) {
    let trash = (0..100).map(|n| dir.join(format!("trash-{name}-{n}"))).find(|p| !p.exists());
    if let Some(trash) = trash
        && rename(&dir.join(format!("old-{name}")), &trash).is_ok()
    {
        let _ = fs::remove_dir_all(&trash);
    }
}

/// Puts back an app a crash left between the two renames, then deletes what earlier updates left (but not downloads,
/// which can go on). Only with the lock.
fn tidy(root: &Path) {
    let dir = updates_dir(root);
    let names = || fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
    for name in names().filter_map(|n| n.strip_prefix("old-").map(str::to_string)).filter(|n| valid_name(n)) {
        if root.join(&name).exists() {
            discard(&dir, &name);
        } else {
            let _ = rename(&dir.join(format!("old-{name}")), &root.join(&name));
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

/// Deletes half-finished downloads that no update needs any more.
fn drop_old_parts(root: &Path, updates: &[Update]) {
    let dir = updates_dir(root);
    if !dir.is_dir() {
        return;
    }
    let Ok(Some(_lock)) = try_lock(root) else { return };
    let keep: Vec<PathBuf> = updates.iter().flat_map(|u| [Some(&u.package), u.tools.as_ref()]).flatten().map(|p| part(&dir, p)).collect();
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "part") && !keep.contains(&path) {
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
            walk(src, &mut |_, n| unpacked += n).unwrap();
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

        fn updates(&self, src: &Source) -> Vec<Update> {
            find_updates(&self.root, "1.0.0", src).unwrap()
        }

        fn word(&self) -> String {
            fs::read_to_string(self.root.join("WordAI").join("WordAI.exe")).unwrap()
        }

        /// What is left in .updates, but for the lock.
        fn left(&self) -> Vec<String> {
            let names = fs::read_dir(updates_dir(&self.root)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
            names.filter(|n| n != "lock").collect()
        }
    }

    /// Serves a folder with byte ranges; the first `cuts` answers of a zip stop half way through.
    fn serve(web: &Path, cuts: u32) -> Source {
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
        Source { base, proto: "=http" }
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
    fn nothing_published_and_offline_are_told_apart() {
        let b = Bench::new();
        assert_eq!(find_updates(&b.root, "1.0", &serve(&b.web, 0)).unwrap_err(), NOT_PUBLISHED);
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let nobody = Source { base: format!("http://{free}"), proto: "=http" };
        assert_eq!(find_updates(&b.root, "1.0", &nobody).unwrap_err(), OFFLINE);
        assert!(!updates_dir(&b.root).exists(), "a check alone leaves nothing behind");
    }

    #[test]
    fn a_manifest_entry_must_be_exactly_right() {
        let good = serde_json::json!({ "name": "WordAI", "version": "2.0", "commit": NEW, "built": LATER, "file": "WordAI-2.zip",
            "size": 5, "unpacked": 9, "sha256": "a".repeat(64) });
        assert!(package(&good).is_some());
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
            assert!(package(&p).is_none(), "{key} {bad:?}");
        }
        for size in [0, MAX_SIZE + 1] {
            let mut p = good.clone();
            p["size"] = size.into();
            assert!(package(&p).is_none(), "{size} bytes");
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
        let stuck = Source { base: format!("http://{}", silent.local_addr().unwrap()), proto: "=http" };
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
}
