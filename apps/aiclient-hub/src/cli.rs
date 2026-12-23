//! What AI Suite does without its window, for scripts and tests. Exit code 0 when it worked.
//!
//! - `--list`: one line for each app: name, installed or not, version, bytes to download;
//! - `--install <App>`: installs the app, or updates it when a newer one is out (0 too when there is nothing to do).
//!   `"AI Suite"` is AI Suite itself: its setup goes on after this, and opens the new one;
//! - `--uninstall <App>`, `--uninstall-all`: removes the app, or every app, without asking; projects and settings
//!   stay, and it says where files that were in an app's folder are now;
//! - `--install-claude`: Claude Code on a computer that has none (the setup runs it).

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::catalog::{self, Catalog, News};
use crate::login::install_claude;
use crate::update::{self, Progress, Source};
use crate::{remove, runs, tool_path};

/// Runs what the command line asks for; None when it asks for the window.
pub fn run(root: &Path) -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let end = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        // with nothing else installed: Claude Code has an installer of its own
        ["--install-claude", ..] => {
            if runs(&tool_path(None, &[], "claude")) {
                Ok(String::new())
            } else {
                install_claude(&Arc::default()).map(|_| String::new())
            }
        }
        ["--list"] => list(root).map(|c| lines(root, &c)),
        ["--install", name] => install(root, name),
        ["--uninstall", name] => remove::uninstall_here(root, name).map(|note| format!("{name} is uninstalled. {note}").trim_end().to_string()),
        ["--uninstall-all"] => uninstall_all(root),
        _ => return None,
    };
    let (text, code) = match end {
        Ok(t) => (t, 0),
        Err(e) => (e, 1),
    };
    // (a window's program has no console of its own: this reaches a script that reads its output)
    let _ = writeln!(std::io::stdout(), "{text}");
    Some(code)
}

/// GitHub's list, or the saved one without the internet.
fn list(root: &Path) -> Result<Catalog, String> {
    let mut found = Err(update::OFFLINE.to_string());
    catalog::look(root, catalog::data_dir().as_deref(), &Source::github(), &mut |news| match news {
        News::Saved(c) | News::List(Ok(c)) => found = Ok(c),
        News::List(Err(e)) if found.is_err() => found = Err(e),
        News::List(Err(_)) | News::Icon => {}
    });
    found
}

fn lines(root: &Path, list: &Catalog) -> String {
    let offers = list.offers(root, env!("CARGO_PKG_VERSION"));
    let line = |p: &update::Package| {
        let offer = offers.iter().find(|o| o.name == p.name);
        let state = match offer {
            Some(o) if o.fresh => "not installed",
            Some(_) => "update ready",
            None if !p.runs_here && update::installed(root, &p.name).is_none() => "not for this Mac",
            None => "installed",
        };
        format!("{}\t{state}\t{}\t{}", p.name, p.version, offer.map_or(0, |o| o.size))
    };
    list.apps().map(line).collect::<Vec<_>>().join("\n")
}

fn install(root: &Path, name: &str) -> Result<String, String> {
    let list = list(root)?;
    let Some(offer) = list.offers(root, env!("CARGO_PKG_VERSION")).into_iter().find(|o| o.name == name) else {
        return if name == update::SUITE || update::installed(root, name).is_some() {
            Ok(format!("{name} is up to date."))
        } else if list.apps().any(|p| p.name == name && !p.runs_here) {
            Err(format!("{}: {name}.", update::NOT_THIS_MAC))
        } else {
            Err(format!("There is no app named {name}."))
        };
    };
    let version = offer.version.clone();
    let job = update::start(root.to_path_buf(), offer);
    loop {
        match job.progress() {
            Progress::Done if name == update::SUITE => {
                return update::run_setup(root, &version).map(|()| format!("The setup of AI Suite {version} is running."));
            }
            Progress::Done => return Ok(format!("{name} is installed. {}", job.note()).trim_end().to_string()),
            Progress::Failed(e) => return Err(e),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Every app, also one a setup made before it does not know.
fn uninstall_all(root: &Path) -> Result<String, String> {
    let (mut said, mut failed) = (Vec::new(), Vec::new());
    for name in remove::removable(root) {
        match remove::uninstall_here(root, &name) {
            Ok(note) if note.is_empty() => {}
            Ok(note) => said.push(format!("{name}: {note}")),
            Err(why) => failed.push(why),
        }
    }
    let all = failed.is_empty();
    said.extend(if all { vec!["Every app is uninstalled.".to_string()] } else { failed });
    if all { Ok(said.join("\n")) } else { Err(said.join("\n")) }
}
