//! The Agent's runs (fork-only): from the editor's prompt to its end. The timer's words, the sound switch, and what
//! `agent_alert.rs` needs from this app: whether a window of it is in front, and the Python that runs `agent_alert.py`.
//! Only the editor's prompts count: proxies, transcripts and a usage refresh are not runs.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Chat, adzim_dir, app_name, resource};
use crate::agent_alert::{Alerts, Now, Outcome, clock};

impl Chat {
    /// The timer and the sounds, read from Adzim's folder the first time. None on the web, which has no brain and no clock.
    pub(super) fn alerts(&mut self) -> Option<&mut Alerts> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        Some(self.alerts.get_or_insert_with(|| Alerts::load(&adzim_dir().unwrap_or_default())))
    }

    /// Whether a prompt of the editor's is being answered: taken by the brain, or waiting for it.
    fn answering(&self) -> bool {
        self.busy || !self.pending.is_empty()
    }

    /// Every logic pass, the hidden ones of a minimised window too: notices the end of a run (its sound, its notification).
    pub(crate) fn alerts_tick(&mut self, ctx: &egui::Context) {
        let busy = self.answering();
        let outcome = self.outcome.clone();
        let app = app_name();
        let now = Now { app: &app, focused: in_front(ctx), recording: false, python: &python, script: resource("agent_alert.py") };
        if let Some(a) = self.alerts() {
            a.update(busy, outcome.as_ref(), &now);
            if a.running().is_some() && !busy {
                // idle with no word on how it ended: looked at again soon, also with the panel closed
                ctx.request_repaint_after(TICK / 2);
            }
        }
    }

    /// The brain started again (it loads the chat) while it was on a job: that job will not be answered.
    pub(super) fn job_lost(&mut self) {
        if self.busy && self.pending.is_empty() {
            // an id no brain sends, so its own next one is new too
            self.outcome = Some(json!({"id": format!("lost at {}", super::now()), "kind": "failed", "secs": 0}));
        }
        self.busy = false;
        self.status.clear();
    }

    /// Takes `outcome` from a control call. Returns why it was left out, when it is not one: the call itself still counts,
    /// so an answer is never lost to it.
    pub(super) fn take_outcome(&mut self, p: &Value) -> Option<&'static str> {
        let o = p.get("outcome").filter(|o| !o.is_null())?;
        if !o["id"].is_number() {
            return Some("outcome needs `id`, a number");
        }
        if !matches!(o["kind"].as_str(), Some("done" | "failed" | "question" | "stopped")) {
            return Some("outcome needs `kind`: done, failed, question or stopped");
        }
        if o.get("secs").is_some_and(|s| !s.as_f64().is_some_and(|s| s >= 0.0)) {
            return Some("outcome's `secs` is not a time");
        }
        self.outcome = Some(o.clone());
        None
    }

    /// The timer's line above the chat box: the time so far, or how the last run ended and its total. The flag: running.
    pub(super) fn run_line(&mut self) -> Option<(String, bool)> {
        let a = self.alerts()?;
        if let Some(d) = a.running() {
            return Some((tlf!("Working for {time}", time = clock(d)), true));
        }
        let (end, d) = a.last()?;
        let time = clock(d);
        let line = match end {
            Outcome::Done => tlf!("Done in {time}", time),
            Outcome::Failed => tlf!("Failed after {time}", time),
            Outcome::Question => tlf!("Asked you after {time}", time),
            Outcome::Stopped => tlf!("Stopped after {time}", time),
        };
        Some((line, false))
    }

    /// The brain's progress line without the time in it, while the timer shows a better one.
    pub(super) fn status_shown(&mut self) -> String {
        if self.alerts().is_some_and(|a| a.running().is_some()) { without_time(&self.status) } else { self.status.clone() }
    }
}

/// "Placing a clip (Claude) · 2 min · 5 steps done" without "2 min" (the brain writes "40 s", "2 min" or "1 h 05 min").
pub(super) fn without_time(status: &str) -> String {
    let is_time = |part: &str| {
        let words: Vec<&str> = part.split(' ').collect();
        words.len().is_multiple_of(2) && words.chunks(2).all(|w| w[0].parse::<u32>().is_ok() && matches!(w[1], "s" | "min" | "h"))
    };
    status.split(" · ").filter(|part| !is_time(part)).collect::<Vec<_>>().join(" · ")
}

/// Whether one of the app's windows has the keyboard and is not minimised. Without word of any window (a test), the
/// input's own focus.
pub(super) fn in_front(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        let known: Vec<bool> = i.raw.viewports.values().filter_map(|v| Some(v.focused? && v.minimized != Some(true))).collect();
        if known.is_empty() { i.raw.focused } else { known.contains(&true) }
    })
}

/// The command that runs a script, with the Python the launcher starts the brain with: the tools folder it names in
/// `ADZIM_TOOLS`, else the app's own `tools` or the one AI Suite's apps share beside them; its Python, else its uv. From
/// the PATH in a dev build and on the Mac.
fn python(script: &Path) -> Command {
    let mut c = if cfg!(windows) {
        let exe = std::env::current_exe().unwrap_or_default();
        let named = std::env::var_os("ADZIM_TOOLS").map(PathBuf::from);
        let tools: Vec<PathBuf> = named.into_iter().chain(exe.ancestors().skip(1).take(2).map(|d| d.join("tools"))).collect();
        python_in(&tools).unwrap_or_else(|| isolated("python"))
    } else {
        isolated("python3")
    };
    c.arg(script);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// The first of these tools folders that holds a Python (or the uv that fetches one).
fn python_in(tools: &[PathBuf]) -> Option<Command> {
    tools.iter().find_map(|t| {
        let (python, uv) = (t.join("python").join("python.exe"), t.join("uv.exe"));
        if python.is_file() {
            return Some(isolated(python));
        }
        uv.is_file().then(|| {
            let mut c = Command::new(uv);
            c.args(["run", "--quiet", "--no-project", "--python", "3.12", "--script"]);
            c
        })
    })
}

/// Python without the user's own packages, and no cache files inside the app (-B).
fn isolated(python: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(python);
    c.args(["-I", "-B"]);
    c
}

/// How often the timer is drawn while it runs.
pub(super) const TICK: Duration = Duration::from_secs(1);
