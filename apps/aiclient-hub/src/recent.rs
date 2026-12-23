//! The projects and documents the user worked on last, across the apps beside the hub, newest first. Each app keeps its
//! own list in its settings folder (`%APPDATA%\<app>`, where its launcher puts it, or a folder in `~/Library/Application
//! Support`); those lists are only read here.
//!
//! The lists are in order but carry no times, so [`Recent::opened`] is the latest time that is certain from the files
//! themselves: a file was opened after it was last changed or put on this computer, and after every file below it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant, SystemTime};

use crate::mac;
use crate::platform::{self, MAC, Takes};

/// A file to open again: `<app folder>\<app>.exe "<path>"`.
#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub app: String,
    pub path: PathBuf,
    /// The file's name without its extension.
    pub title: String,
    /// When it was last opened, at the earliest (see the module's notes).
    pub opened: SystemTime,
}

/// Where an app keeps its list: the engine in its folder, the settings file, and the list's place in it. In a `.toml` that
/// is at most one table and a key. On the Mac the engine and the settings folder have names of their own.
struct Store {
    engine: &'static str,
    mac: (&'static str, &'static str),
    /// How the Mac app takes a file while it is open.
    takes: Takes,
    file: &'static str,
    keys: &'static [&'static str],
}

const STORES: &[Store] = &[
    Store {
        engine: "filmcraft",
        mac: ("videokraf-engine", "VideoKraf"),
        takes: Takes::Nothing,
        file: "preferences.json",
        keys: &["general", "recentProjects"],
    },
    Store { engine: "vectorcraft", mac: ("vektorkraf-engine", "VektorKraf"), takes: Takes::Documents, file: "config.toml", keys: &["ui", "recent_files"] },
    Store { engine: "wordcraft", mac: ("wordai-engine", "WordAI"), takes: Takes::Documents, file: "config.toml", keys: &["recent"] },
    Store { engine: "effectcraft", mac: ("effectai-engine", "EffectAI"), takes: Takes::Documents, file: "prefs.json", keys: &["recentProjects"] },
    Store { engine: "gridcraft", mac: ("gridai-engine", "GridAI"), takes: Takes::Documents, file: "ui.json", keys: &["recent"] },
    Store { engine: "photocraft", mac: ("fotokraf-engine", "FotoKraf"), takes: Takes::Documents, file: "config.toml", keys: &["fileHandling", "recentFiles"] },
    Store { engine: "soundcraft", mac: ("suarakraf-engine", "SuaraKraf"), takes: Takes::Again, file: "ui.json", keys: &["recent_sessions"] },
];

/// A larger settings file is not one of the apps' own.
const SETTINGS_MAX: u64 = 16 * 1024 * 1024;
/// The most files looked at for one app.
const PER_APP: usize = 30;
/// How long a drive or network share may take to answer; its files are left out after that.
const ANSWER: Duration = Duration::from_millis(1500);

/// [`find`] in a thread: the window never waits for it.
pub fn start(apps: Vec<(String, PathBuf)>, limit: usize) -> Option<Receiver<Vec<Recent>>> {
    let (tx, rx) = channel();
    let job = move || {
        let _ = tx.send(find(&apps, limit));
    };
    std::thread::Builder::new().name("hub-recent".into()).spawn(job).ok()?;
    Some(rx)
}

/// The latest `limit` files of `apps` (name, folder) that still exist. Takes up to [`ANSWER`] when a drive does not answer.
pub fn find(apps: &[(String, PathBuf)], limit: usize) -> Vec<Recent> {
    let (Some(data), Some(home)) = (platform::settings_dir(), platform::home()) else { return Vec::new() };
    find_in(apps, &data, &home, limit, MAC)
}

/// The app's store, by the engine it has.
fn store(app: &Path, mac: bool) -> Option<&'static Store> {
    let engine = |s: &Store| if mac { mac::programs_dir(app).join(s.mac.0) } else { app.join(format!("{}.exe", s.engine)) };
    STORES.iter().find(|s| engine(s).is_file())
}

/// How the app in the folder `app` takes a file while it is open (the Mac only).
pub fn takes(app: &Path) -> Takes {
    store(app, MAC).map_or(Takes::Documents, |s| s.takes)
}

fn find_in(apps: &[(String, PathBuf)], data: &Path, home: &Path, limit: usize, mac: bool) -> Vec<Recent> {
    let lists: Vec<(&str, Vec<PathBuf>)> = apps
        .iter()
        .filter_map(|(name, dir)| {
            let store = store(dir, mac)?;
            Some((name.as_str(), listed(store, &data.join(if mac { store.mac.1 } else { name }), home)))
        })
        .collect();
    let times = file_times(lists.iter().flat_map(|(_, l)| l));
    let mut all = Vec::new();
    for (app, list) in lists {
        // from the oldest up: each was opened after the ones below it
        let mut opened = SystemTime::UNIX_EPOCH;
        let mut own = Vec::new();
        for path in list.into_iter().rev() {
            let Some(at) = times.get(&path) else { continue };
            opened = opened.max(*at);
            let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            own.push(Recent { app: app.to_string(), path, title, opened });
        }
        all.extend(own.into_iter().rev());
    }
    all.sort_by_key(|r| std::cmp::Reverse(r.opened));
    let mut seen = HashSet::new();
    all.retain(|r| seen.insert(same_name(&r.path)));
    all.truncate(limit);
    all
}

/// One app's own list, newest first: whole paths only, without its recovery files and auto-saves.
fn listed(store: &Store, data: &Path, home: &Path) -> Vec<PathBuf> {
    let file = data.join(store.file);
    if !std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= SETTINGS_MAX) {
        return Vec::new();
    }
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let paths = if store.file.ends_with(".toml") { toml_list(&text, store.keys) } else { json_list(&text, store.keys) };
    let own = same_name(data);
    let mut seen = HashSet::new();
    paths
        .iter()
        .map(|p| match p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
            // WordCraft writes the home folder as ~
            Some(rest) => rest.split(['/', '\\']).filter(|s| !s.is_empty()).fold(home.to_path_buf(), |at, part| at.join(part)),
            None => PathBuf::from(p),
        })
        .filter(|p| p.is_absolute() && !Path::new(&same_name(p)).starts_with(&own) && !auto_saved(p) && seen.insert(same_name(p)))
        .take(PER_APP)
        .collect()
}

/// A path as the system compares it: any case, and on Windows either slash.
fn same_name(p: &Path) -> String {
    let path = p.to_string_lossy().to_lowercase();
    if MAC { path } else { path.replace('/', "\\") }
}

/// In a folder of auto-saves beside the project ("EffectCraft Auto-Save").
fn auto_saved(p: &Path) -> bool {
    p.parent().and_then(Path::file_name).is_some_and(|n| n.to_string_lossy().to_lowercase().ends_with("auto-save"))
}

/// The files that exist, with when each was last changed or put here. Each drive or share is asked in its own thread, so
/// one that does not answer only leaves its own files out.
fn file_times<'a>(paths: impl Iterator<Item = &'a PathBuf>) -> HashMap<PathBuf, SystemTime> {
    let mut drives: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for p in paths {
        let drive = if MAC { mac::volume(p) } else { p.components().take(1).collect() };
        drives.entry(drive).or_default().push(p.clone());
    }
    let (tx, rx) = channel();
    for (_, files) in drives {
        let tx = tx.clone();
        let _ = std::thread::Builder::new().name("hub-recent-drive".into()).spawn(move || {
            for f in files {
                let Ok(m) = std::fs::metadata(&f) else { continue };
                let at = [m.modified(), m.created()].into_iter().flatten().max().unwrap_or(SystemTime::UNIX_EPOCH);
                // a clock that was wrong must not keep a file on top
                if m.is_file() && tx.send((f, at.min(SystemTime::now()))).is_err() {
                    return;
                }
            }
        });
    }
    drop(tx);
    let until = Instant::now() + ANSWER;
    let mut found = HashMap::new();
    while let Ok((f, at)) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        found.insert(f, at);
    }
    found
}

fn json_list(text: &str, keys: &[&str]) -> Vec<String> {
    let doc = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).unwrap_or_default();
    let list = keys.iter().try_fold(&doc, |v, k| v.get(k)).and_then(|v| v.as_array());
    list.into_iter().flatten().filter_map(|v| v.as_str()).map(str::to_string).collect()
}

/// The strings of one array in a TOML file, as the apps' settings store writes it: `[table]` lines at the left edge, and
/// the array over one line or several. Empty when it is missing or broken.
fn toml_list(text: &str, keys: &[&str]) -> Vec<String> {
    let Some((key, table)) = keys.split_last() else { return Vec::new() };
    let (mut here, mut at) = (table.is_empty(), 0);
    for line in text.split_inclusive('\n') {
        if line.starts_with('[') {
            here = line.trim_end().strip_prefix('[').and_then(|l| l.strip_suffix(']')).is_some_and(|name| table == [name]);
        } else if here && let Some(value) = line.strip_prefix(key).and_then(|l| l.trim_start().strip_prefix('=')) {
            // from the value on, in the whole text: it may go on over more lines
            return text.get(at + line.len() - value.len()..).and_then(toml_strings).unwrap_or_default();
        }
        at += line.len();
    }
    Vec::new()
}

/// `["a", 'b', …]` at the start of `text`; None when it is anything else.
fn toml_strings(text: &str) -> Option<Vec<String>> {
    let mut rest = text.trim_start().strip_prefix('[')?;
    let mut out = Vec::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.starts_with(']') {
            return Some(out);
        } else if let Some(comment) = rest.strip_prefix('#') {
            rest = comment.split_once('\n')?.1;
        } else {
            let (s, after) = toml_string(rest)?;
            out.push(s);
            rest = after;
        }
    }
}

/// One TOML string at the start of `text`, and what follows it: `'…'` and `'''…'''` as written, `"…"` and `"""…"""` with escapes.
fn toml_string(text: &str) -> Option<(String, &str)> {
    for quote in ["'''", "'"] {
        if let Some(rest) = text.strip_prefix(quote) {
            return rest.split_once(quote).map(|(s, after)| (s.to_string(), after));
        }
    }
    let quote = if text.starts_with("\"\"\"") { "\"\"\"" } else { "\"" };
    let mut rest = text.strip_prefix(quote)?;
    let mut out = String::new();
    loop {
        if let Some(after) = rest.strip_prefix(quote) {
            return Some((out, after));
        }
        let mut chars = rest.chars();
        let c = match chars.next()? {
            '\\' => match chars.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                u @ ('u' | 'U') => {
                    let digits = chars.as_str().get(..if u == 'u' { 4 } else { 8 })?;
                    chars = chars.as_str().get(digits.len()..)?.chars();
                    char::from_u32(u32::from_str_radix(digits, 16).ok()?)?
                }
                c @ ('"' | '\\') => c,
                _ => return None,
            },
            c => c,
        };
        out.push(c);
        rest = chars.as_str();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// A made-up computer: apps, their settings and documents, in a folder of its own that goes with it.
    struct Pc(PathBuf);

    impl Pc {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("hub-recent-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("home")).unwrap();
            Self(dir)
        }

        fn write(&self, path: &str, text: &str) -> PathBuf {
            let p = path.split('/').fold(self.0.clone(), |at, part| at.join(part));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            p
        }

        /// An installed app and its settings file.
        fn app(&self, name: &str, engine: &str, file: &str, settings: &str) -> (String, PathBuf) {
            self.write(&format!("suite/{name}/{engine}.exe"), "");
            self.write(&format!("data/{name}/{file}"), settings);
            (name.to_string(), self.0.join("suite").join(name))
        }

        /// A document last changed (and made) `minutes` ago.
        fn doc(&self, path: &str, minutes: u64) -> String {
            use std::os::windows::fs::FileTimesExt;
            let p = self.write(path, "x");
            let at = SystemTime::now() - Duration::from_secs(minutes * 60);
            let times = std::fs::FileTimes::new().set_modified(at).set_created(at);
            std::fs::File::options().write(true).open(&p).unwrap().set_times(times).unwrap();
            p.to_string_lossy().into_owned()
        }

        fn find(&self, apps: &[(String, PathBuf)], limit: usize) -> Vec<String> {
            find_in(apps, &self.0.join("data"), &self.0.join("home"), limit, false).into_iter().map(|r| format!("{} {}", r.app, r.title)).collect()
        }
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn json(path: &str) -> String {
        serde_json::to_string(path).unwrap()
    }

    #[test]
    fn every_apps_own_list_is_read() {
        let pc = Pc::new("formats");
        let d: Vec<String> = (1..=7).map(|i| pc.doc(&format!("docs/Bob's d{i}.x"), i)).collect();
        pc.doc("home/Kerja/Surat — akhir.docx", 9);
        let apps = [
            pc.app("PremiereAI", "filmcraft", "preferences.json", &format!(r#"{{"version": 3, "general": {{"atStartup": "x", "recentProjects": [{}]}}}}"#, json(&d[0]))),
            // a path with an apostrophe is written in triple quotes
            pc.app(
                "VectorAI",
                "vectorcraft",
                "config.toml",
                &format!("schema_version = 1\nrecent_files = ['C:\\no.svg']\n\n[ui]\nzoom = 1.0\nrecent_files = ['''{}''']\nrecent_fonts = []\n\n[ui.dock]\nrecent_files = 3\n", d[1]),
            ),
            pc.app("WordAI", "wordcraft", "config.toml", "schema_version = 1\nrecentSymbols = []\nrecent = [\"~/Kerja/Surat \\u2014 akhir.docx\"]\n\n[fontPicker]\nrecent = [\"Arial\"]\n"),
            pc.app("EffectAI", "effectcraft", "prefs.json", &format!(r#"{{"version": 6, "recentProjects": [{}], "recentFootage": ["C:\\clip.mp4"]}}"#, json(&d[3]))),
            pc.app("GridAI", "gridcraft", "ui.json", &format!(r#"{{"language": "en", "recent": [{}]}}"#, json(&d[4]))),
            pc.app("PhotoAI", "photocraft", "config.toml", &format!("schema_version = 2\n\n[fileHandling]\nrecentFileCount = 20\nrecentFiles = [\n    {}, # last\n]\n", json(&d[5]))),
            pc.app("AudioAI", "soundcraft", "ui.json", &format!(r#"{{"recent_sessions": [{}], "docking": {{}}}}"#, json(&d[6]))),
        ];
        assert_eq!(
            pc.find(&apps, 20),
            [
                "PremiereAI Bob's d1",
                "VectorAI Bob's d2",
                "EffectAI Bob's d4",
                "GridAI Bob's d5",
                "PhotoAI Bob's d6",
                "AudioAI Bob's d7",
                "WordAI Surat — akhir"
            ]
        );
    }

    #[test]
    fn on_the_mac_the_lists_are_in_the_macs_own_folders() {
        let pc = Pc::new("mac");
        let doc = |n: u64| pc.doc(&format!("docs/d{n}.x"), n);
        let settings = [
            ("PremiereAI", "videokraf-engine", "VideoKraf/preferences.json", format!(r#"{{"general": {{"recentProjects": [{}]}}}}"#, json(&doc(1)))),
            ("PhotoAI", "fotokraf-engine", "FotoKraf/config.toml", format!("[fileHandling]\nrecentFiles = [{}]\n", json(&doc(2)))),
            ("AudioAI", "suarakraf-engine", "SuaraKraf/ui.json", format!(r#"{{"recent_sessions": [{}]}}"#, json(&doc(3)))),
        ];
        let apps = settings.map(|(name, engine, file, text)| {
            pc.write(&format!("Applications/{name}.app/Contents/MacOS/{engine}"), "");
            pc.write(&format!("data/{file}"), &text);
            (name.to_string(), pc.0.join("Applications").join(format!("{name}.app")))
        });
        let found = find_in(&apps, &pc.0.join("data"), &pc.0.join("home"), 9, true);
        assert_eq!(found.iter().map(|r| format!("{} {}", r.app, r.title)).collect::<Vec<_>>(), ["PremiereAI d1", "PhotoAI d2", "AudioAI d3"]);
    }

    #[test]
    fn an_apps_order_is_kept_between_the_other_apps_files() {
        let pc = Pc::new("order");
        // opened last, though it was changed long before the one below it
        let film = format!(r#"{{"general": {{"recentProjects": [{}, {}]}}}}"#, json(&pc.doc("docs/old.fcproj", 500)), json(&pc.doc("docs/new.fcproj", 20)));
        let art = format!("[ui]\nrecent_files = ['{}', '{}']\n", pc.doc("docs/logo.svg", 5), pc.doc("docs/icon.svg", 90));
        let apps = [pc.app("PremiereAI", "filmcraft", "preferences.json", &film), pc.app("VectorAI", "vectorcraft", "config.toml", &art)];
        let found = pc.find(&apps, 20);
        assert_eq!(found, ["VectorAI logo", "PremiereAI old", "PremiereAI new", "VectorAI icon"]);
        assert_eq!(pc.find(&apps, 2), found[..2]);
    }

    #[test]
    fn a_file_is_listed_once_however_it_is_written() {
        let pc = Pc::new("once");
        let art = pc.doc("docs/art.svg", 5);
        let list = format!("[ui]\nrecent_files = ['{art}', '{}']\n", art.to_uppercase().replace('\\', "/"));
        let photo = format!("[fileHandling]\nrecentFiles = ['{art}']\n");
        let apps = [pc.app("VectorAI", "vectorcraft", "config.toml", &list), pc.app("PhotoAI", "photocraft", "config.toml", &photo)];
        assert_eq!(pc.find(&apps, 20), ["VectorAI art"]);
    }

    #[test]
    fn gone_unsaved_and_unusable_entries_are_left_out() {
        let pc = Pc::new("gone");
        let kept = pc.doc("docs/kept.ecproj", 5);
        let recovery = pc.doc("data/EffectAI/Recovery/lost.ecproj", 1);
        let auto = pc.doc("docs/EffectCraft Auto-Save/kept auto-save 1.ecproj", 1);
        let folder = pc.0.join("docs").to_string_lossy().into_owned();
        let gone = pc.0.join("docs/gone.ecproj").to_string_lossy().into_owned();
        let list = [&gone, &recovery, &auto, &folder, "Q:\\removed\\a.ecproj", "relative.ecproj", "", &kept].map(json).join(", ");
        let apps = [pc.app("EffectAI", "effectcraft", "prefs.json", &format!(r#"{{"recentProjects": [7, null, {list}]}}"#))];
        assert_eq!(pc.find(&apps, 20), ["EffectAI kept"]);
    }

    #[test]
    fn broken_or_missing_settings_take_nothing_from_the_other_apps() {
        let pc = Pc::new("broken");
        let good = pc.doc("docs/good.xlsx", 5);
        let no_settings = pc.app("AudioAI", "soundcraft", "other.json", "");
        let unknown = pc.app("NewAI", "newcraft", "ui.json", &format!(r#"{{"recent": [{}]}}"#, json(&good)));
        let grid = pc.app("GridAI", "gridcraft", "ui.json", &format!(r#"{{"recent": [{}]}}"#, json(&good)));
        for toml in [
            "",
            "recent",
            "recent =",
            "recent = [",
            "recent = [\"a",
            "recent = [\"\\",
            "recent = [\"\\u12",
            "recent = [\"\\ué123\"]",
            "recent = [''",
            "recent = [1, 2]",
            "recent = \"é",
            "[",
            "]\n[]",
        ] {
            let word = pc.app("WordAI", "wordcraft", "config.toml", toml);
            for film in ["", "{", "[]", "null", r#"{"general": 4}"#, r#"{"general": {"recentProjects": "x"}}"#] {
                let film = pc.app("PremiereAI", "filmcraft", "preferences.json", film);
                assert_eq!(pc.find(&[film, word.clone(), no_settings.clone(), unknown.clone(), grid.clone()], 9), ["GridAI good"], "{toml}");
            }
        }
    }
}
