//! An app's shortcut in the Start menu, as the setup used to make it: `<App>.lnk`, with the app's own icon. Windows' own
//! WScript.Shell writes and reads it, from a hidden PowerShell. An app may also be installed on its own, outside the
//! suite, with a shortcut of that same name: that one is never changed or deleted here.

use std::fs;
use std::path::{Path, PathBuf};

use crate::platform::{adzim_dir, app_dir, exe, powershell};

/// The user's own Start menu folder; None when Windows does not say, and on a Mac, which has none.
pub fn menu() -> Option<PathBuf> {
    let data = std::env::var_os("APPDATA").filter(|v| cfg!(windows) && !v.is_empty())?;
    Some(PathBuf::from(data).join("Microsoft").join("Windows").join("Start Menu").join("Programs"))
}

/// Makes the shortcut of the app in `root`, over an older one of its own. Answers whether it is there and opens the app.
pub fn make(menu: &Path, root: &Path, name: &str) -> bool {
    const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; $s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:AISUITE_LINK); \
         $s.TargetPath = $env:AISUITE_EXE; $s.WorkingDirectory = $env:AISUITE_DIR; \
         if (Test-Path -LiteralPath $env:AISUITE_ICON) { $s.IconLocation = $env:AISUITE_ICON + ',0' }; $s.Save()";
    if fs::create_dir_all(menu).is_err() {
        return false;
    }
    let dir = app_dir(root, name);
    let Some(link) = links(menu, name).into_iter().find(|l| !l.exists() || opens(l, &dir)) else { return false };
    let mut c = powershell(SCRIPT);
    c.env("AISUITE_LINK", &link).env("AISUITE_EXE", dir.join(exe(name))).env("AISUITE_DIR", &dir);
    c.env("AISUITE_ICON", adzim_dir(&dir).join("icon.ico")).stdout(std::process::Stdio::null());
    let made = c.status().is_ok_and(|s| s.success());
    // read back: a path this Windows' old code page can't write is saved with question marks
    if made && !opens(&link, &dir) {
        let _ = fs::remove_file(&link);
        return false;
    }
    made
}

/// The shortcuts that open the app in `root`. Asked while the app is still there: Windows may have written its path in
/// another way (a short name in full), and only an existing one can be compared.
pub fn of(menu: &Path, root: &Path, name: &str) -> Vec<PathBuf> {
    links(menu, name).into_iter().filter(|l| l.is_file() && opens(l, &app_dir(root, name))).collect()
}

/// The names a shortcut of the app can have: the second when another copy of the app has the first.
fn links(menu: &Path, name: &str) -> [PathBuf; 2] {
    [menu.join(format!("{name}.lnk")), menu.join(format!("{name} (AI Suite).lnk"))]
}

/// Whether a shortcut opens a program inside `dir`.
fn opens(link: &Path, dir: &Path) -> bool {
    const SCRIPT: &str =
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; (New-Object -ComObject WScript.Shell).CreateShortcut($env:AISUITE_LINK).TargetPath";
    let Ok(out) = powershell(SCRIPT).env("AISUITE_LINK", link).output() else { return false };
    let text = String::from_utf8_lossy(&out.stdout);
    let target = Path::new(text.trim_start_matches('\u{feff}').trim());
    match (fs::canonicalize(target), fs::canonicalize(dir)) {
        (Ok(t), Ok(d)) => t.starts_with(d),
        _ => Path::new(&target.to_string_lossy().to_lowercase()).starts_with(dir.to_string_lossy().to_lowercase()),
    }
}
