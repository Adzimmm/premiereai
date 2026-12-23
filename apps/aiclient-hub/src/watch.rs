//! Notices that something on the disk changed: a sign-in made or ended in an app's Agent panel, Codex or Claude Code
//! installed or removed. Only a look at a few files' times, in a thread of its own and only while the window can be seen;
//! what follows from a change is up to the window.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

/// Between two looks. A change counts once two looks in a row agree on it, so it is known within twice this.
const EVERY: Duration = Duration::from_millis(1500);

/// A file as far as its disk tells: when it was written and how long it is; None when it is not there.
pub type Mark = Option<(PathBuf, Option<SystemTime>, u64)>;

pub fn mark(file: &Path) -> Mark {
    let m = std::fs::metadata(file).ok().filter(|m| m.is_file())?;
    Some((file.to_path_buf(), m.modified().ok(), m.len()))
}

/// What was seen, to tell a change once.
struct Seen<T> {
    told: Option<T>,
    last: Option<T>,
}

impl<T: PartialEq + Clone> Seen<T> {
    fn new() -> Self {
        Self { told: None, last: None }
    }

    /// Whether `now` is news. The first look never is, and neither is one that is still changing: a file that is deleted
    /// and written again is one change.
    fn changed(&mut self, now: T) -> bool {
        let settled = self.last.as_ref() == Some(&now);
        self.last = Some(now.clone());
        if self.told.is_none() {
            self.told = Some(now);
            return false;
        }
        let news = settled && self.told.as_ref() != Some(&now);
        if news {
            self.told = Some(now);
        }
        news
    }
}

struct State {
    /// Where the tools may be.
    dirs: Vec<PathBuf>,
    awake: bool,
    changed: bool,
    /// What is there now is known already.
    known: bool,
    over: bool,
}

struct Shared {
    state: Mutex<State>,
    bell: Condvar,
}

fn hold(s: &Shared) -> MutexGuard<'_, State> {
    s.state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The thread that looks. It ends with this.
pub struct Watcher {
    shared: Arc<Shared>,
}

impl Watcher {
    /// `look` is given the tools' folders; `wake` is called when what it answers has changed.
    pub fn start<T: PartialEq + Clone + Send + 'static>(
        dirs: Vec<PathBuf>,
        look: impl Fn(&[PathBuf]) -> T + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared { state: Mutex::new(State { dirs, awake: true, changed: false, known: false, over: false }), bell: Condvar::new() });
        let s = shared.clone();
        // (without the thread the window still checks when it comes to the front)
        let _ = std::thread::Builder::new().name("hub-watch".into()).spawn(move || {
            let mut seen = Seen::new();
            loop {
                let dirs = {
                    let mut state = s.bell.wait_while(hold(&s), |x| !x.awake && !x.over).unwrap_or_else(PoisonError::into_inner);
                    if state.over {
                        return;
                    }
                    if std::mem::take(&mut state.known) {
                        seen = Seen::new();
                    }
                    state.dirs.clone()
                };
                if seen.changed(look(&dirs)) {
                    hold(&s).changed = true;
                    wake();
                }
                drop(s.bell.wait_timeout_while(hold(&s), EVERY, |x| !x.over && !x.known));
            }
        });
        Self { shared }
    }

    /// Whether it looks: not while the window is minimised. Awake again, it sees what changed meanwhile.
    pub fn awake(&self, awake: bool) {
        let mut s = hold(&self.shared);
        if s.awake != awake {
            s.awake = awake;
            self.shared.bell.notify_all();
        }
    }

    pub fn dirs(&self, dirs: Vec<PathBuf>) {
        hold(&self.shared).dirs = dirs;
    }

    /// The window is asking anew right now, so what is there at this moment is no news.
    pub fn known(&self) {
        let mut s = hold(&self.shared);
        (s.known, s.changed) = (true, false);
        self.shared.bell.notify_all();
    }

    /// Whether there was a change since this was last asked.
    pub fn changed(&self) -> bool {
        std::mem::take(&mut hold(&self.shared).changed)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        hold(&self.shared).over = true;
        self.shared.bell.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    /// The changes told while one file goes through `steps`, each looked at three times.
    fn told(name: &str, steps: &[&dyn Fn(&Path)]) -> Vec<usize> {
        let file = std::env::temp_dir().join(format!("hub watch {name} {}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut seen = Seen::new();
        assert!((0..3).all(|_| !seen.changed(mark(&file))), "nothing changed yet");
        let all = steps.iter().map(|step| {
            step(&file);
            (0..3).filter(|_| seen.changed(mark(&file))).count()
        });
        let all = all.collect();
        let _ = std::fs::remove_file(&file);
        all
    }

    #[test]
    fn each_change_is_told_once_and_no_change_never() {
        let write = |f: &Path| std::fs::write(f, "signed in").unwrap();
        let later = |f: &Path| {
            let time = SystemTime::now() + Duration::from_secs(60);
            std::fs::OpenOptions::new().write(true).open(f).unwrap().set_modified(time).unwrap();
        };
        let gone = |f: &Path| std::fs::remove_file(f).unwrap();
        assert_eq!(told("all", &[&write, &|_| (), &later, &gone, &|_| ()]), [1, 0, 1, 1, 0]);
    }

    #[test]
    fn a_file_written_anew_is_one_change_and_one_put_back_is_none() {
        let mut seen = Seen::new();
        assert_eq!([1, 1, 0, 2, 2, 2].into_iter().filter(|n| seen.changed(*n)).count(), 1);
        assert_eq!([0, 2, 2].into_iter().filter(|n| seen.changed(*n)).count(), 0);
    }

    #[test]
    fn a_sleeping_watcher_does_not_look_and_catches_up() {
        let (looks, value) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let (l, v) = (looks.clone(), value.clone());
        let w = Watcher::start(
            Vec::new(),
            move |_| {
                l.fetch_add(1, Ordering::SeqCst);
                v.load(Ordering::SeqCst)
            },
            || (),
        );
        let wait = |until: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !until() && start.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait(&|| looks.load(Ordering::SeqCst) > 0);
        w.awake(false);
        // (one look may have been under way)
        std::thread::sleep(EVERY + EVERY / 2);
        let before = looks.load(Ordering::SeqCst);
        value.store(1, Ordering::SeqCst);
        std::thread::sleep(EVERY * 2);
        assert_eq!((looks.load(Ordering::SeqCst), w.changed()), (before, false));
        w.awake(true);
        let told = std::cell::Cell::new(false);
        wait(&|| {
            told.set(told.get() || w.changed());
            told.get()
        });
        assert!(told.get());
        // a change the window made itself, and asked about
        value.store(2, Ordering::SeqCst);
        w.known();
        std::thread::sleep(EVERY * 3);
        assert!(!w.changed());
    }
}
