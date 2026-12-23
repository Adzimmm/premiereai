//! The Mac's own rules, apart from the calls to macOS (platform.rs, running.rs and update.rs make those): how an app's
//! `.app` is laid out, which links in it are fine, which Macs run it, and what `ps`, `df` and `tar` say. Nothing here
//! needs a Mac, so its tests run on Windows too.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// `<App>.app`, which is also what is at the top of an app's zip.
pub fn bundle(root: &Path, name: &str) -> PathBuf {
    root.join(format!("{name}.app"))
}

/// The app's `adzim` folder: `build.json`, the icons, the brain.
pub fn adzim_dir(app: &Path) -> PathBuf {
    app.join("Contents").join("Resources").join("adzim")
}

pub fn programs_dir(app: &Path) -> PathBuf {
    app.join("Contents").join("MacOS")
}

/// The app a file in the apps' folder is, by its name.
pub fn bundle_name(file: &str) -> Option<&str> {
    file.strip_suffix(".app").filter(|n| !n.is_empty())
}

/// Whether a package for `arch` runs on this Mac (`arm`: Apple silicon); None for a word no package may have.
pub fn runs(arch: &str, arm: bool) -> Option<bool> {
    match arch {
        "universal" => Some(true),
        "arm64" => Some(arm),
        _ => None,
    }
}

/// Whether a link in the folder `at` (from the app's own folder) stays inside the app: a relative one that never climbs
/// above it. What it really leads to is looked at too, once it is unpacked.
pub fn link_stays(at: &Path, target: &Path) -> bool {
    let mut depth = at.components().filter(|c| matches!(c, Component::Normal(_))).count();
    let mut parts = 0;
    for part in target.components() {
        parts += 1;
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    parts > 0
}

/// Whether a zip puts anything *through* one of its own links, which would land wherever the link leads. `names` is
/// `tar -tf`'s list and `long` `tar -tvf`'s, line for line the same entries; a link's line starts with `l`.
pub fn through_a_link(names: &str, long: &str) -> bool {
    if names.lines().count() != long.lines().count() {
        return true;
    }
    let plain = |n: &str| n.split('/').filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/").to_lowercase();
    let names: Vec<String> = names.lines().map(plain).collect();
    let links: std::collections::HashSet<&str> = names.iter().zip(long.lines()).filter(|(_, l)| l.starts_with('l')).map(|(n, _)| n.as_str()).collect();
    // each folder an entry is in
    let folders = |n: &str| n.match_indices('/').map(|(i, _)| i).collect::<Vec<_>>();
    names.iter().any(|n| folders(n).into_iter().any(|i| n.get(..i).is_some_and(|f| links.contains(f))))
}

/// The picture of 256 by 256 in an `.icns` file, or the next best: each part is a name, its length with these 8 bytes, and
/// here a PNG.
pub fn icon_png(icns: &[u8]) -> Option<Vec<u8>> {
    let length = |at: usize| icns.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_be_bytes).and_then(|n| usize::try_from(n).ok());
    let mut parts = Vec::new();
    let mut at: usize = 8;
    while icns.starts_with(b"icns")
        && let Some(name) = icns.get(at..at.checked_add(4)?)
        && let Some(size) = length(at + 4).filter(|n| *n >= 8)
    {
        let end = at.checked_add(size)?;
        parts.push((name, icns.get(at + 8..end).unwrap_or_default()));
        at = end;
    }
    // 256, 128 twice as sharp, 512, 128
    let best = [b"ic08", b"ic13", b"ic09", b"ic07"].into_iter().find_map(|want| parts.iter().find(|(name, png)| name == want && png.starts_with(b"\x89PNG")));
    best.map(|(_, png)| png.to_vec())
}

/// The free bytes in the output of `df -Pk <folder>`: the number before the percentage (a disk's name may have spaces).
pub fn free_bytes(df: &str) -> Option<u64> {
    let cells: Vec<&str> = df.lines().nth(1)?.split_whitespace().collect();
    let percent = cells.iter().position(|c| c.strip_suffix('%').is_some_and(|n| n.parse::<u32>().is_ok()))?;
    cells.get(percent.checked_sub(1)?)?.parse::<u64>().ok()?.checked_mul(1024)
}

/// Whether any process in `ps`'s list (`ps -axww -o command=`: whole command lines) runs from the app: the editor, its
/// launcher, or the Agent's Python.
pub fn in_use(ps: &str, app: &Path) -> bool {
    ps.lines().any(|l| inside(l, app).next().is_some())
}

/// Whether the app itself is open: its launcher or its editor, but not its `…-cli`, which works with no window.
pub fn is_open(ps: &str, app: &Path) -> bool {
    let program = |rest: &str| rest.strip_prefix("MacOS/").and_then(|p| p.split_whitespace().next()).is_some_and(|p| !p.ends_with("-cli"));
    ps.lines().any(|l| inside(l, app).any(program))
}

/// What follows `<app>/Contents/` in a command line, each time a path there begins with it (`~/Applications/WordAI.app`
/// ends like `/Applications/WordAI.app`, and is another app).
fn inside<'a>(line: &'a str, app: &Path) -> impl Iterator<Item = &'a str> {
    let folder = format!("{}/Contents/", app.to_string_lossy());
    let length = folder.len();
    let found: Vec<usize> = line.match_indices(&folder).map(|(i, _)| i).collect();
    let begins = move |i: &usize| line.get(..*i).is_some_and(|b| b.is_empty() || b.ends_with([' ', '=', '"', '\'']));
    found.into_iter().filter(begins).filter_map(move |i| line.get(i + length..))
}

/// Where the Mac apps look for `claude` and `codex` (each app's app-launcher.zsh): a program that Finder starts gets a
/// PATH without them.
pub fn tool_dirs(home: &Path) -> Vec<PathBuf> {
    let own = |parts: [&str; 2]| parts.iter().fold(home.to_path_buf(), |at, p| at.join(p));
    vec![own([".local", "bin"]), "/opt/homebrew/bin".into(), "/usr/local/bin".into(), own([".npm-global", "bin"]), own([".bun", "bin"])]
}

/// The PATH the tools run with: [`tool_dirs`], then the one this program has. Codex from npm needs it to find `node`.
pub fn path(home: &Path, had: Option<OsString>) -> Option<OsString> {
    let had = had.filter(|p| !p.is_empty()).unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    let mut dirs = tool_dirs(home);
    for d in std::env::split_paths(&had) {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    std::env::join_paths(dirs).ok()
}

/// The disk a file is on: a folder in `/Volumes`, or the Mac's own.
pub fn volume(path: &Path) -> PathBuf {
    path.components().take(if path.starts_with("/Volumes") { 3 } else { 1 }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_a_bundle_of_its_name() {
        let app = bundle(Path::new("/Applications"), "WordAI");
        assert_eq!(app.file_name().and_then(|n| n.to_str()).and_then(bundle_name), Some("WordAI"));
        assert!(adzim_dir(&app).starts_with(&app) && programs_dir(&app).starts_with(&app));
        for other in ["WordAI", ".app", "WordAI.app.txt"] {
            assert_eq!(bundle_name(other), None, "{other}");
        }
    }

    #[test]
    fn an_arm_package_is_not_for_an_intel_mac() {
        assert_eq!([runs("arm64", true), runs("arm64", false), runs("universal", false)], [Some(true), Some(false), Some(true)]);
        for word in ["", "x86_64", "ARM64"] {
            assert_eq!(runs(word, true), None, "{word}");
        }
    }

    #[test]
    fn a_link_may_not_leave_the_app() {
        let at = Path::new("Contents/Frameworks/A.framework");
        for ok in ["A", "Versions/Current/A", "../B.framework", "./A", "../../../Contents/Info.plist"] {
            assert!(link_stays(at, Path::new(ok)), "{ok}");
        }
        for bad in ["", "/usr/lib/x", "../../../../x", "../../../../WordAI.app/Contents", "A/../../../../../x"] {
            assert!(!link_stays(at, Path::new(bad)), "{bad}");
        }
        assert!(!link_stays(Path::new(""), Path::new("..")));
    }

    #[test]
    fn a_zip_that_writes_through_its_own_link_is_found() {
        let long =
            "drwxr-xr-x  0 501 20  0 Dec 22 10:00 A.app/\nlrwxr-xr-x  0 501 20  7 Dec 22 10:00 A.app/in -> ../../x\n-rw-r--r--  0 501 20  7 Dec 22 10:00 x\n";
        assert!(through_a_link("A.app/\nA.app/in\nA.app/in/evil\n", long));
        assert!(through_a_link("A.app/\nA.app/in\n./A.app//IN/evil\n", long), "the Mac's disk takes any case");
        assert!(!through_a_link("A.app/\nA.app/in\nA.app/inside\n", long));
        assert!(through_a_link("A.app/\nA.app/in\n", long), "lists that do not match");
    }

    #[test]
    fn dfs_answer_is_read_whatever_the_disk_is_called() {
        let df = |disk: &str| {
            format!("Filesystem 1024-blocks      Used Available Capacity  Mounted on\n{disk}   971350180 9000000 512000 98%    /System/Volumes/Data\n")
        };
        for disk in ["/dev/disk3s5", "map auto home", "//me@nas/My 50 files"] {
            assert_eq!(free_bytes(&df(disk)), Some(512_000 * 1024), "{disk}");
        }
        for text in ["", "Filesystem\n", "Filesystem\n98%\n", "Filesystem\na b c\n", "Filesystem\nx 99999999999999999999 1% /\n"] {
            assert_eq!(free_bytes(text), None, "{text:?}");
        }
    }

    #[test]
    fn an_app_is_open_by_its_own_programs_only() {
        let app = Path::new("/Applications/WordAI.app");
        let state = |line: &str| (is_open(line, app), in_use(line, app));
        assert_eq!(state("/Applications/WordAI.app/Contents/MacOS/wordai-engine /Users/a b/letter.docx"), (true, true));
        assert_eq!(state("/bin/zsh /Applications/WordAI.app/Contents/MacOS/WordAI"), (true, true));
        // what works for it without a window: no "Open now", but an update waits for it
        assert_eq!(state("/Applications/WordAI.app/Contents/MacOS/wordcraft-cli mcp"), (false, true));
        assert_eq!(state("python3 -I /Applications/WordAI.app/Contents/Resources/adzim/agent_boot.py kraf_otak"), (false, true));
        for other in
            ["", "/Users/me/Applications/WordAI.app/Contents/MacOS/WordAI", "/Applications/MyWordAI.app/Contents/MacOS/x", "open /Applications/WordAI.app"]
        {
            assert_eq!(state(other), (false, false), "{other}");
        }
    }

    #[test]
    fn the_tools_come_before_the_poor_path_of_finder() {
        let home = Path::new("/Users/me");
        let dirs = tool_dirs(home);
        assert!(dirs.contains(&home.join(".local").join("bin")) && dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
    }

    #[test]
    fn the_logo_is_read_from_the_mac_icon_and_nonsense_is_not() {
        let part = |name: &[u8], data: &[u8]| [name, &u32::try_from(data.len() + 8).unwrap().to_be_bytes(), data].concat();
        let (big, right) = (b"\x89PNG big".as_slice(), b"\x89PNG right".as_slice());
        let icns = part(b"icns", &[part(b"TOC ", b"x"), part(b"ic09", big), part(b"ic08", right)].concat());
        assert_eq!(icon_png(&icns).as_deref(), Some(right));
        assert_eq!(icon_png(&part(b"icns", &[part(b"ic08", b"jpeg"), part(b"ic09", big)].concat())).as_deref(), Some(big));
        for cut in 0..icns.len() {
            let _ = icon_png(&icns[..cut]);
        }
        for bad in [&b""[..], b"icns", b"icns\0\0\0\0ic08\0\0\0\0", b"icns\0\0\0\0ic08\xff\xff\xff\xff\x89PNG"] {
            assert_eq!(icon_png(bad), None);
        }
    }

    #[test]
    fn each_volume_is_asked_on_its_own() {
        let on = |p: &str| volume(Path::new(p));
        assert_eq!(on("/Users/a/x"), on("/tmp/y"));
        assert_ne!(on("/Volumes/USB/x"), on("/Users/a/x"));
        assert_ne!(on("/Volumes/USB/x"), on("/Volumes/NAS/x"));
        assert_eq!(on("/Volumes/USB/x"), on("/Volumes/USB/b/c"));
    }
}
