//! Which of the apps beside the hub are open, and bringing an open one to the front.
//!
//! Windows' own `tasklist` says which programs run, by name only, and another copy of an editor (an official FilmCraft)
//! has the same name as the suite's: so each new process with one of the apps' names is looked up once, for its path. Only
//! programs in the app's own folder count: its launcher, which stays as long as the editor it started, and the editor.
//!
//! On the Mac one `ps` tells it all, and `open` brings an app to the front (rules in mac.rs).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use crate::mac;
use crate::platform::{self, MAC, powershell, quiet};

/// The apps are looked for at most this often: each look costs a tenth of a second or two of processor time.
pub const EVERY: Duration = Duration::from_secs(3);

/// A process: its number and its program's file name, in lower case.
type Process = (u32, String);
/// Where each process with an app's name runs from; None when Windows does not say.
type Paths = HashMap<Process, Option<PathBuf>>;
/// A check's answer: the open apps, and their processes' paths for the next one.
type Seen = (BTreeSet<String>, Paths);

/// The apps that are open, kept up to date by [`Running::poll`].
pub struct Running {
    apps: Vec<(String, PathBuf)>,
    open: BTreeSet<String>,
    paths: Paths,
    rx: Option<Receiver<Option<Seen>>>,
    checked: Option<Instant>,
}

impl Running {
    /// `apps`: each app's name and folder.
    pub fn new(apps: Vec<(String, PathBuf)>) -> Self {
        Self { apps, open: BTreeSet::new(), paths: Paths::new(), rx: None, checked: None }
    }

    /// The names of the open apps, as last seen. While `active` (the window shows), a check starts in a thread every
    /// [`EVERY`]; `wake` is called when it has an answer. Not active, nothing is started and nothing keeps running.
    pub fn poll(&mut self, active: bool, wake: impl FnOnce() + Send + 'static) -> &BTreeSet<String> {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(answer) => {
                    if let Some((open, paths)) = answer {
                        self.open = open;
                        self.paths = paths;
                    }
                    self.rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if active && self.rx.is_none() && self.checked.is_none_or(|t| t.elapsed() >= EVERY) {
            self.checked = Some(Instant::now());
            let (tx, rx) = channel();
            let (apps, paths) = (self.apps.clone(), self.paths.clone());
            let job = move || {
                let _ = tx.send(check(&apps, paths));
                wake();
            };
            if std::thread::Builder::new().name("hub-running".into()).spawn(job).is_ok() {
                self.rx = Some(rx);
            }
        }
        &self.open
    }

    /// The next [`Running::poll`] looks at once: after an app was opened from here, or the window came back.
    pub fn soon(&mut self) {
        self.checked = None;
    }
}

/// Whether anything runs from the app `dir` now, on the Mac; also when macOS does not say.
pub fn in_use(dir: &Path) -> bool {
    platform::processes().is_none_or(|ps| mac::in_use(&ps, dir))
}

/// Brings the open app in `dir` to the front, and back from the taskbar when it is minimized. Answers whether it had a
/// window to bring. Windows allows it while the hub itself is in front: call it from a click.
pub fn focus(dir: &Path) -> Option<Receiver<bool>> {
    // the folder goes in as a variable, never as part of the script
    const SCRIPT: &str = "$p = Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Path -and (Split-Path $_.Path) -eq $env:AISUITE_APP } | \
         Sort-Object StartTime | Select-Object -Last 1; if (-not $p) { exit 1 }; \
         try { Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes; \
         $w = [Windows.Automation.AutomationElement]::FromHandle($p.MainWindowHandle).GetCurrentPattern([Windows.Automation.WindowPattern]::Pattern); \
         if ($w.Current.WindowVisualState -eq 'Minimized') { $w.SetWindowVisualState('Normal') } } catch {}; \
         if ((New-Object -ComObject WScript.Shell).AppActivate($p.Id)) { exit 0 }; exit 1";
    let dir = dir.to_path_buf();
    let (tx, rx) = channel();
    let job = move || {
        let mut c = if MAC { platform::launch(&dir, "", None, None) } else { powershell(SCRIPT) };
        c.env("AISUITE_APP", &dir).stdout(std::process::Stdio::null());
        let _ = tx.send(c.status().is_ok_and(|s| s.success()));
    };
    std::thread::Builder::new().name("hub-focus".into()).spawn(job).ok()?;
    Some(rx)
}

/// The open apps now, and where their processes run from; None when the system could not say.
fn check(apps: &[(String, PathBuf)], known: Paths) -> Option<Seen> {
    if MAC {
        let ps = platform::processes()?;
        return Some((apps.iter().filter(|(_, dir)| mac::is_open(&ps, dir)).map(|(name, _)| name.clone()).collect(), known));
    }
    let mut c = std::process::Command::new("tasklist.exe");
    // without session 0, Windows' own services: a third fewer to go through
    let out = quiet(c.args(["/FI", "SESSION gt 0", "/FO", "CSV", "/NH"])).stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success())?;
    let ours = candidates(&String::from_utf8_lossy(&out.stdout), &programs(apps));
    let paths = look_up(ours, known, paths_of)?;
    Some((open_apps(apps, &paths), paths))
}

/// The programs in the apps' own folders (launchers and editors), by file name in lower case.
fn programs(apps: &[(String, PathBuf)]) -> HashSet<String> {
    let files = apps.iter().filter_map(|(_, dir)| std::fs::read_dir(dir).ok()).flatten().flatten();
    files.map(|f| f.file_name().to_string_lossy().to_lowercase()).filter(|n| n.ends_with(".exe")).collect()
}

/// The processes in `tasklist /FO CSV /NH` (`"WordAI.exe","1234","Console","1","12,345 K"`) that carry one of `names`.
fn candidates(csv: &str, names: &HashSet<String>) -> Vec<Process> {
    csv.lines()
        .filter_map(|l| {
            let mut cells = l.trim().strip_prefix('"')?.split("\",\"");
            let (name, pid) = (cells.next()?.to_lowercase(), cells.next()?.parse().ok()?);
            names.contains(&name).then_some((pid, name))
        })
        .collect()
}

/// `ours` with their paths: from `known`, and `ask` once for the new ones. None when they could not be asked for.
fn look_up(ours: Vec<Process>, mut known: Paths, ask: impl FnOnce(&[u32]) -> Option<HashMap<u32, PathBuf>>) -> Option<Paths> {
    let new: Vec<u32> = ours.iter().filter(|p| !known.contains_key(p)).map(|(pid, _)| *pid).collect();
    let mut found = if new.is_empty() { HashMap::new() } else { ask(&new)? };
    Some(
        ours.into_iter()
            .map(|p| {
                let path = known.remove(&p).unwrap_or_else(|| found.remove(&p.0));
                (p, path)
            })
            .collect(),
    )
}

fn paths_of(pids: &[u32]) -> Option<HashMap<u32, PathBuf>> {
    let ids = pids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    let script = format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-Process -Id {ids} -ErrorAction SilentlyContinue | ForEach-Object {{ \"$($_.Id)|$($_.Path)\" }}; exit 0"
    );
    let out = powershell(&script).output().ok().filter(|o| o.status.success())?;
    Some(parse_paths(&String::from_utf8_lossy(&out.stdout)))
}

/// `1234|C:\…\WordAI.exe` lines; a process Windows says nothing about has no path.
fn parse_paths(text: &str) -> HashMap<u32, PathBuf> {
    let lines = text.lines().filter_map(|l| l.trim_start_matches('\u{feff}').trim().split_once('|'));
    lines.filter(|(_, path)| !path.is_empty()).filter_map(|(pid, path)| Some((pid.parse().ok()?, PathBuf::from(path)))).collect()
}

/// The apps with a process that runs from their own folder.
fn open_apps(apps: &[(String, PathBuf)], paths: &Paths) -> BTreeSet<String> {
    let folder = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let used: HashSet<String> = paths.values().flatten().filter_map(|p| p.parent()).map(folder).collect();
    apps.iter().filter(|(_, dir)| used.contains(&folder(dir))).map(|(name, _)| name.clone()).collect()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn suite() -> Vec<(String, PathBuf)> {
        ["PremiereAI", "WordAI"].map(|n| (n.to_string(), PathBuf::from(format!("C:\\Users\\A B\\Programs\\AI Suite\\{n}")))).to_vec()
    }

    fn names() -> HashSet<String> {
        ["premiereai.exe", "filmcraft.exe", "wordai.exe", "wordcraft.exe"].map(String::from).into()
    }

    const TASKS: &str = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\r\n\
        \"filmcraft.exe\",\"4312\",\"Console\",\"1\",\"812,440 K\"\r\n\
        \"WordAI.exe\",\"77\",\"Console\",\"1\",\"9.120 K\"\r\n\
        \"wordcraft.exe\",\"78\",\"Console\",\"1\",\"9.120 K\"\r\n\
        \"mywordai.exe\",\"79\",\"Console\",\"1\",\"9.120 K\"\r\n\
        \"wordai.exe\",\"not a number\",\"Console\"\r\n\"\r\n";

    #[test]
    fn another_copy_with_the_same_name_is_not_the_suites() {
        let ours = candidates(TASKS, &names());
        assert_eq!(ours.iter().map(|p| p.0).collect::<Vec<_>>(), [4312, 77, 78]);
        let answer = "4312|C:\\Program Files\\FilmCraft\\filmcraft.exe\r\n77|c:\\users\\a b\\programs\\ai suite\\wordai\\WordAI.exe\r\n78|\r\n";
        let paths = look_up(ours, Paths::new(), |_| Some(parse_paths(answer))).unwrap();
        assert_eq!(open_apps(&suite(), &paths), BTreeSet::from(["WordAI".to_string()]));
    }

    #[test]
    fn an_editor_whose_launcher_is_gone_is_still_open_and_a_tool_is_not() {
        let paths = |file: &str| Paths::from([((5, "x.exe".to_string()), Some(suite()[0].1.join(file)))]);
        assert_eq!(open_apps(&suite(), &paths("filmcraft.exe")), BTreeSet::from(["PremiereAI".to_string()]));
        assert_eq!(open_apps(&suite(), &paths("adzim\\filmcraft-cli.exe")), BTreeSet::new());
    }

    #[test]
    fn each_process_is_asked_about_once_and_forgotten_when_it_ends() {
        let word = |pid: u32| (pid, "wordai.exe".to_string());
        let exe = suite()[1].1.join("WordAI.exe");
        let first = look_up(vec![word(1), word(2)], Paths::new(), |_| Some(HashMap::from([(1, exe.clone())]))).unwrap();
        // 2 has no path, and is not asked about again either
        let next = look_up(vec![word(1), word(2), word(3)], first.clone(), |new| {
            assert_eq!(new, [3]);
            Some(HashMap::from([(3, exe.clone())]))
        });
        assert_eq!(next.unwrap().len(), 3);
        assert_eq!(look_up(vec![word(2)], first.clone(), |_| None).unwrap().len(), 1);
        // the same number, another program
        assert!(look_up(vec![(1, "filmcraft.exe".to_string())], first, |_| None).is_none());
    }

    #[test]
    fn no_processes_and_other_languages_messages_are_read_as_none() {
        for text in ["", "INFO: No tasks are running which match the specified criteria.\r\n", "\"wordai.exe\""] {
            assert!(candidates(text, &names()).is_empty());
        }
    }
}
