//! What differs between Windows and the Mac: folders, file names, the system's own programs, and how an app is laid out,
//! opened and seen to be in use. The Mac's rules that need no Mac are in mac.rs (adzim/SUITE-FORMAT.md, section 4).
//! shortcut.rs (the Start menu) is for Windows only.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;

use crate::{mac, update};

/// The Mac (Windows is the only other system AI Suite is for).
pub const MAC: bool = !cfg!(windows);

/// The app list in the release.
pub const LIST_FILE: &str = if MAC { "suite-mac.json" } else { "suite.json" };
/// The list whose words every computer's cards show, so an app is described alike on Windows and the Mac: Windows'.
pub const WORDS_FILE: &str = "suite.json";

/// A system's variable that is a folder.
fn folder(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The user's own folder.
pub fn home() -> Option<PathBuf> {
    folder(if MAC { "HOME" } else { "USERPROFILE" })
}

/// Where the Mac's programs keep their settings.
fn app_support() -> Option<PathBuf> {
    Some(home()?.join("Library").join("Application Support"))
}

/// Where the apps keep their settings, each in a folder of its own.
pub fn settings_dir() -> Option<PathBuf> {
    if MAC { app_support() } else { folder("APPDATA") }
}

/// `AI Suite Data`: the suite's own folder for what it keeps, apart from the apps and from the user's files.
pub fn data_dir() -> Option<PathBuf> {
    let base = if MAC { app_support()? } else { folder("LOCALAPPDATA")? };
    Some(base.join("AI Suite Data"))
}

/// The folder the apps are in: on Windows AI Suite's own; on the Mac `/Applications` when the user can write there, else
/// `~/Applications` (made with the first app). `AICLIENT_ROOT` names another one.
pub fn install_root() -> PathBuf {
    let own = || std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    folder("AICLIENT_ROOT").or_else(if MAC { applications } else { own }).unwrap_or_default()
}

fn applications() -> Option<PathBuf> {
    let all = Path::new("/Applications");
    let mut c = Command::new("/bin/test");
    let writable = quiet(c.arg("-w").arg(all)).status().is_ok_and(|s| s.success());
    if writable { Some(all.to_path_buf()) } else { Some(home()?.join("Applications")) }
}

/// What the apps' folder is called in a message.
pub const ROOT_NAME: &str = if MAC { "Applications folder" } else { "AI Suite folder" };

/// Whether this is a Mac with Apple silicon, also when this program itself runs there as an Intel one.
pub fn apple_silicon() -> bool {
    static ARM: OnceLock<bool> = OnceLock::new();
    *ARM.get_or_init(|| {
        let ask = || {
            let mut c = Command::new("/usr/sbin/sysctl");
            quiet(c.args(["-n", "hw.optional.arm64"])).stderr(Stdio::null()).output().is_ok_and(|o| o.stdout.starts_with(b"1"))
        };
        MAC && (cfg!(target_arch = "aarch64") || ask())
    })
}

/// Where an app (or the shared tools) is installed. On the Mac `<name>.app`, also at the top of its zip.
pub fn app_dir(root: &Path, name: &str) -> PathBuf {
    if MAC { mac::bundle(root, name) } else { root.join(name) }
}

/// The app a folder's name in [`install_root`] stands for.
pub fn app_name(folder: &str) -> Option<&str> {
    if MAC { mac::bundle_name(folder) } else { Some(folder) }
}

/// The app's `adzim` folder: `build.json`, the icons, the brain.
pub fn adzim_dir(app: &Path) -> PathBuf {
    if MAC { mac::adzim_dir(app) } else { app.join("adzim") }
}

/// The app's own logo, as a PNG.
pub fn icon(app: &Path, name: &str) -> Option<Vec<u8>> {
    if MAC {
        let icns = app.join("Contents").join("Resources").join(format!("{name}.icns"));
        return mac::icon_png(&std::fs::read(icns).ok()?);
    }
    std::fs::read(adzim_dir(app).join("icon.png")).ok()
}

/// One of the app's programs.
pub fn program(app: &Path, name: &str) -> PathBuf {
    if MAC { mac::programs_dir(app).join(name) } else { app.join(exe(name)) }
}

/// A program's file name.
pub fn exe(name: &str) -> String {
    if MAC { name.to_string() } else { format!("{name}.exe") }
}

/// How an app that is open already takes a file on the Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// Finder's way: it opens the file in the window it has.
    Documents,
    /// Its launcher runs once more, with the file.
    Again,
    /// Not at all: only from its own File menu.
    Nothing,
}

/// What starts an app, with a file to open. On Windows its launcher, which decides what becomes of the file when the app
/// is open already; on the Mac `open`, by what the app `takes` then (None: it is not open).
pub fn launch(app: &Path, name: &str, file: Option<&Path>, takes: Option<Takes>) -> Command {
    if !MAC {
        let mut c = Command::new(program(app, name));
        c.current_dir(app).args(file);
        return c;
    }
    let mut c = Command::new("/usr/bin/open");
    match (file, takes) {
        (Some(f), Some(Takes::Documents)) => c.arg("-a").arg(app).arg(f),
        (Some(f), Some(Takes::Again)) => c.arg("-n").arg("-a").arg(app).arg("--args").arg(f),
        (Some(f), None) => c.arg("-a").arg(app).arg("--args").arg(f),
        _ => c.arg(app),
    };
    quiet(&mut c);
    c
}

/// Starts a program that goes on by itself. On the Mac somebody has to wait for its end, or it stays in the list of
/// processes.
pub fn start(mut c: Command) -> std::io::Result<()> {
    let mut child = c.spawn()?;
    if MAC {
        let _ = std::thread::Builder::new().name("hub-child".into()).spawn(move || child.wait());
    }
    Ok(())
}

/// Console programs (curl, PowerShell) run without a window; on the Mac with a PATH that has the brains' tools, and in a
/// group of their own ([`end`]).
pub fn quiet(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        static PATH: OnceLock<Option<std::ffi::OsString>> = OnceLock::new();
        if let Some(path) = PATH.get_or_init(|| mac::path(&home()?, std::env::var_os("PATH"))) {
            c.env("PATH", path);
        }
        c.process_group(0);
    }
    c.stdin(Stdio::null())
}

/// Ends a program started by way of [`quiet`]. On the Mac what it started goes with it: a cancelled `curl … | bash`
/// would go on installing, and hold on to the output that is being read.
pub fn end(child: &mut Child) {
    if MAC && matches!(child.try_wait(), Ok(None)) {
        let _ = Command::new("/bin/kill").args(["-KILL", &format!("-{}", child.id())]).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
}

/// Ends a program and all it started. Not for a sign-in: the browser may be among them, with all the user's pages.
pub fn end_all(child: &mut Child) {
    if !MAC && matches!(child.try_wait(), Ok(None)) {
        let mut c = Command::new(system_tool("taskkill"));
        let _ = quiet(c.args(["/F", "/T", "/PID", &child.id().to_string()])).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    end(child);
}

/// Opens a page in the browser, or a folder.
pub fn open(what: &str) {
    let mut c = Command::new(if MAC { "/usr/bin/open" } else { "explorer.exe" });
    quiet(c.arg(what));
    let _ = start(c);
}

/// Windows PowerShell itself, whatever the PATH has.
pub fn powershell_exe() -> PathBuf {
    let exe = system32().join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    if exe.is_file() { exe } else { PathBuf::from("powershell.exe") }
}

fn system32() -> PathBuf {
    folder("SystemRoot").unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("System32")
}

/// Windows PowerShell with no window; what a script works on goes in as variables, never as part of it.
pub fn powershell(script: &str) -> Command {
    let mut c = Command::new(powershell_exe());
    quiet(c.args(["-NoProfile", "-NonInteractive", "-Command", script])).stderr(Stdio::null());
    c
}

/// The system's own curl and tar (and the Mac's ditto and codesign): `System32\<name>.exe` or `/usr/bin/<name>` itself, not
/// one a PATH may hold.
pub fn system_tool(name: &str) -> PathBuf {
    if MAC {
        return Path::new("/usr/bin").join(name);
    }
    system32().join(exe(name))
}

/// What the Agent's notifications of an app keep in Windows' registry for this user, its name and picture
/// (adzim-agent/brain/agent_alert.py makes the key).
fn notification_key(app: &str) -> Option<String> {
    let letters: String = app.split(' ').collect();
    update::valid_name(app).then(|| format!(r"HKCU\Software\Classes\AppUserModelId\AISuite.{letters}"))
}

/// Windows' own reg.exe, to delete only that key.
fn delete_notification_key(app: &str) -> Option<Command> {
    let mut c = Command::new(system_tool("reg"));
    quiet(c.args(["delete", &notification_key(app)?, "/f"])).stdout(Stdio::null()).stderr(Stdio::null());
    Some(c)
}

/// Forgets it, for an uninstalled app. There may be none, and nothing depends on it: any error is passed over.
pub fn forget_notifications(app: &str) {
    if !MAC && let Some(mut c) = delete_notification_key(app) {
        let _ = c.status();
    }
}

/// Says what the disk of `dir` has free (Rust's own library can't tell); [`read_free`] reads the answer.
pub fn free_space(dir: &Path) -> Command {
    if MAC {
        let mut c = Command::new("/bin/df");
        c.arg("-Pk").arg(dir);
        return c;
    }
    let mut c = powershell("[IO.DriveInfo]::new([IO.Path]::GetPathRoot($env:AISUITE_DIR)).AvailableFreeSpace");
    c.env("AISUITE_DIR", dir);
    c
}

/// Bytes.
pub fn read_free(answer: &str) -> Option<u64> {
    if MAC { mac::free_bytes(answer) } else { answer.trim().parse().ok() }
}

/// Every process's whole command line, on the Mac; None when it does not say.
pub fn processes() -> Option<String> {
    let mut c = Command::new("/bin/ps");
    let out = quiet(c.args(["-axww", "-o", "command="])).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether another program has this file open. (A Mac does not say: false.)
pub fn held_open(file: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let alone = std::fs::OpenOptions::new().read(true).share_mode(0).open(file);
        alone.is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        false
    }
}

/// Windows' answer when somebody else has a file open.
const SHARING_VIOLATION: i32 = 32;

/// Whether this file is a program or library that runs now. Windows lets nobody write to one, so opening it for writing
/// (nothing is written) tells, without a list of the computer's processes. (A Mac lets one be written to: [`processes`].)
pub fn in_use(file: &Path) -> bool {
    let program = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("dll"));
    program && std::fs::OpenOptions::new().write(true).open(file).is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn only_the_apps_own_notification_key_is_deleted() {
        let args = |app: &str| delete_notification_key(app).map(|c| c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>());
        let key = r"HKCU\Software\Classes\AppUserModelId\AISuite.WordAI";
        assert_eq!(args("WordAI").unwrap(), ["delete", key, "/f"]);
        assert_eq!(args("Word AI").unwrap()[1], key, "as agent_alert.py writes a name with a space");
        // never the key above it, another one, or an option of reg.exe
        for bad in ["", " ", ".", "*", "..\\x", "WordAI\\x", "WordAI /va", "/va", "WordAI\"", "NUL"] {
            assert!(args(bad).is_none(), "{bad:?}");
        }
        assert!(delete_notification_key("WordAI").is_some_and(|c| Path::new(c.get_program()).is_absolute()));
    }
}
