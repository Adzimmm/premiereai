//! Signing in to Claude and ChatGPT with no window of a tool's own (`claude auth login`, `codex login`): the tool opens its
//! page in the browser, waits there for the answer and signs in by itself. Claude Code is installed first where there is
//! none. The sign-in lands in the user's profile, for every app on this computer.
//!
//! The address a tool prints is never opened nor shown: Claude Code's is of another page than the one it opens itself, one
//! that ends in a code to copy. "Open page again" ends the waiting tool and starts it anew instead.

use std::io::BufRead;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crate::platform::{self, MAC, quiet};
use crate::{App, Brain, NO_CODEX, STATUS_MAX, SignIn, signed_at, tool_path};

/// A sign-in page is given up after this long.
const LOGIN_MAX: Duration = Duration::from_secs(10 * 60);
/// Claude Code's download: enough for a slow connection.
const INSTALL_MAX: Duration = Duration::from_secs(30 * 60);
/// A brain that is asked for a word.
const ANSWER_MAX: Duration = Duration::from_secs(2 * 60);
/// A tool that has its answer ends by itself (Claude Code may still wait on its input); after this long it is ended.
const LAST_WORDS: Duration = Duration::from_secs(5);
/// A tool's first run on a slow computer, which looks the 330 MB over for viruses first.
const FIRST_RUN_MAX: Duration = Duration::from_secs(2 * 60);
/// The page is open after this long, when the tool says nothing of it.
const PAGE_OPENS: Duration = Duration::from_secs(4);
/// About what Claude Code's download is.
pub const CLAUDE_SIZE: &str = "330 MB";
/// Where `codex login` waits for the browser, on every computer. (Claude Code takes any port that is free.)
const CODEX_PORT: u16 = 1455;

const OPENING: &str = "Opening the sign-in page in your browser…";
const WAITING: &str = "Waiting for your browser…";
/// `codex login` ends another one that waits, and takes its port.
const TAKES_OVER: &str =
    "A ChatGPT sign-in was already waiting, in an app's Agent panel or another window. This one takes its place: use the page that opens now.";

/// The page before it leads to a tool that has ended: the browser would say that it can't reach localhost.
const NEWEST: &str = "Use the page that opened last. The one before it no longer works: close it.";

/// A sign-in under way, or (`test`) a question to the brain that is signed in.
pub struct Login {
    pub brain: Brain,
    state: Shared,
}

type Shared = Arc<Mutex<State>>;

#[derive(Default)]
pub struct State {
    step: String,
    note: String,
    /// The page is open: it is the user's turn.
    waiting: bool,
    /// Claude Code was put on this computer.
    installed: bool,
    /// The tool, or Claude Code's installer (`tree`: what that started ends with it).
    child: Option<Child>,
    tree: bool,
    cancelled: bool,
    /// The page is wanted once more.
    again: bool,
    done: Option<End>,
}

/// How a sign-in ended.
#[derive(Debug, PartialEq, Eq)]
pub struct End {
    pub status: SignIn,
    /// What went wrong; "" when nothing did, or it was cancelled.
    pub why: String,
    /// The brain was asked for a word, and gave it.
    pub answered: bool,
}

impl End {
    fn stopped(status: SignIn) -> Self {
        Self { status, why: String::new(), answered: false }
    }

    fn failed(status: SignIn, why: impl Into<String>) -> Self {
        Self { status, why: why.into(), answered: false }
    }
}

/// What the window shows of it.
pub struct View {
    pub step: String,
    pub note: String,
    pub waiting: bool,
    pub installed: bool,
}

fn hold(st: &Shared) -> MutexGuard<'_, State> {
    st.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Login {
    pub fn start(root: &Path, apps: &[App], brain: Brain, test: bool) -> Self {
        let state = Arc::new(Mutex::new(State { step: "Starting…".into(), ..State::default() }));
        let st = state.clone();
        let (claude, codex) = (tool_path(Some(root), apps, "claude"), tool_path(Some(root), apps, "codex"));
        let spawned = std::thread::Builder::new().name("hub-login".into()).spawn(move || {
            let end = if test { asked(&st, brain, if brain == Brain::Claude { &claude } else { &codex }) } else { sign_in(&st, brain, claude, &codex) };
            let mut s = hold(&st);
            s.done = Some(if s.cancelled { End::stopped(end.status) } else { end });
        });
        if spawned.is_err() {
            hold(&state).done = Some(End::failed(SignIn::Unknown, "Could not start the sign-in. Try again."));
        }
        Self { brain, state }
    }

    pub fn view(&self) -> View {
        let s = hold(&self.state);
        View { step: s.step.clone(), note: s.note.clone(), waiting: s.waiting, installed: s.installed }
    }

    /// Its end, once.
    pub fn ended(&self) -> Option<End> {
        hold(&self.state).done.take()
    }

    /// At any moment; the thread ends the tool, and then this.
    pub fn cancel(&self) {
        let mut s = hold(&self.state);
        (s.cancelled, s.waiting) = (true, false);
        s.step = "Cancelling…".into();
    }

    /// The page once more (the browser was closed, or it opened in the wrong one).
    pub fn page_again(&self) {
        page_again(&self.state);
    }
}

fn page_again(st: &Shared) {
    let mut s = hold(st);
    if s.waiting && !s.cancelled {
        (s.again, s.waiting) = (true, false);
        s.step = OPENING.into();
    }
}

impl Drop for Login {
    /// A sign-in still waiting when the window closes is ended with it.
    fn drop(&mut self) {
        let mut s = hold(&self.state);
        s.cancelled = true;
        if let Some(mut c) = s.child.take() {
            if s.tree { platform::end_all(&mut c) } else { platform::end(&mut c) }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Itself,
    Cancelled,
    Again,
    TimeUp,
}

struct Ran {
    end: Ended,
    /// It went well, by its own answer.
    ok: bool,
    said: String,
}

/// Runs a tool with no window until it ends, is cancelled, is wanted anew, or `max` is over. `see` is given each line it
/// says (its output and errors) and, now and then, None; true from it means the tool has what it waited for.
fn run_tool(st: &Shared, mut c: Command, max: Duration, mut see: impl FnMut(&mut State, Option<&str>) -> bool) -> std::io::Result<Ran> {
    let (reader, writer) = std::io::pipe()?;
    c.stdout(writer.try_clone()?).stderr(writer);
    let child = c.spawn()?;
    drop(c); // this side's ends of the pipe
    hold(st).child = Some(child);
    let (tx, rx) = channel();
    // (never waited for: a browser the tool started may hold on to its output)
    let read = std::thread::Builder::new().name("hub-tool".into()).spawn(move || {
        let (mut out, mut line) = (std::io::BufReader::new(reader), Vec::new());
        while matches!(out.read_until(b'\n', &mut line), Ok(n) if n > 0) && tx.send(String::from_utf8_lossy(&line).into_owned()).is_ok() {
            line.clear();
        }
    });
    let mut until = Instant::now() + max;
    let (mut said, mut has_it) = (String::new(), false);
    loop {
        let line = rx.recv_timeout(Duration::from_millis(100));
        if line == Err(RecvTimeoutError::Disconnected) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut s = hold(st);
        if let Ok(l) = &line
            && said.len() < 200_000
        {
            said.push_str(l);
        }
        if !has_it && see(&mut s, line.as_deref().ok()) {
            has_it = true;
            until = Instant::now() + LAST_WORDS;
        }
        let end = if s.cancelled {
            Ended::Cancelled
        } else if s.again && !has_it {
            Ended::Again
        } else if Instant::now() >= until || read.is_err() {
            if has_it { Ended::Itself } else { Ended::TimeUp }
        } else {
            let ended =
                if line.is_ok() { None } else { s.child.as_mut().map_or(Some(false), |c| c.try_wait().map_or(Some(false), |e| e.map(|e| e.success()))) };
            let Some(ok) = ended else { continue };
            (s.child, s.waiting) = (None, false);
            drop(s);
            // its last lines
            while let Ok(l) = rx.recv_timeout(Duration::from_millis(200)) {
                has_it |= see(&mut hold(st), Some(&l));
                said.push_str(&l);
            }
            return Ok(Ran { end: Ended::Itself, ok: ok || has_it, said });
        };
        s.again = false;
        let (child, tree) = (s.child.take(), s.tree);
        drop(s);
        if let Some(mut c) = child {
            // of a sign-in only the tool itself: the browser may be a child of it, with all the user's pages
            if tree {
                platform::end_all(&mut c)
            } else {
                platform::end(&mut c)
            }
            let _ = c.wait();
        }
        return Ok(Ran { end, ok: has_it, said });
    }
}

fn nothing(_: &mut State, _: Option<&str>) -> bool {
    false
}

fn cancelled(st: &Shared) -> bool {
    hold(st).cancelled
}

fn step(st: &Shared, text: impl Into<String>) {
    let mut s = hold(st);
    if !s.cancelled {
        (s.step, s.waiting) = (text.into(), false);
    }
}

fn tool(exe: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(exe);
    quiet(c.args(args));
    c
}

/// Whether Claude Code is here and runs.
fn works(st: &Shared, exe: &Path) -> bool {
    run_tool(st, tool(exe, &["--version"]), FIRST_RUN_MAX, nothing).is_ok_and(|r| r.ok)
}

/// A status command's answer, as `crate::sign_in` reads it, but Cancel ends it.
fn status(st: &Shared, exe: &Path, args: &[&str]) -> SignIn {
    match run_tool(st, tool(exe, args), STATUS_MAX, nothing) {
        Ok(Ran { end: Ended::Itself, ok, .. }) => {
            if ok {
                SignIn::In
            } else {
                SignIn::Out
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => SignIn::Missing,
        _ => SignIn::Unknown,
    }
}

/// One sign-in, start to end.
fn sign_in(st: &Shared, brain: Brain, mut claude: PathBuf, codex: &Path) -> End {
    if brain == Brain::Claude && !works(st, &claude) {
        if cancelled(st) {
            return End::stopped(SignIn::Missing);
        }
        match install_claude(st) {
            Ok(c) => claude = c,
            Err(why) => return End::failed(SignIn::Missing, why),
        }
        hold(st).installed = true;
    }
    if cancelled(st) {
        return End::stopped(SignIn::Out);
    }
    let (exe, args, status_args, port): (&Path, &[&str], &[&str], _) = match brain {
        Brain::Claude => (&claude, &["auth", "login", "--claudeai"], &["auth", "status", "--text"], None),
        Brain::ChatGpt => (codex, &["login"], &["login", "status"], Some(CODEX_PORT)),
    };
    let command = || {
        let mut c = tool(exe, args);
        if brain == Brain::Claude {
            // it also waits on its input, for a pasted code: kept open (and empty)
            c.stdin(Stdio::piped());
        }
        c
    };
    let before = signed_at(brain);
    let ran = match in_browser(st, brain, port, command, || signed_at(brain) != before) {
        Ok(ran) => ran,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return End::failed(SignIn::Missing, if brain == Brain::Claude { "Claude Code is not on this computer. Press Install." } else { NO_CODEX });
        }
        Err(e) => return End::failed(SignIn::Unknown, format!("Could not start the sign-in: {e}")),
    };
    match ran.end {
        Ended::Cancelled => return End::stopped(SignIn::Out),
        Ended::TimeUp => return End::failed(SignIn::Out, "Nobody finished the sign-in in the browser within 10 minutes. Press Sign in to try again."),
        Ended::Itself | Ended::Again => {}
    }
    step(st, "Checking the sign-in…");
    let after = status(st, exe, status_args);
    if cancelled(st) {
        return End::stopped(after);
    }
    match after {
        // (an old sign-in the service refuses still looks fine to the tool: only a new one counts)
        SignIn::In if ran.ok || before.is_none() || signed_at(brain) != before => asked(st, brain, exe),
        SignIn::Unknown => End::failed(after, "The sign-in could not be checked. It is tried again by itself."),
        SignIn::In => End::failed(SignIn::Out, not_finished(brain, &ran.said)),
        _ => End::failed(after, not_finished(brain, &ran.said)),
    }
}

/// Runs a sign-in tool until the browser answered it, and anew each time the page is wanted once more. `signed_in`: a new
/// sign-in is there, so there is nothing more to open.
fn in_browser(st: &Shared, brain: Brain, port: Option<u16>, command: impl Fn() -> Command, signed_in: impl Fn() -> bool) -> std::io::Result<Ran> {
    let mut first = true;
    loop {
        // the tool before this one has ended, and with it its hold on the port; somebody else's may last
        let until = Instant::now() + Duration::from_secs(if first { 0 } else { 5 });
        while port.is_some_and(taken) && Instant::now() < until && !cancelled(st) {
            std::thread::sleep(Duration::from_millis(100));
        }
        step(st, OPENING);
        hold(st).note = if port.is_some_and(taken) {
            TAKES_OVER.into()
        } else if first {
            String::new()
        } else {
            NEWEST.into()
        };
        let since = Instant::now();
        let ran = run_tool(st, command(), LOGIN_MAX, |s, line| {
            let line = line.unwrap_or_default().to_lowercase();
            if line.contains("login successful") || line.contains("successfully logged in") {
                (s.step, s.waiting) = (format!("Signed in to {}.", brain.name()), false);
                return true;
            }
            // it names the page once it has opened it
            if !s.waiting && !s.again && !s.cancelled && (line.contains("https://") || since.elapsed() > PAGE_OPENS) {
                (s.step, s.waiting) = (WAITING.into(), true);
            }
            false
        })?;
        if ran.end != Ended::Again || signed_in() {
            return Ok(ran);
        }
        first = false;
    }
}

/// Whether some program waits on this port of this computer.
fn taken(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err_and(|e| e.kind() == std::io::ErrorKind::AddrInUse)
}

/// Why a sign-in tool ended without a sign-in, from what it said, and what to do about it.
fn not_finished(brain: Brain, said: &str) -> String {
    let n = brain.name();
    // a line with an address may hold the page's one-time codes
    let wrong = said.lines().rev().map(str::trim).find(|l| {
        let l = l.to_lowercase();
        !l.contains("://") && ["error", "fail", "in use", "denied", "cancel"].iter().any(|w| l.contains(w))
    });
    let low = wrong.unwrap_or_default().to_lowercase();
    if brain == Brain::ChatGpt && low.contains("in use") {
        return format!("Another {n} sign-in is waiting, in an app's Agent panel or another window. Finish or cancel it there, then press Sign in.");
    }
    if brain == Brain::ChatGpt && low.contains("cancel") {
        return format!("Another {n} sign-in, in an app's Agent panel or another window, took the place of this one. Finish it there, or press Sign in.");
    }
    let wrong = wrong.map(|w| format!(" ({})", w.chars().take(160).collect::<String>())).unwrap_or_default();
    format!("The {n} sign-in was not finished. Press Sign in to try again.{wrong}")
}

/// How much of Claude Code's download is there; its installer says nothing of it. Only a file written since `start`.
fn downloaded(start: SystemTime) -> Option<u64> {
    let dir = platform::home()?.join(".claude").join("downloads");
    let new = |m: &std::fs::Metadata| m.is_file() && m.modified().is_ok_and(|t| t >= start);
    std::fs::read_dir(dir).ok()?.flatten().filter_map(|e| std::fs::metadata(e.path()).ok()).filter(new).map(|m| m.len()).max()
}

/// Claude Code, installed when this computer has none, with Anthropic's own installer (into ~/.local/bin).
pub fn install_claude(st: &Shared) -> Result<PathBuf, String> {
    let c = if MAC {
        let mut c = Command::new("/bin/bash");
        quiet(c.args(["-c", "set -o pipefail; curl -fsSL https://claude.ai/install.sh | bash"]));
        c
    } else {
        // its progress bar makes Windows PowerShell 5's downloads many times slower; an old Windows 10 has TLS 1.2 off
        let mut c = Command::new(platform::powershell_exe());
        let script = "$ProgressPreference='SilentlyContinue'; [Net.ServicePointManager]::SecurityProtocol = \
             [Net.ServicePointManager]::SecurityProtocol -bor 3072; \
             try { irm https://claude.ai/install.ps1 | iex } catch { Write-Output $_.Exception.Message; exit 1 }";
        // (without Bypass a new Windows does not load PowerShell's own Get-FileHash, which the installer needs)
        quiet(c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]));
        c
    };
    install_with(st, c)
}

fn install_with(st: &Shared, installer: Command) -> Result<PathBuf, String> {
    step(st, format!("Installing Claude Code (about {CLAUDE_SIZE})…"));
    hold(st).tree = true;
    let start = SystemTime::now();
    let mut most = 0;
    let ran = run_tool(st, installer, INSTALL_MAX, |s, _| {
        let now = downloaded(start).unwrap_or_default() / 1_000_000;
        if now > most {
            most = now;
            s.step = format!("Downloading Claude Code: {now} of about {CLAUDE_SIZE}…");
        } else if most > 0 && now == 0 {
            s.step = "Setting up Claude Code…".into();
        }
        false
    });
    hold(st).tree = false;
    let (said, late) = match ran {
        Ok(Ran { end: Ended::Cancelled, .. }) => return Err(String::new()),
        Ok(ran) => (ran.said, ran.end == Ended::TimeUp),
        Err(e) => (e.to_string(), false),
    };
    let claude = tool_path(None, &[], "claude");
    if works(st, &claude) {
        return Ok(claude);
    }
    let last =
        if late { "it took more than 30 minutes" } else { said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("the installer said nothing") };
    let last: String = last.trim_end_matches('.').chars().take(200).collect();
    Err(format!("Claude Code could not be installed. Check the internet connection, then press Install again. ({last})"))
}

/// Asks a brain for one word, as the apps do. Signed in is not yet usable: the plan may leave Claude Code out, a limit may
/// be reached, the sign-in may have been taken back.
fn asked(st: &Shared, brain: Brain, exe: &Path) -> End {
    step(st, format!("Checking that {} answers…", brain.name()));
    let prompt = "Reply with just: ok";
    let mut c = match brain {
        Brain::Claude => tool(
            exe,
            &[
                "-p",
                prompt,
                "--model",
                "haiku",
                "--output-format",
                "json",
                "--strict-mcp-config",
                "--settings",
                "{\"disableAllHooks\":true}",
                "--disable-slash-commands",
            ],
        ),
        Brain::ChatGpt => tool(exe, &["exec", "--json", "--ignore-user-config", "--skip-git-repo-check", "-c", "model_reasoning_effort=\"low\"", prompt]),
    };
    c.current_dir(std::env::temp_dir());
    let why = match run_tool(st, c, ANSWER_MAX, nothing) {
        Ok(Ran { end: Ended::TimeUp, .. }) => "no answer within two minutes".into(),
        Ok(ran) => answer_error(&ran.said),
        Err(e) => e.to_string(),
    };
    End { status: SignIn::In, answered: why.is_empty(), why }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brain_is_ready_only_when_it_answered() {
        assert_eq!(answer_error(r#"{"type":"result","is_error":false,"result":"ok"}"#), "");
        assert_eq!(answer_error("{\"type\":\"thread.started\"}\n{\"type\":\"turn.completed\"}"), "");
        let ended = answer_error(r#"{"type":"result","is_error":true,"result":"Failed to authenticate. API Error: 401"}"#);
        assert!(crate::sign_in_ended(&ended), "{ended}");
        let limit = answer_error(r#"{"type":"turn.failed","error":{"message":"You've hit your usage limit."}}"#);
        assert!(limit.contains("usage limit") && !crate::sign_in_ended(&limit), "{limit}");
        assert!(!answer_error("").is_empty(), "silence is not an answer");
    }

    #[test]
    fn why_a_sign_in_did_not_finish_never_holds_an_address() {
        let said = "Starting local login server on http://localhost:1455\nError logging in: https://auth.example/x?code=1 failed\nError logging in: denied\n";
        let why = not_finished(Brain::ChatGpt, said);
        assert!(why.contains("denied") && !why.contains("://"), "{why}");
        let other = |said: &str| not_finished(Brain::ChatGpt, said).starts_with("Another ChatGPT sign-in");
        assert!(other("Error logging in: Port 127.0.0.1:1455 is already in use") && other("Error logging in: Login server error: Login cancelled"));
        assert!(!other("") && not_finished(Brain::Claude, "").contains("Press Sign in"));
    }

    #[test]
    fn a_port_somebody_waits_on_is_seen_until_they_end() {
        let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = other.local_addr().unwrap().port();
        assert!(taken(port));
        drop(other);
        assert!(!taken(port));
    }

    /// Stand-ins made of Windows' own cmd and ping.
    #[cfg(windows)]
    mod with_tools {
        use super::*;

        /// (cmd reads quotes its own way: the file goes by its folder and a plain name instead)
        fn cmd(script: &str, file: &Path) -> Command {
            let mut c = Command::new(platform::system_tool("cmd"));
            quiet(c.args(["/d", "/c", script]));
            if let (Some(dir), Some(name)) = (file.parent().filter(|d| d.is_dir()), file.file_name()) {
                c.current_dir(dir).env("FILE", name);
            }
            c
        }

        fn file(name: &str) -> PathBuf {
            let f = std::env::temp_dir().join(format!("hub-login-{name}-{}", std::process::id()));
            let _ = std::fs::remove_file(&f);
            f
        }

        fn until(what: &str, is: impl Fn() -> bool) {
            let start = Instant::now();
            while !is() {
                assert!(start.elapsed() < Duration::from_secs(30), "waited too long: {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// A tool that says in FILE that it started, prints an address, as Claude Code does, and waits a minute.
        const WAITS: &str = "echo started>>%FILE% & echo If the browser didn't open, visit: https://example.test/shows-a-code & ping -n 60 127.0.0.1 >nul";

        #[test]
        fn open_page_again_starts_the_tool_anew_and_says_nothing_of_a_failure() {
            let f = file("again");
            let st = Shared::default();
            let times = || std::fs::read_to_string(&f).unwrap_or_default().lines().count();
            let (s, g) = (st.clone(), f.clone());
            let run = std::thread::spawn(move || in_browser(&s, Brain::Claude, None, || cmd(WAITS, &g), || false).unwrap());
            for n in 1..=3 {
                until("the page", || hold(&st).waiting);
                assert_eq!(times(), n, "one tool for each page");
                assert!(!hold(&st).step.contains("://") && !hold(&st).note.contains("://"), "the printed address stays out of the window");
                let before = hold(&st).child.as_ref().map(Child::id);
                page_again(&st);
                page_again(&st); // a double click is one
                assert!(hold(&st).done.is_none() && !hold(&st).waiting);
                until("a new tool", || hold(&st).child.as_ref().map(Child::id).is_some_and(|id| Some(id) != before));
            }
            until("the page", || hold(&st).waiting);
            hold(&st).cancelled = true;
            assert_eq!(run.join().unwrap().end, Ended::Cancelled);
            assert_eq!(times(), 4);
            let _ = std::fs::remove_file(f);
        }

        #[test]
        fn a_sign_in_made_just_before_the_page_is_wanted_again_opens_none() {
            let f = file("signed-in");
            let st = Shared::default();
            let (s, g) = (st.clone(), f.clone());
            let run = std::thread::spawn(move || in_browser(&s, Brain::Claude, None, || cmd(WAITS, &g), || true).unwrap());
            until("the page", || hold(&st).waiting);
            page_again(&st);
            assert_eq!(run.join().unwrap().end, Ended::Again);
            assert_eq!(std::fs::read_to_string(&f).unwrap().lines().count(), 1);
            let _ = std::fs::remove_file(f);
        }

        #[test]
        fn a_sign_in_ends_though_the_browser_holds_on_to_its_output() {
            let st = Shared::default();
            let start = Instant::now();
            // (`start /b`: a program that goes on, with the tool's own output)
            let script = "echo https://example.test & start /b ping -n 25 127.0.0.1 & echo Login successful.";
            let ran = in_browser(&st, Brain::Claude, None, || cmd(script, Path::new("")), || false).unwrap();
            assert!(ran.ok && ran.end == Ended::Itself && !hold(&st).waiting);
            assert!(start.elapsed() < Duration::from_secs(20));
        }

        #[test]
        fn cancel_while_installing_ends_what_the_installer_started() {
            let f = file("installer");
            let st = Shared::default();
            let (s, g) = (st.clone(), f.clone());
            // the installer starts a program that writes the file a little later
            let later = f.with_extension("cmd");
            std::fs::write(&later, "@ping -n 4 127.0.0.1 >nul\r\n@echo it went on>%FILE%\r\n").unwrap();
            let script = r"cmd /d /c .\%FILE%.cmd";
            assert!(cmd(script, &f).status().unwrap().success() && f.exists(), "left alone, it goes on");
            std::fs::remove_file(&f).unwrap();
            let run = std::thread::spawn(move || install_with(&s, cmd(script, &g)));
            until("the installer", || hold(&st).child.is_some());
            std::thread::sleep(Duration::from_millis(700));
            let start = Instant::now();
            hold(&st).cancelled = true;
            assert!(run.join().unwrap().is_err() && start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_secs(5));
            assert!(!f.exists(), "it goes on installing after Cancel");
            let _ = std::fs::remove_file(later);
        }

        #[test]
        fn another_sign_in_that_waits_is_named() {
            let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = other.local_addr().unwrap().port();
            let st = Shared::default();
            let note = |st: &Shared| {
                in_browser(st, Brain::ChatGpt, Some(port), || cmd("echo Successfully logged in", Path::new("")), || false).unwrap();
                hold(st).note.clone()
            };
            assert!(note(&st).contains("Agent panel"));
            drop(other);
            assert_eq!(note(&st), "");
        }
    }
}
