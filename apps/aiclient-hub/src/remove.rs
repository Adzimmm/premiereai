//! Uninstalls one app: its folder in the suite's, its shortcut and its notifications' key, nothing else. Its settings (`%APPDATA%\<App>`), the
//! user's projects and files, and the tools the other apps share stay. On the Mac: the `.app`, and nothing in ~/Library.
//!
//! The folder is renamed away in one step, then deleted: a crash before the rename leaves the whole app, and one after it
//! leaves only what the next check deletes (`update::tidy`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use crate::{keep, platform, shortcut, update};

/// Uninstalls `<root>\<name>` (on the Mac `<name>.app`) in a thread.
pub fn start(root: &Path, name: &str) -> Receiver<Result<String, String>> {
    let (tx, rx) = channel();
    let (root, name) = (root.to_path_buf(), name.to_string());
    let failed = tx.clone();
    let job = move || {
        let _ = tx.send(uninstall_here(&root, &name));
    };
    if std::thread::Builder::new().name("hub-uninstall".into()).spawn(job).is_err() {
        let _ = failed.send(Err("Could not start uninstalling.".into()));
    }
    rx
}

/// [`uninstall`], with what the app has in this user's Windows: its shortcut, and its notifications' name and picture.
pub fn uninstall_here(root: &Path, name: &str) -> Result<String, String> {
    let note = uninstall(root, name, shortcut::menu().as_deref(), platform::home().as_deref())?;
    platform::forget_notifications(name);
    Ok(note)
}

/// Files of the user in its folder go to `home` first (keep.rs). Answers "", or where they are.
pub fn uninstall(root: &Path, name: &str, menu: Option<&Path>, home: Option<&Path>) -> Result<String, String> {
    let app = app_folder(root, name)?;
    let _lock = match update::try_lock(root) {
        Ok(Some(lock)) => lock,
        Ok(None) => return Err("Another install or update is under way. Try again when it is done.".into()),
        Err(_) => return Err(update::no_write()),
    };
    update::tidy(root);
    let dir = update::updates_dir(root);
    update::refuse_running(root, name)?;
    let links = menu.map(|m| shortcut::of(m, root, name)).unwrap_or_default();
    // what an older update left there would be put back as the app
    if dir.join(format!("old-{name}")).exists() {
        return Err(update::close_first(name));
    }
    let kept = keep::put_away(root, name, home)?;
    let note = kept.note();
    if let Err(e) = update::throw_away(&dir, name, &app) {
        kept.undo();
        return Err(update::held(name, &e));
    }
    keep::forget_list(root, name);
    for link in links {
        let _ = fs::remove_file(link);
    }
    Ok(note)
}

/// The app's own folder: right inside `root`, a real folder and not a link to one, with that app's `build.json`.
fn app_folder(root: &Path, name: &str) -> Result<PathBuf, String> {
    let app = platform::app_dir(root, name);
    let reserved = [update::TOOLS, update::SUITE].iter().any(|r| r.eq_ignore_ascii_case(name));
    let real = fs::symlink_metadata(&app).is_ok_and(|m| m.is_dir() && !m.is_symlink());
    let inside = || fs::canonicalize(&app).is_ok_and(|a| fs::canonicalize(root).is_ok_and(|r| a.parent() == Some(r.as_path())));
    if update::valid_name(name) && !reserved && real && inside() && update::installed(root, name).is_some() {
        Ok(app)
    } else {
        Err(format!("{} is not an app AI Suite can uninstall.", if update::valid_name(name) { name } else { "This" }))
    }
}

/// The apps in `root` that [`uninstall`] takes.
pub fn removable(root: &Path) -> Vec<String> {
    let names = fs::read_dir(root).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
    names.filter_map(|n| platform::app_name(&n).map(str::to_string)).filter(|n| app_folder(root, n).is_ok()).collect()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::process::Command;

    struct Suite(PathBuf);

    impl Suite {
        fn new(test: &str) -> Self {
            let s = Self(std::env::temp_dir().join(format!("hub remove {test} {}", std::process::id())));
            let _ = fs::remove_dir_all(&s.0);
            for name in ["WordAI", "GridAI"] {
                s.write(&format!("suite/{name}/adzim/build.json"), &format!(r#"{{"app_name": "{name}", "version": "1", "commit": "1", "built": "x"}}"#));
                s.write(&format!("suite/{name}/{name}.exe"), "exe");
            }
            s.write("suite/tools/uv.exe", "tool");
            s
        }

        fn write(&self, path: &str, text: &str) -> PathBuf {
            let p = path.split('/').fold(self.0.clone(), |at, part| at.join(part));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, text).unwrap();
            p
        }

        fn root(&self) -> PathBuf {
            self.0.join("suite")
        }
    }

    impl Drop for Suite {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn junction(link: &Path, to: &Path) {
        let mut c = platform::powershell("New-Item -ItemType Junction -Path $env:L -Target $env:T");
        assert!(c.env("L", link).env("T", to).stdout(std::process::Stdio::null()).status().unwrap().success() && link.exists());
    }

    #[test]
    fn only_the_app_goes_and_what_it_links_to_stays() {
        let s = Suite::new("one");
        let mine = s.write("documents/letter.docx", "mine");
        junction(&s.root().join("WordAI").join("linked"), &s.0.join("documents"));
        let menu = s.0.join("menu");
        assert!(shortcut::make(&menu, &s.root(), "WordAI") && shortcut::make(&menu, &s.root(), "GridAI"));
        uninstall(&s.root(), "WordAI", Some(&menu), None).unwrap();
        assert!(!s.root().join("WordAI").exists() && !link_of(&menu, "WordAI").exists());
        assert!(s.root().join("GridAI").join("GridAI.exe").exists() && link_of(&menu, "GridAI").exists());
        assert!(s.root().join("tools").join("uv.exe").exists() && mine.exists());
        let left: Vec<_> = fs::read_dir(update::updates_dir(&s.root())).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["lock"]);
        assert_eq!(removable(&s.root()), ["GridAI"]);
    }

    fn link_of(menu: &Path, name: &str) -> PathBuf {
        menu.join(format!("{name}.lnk"))
    }

    #[test]
    fn another_copys_shortcut_stays() {
        let (s, other) = (Suite::new("ours"), Suite::new("other"));
        let menu = s.0.join("menu");
        assert!(shortcut::make(&menu, &other.root(), "WordAI"));
        let theirs = fs::read(link_of(&menu, "WordAI")).unwrap();
        // the suite's own gets another name, once
        assert!(shortcut::make(&menu, &s.root(), "WordAI") && shortcut::make(&menu, &s.root(), "WordAI"));
        assert_eq!(fs::read(link_of(&menu, "WordAI")).unwrap(), theirs);
        assert_eq!(fs::read_dir(&menu).unwrap().count(), 2);
        uninstall(&s.root(), "WordAI", Some(&menu), None).unwrap();
        // only theirs is left, also when their program is gone (a drive that is not there)
        assert_eq!(fs::read_dir(&menu).unwrap().count(), 1);
        assert_eq!(fs::read(link_of(&menu, "WordAI")).unwrap(), theirs);
        fs::remove_dir_all(other.root().join("WordAI")).unwrap();
        s.write("suite/WordAI/WordAI.exe", "again");
        assert!(shortcut::make(&menu, &s.root(), "WordAI"));
        assert_eq!(fs::read(link_of(&menu, "WordAI")).unwrap(), theirs);
    }

    #[test]
    fn a_link_or_anything_but_an_app_is_refused() {
        let s = Suite::new("refused");
        let outside = s.write("elsewhere/PhotoAI/adzim/build.json", r#"{"app_name": "PhotoAI", "version": "1", "commit": "1", "built": "x"}"#);
        junction(&s.root().join("PhotoAI"), &s.0.join("elsewhere").join("PhotoAI"));
        s.write("suite/Notes/mine.txt", "mine");
        // someone else's build.json
        s.write("suite/CopyAI/adzim/build.json", r#"{"app_name": "WordAI", "version": "1", "commit": "1", "built": "x"}"#);
        for name in ["PhotoAI", "Notes", "CopyAI", "tools", "Tools", "AI Suite", "NoSuch", "", ".", "..", "../suite/WordAI", "WordAI/adzim", "WordAI\\", "C:\\"]
        {
            assert!(uninstall(&s.root(), name, None, None).is_err(), "{name:?}");
        }
        assert!(outside.exists() && s.root().join("PhotoAI").exists() && s.root().join("Notes").join("mine.txt").exists());
        assert!(s.root().join("WordAI").exists() && s.root().join("tools").exists());
    }

    #[test]
    fn a_running_app_is_not_uninstalled() {
        let s = Suite::new("running");
        let exe = s.root().join("WordAI").join("WordAI.exe");
        let ping = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("PING.EXE");
        fs::copy(ping, &exe).unwrap();
        let mut app = Command::new(&exe).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let refused = uninstall(&s.root(), "WordAI", None, None);
        app.kill().unwrap();
        app.wait().unwrap();
        assert_eq!(refused, Err(update::close_first("WordAI")));
        assert!(exe.exists() && s.root().join("WordAI").join("adzim").join("build.json").exists());
        uninstall(&s.root(), "WordAI", None, None).unwrap();
    }

    #[test]
    fn a_crash_while_deleting_is_finished_by_the_next_check() {
        let s = Suite::new("crash");
        let dir = update::updates_dir(&s.root());
        fs::create_dir_all(&dir).unwrap();
        fs::rename(s.root().join("WordAI"), dir.join("trash-WordAI-0")).unwrap();
        update::repair(&s.root());
        assert!(!dir.join("trash-WordAI-0").exists() && !s.root().join("WordAI").exists());
    }
}
