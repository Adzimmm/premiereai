//! The Agent's timer, its last words and the sound switch, in the real app on its control channel, as the brain uses it.

use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::agent_alert::Alerts;
use crate::control::ControlRequest;

struct Bench {
    h: Harness<'static, FilmcraftApp>,
    tx: Sender<ControlRequest>,
    /// The Agent's folder of this test: the sound choice is not the computer's own.
    dir: std::path::PathBuf,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Bench {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("premiereai-runs-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = channel();
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default()).with_control(rx);
        app.adzim.alerts = Some(Alerts::load(&dir));
        let mut b = Harness::builder().with_size(egui::vec2(1600.0, 980.0));
        if std::env::var_os("FILMCRAFT_UI_SHOTS").is_some() {
            b = b.wgpu().with_pixels_per_point(1.0);
        }
        let h = b.build_eframe(move |cc| {
            crate::framework::install_headless(&cc.egui_ctx);
            app
        });
        let mut b = Self { h, tx, dir };
        b.frames(4);
        b.ok("ui.panel.show", json!({"panel": "AdzimAi"}));
        b.frames(4);
        b
    }

    /// Frames as eframe runs them: the control channel's keys and clicks enter through `raw_input_hook`.
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            let ctx = self.h.ctx.clone();
            let mut raw = std::mem::take(self.h.input_mut());
            eframe::App::raw_input_hook(self.h.state_mut(), &ctx, &mut raw);
            *self.h.input_mut() = raw;
            self.h.step();
        }
    }

    fn ok(&mut self, method: &str, params: Value) -> Value {
        let (req, reply) = ControlRequest::new(method, params.clone());
        self.tx.send(req).unwrap();
        for _ in 0..600 {
            self.frames(1);
            if let Ok(v) = reply.try_recv() {
                assert_eq!(v["ok"], json!(true), "{method} {params}: {v}");
                return v["result"].clone();
            }
        }
        panic!("no reply to {method}");
    }

    fn send(&mut self, text: &str) {
        self.ok("ui.click", json!({"id": "adzim.input"}));
        self.frames(2);
        self.ok("ui.type", json!({"text": text}));
        self.frames(2);
        self.ok("ui.click", json!({"id": "adzim.send"}));
        self.frames(3);
    }

    /// The timer's words as drawn, if it is.
    fn timer(&mut self) -> Option<String> {
        self.frames(2);
        self.h.state().auto.find("adzim.timer").map(|e| e.label.clone())
    }

    fn shot(&mut self, name: &str) {
        if let Some(dir) = std::env::var_os("FILMCRAFT_UI_SHOTS") {
            self.frames(3);
            self.h.render().unwrap().save(std::path::Path::new(&dir).join(name)).unwrap();
        }
    }
}

#[test]
fn the_timer_runs_from_send_to_the_answer_and_says_how_it_ended() {
    let mut b = Bench::new("ends");
    assert_eq!(b.timer(), None, "no prompt yet");
    b.shot("before.png");
    for (n, (kind, words)) in
        [(None, "Done in"), (Some("done"), "Done in"), (Some("failed"), "Failed after"), (Some("question"), "Asked you after")].into_iter().enumerate()
    {
        b.send("potong");
        assert!(b.timer().is_some_and(|t| t.starts_with("Working for")), "it waits for the brain: {:?}", b.timer());
        assert_eq!(b.ok("adzim.inbox", json!({}))["messages"].as_array().map(Vec::len), Some(1));
        b.ok("adzim.status", json!({"busy": true, "line": "Placing a clip (Claude) · 2 min · 5 steps done"}));
        assert!(b.timer().is_some_and(|t| t.starts_with("Working for")));
        b.shot(&format!("running-{n}.png"));
        let mut reply = json!({"text": "Siap."});
        if let Some(kind) = kind {
            reply["outcome"] = json!({"id": n + 1, "kind": kind, "secs": 3.5});
        }
        b.ok("adzim.reply", reply);
        if kind.is_none() {
            std::thread::sleep(Duration::from_millis(1700)); // an older brain: idle for a while is the end
        }
        assert!(b.timer().is_some_and(|t| t.starts_with(words)), "{kind:?}: {:?}", b.timer());
        b.shot(&format!("ended-{n}.png"));
    }
}

#[test]
fn stop_ends_the_run_as_stopped_whatever_the_brain_says() {
    let mut b = Bench::new("stop");
    for outcome in [json!({"id": 1, "kind": "done"}), Value::Null] {
        b.send("potong");
        b.ok("adzim.inbox", json!({}));
        b.ok("adzim.status", json!({"busy": true, "line": "Thinking"}));
        b.frames(2);
        b.ok("ui.click", json!({"id": "adzim.stop"}));
        b.frames(2);
        b.ok("adzim.reply", json!({"text": "Dihentikan.", "outcome": outcome}));
        std::thread::sleep(Duration::from_millis(1700));
        assert!(b.timer().is_some_and(|t| t.starts_with("Stopped after")), "{:?}", b.timer());
    }
}

/// Work the editor did not ask the Agent for (a usage check, a transcript) has no timer.
#[test]
fn background_work_starts_no_timer() {
    let mut b = Bench::new("background");
    b.ok("adzim.status", json!({"busy": true, "line": "Refreshing usage…"}));
    b.ok("adzim.task", json!({"label": "Transcribing", "pct": 0.4}));
    assert_eq!(b.timer(), None);
    b.ok("adzim.status", json!({"busy": false, "line": ""}));
    std::thread::sleep(Duration::from_millis(1700));
    assert_eq!(b.timer(), None);
}

#[test]
fn an_outcome_that_is_none_costs_no_answer_and_the_result_says_so() {
    let mut b = Bench::new("invalid");
    b.send("potong");
    b.ok("adzim.inbox", json!({}));
    let bad = [json!("done"), json!({"kind": "done"}), json!({"id": 1, "kind": "maybe"}), json!({"id": 1, "kind": "done", "secs": -2})];
    for o in &bad {
        assert!(b.ok("adzim.status", json!({"busy": true, "outcome": o}))["outcomeIgnored"].is_string(), "{o}");
    }
    let before = b.h.state().adzim.lines.len();
    let r = b.ok("adzim.reply", json!({"text": "Siap.", "outcome": bad[2]}));
    assert!(r["id"].is_number() && r["outcomeIgnored"].is_string(), "{r}");
    assert_eq!(b.h.state().adzim.lines.len(), before + 1);
}

/// A brain started again in the middle of a job loads the chat: the job is lost, and the timer does not run for ever.
#[test]
fn a_job_lost_with_its_brain_has_failed() {
    let mut b = Bench::new("lost");
    b.send("potong");
    b.ok("adzim.load", json!({"messages": []}));
    assert!(b.timer().is_some_and(|t| t.starts_with("Working for")), "not taken yet: the brain that connects will answer");
    b.ok("adzim.inbox", json!({}));
    b.ok("adzim.load", json!({"messages": []}));
    assert!(b.timer().is_some_and(|t| t.starts_with("Failed after")), "{:?}", b.timer());
}

#[test]
fn the_sound_button_is_remembered_and_leaves_the_keys_with_the_chat_box() {
    let mut b = Bench::new("sound");
    let tool = b.h.state().ui.tool;
    for on in [false, true, false] {
        b.ok("ui.click", json!({"id": "adzim.sound"}));
        b.frames(4);
        assert_eq!(Alerts::load(&b.dir).sound_on, on);
        // C is the Razor
        b.ok("ui.key", json!({"key": "C"}));
        b.frames(3);
        assert_eq!(b.h.state().ui.tool, tool, "the key went to the chat box");
        assert!(!b.h.state().adzim.menu_open, "the rest of the mark opens the menu, not this");
    }
    let of = |b: &Bench, id: &str| b.h.state().auto.find(id).map(|e| e.label.clone());
    assert_eq!(of(&b, "adzim.sound").as_deref(), Some("Agent sound: off"));
    b.shot("sound-off.png");
    b.ok("ui.click", json!({"id": "adzim.menu"}));
    b.frames(3);
    assert!(b.h.state().adzim.menu_open && !Alerts::load(&b.dir).sound_on);
}

/// The way in on a new computer, as the brain tells it: only a wait for the browser can be started over.
#[test]
fn a_waiting_sign_in_can_be_started_over_but_not_an_install() {
    use egui_kittest::kittest::Queryable;
    let mut b = Bench::new("login");
    for (n, (state, detail, again)) in [
        ("out", "Claude Code is not on this computer yet. Logging in installs it first.", false),
        ("waiting", "Installing Claude Code (about 300 MB, the first time only)…", false),
        ("waiting", "Press Authorize in your browser. This signs in by itself.", true),
        ("waiting", "Signed in. Checking that Claude answers…", false),
    ]
    .into_iter()
    .enumerate()
    {
        b.h.state_mut().adzim.login_read = f64::MAX; // this test is the brain: login.json is not looked at
        b.h.state_mut().adzim.logins[0] = super::SignIn { state: state.into(), detail: detail.into() };
        b.frames(3);
        b.shot(&format!("login-{n}.png"));
        assert!(b.h.query_by_label(detail).is_some(), "{detail}");
        assert_eq!(b.h.query_by_label("Cancel").is_some(), state == "waiting", "{detail}");
        assert_eq!(b.h.query_by_label("Open the sign-in page again").is_some(), again, "{detail}");
    }
}

/// A minimised window runs the app's logic and draws nothing: the end is noticed there, and the window is not in front.
#[test]
fn a_run_ends_while_the_window_is_minimised() {
    let mut b = Bench::new("minimised");
    b.send("potong");
    b.ok("adzim.inbox", json!({}));
    b.frames(2);
    let (req, _reply) = ControlRequest::new("adzim.reply", json!({"text": "Siap.", "outcome": {"id": 1, "kind": "done"}}));
    b.tx.send(req).unwrap();
    let mut raw = egui::RawInput { focused: true, ..Default::default() };
    raw.viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { focused: Some(true), minimized: Some(true), ..Default::default() });
    let ctx = b.h.ctx.clone();
    let mut front = true;
    let _ = ctx.run_logic(&raw, |ctx| {
        b.h.state_mut().logic_inner(ctx);
        front = super::runs::in_front(ctx);
    });
    assert!(b.h.state().adzim.alerts.as_ref().is_some_and(|a| a.last().is_some()) && !front);
}

#[test]
fn the_progress_line_leaves_the_time_to_the_timer() {
    for (line, shown) in [
        ("Placing a clip (Claude) · 40 s · 1 step done", "Placing a clip (Claude) · 1 step done"),
        ("Placing a clip (Claude) · 1 h 05 min · 12 steps done", "Placing a clip (Claude) · 12 steps done"),
        ("Agent is thinking (Claude · opus · high)", "Agent is thinking (Claude · opus · high)"),
        ("Trim to 5 s", "Trim to 5 s"),
    ] {
        assert_eq!(super::runs::without_time(line), shown);
    }
}

/// `agent_alert.rs` is adzim-agent's `alert.rs`. Line ends are git's (a Windows checkout may have CRLF).
#[test]
fn the_alerts_are_the_same_file_as_the_other_apps() {
    let theirs = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../adzim-agent/src/alert.rs");
    let Ok(theirs) = std::fs::read_to_string(theirs) else {
        eprintln!("skipped: no adzim-agent beside this repository");
        return;
    };
    let same = include_str!("../../agent_alert.rs").replace("\r\n", "\n") == theirs.replace("\r\n", "\n");
    assert!(same, "copy adzim-agent/src/alert.rs over crates/ui-egui/src/agent_alert.rs");
}
