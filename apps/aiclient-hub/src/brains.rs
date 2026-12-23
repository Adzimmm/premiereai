//! The strip under the title bar that always says how Claude and ChatGPT stand on this computer: not installed, signed
//! out, or signed in and as whom. Every app uses the same two.

use egui::{Align, CornerRadius, FontId, Layout, RichText, vec2};

use crate::login::CLAUDE_SIZE;
use crate::platform::{MAC, open as open_url};
use crate::update::{self, Progress};
use crate::{
    BG, Brain, CARD, Clicks, Color32, DIM, ERR, Hub, LINE, Look, NO_CODEX, PAD, SOFT, SignIn, TEXT, VIOLET, across, btn, caps, megabytes, named_text_btn,
    title_font,
};

const ROW_H: f32 = 50.0;
/// From this width on the two are side by side.
const WIDE: f32 = 760.0;
/// Where the Mac's owner gets Codex.
const CODEX_PAGE: &str = "https://github.com/openai/codex#readme";

/// How Codex, which ChatGPT needs, can come to this computer.
enum Codex {
    /// Its download, with the tools the apps share.
    Get(u64),
    /// Under way: how far, and whether Cancel here stops it (it may come with an app).
    Coming {
        text: String,
        part: f32,
        own: bool,
    },
    Waiting,
    /// From its maker's page.
    Page,
    Not(String),
}

impl Hub {
    pub fn brains_height(&self, width: f32) -> f32 {
        let rows = if width >= WIDE { 1.0 } else { 2.0 };
        // a question, or what to do in the browser, comes under the two, which stay to be seen
        ROW_H * if self.accounts.confirm.is_some() || self.in_browser().is_some() { rows + 1.0 } else { rows }
    }

    /// The one whose sign-in page is open in the browser.
    fn in_browser(&self) -> Option<Brain> {
        self.accounts.login.as_ref().filter(|l| l.view().waiting).map(|l| l.brain)
    }

    /// Drawn outside what scrolls, so it is always there.
    pub fn brains(&mut self, ui: &mut egui::Ui, r: egui::Rect, clicks: &mut Clicks) {
        ui.painter().rect_filled(r, CornerRadius::ZERO, CARD);
        ui.painter().hline(r.x_range(), r.bottom(), egui::Stroke::new(1.0, LINE));
        let mut all = r.shrink2(vec2(PAD, 0.0));
        if let Some(b) = self.accounts.confirm {
            let ask = egui::Rect::from_min_max(egui::pos2(all.left(), all.bottom() - ROW_H), all.max);
            ui.painter().hline(r.x_range(), ask.top(), egui::Stroke::new(1.0, LINE));
            across(ui, ask, "sign-out", |ui| self.confirm_sign_out(ui, b, clicks));
            all.max.y = ask.top();
        }
        // (the strip was measured before this frame: a page that opened since waits for the next)
        let browser = self.in_browser().filter(|_| self.accounts.confirm.is_none() && r.height() >= self.brains_height(r.width()));
        let (wide, line) = (r.width() >= WIDE, egui::Stroke::new(1.0, LINE));
        let half = (all.width() - 40.0) / 2.0;
        let mut top = all.top();
        for (i, b) in [Brain::Claude, Brain::ChatGpt].into_iter().enumerate() {
            let row = if wide {
                egui::Rect::from_min_size(all.min + vec2(i as f32 * (half + 40.0), 0.0), vec2(half, ROW_H))
            } else {
                egui::Rect::from_min_size(egui::pos2(all.left(), top), vec2(all.width(), ROW_H))
            };
            if i > 0 {
                if wide {
                    ui.painter().vline(row.left() - 20.0, all.y_range(), line)
                } else {
                    ui.painter().hline(r.x_range(), row.top(), line)
                };
            }
            across(ui, row, ("brain", i), |ui| self.brain_row(ui, row, b, clicks));
            top = row.bottom();
            if browser == Some(b) {
                let under = row.translate(vec2(0.0, ROW_H));
                across(ui, under, "in-browser", |ui| in_browser(ui, b, clicks));
                top = under.bottom();
            }
        }
    }

    fn confirm_sign_out(&mut self, ui: &mut egui::Ui, b: Brain, clicks: &mut Clicks) {
        let n = b.name();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if btn(ui, "Cancel", Look::Line, 0.0, &format!("Cancel signing out of {n}")).clicked() {
                self.accounts.confirm = None;
            }
            if btn(ui, "Sign out", Look::White, 0.0, &format!("Sign out of {n}, for every app on this computer")).clicked() {
                clicks.sign_out = Some(b);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let text = format!("Sign out of {n}? It is for every app on this computer.");
                ui.add(egui::Label::new(RichText::new(text).font(FontId::proportional(13.5)).color(TEXT)).wrap());
            });
        });
    }

    /// One of the two: a sign, its name and state in words, a line about it, and the button that fits.
    fn brain_row(&self, ui: &mut egui::Ui, row: egui::Rect, b: Brain, clicks: &mut Clicks) {
        let a = &self.accounts;
        let s = a.status(b);
        // one sign-in at a time, and none with a Codex that is being replaced
        let idle = a.login.is_none() && a.signing_out.is_none() && !(b == Brain::ChatGpt && self.tools_busy());
        let codex = (b == Brain::ChatGpt && s == SignIn::Missing).then(|| self.codex());
        let login = self.accounts.login.as_ref().filter(|l| l.brain == b);
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if login.is_some() {
                clicks.cancel_sign_in |= btn(ui, "Cancel", Look::Line, 0.0, &format!("Cancel signing in to {}", b.name())).clicked();
            } else if let Some(c) = &codex {
                codex_button(ui, c, clicks);
            } else if idle && s == SignIn::Missing {
                if btn(ui, "Install", Look::Install, 0.0, &format!("Install Claude Code, about {CLAUDE_SIZE}, then sign in to Claude")).clicked() {
                    clicks.sign_in = Some((b, false));
                }
            } else if idle && s == SignIn::Out {
                if btn(ui, "Sign in", Look::White, 0.0, &format!("Sign in to {}", b.name())).clicked() {
                    clicks.sign_in = Some((b, false));
                }
            } else if idle && s == SignIn::In {
                if self.accounts.confirm != Some(b) {
                    let name = format!("Sign out of {}", b.name());
                    if named_text_btn(ui, "Sign out", &name).on_hover_text(format!("{name}, for every app on this computer")).clicked() {
                        clicks.ask_sign_out = Some(b);
                    }
                    ui.add_space(6.0);
                }
                let tip = format!("Ask {} for one word, to see that it works in the apps", b.name());
                if named_text_btn(ui, "Test", &format!("Test {}", b.name())).on_hover_text(tip).clicked() {
                    clicks.sign_in = Some((b, true));
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                sign(ui, s);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add_space(8.0);
                    let (word, color) = s.label();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(b.name()).font(title_font(14.5)).color(TEXT));
                        let resp = ui.label(caps(word, color));
                        // said when it changes: it may be an app that signed in or out
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{}: {word}", b.name())));
                        ui.ctx().accesskit_node_builder(resp.id, |n| n.set_live(egui::accesskit::Live::Polite));
                    });
                    let (line, color) = self.brain_line(b, codex.as_ref());
                    let text = RichText::new(&line).font(FontId::proportional(12.0)).color(color);
                    ui.add(egui::Label::new(text).truncate());
                });
            });
        });
        if let Some(Codex::Coming { part, .. }) = codex {
            let bar = egui::Rect::from_min_max(egui::pos2(row.left(), row.bottom() - 4.0), egui::pos2(row.right(), row.bottom() - 1.0));
            ui.painter().rect_filled(bar, CornerRadius::same(1), LINE);
            ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, vec2(bar.width() * part.clamp(0.0, 1.0), bar.height())), CornerRadius::same(1), VIOLET);
        }
    }

    /// The line under a brain's name.
    fn brain_line(&self, b: Brain, codex: Option<&Codex>) -> (String, Color32) {
        let a = &self.accounts;
        let s = a.status(b);
        if let Some(l) = a.login.as_ref().filter(|l| l.brain == b) {
            return (l.view().step, SOFT);
        }
        if let Some((_, why)) = a.failed.as_ref().filter(|(f, _)| *f == b) {
            return (why.clone(), ERR);
        }
        let failed = self.updates.failed.get(update::TOOLS);
        let other = a.login.as_ref().map(|l| l.brain.name());
        let line = match (s, codex) {
            (SignIn::In, _) => a.who[b as usize].clone(),
            (SignIn::Out, _) if b == Brain::ChatGpt && self.tools_busy() => "Its tools are being updated. Then you can sign in.".into(),
            (SignIn::Out, _) | (SignIn::Missing, None) if other.is_some() => format!("Next: finish or cancel the {} sign-in first.", other.unwrap_or_default()),
            (SignIn::Out, _) => "Sign in once, for every app.".into(),
            (SignIn::Unknown, _) => "Could not be checked. It is tried again by itself.".into(),
            (SignIn::Checking, _) => String::new(),
            (SignIn::Missing, Some(Codex::Coming { text, .. })) => text.clone(),
            (SignIn::Missing, Some(Codex::Waiting)) => "Waiting for its turn…".into(),
            (SignIn::Missing, Some(_)) if failed.is_some() => return (failed.cloned().unwrap_or_default(), ERR),
            (SignIn::Missing, Some(Codex::Get(size))) => format!("ChatGPT needs Codex: {} to download.", megabytes(*size)),
            (SignIn::Missing, Some(Codex::Page)) => NO_CODEX.into(),
            (SignIn::Missing, Some(Codex::Not(why))) => why.clone(),
            (SignIn::Missing, None) => format!("One click: about {CLAUDE_SIZE}, then you sign in."),
        };
        (line, DIM)
    }

    fn codex(&self) -> Codex {
        if MAC {
            return Codex::Page;
        }
        let up = &self.updates;
        if let Some((u, job)) = up.job.as_ref().filter(|(u, _)| u.name == update::TOOLS || u.brings_tools()) {
            let own = u.name == update::TOOLS;
            let (text, part) = progress_text(&job.progress());
            return Codex::Coming { text: if own { text } else { format!("Comes with {}. {text}", self.title(&u.name)) }, part, own };
        }
        if up.has(update::TOOLS) {
            return Codex::Waiting;
        }
        match self.tools_offer() {
            Some(u) => Codex::Get(u.size),
            None if up.rx.is_some() => Codex::Not("ChatGPT needs Codex. Loading the app list…".into()),
            None if self.accounts.rx.is_some() => Codex::Not("ChatGPT needs Codex. Looking for it…".into()),
            None if up.problem.as_deref() == Some(update::OFFLINE) => Codex::Not("No internet. Connect, and Install comes here by itself.".into()),
            None if up.list.is_none() => Codex::Not("Press Retry at the app list below, then install it here.".into()),
            None => Codex::Not("ChatGPT needs Codex, which is not in the app list now.".into()),
        }
    }

    /// The tools the apps share, which hold Codex: not here yet, or here without it.
    pub fn tools_offer(&self) -> Option<update::Update> {
        let up = &self.updates;
        let missing = self.accounts.chatgpt == SignIn::Missing && self.accounts.rx.is_none();
        up.of(update::TOOLS).cloned().or_else(|| up.list.as_ref().filter(|_| missing)?.tools_again(&self.root, env!("CARGO_PKG_VERSION")))
    }
}

/// What to do while the sign-in page is open, under the brain it is for.
fn in_browser(ui: &mut egui::Ui, b: Brain, clicks: &mut Clicks) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let tip = "Opens a new page in your browser. Close the one before it.";
        clicks.page_again |= btn(ui, "Open page again", Look::Line, 0.0, &format!("Open page again, to sign in to {}", b.name())).on_hover_text(tip).clicked();
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let text = match b {
                Brain::Claude => "Press Authorize in your browser. It signs in by itself.",
                Brain::ChatGpt => "Sign in in your browser and allow it. The rest goes by itself.",
            };
            let resp = ui.add(egui::Label::new(RichText::new(text).font(FontId::proportional(13.5)).color(TEXT)).wrap());
            ui.ctx().accesskit_node_builder(resp.id, |n| n.set_live(egui::accesskit::Live::Polite));
        });
    });
}

fn codex_button(ui: &mut egui::Ui, codex: &Codex, clicks: &mut Clicks) {
    match codex {
        Codex::Get(size) => {
            let name = format!("Install Codex, for ChatGPT: {} to download", megabytes(*size));
            let tip = "Codex comes with the tools the Agent uses in every app. No app is installed with it.";
            if btn(ui, "Install", Look::Install, 0.0, &name).on_hover_text(tip).clicked() {
                clicks.update = Some(update::TOOLS.into());
            }
        }
        Codex::Coming { own: true, .. } => clicks.cancel_update |= btn(ui, "Cancel", Look::Line, 0.0, "Cancel installing Codex").clicked(),
        Codex::Waiting => {
            if btn(ui, "Cancel", Look::Line, 0.0, "Cancel installing Codex").clicked() {
                clicks.cancel_waiting = Some(update::TOOLS.into());
            }
        }
        Codex::Page => {
            if btn(ui, "Get Codex", Look::Line, 0.0, "Get Codex from its page").clicked() {
                open_url(CODEX_PAGE);
            }
        }
        Codex::Coming { .. } | Codex::Not(_) => {}
    }
}

/// A shape for each state, beside its words: a tick, a ring, a line, or the wheel that turns.
fn sign(ui: &mut egui::Ui, s: SignIn) {
    if s == SignIn::Checking {
        ui.add(egui::Spinner::new().size(16.0).color(DIM));
        return;
    }
    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
    let (p, k, color) = (ui.painter(), r.center(), s.label().1);
    let line = egui::Stroke::new(1.8, if s == SignIn::In { BG } else { color });
    if s == SignIn::In {
        p.circle_filled(k, 8.0, color);
        p.line(vec![k + vec2(-3.5, 0.3), k + vec2(-1.0, 2.8), k + vec2(3.6, -2.4)], line);
        return;
    }
    p.circle_stroke(k, 7.2, egui::Stroke::new(1.6, color));
    match s {
        SignIn::Missing => {
            p.line_segment([k + vec2(-3.0, 0.0), k + vec2(3.0, 0.0)], line);
        }
        SignIn::Unknown => {
            p.line_segment([k + vec2(0.0, -4.0), k + vec2(0.0, 0.8)], line);
            p.circle_filled(k + vec2(0.0, 3.4), 1.1, color);
        }
        _ => {}
    }
}

/// What an install is doing, and how far it is (0 to 1).
pub fn progress_text(p: &Progress) -> (String, f32) {
    let part = |done: u64, total: u64| done as f32 / total.max(1) as f32;
    match p {
        Progress::Downloading { done, total } => {
            let part = part(*done, *total);
            (format!("{:.0}%: {} of {}", part * 100.0, done / 1_000_000, megabytes(*total)), part)
        }
        Progress::Waiting { done, total } => ("Waiting for the internet…".into(), part(*done, *total)),
        Progress::Verifying => ("Checking the download…".into(), 1.0),
        Progress::Installing => ("Installing…".into(), 1.0),
        Progress::Done | Progress::Failed(_) => (String::new(), 1.0),
    }
}
