//! PremiereAI's launcher on Windows: what `adzim/app-launcher.zsh` does on the Mac.
//!
//! Installed as `<App>\PremiereAI.exe` beside the engine (`filmcraft.exe`), `adzim\` (the brain, build.json)
//! and `tools\` (codex.exe, uv.exe, ffmpeg.exe): its own, or the suite's `..\tools` (`tools_dir`). It:
//! 1. reads `adzim\build.json`: `app_name`, `port`, `engine`;
//! 2. keeps the data in `%APPDATA%\<app_name>` (projects' recovery, settings) and Adzim's in its `adzim\`;
//! 3. writes a fresh control token (64 hex) and the port there, for the brain and its MCP server;
//! 4. starts the brain (`adzim\agent_boot.py adzim_otak`, no console window: the newest good copy on this PC, or the one
//!    in `adzim\`; both come from the adzim-agent repo), then the app with
//!    `--control <port>`, and waits; when the app quits, the brain is ended too.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// CREATE_NO_WINDOW: console programs (uv, python, codex) run without a window.
#[cfg(windows)]
fn no_window(c: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    c.creation_flags(0x0800_0000)
}
#[cfg(not(windows))]
fn no_window(c: &mut Command) -> &mut Command {
    c
}

/// A string field of a flat JSON object (build.json is written by our own scripts: no escapes in these values).
fn field(json: &str, key: &str) -> Option<String> {
    let at = json.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start();
    if let Some(s) = rest.strip_prefix('"') {
        return s.find('"').map(|e| s[..e].to_string());
    }
    let end = rest.find([',', '}']).unwrap_or(rest.len());
    Some(rest[..end].trim().to_string())
}

/// 64 hex digits from the OS's randomness (std's RandomState keys come from it).
fn token() -> String {
    (0..4)
        .map(|i| {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(i);
            h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
            format!("{:016x}", h.finish())
        })
        .collect()
}

/// A message box without any extra crate: PowerShell's.
fn alert(title: &str, text: &str) {
    let ps = format!(
        "Add-Type -AssemblyName PresentationFramework; [System.Windows.MessageBox]::Show('{}', '{}') | Out-Null",
        text.replace('\'', "''"),
        title.replace('\'', "''")
    );
    let _ = no_window(Command::new("powershell.exe").args(["-NoProfile", "-Command", &ps])).status();
}

fn log_file(p: &Path) -> Stdio {
    std::fs::OpenOptions::new().create(true).append(true).open(p).map_or_else(|_| Stdio::null(), Stdio::from)
}

/// Whether a PremiereAI engine from this folder is running: Windows lets nobody open a running program's file for writing. By
/// its file, not its name: an official FilmCraft's `filmcraft.exe` elsewhere on the PC is another program.
fn running(engine: &Path) -> bool {
    match std::fs::OpenOptions::new().write(true).open(engine) {
        Err(e) if e.raw_os_error() == Some(32) => true, // ERROR_SHARING_VIOLATION
        // a folder this account can't write to: by the name after all
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => name_running(engine),
        _ => false,
    }
}

/// Whether any program with the engine's file name is running.
fn name_running(engine: &Path) -> bool {
    let name = engine.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    no_window(Command::new("tasklist").args(["/FI", &format!("IMAGENAME eq {name}"), "/FO", "CSV", "/NH"]).stdin(Stdio::null()).stderr(Stdio::null()))
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains(&format!("\"{name}\"")))
        .unwrap_or(false)
}

/// `s` as a JSON string.
fn json(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Sends each request to the open app's control channel, one line each, and stops at the first one it does not do.
fn ask(port: u16, requests: &[String]) -> std::io::Result<()> {
    let mut app = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(1))?;
    app.set_read_timeout(Some(Duration::from_secs(70)))?; // the app gives up on a request after a minute
    let mut replies = BufReader::new(app.try_clone()?);
    for r in requests {
        app.write_all(format!("{r}\n").as_bytes())?;
        let mut reply = String::new();
        replies.read_line(&mut reply)?;
        if !reply.replace(' ', "").contains("\"ok\":true") {
            return Err(std::io::Error::other(reply));
        }
    }
    Ok(())
}

/// The files on this command line, as full paths (the open app has another working folder).
fn files() -> Vec<String> {
    std::env::args_os()
        .skip(1)
        .filter(|a| !a.to_string_lossy().starts_with('-'))
        .map(|a| std::path::absolute(&a).unwrap_or_else(|_| PathBuf::from(a)).to_string_lossy().into_owned())
        .collect()
}

/// What asks the open PremiereAI for `files`: a project opens as from its own menu, which asks to save unsaved changes
/// first (`ui.menu.invoke` is the menu), and media is imported into the open
/// project. Then its window comes to the front.
fn open_requests(token: &str, files: &[String]) -> Vec<String> {
    let project = files.iter().find(|f| Path::new(f).extension().is_some_and(|e| e.eq_ignore_ascii_case("fcproj")));
    let command = match project {
        Some(p) => format!("{{\"command\": \"file.open\", \"params\": {{\"path\": {}}}}}", json(p)),
        None => {
            let paths: Vec<String> = files.iter().map(|f| json(f)).collect();
            format!("{{\"command\": \"file.import\", \"params\": {{\"paths\": [{}]}}}}", paths.join(", "))
        }
    };
    [("ui.menu.invoke", command.as_str()), ("ui.focus", "{}")]
        .iter()
        .map(|(m, p)| format!("{{\"id\": 1, \"token\": {}, \"method\": \"{m}\", \"params\": {p}}}", json(token)))
        .collect()
}

/// The folder with uv.exe, codex.exe and the other tools: the app's own `tools\` when it has one (its folder copied
/// alone), else the one the suite's apps share, beside their folders.
fn tools_dir(here: &Path) -> PathBuf {
    let own = here.join("tools");
    match here.parent() {
        Some(suite) if !own.join("uv.exe").is_file() => suite.join("tools"),
        _ => own,
    }
}

fn main() {
    let exe = std::env::current_exe().expect("own path");
    let here = exe.parent().expect("own folder").to_path_buf();
    let build = std::fs::read_to_string(here.join("adzim/build.json")).unwrap_or_default();
    let app = field(&build, "app_name").filter(|s| !s.is_empty()).unwrap_or_else(|| "PremiereAI".into());
    let port: u16 = field(&build, "port").and_then(|p| p.parse().ok()).unwrap_or(9879);
    let engine = here.join(field(&build, "engine").filter(|s| !s.is_empty()).unwrap_or_else(|| "filmcraft.exe".into()));

    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| here.clone());
    let data = base.join(&app);
    let dir = data.join("adzim");
    let _ = std::fs::create_dir_all(&dir);

    // open already: it gets the files (it may only just have been started: its channel answers within seconds)
    if running(&engine) {
        let files = files();
        let start = Instant::now();
        let given = !files.is_empty()
            && loop {
                let token = std::fs::read_to_string(dir.join("token")).unwrap_or_default();
                match ask(port, &open_requests(token.trim(), &files)) {
                    Ok(()) => break true,
                    // not listening yet
                    Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::TimedOut) && start.elapsed() < Duration::from_secs(20) => {
                        std::thread::sleep(Duration::from_millis(500));
                    }
                    Err(_) => break false,
                }
            };
        if files.is_empty() {
            alert(&app, &format!("{app} is already open. Close it first to open it again."));
        } else if !given {
            alert(&app, &format!("{app} is already open and could not open this file:\n{}\n\nOpen it from {app}'s File menu.", files.join("\n")));
        }
        return;
    }
    if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
        alert(&app, &format!("{app} can't start: another program is using port {port}. Close that program first."));
        return;
    }
    let tok = token();
    let _ = std::fs::write(dir.join("port"), port.to_string());
    let _ = std::fs::write(dir.join("token"), &tok);

    // the tools first on PATH, for the app, the brain and everything they start
    let tools = tools_dir(&here);
    let path = std::env::join_paths(std::iter::once(tools.clone()).chain(std::env::var_os("PATH").iter().flat_map(std::env::split_paths))).unwrap_or_default();
    let env = |c: &mut Command| {
        c.env("PATH", &path)
            .env("ADZIM_DIR", &dir)
            .env("ADZIM_TOOLS", &tools)
            .env("FILMCRAFT_DATA_DIR", &data)
            .env("VIDEOKRAF_CLI", here.join("adzim/filmcraft-cli.exe"));
    };

    // a brain left from a crash: end it (its pid is kept beside the token)
    if let Some(pid) = std::fs::read_to_string(dir.join("brain.pid")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())) {
        // only while it is still a uv or python process: that number may belong to another program by now
        let image = no_window(Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]).stdin(Stdio::null()).stderr(Stdio::null()))
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase())
            .unwrap_or_default();
        if image.contains("\"uv.exe\"") || image.contains("\"python") {
            let _ = no_window(Command::new("taskkill").args(["/F", "/T", "/PID", &pid]).stdout(Stdio::null()).stderr(Stdio::null())).status();
        }
    }
    // the login screen's flags and state from before: the brain checks the login again when it starts
    for f in ["login", "login_cancel", "logout", "login.json"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    let otak = dir.join("otak.log");
    if otak.is_file() {
        let _ = std::fs::rename(&otak, dir.join("otak.prev.log"));
    }
    // with the Python that comes with the tools (nothing to download on a new computer), else the one uv gets
    let start_brain = || {
        let python = tools.join("python").join("python.exe");
        let mut c = if python.is_file() {
            let mut c = Command::new(python);
            c.args(["-I", "-B"]);
            c
        } else {
            let mut c = Command::new(tools.join("uv.exe"));
            c.args(["run", "--quiet", "--no-project", "--python", "3.12", "--script"]);
            c
        };
        c.arg(here.join("adzim/agent_boot.py")).arg("adzim_otak");
        env(&mut c);
        c.env("ADZIM_PPID", std::process::id().to_string()); // this program lives as long as the app
        c.current_dir(&dir).stdin(Stdio::null()).stdout(log_file(&otak)).stderr(log_file(&otak));
        let brain = no_window(&mut c).spawn().ok();
        if let Some(b) = &brain {
            let _ = std::fs::write(dir.join("brain.pid"), b.id().to_string());
        }
        (brain, Instant::now())
    };
    let (mut brain, mut started) = start_brain();

    let mut app_cmd = Command::new(&engine);
    app_cmd.arg("--control").arg(port.to_string()).args(std::env::args_os().skip(1)).env("FILMCRAFT_CONTROL_TOKEN", &tok);
    env(&mut app_cmd);
    app_cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(log_file(&dir.join("app.log")));
    let status = app_cmd.spawn().and_then(|mut c| {
        loop {
            if let Some(s) = c.try_wait()? {
                return Ok(s);
            }
            // a brain that ended (it could not start, or crashed) is started again while the app is open
            let ended = brain.as_mut().is_none_or(|b| !matches!(b.try_wait(), Ok(None)));
            if ended && started.elapsed() > Duration::from_secs(10) {
                (brain, started) = start_brain();
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });
    if let Err(e) = &status {
        alert(&app, &format!("{app} could not start: {e}\n{}", engine.display()));
    }
    // the app is gone: the brain too (its chat is saved after every answer)
    if let Some(b) = brain {
        let _ = no_window(Command::new("taskkill").args(["/F", "/T", "/PID", &b.id().to_string()]).stdout(Stdio::null()).stderr(Stdio::null())).status();
        let _ = std::fs::remove_file(dir.join("brain.pid"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apps_own_tools_win_over_the_shared_ones() {
        let suite = std::env::temp_dir().join(format!("premiereai-tools-test-{}", std::process::id()));
        let app = suite.join("App");
        std::fs::create_dir_all(app.join("tools")).unwrap();
        assert_eq!(tools_dir(&app), suite.join("tools"), "a tools folder without uv.exe is not one");
        std::fs::write(app.join("tools").join("uv.exe"), "").unwrap();
        assert_eq!(tools_dir(&app), app.join("tools"));
        let _ = std::fs::remove_dir_all(&suite);
    }

    #[test]
    fn a_windows_path_survives_in_a_request() {
        let r = open_requests("t", &["C:\\My \"cut\"\\a.fcproj".to_string()]).join("\n");
        assert!(r.contains(r#""C:\\My \"cut\"\\a.fcproj""#), "{r}");
    }

    #[test]
    fn an_engine_counts_as_running_by_its_file_not_its_name() {
        let dir = std::env::temp_dir().join(format!("premiereai-running-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // this test's own program is running; a copy of it with the same name is not
        let me = std::env::current_exe().unwrap();
        let copy = dir.join(me.file_name().unwrap());
        std::fs::copy(&me, &copy).unwrap();
        assert!(running(&me) && !running(&copy));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
