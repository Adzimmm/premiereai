//! The user's own files in an app's folder. An update puts a new folder in the place of the old one, and an uninstall
//! deletes it, so first whatever did not come with the app goes to `~/Adzim/<App>/From the app folder <date>`, where the
//! Agent puts finished files too.
//!
//! What came with an app is in a list written with each install (`.updates\files-<App>.json`: the commit, and each file
//! with its size). An app from the 0.23 setup has none: there the files' times tell.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::platform::{self, MAC};
use crate::update;

/// How much later than its app's `build.json` a file is made or changed when it is not the app's.
const LATER: Duration = Duration::from_secs(5 * 60);

/// Files put away, while their originals are still in the app's folder.
#[derive(Debug, Default)]
pub struct Kept {
    /// Where they are; None when there were none.
    pub to: Option<PathBuf>,
    made: Vec<PathBuf>,
}

impl Kept {
    /// Takes them away again: the app's folder stays, with the originals.
    pub fn undo(self) {
        let Some(top) = self.to else { return };
        for f in &self.made {
            let _ = fs::remove_file(f);
        }
        remove_empty(&top);
    }

    /// "", or what to tell the user.
    pub fn note(&self) -> String {
        self.to.as_ref().map(|to| format!("Files of yours were in its folder. They are now in {}", to.display())).unwrap_or_default()
    }
}

/// Deletes the folder and those in it, as far as there is no file in them.
fn remove_empty(dir: &Path) {
    for sub in fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
        remove_empty(&sub.path());
    }
    let _ = fs::remove_dir(dir);
}

/// Puts a copy of each of the user's files in the app `name`'s folder into `home`. The app's folder is not changed. When
/// one can't be put away, none is, and the error is for the user.
pub fn put_away(root: &Path, name: &str, home: Option<&Path>) -> Result<Kept, String> {
    let app = platform::app_dir(root, name);
    if !app.is_dir() {
        return Ok(Kept::default());
    }
    let stopped = |to: &Path| {
        let (from, to) = (app.display(), to.display());
        format!(
            "{name} has files of yours in its folder ({from}), and they could not be moved to {to}. Nothing was changed. Free some disk space, or move them yourself."
        )
    };
    let mine = users_files(root, name, &app).map_err(|_| format!("Could not look for files of yours in {}. Nothing was changed.", app.display()))?;
    if mine.is_empty() {
        return Ok(Kept::default());
    }
    let to = Path::new("Adzim").join(name).join(format!("From the app folder {}", chrono::Local::now().format("%Y-%m-%d")));
    let Some(to) = home.map(|h| h.join(&to)) else { return Err(stopped(&to)) };
    let mut kept = Kept { to: Some(to.clone()), made: Vec::new() };
    for file in mine {
        match copy_beside(&app.join(&file), &to.join(&file)) {
            Ok(made) => kept.made.push(made),
            Err(_) => {
                kept.undo();
                return Err(stopped(&to));
            }
        }
    }
    Ok(kept)
}

/// The same file under the name `to`, or with a number when that is taken. On one disk it is a second name for the same
/// data, which costs no time or space.
fn copy_beside(from: &Path, to: &Path) -> io::Result<PathBuf> {
    let dir = to.parent().ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir_all(dir)?;
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_os_string();
    let mut n = 1;
    loop {
        let mut name = part(to.file_stem());
        if n > 1 {
            name.push(format!(" ({n})"));
        }
        if to.extension().is_some() {
            name.push(".");
            name.push(part(to.extension()));
        }
        let to = dir.join(name);
        // (a link that leads nowhere has the name too)
        if fs::symlink_metadata(&to).is_ok() || fs::hard_link(from, &to).is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists) {
            n += 1;
            continue;
        }
        if fs::symlink_metadata(&to).is_err() {
            copy(from, &to).inspect_err(|_| {
                let _ = fs::remove_file(&to);
            })?;
        }
        return Ok(to);
    }
}

/// Onto another disk.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let mut old = File::open(from)?;
    let mut new = File::create_new(to)?;
    io::copy(&mut old, &mut new)?;
    if let Ok(time) = old.metadata().and_then(|m| m.modified()) {
        let _ = new.set_modified(time);
    }
    // it is all there before the original goes
    new.sync_all()
}

/// The files in the app's folder that did not come with it, from that folder. Links are neither followed nor kept.
fn users_files(root: &Path, name: &str, app: &Path) -> io::Result<Vec<PathBuf>> {
    let listed = list_of(root, name);
    let start = if listed.is_none() { times(&app_time_file(app, name)) } else { None };
    let mut mine = Vec::new();
    for (file, size) in files(app)? {
        let its_own = match (&listed, start) {
            // one that is another size now was written over
            (Some(list), _) => list.get(&key(&file)) == Some(&size),
            // a Mac app is signed (and maybe notarised) after its build.json, and nobody saves a file in one
            (None, _) if MAC => true,
            (None, Some(start)) => came_with(&file, times(&app.join(&file)), start),
            (None, None) => false,
        };
        if !its_own && !made_by_the_app(&file) {
            mine.push(file);
        }
    }
    Ok(mine)
}

/// `build.json`, whose time is the build's; the program when that is gone.
fn app_time_file(app: &Path, name: &str) -> PathBuf {
    let build = platform::adzim_dir(app).join("build.json");
    if build.is_file() { build } else { platform::program(app, name) }
}

/// When a file was last changed, and when it was put on this disk (not every disk says).
type Times = (SystemTime, Option<SystemTime>);

fn times(file: &Path) -> Option<Times> {
    let m = fs::metadata(file).ok()?;
    Some((m.modified().ok()?, m.created().ok()))
}

/// Whether a file came with an app without a list, whose `build.json` has the times `start`.
fn came_with(file: &Path, its: Option<Times>, start: Times) -> bool {
    let Some((changed, made)) = its else { return false };
    // An old file keeps its old time when it is copied here, but not the time it was made. A setup that went over an older
    // one makes new files late as well: those are in adzim, or programs.
    let program = file.extension().is_some_and(|e| ["exe", "dll"].iter().any(|p| e.eq_ignore_ascii_case(p)));
    let late = |time: Option<SystemTime>, start: Option<SystemTime>| time.zip(start).is_some_and(|(t, s)| t > s + LATER);
    !(late(Some(changed), Some(start.0)) || late(made, start.1) && !program && !in_adzim(file))
}

fn in_adzim(file: &Path) -> bool {
    file.components().next().is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("adzim"))
}

/// What Python and the brain write beside the app's own files.
fn made_by_the_app(file: &Path) -> bool {
    let ends = |e: &str| file.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
    ends("pyc") || file.components().any(|c| c.as_os_str() == "__pycache__") || (in_adzim(file) && ends("log"))
}

/// The files in `app` (paths from there) and their sizes, without links.
fn files(app: &Path) -> io::Result<Vec<(PathBuf, u64)>> {
    let mut all = Vec::new();
    update::walk(app, &|_| true, &mut |path, size| {
        let link = fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
        if !link && let Ok(file) = path.strip_prefix(app) {
            all.push((file.to_path_buf(), size));
        }
    })?;
    Ok(all)
}

// ---- the list of what came with an app

fn list_file(root: &Path, name: &str) -> PathBuf {
    update::updates_dir(root).join(format!("files-{name}.json"))
}

/// A path as the disk compares it.
fn key(file: &Path) -> String {
    file.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// What is in the unpacked package `dir`, for [`write_list`].
pub fn list(dir: &Path, commit: &str) -> io::Result<String> {
    let files: serde_json::Map<String, Value> = files(dir)?.into_iter().map(|(f, size)| (key(&f), size.into())).collect();
    Ok(json!({ "commit": commit, "files": files }).to_string())
}

/// Keeps the list of the app that was just installed. Without it (a full disk) the files' times tell.
pub fn write_list(root: &Path, name: &str, list: &str) {
    if fs::write(list_file(root, name), list).is_err() {
        forget_list(root, name);
    }
}

pub fn forget_list(root: &Path, name: &str) {
    let _ = fs::remove_file(list_file(root, name));
}

/// The list, when it is the installed build's: a setup may have put another one there since.
fn list_of(root: &Path, name: &str) -> Option<HashMap<String, u64>> {
    let list = serde_json::from_str::<Value>(&fs::read_to_string(list_file(root, name)).ok()?).ok()?;
    let (commit, _) = update::installed(root, name)?;
    if commit.is_empty() || list["commit"].as_str() != Some(&commit) {
        return None;
    }
    let files = list["files"].as_object()?;
    Some(files.iter().filter_map(|(f, size)| Some((f.clone(), size.as_u64()?))).collect())
}
