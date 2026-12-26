//! The app list on GitHub (`suite.json`, adzim/SUITE-FORMAT.md): what there is to install, for the cards. The last good
//! list and the apps' icons are kept in the suite's own data folder, so the window has them at once and without the
//! internet. Nothing in the list is trusted: update.rs checks each entry, and an icon is only shown when it is byte for
//! byte the list's and a picture of a sensible size.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use crate::platform;
use crate::update::{self, Kind, Package, Source, Update};

/// The largest icon file, and its largest side: a small file can unpack to a picture that fills the memory.
const ICON_MAX: usize = 512 * 1024;
const ICON_SIDE: u32 = 1024;
const UNREADABLE: &str = "The app list could not be read.";

/// One good list.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    packages: Vec<Package>,
    /// Windows' words for each app, on the Mac: the cards say what Windows' do.
    words: Vec<update::Words>,
}

impl Catalog {
    fn read(json: &str) -> Result<Self, String> {
        let packages = update::parse_manifest(json)?;
        if packages.is_empty() { Err(UNREADABLE.into()) } else { Ok(Self { packages, words: Vec::new() }) }
    }

    /// Windows' words for `name`, when this list is not Windows' and that one has the app.
    pub fn words(&self, name: &str) -> Option<&update::Words> {
        self.words.iter().find(|w| w.name == name)
    }

    /// The apps in it, whether installed or not.
    pub fn apps(&self) -> impl Iterator<Item = &Package> {
        self.packages.iter().filter(|p| p.kind == Kind::App)
    }

    /// What it has for this computer now. Reads each installed app's `build.json`.
    pub fn offers(&self, root: &Path, suite_version: &str) -> Vec<Update> {
        update::offers(root, suite_version, &self.packages)
    }
}

impl Catalog {
    /// The shared tools, to be installed over what is there of them.
    pub fn tools_again(&self, root: &Path, suite_version: &str) -> Option<Update> {
        update::tools_again(root, suite_version, &self.packages)
    }
}

/// What a check finds, in this order.
pub enum News {
    /// The list from last time, before GitHub is asked.
    Saved(Catalog),
    /// GitHub's list, or why there is none ([`update::OFFLINE`] among others).
    List(Result<Catalog, String>),
    /// An app's icon has come.
    Icon,
}

/// Where the last list and the icons are kept.
pub fn data_dir() -> Option<PathBuf> {
    Some(platform::data_dir()?.join("catalog"))
}

/// Puts right what a crash left in `root`, then reads the list and the icons, in a thread. The receiver ends with it.
pub fn check(root: &Path) -> Receiver<News> {
    let (tx, rx) = channel();
    let root = root.to_path_buf();
    let failed = tx.clone();
    let spawned = std::thread::Builder::new().name("hub-updates".into()).spawn(move || {
        look(&root, data_dir().as_deref(), &Source::github(), &mut |news| {
            let _ = tx.send(news);
        });
    });
    if spawned.is_err() {
        let _ = failed.send(News::List(Err("Could not check for updates.".into())));
    }
    rx
}

/// One check; `data` is where the last list is kept (None keeps none).
pub fn look(root: &Path, data: Option<&Path>, src: &Source, tell: &mut dyn FnMut(News)) {
    update::repair(root);
    if let Some(saved) = data.and_then(saved) {
        tell(News::Saved(saved));
    }
    let list = update::fetch_manifest(root, src).and_then(|json| Catalog::read(&json).map(|c| (c, json)));
    let list = match list {
        Ok((mut list, json)) => {
            if platform::LIST_FILE != platform::WORDS_FILE {
                list.words = words(root, src, data);
            }
            update::drop_old_parts(root, &list.packages);
            if let Some(data) = data {
                // a full or read-only disk only means no list without the internet
                let _ = write(&data.join(platform::LIST_FILE), json.as_bytes());
                drop_old_icons(data, &list);
            }
            list
        }
        Err(why) => return tell(News::List(Err(why))),
    };
    tell(News::List(Ok(list.clone())));
    let Some(data) = data else { return };
    for p in list.apps().filter(|p| icon(data, p).is_none()) {
        let Some((file, sum)) = &p.icon else { continue };
        if let Some(bytes) = update::fetch_small(root, src, p, file, ICON_MAX)
            && update::sha256(&bytes) == *sum
            && write(&icons(data).join(file), &bytes).is_ok()
        {
            tell(News::Icon);
        }
    }
}

fn saved(data: &Path) -> Option<Catalog> {
    let mut list = Catalog::read(&fs::read_to_string(data.join(platform::LIST_FILE)).ok()?).ok()?;
    if platform::LIST_FILE != platform::WORDS_FILE {
        list.words = fs::read_to_string(data.join(platform::WORDS_FILE)).map(|j| update::parse_words(&j)).unwrap_or_default();
    }
    Some(list)
}

/// Windows' words from GitHub, kept for next time; those kept last time when GitHub has none to give.
fn words(root: &Path, src: &Source, data: Option<&Path>) -> Vec<update::Words> {
    let kept = data.map(|d| d.join(platform::WORDS_FILE));
    match update::fetch_list(root, src, platform::WORDS_FILE).map(|json| (update::parse_words(&json), json)) {
        Ok((words, json)) if !words.is_empty() => {
            if let Some(kept) = &kept {
                let _ = write(kept, json.as_bytes());
            }
            words
        }
        _ => kept.and_then(|k| fs::read_to_string(k).ok()).map(|j| update::parse_words(&j)).unwrap_or_default(),
    }
}

/// Beside the file first, so a crash leaves the old one whole.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let new = path.with_extension("new");
    fs::write(&new, bytes)?;
    fs::rename(&new, path)
}

fn icons(data: &Path) -> PathBuf {
    data.join("icons")
}

/// An app's icon as it was kept, when it is exactly the list's and fit to be decoded.
pub fn icon(data: &Path, p: &Package) -> Option<Vec<u8>> {
    let (file, sum) = p.icon.as_ref()?;
    let path = icons(data).join(file);
    if fs::metadata(&path).ok()?.len() > ICON_MAX as u64 {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    (update::sha256(&bytes) == *sum && sensible_png(&bytes)).then_some(bytes)
}

/// A PNG whose header asks for a picture of at most [`ICON_SIDE`] a side.
fn sensible_png(bytes: &[u8]) -> bool {
    let side = |at: usize| bytes.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_be_bytes);
    let fits = |at: usize| side(at).is_some_and(|n| (1..=ICON_SIDE).contains(&n));
    bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") && fits(16) && fits(20)
}

fn drop_old_icons(data: &Path, list: &Catalog) {
    for entry in fs::read_dir(icons(data)).into_iter().flatten().flatten() {
        let listed = list.apps().filter_map(|p| p.icon.as_ref()).any(|(file, _)| entry.file_name() == file.as_str());
        if !listed {
            let _ = fs::remove_file(entry.path());
        }
    }
}
