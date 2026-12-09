//! AiClient's launcher on Windows: what `adzim/app-launcher.zsh` does on the Mac.
//!
//! Installed as `<App>\PremiereAI (Client).exe` beside the engine (`filmcraft.exe`), `adzim\` (the brain, build.json)
//! and `tools\` (codex.exe, uv.exe, ffmpeg.exe). It:
//! 1. reads `adzim\build.json`: `app_name`, `port`, `engine`;
//! 2. keeps the data in `%APPDATA%\<app_name>` (projects' recovery, settings) and Adzim's in its `adzim\`;
//! 3. writes a fresh control token (64 hex) and the port there, for the brain and its MCP server;
//! 4. starts the brain (`uv run --python 3.12 adzim\adzim_otak.py`, no console window), then the app with
//!    `--control <port>`, and waits; when the app quits, the brain is ended too.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

fn main() {
    let exe = std::env::current_exe().expect("own path");
    let here = exe.parent().expect("own folder").to_path_buf();
    let build = std::fs::read_to_string(here.join("adzim/build.json")).unwrap_or_default();
    let app = field(&build, "app_name").filter(|s| !s.is_empty()).unwrap_or_else(|| "PremiereAI (Client)".into());
    let port: u16 = field(&build, "port").and_then(|p| p.parse().ok()).unwrap_or(9879);
    let engine = here.join(field(&build, "engine").filter(|s| !s.is_empty()).unwrap_or_else(|| "filmcraft.exe".into()));
    // a client build (AiClient) or the editor's own app on Windows (adzim/build-windows.ps1: "client": false)
    let client = field(&build, "client").as_deref() != Some("false");

    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| here.clone());
    let data = base.join(&app);
    let dir = data.join("adzim");
    let _ = std::fs::create_dir_all(&dir);

    if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
        alert(&app, &format!("{app} is already open (port {port} is in use). Close the other one first."));
        return;
    }
    let tok = token();
    let _ = std::fs::write(dir.join("port"), port.to_string());
    let _ = std::fs::write(dir.join("token"), &tok);

    // the app's own tools first on PATH, for the app, the brain and everything they start
    let tools = here.join("tools");
    let path = std::env::join_paths(std::iter::once(tools.clone()).chain(std::env::var_os("PATH").iter().flat_map(std::env::split_paths)))
        .unwrap_or_default();
    let env = |c: &mut Command| {
        c.env("PATH", &path)
            .env("ADZIM_DIR", &dir)
            .env("ADZIM_TOOLS", &tools)
            .env("FILMCRAFT_DATA_DIR", &data)
            .env("VIDEOKRAF_CLI", here.join("adzim/filmcraft-cli.exe"));
        if client {
            c.env("ADZIM_CLIENT", "1");
        }
    };

    // a brain left from a crash: end it (its pid is kept beside the token)
    if let Some(pid) = std::fs::read_to_string(dir.join("brain.pid")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        let _ = no_window(Command::new("taskkill").args(["/F", "/T", "/PID", &pid]).stdout(Stdio::null()).stderr(Stdio::null())).status();
    }
    // the login screen's flags and state from before: the brain checks the login again when it starts
    for f in ["login", "login_cancel", "logout", "login.json"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    let otak = dir.join("otak.log");
    if otak.is_file() {
        let _ = std::fs::rename(&otak, dir.join("otak.prev.log"));
    }
    let mut brain = Command::new(tools.join("uv.exe"));
    brain.args(["run", "--quiet", "--no-project", "--python", "3.12", "--script"]).arg(here.join("adzim/adzim_otak.py"));
    env(&mut brain);
    brain.current_dir(&dir).stdin(Stdio::null()).stdout(log_file(&otak)).stderr(log_file(&otak));
    let brain = no_window(&mut brain).spawn().ok();
    if let Some(b) = &brain {
        let _ = std::fs::write(dir.join("brain.pid"), b.id().to_string());
    }

    let mut app_cmd = Command::new(&engine);
    app_cmd.arg("--control").arg(port.to_string()).args(std::env::args_os().skip(1)).env("FILMCRAFT_CONTROL_TOKEN", &tok);
    env(&mut app_cmd);
    app_cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(log_file(&dir.join("app.log")));
    let status = app_cmd.spawn().and_then(|mut c| c.wait());
    if let Err(e) = &status {
        alert(&app, &format!("{app} could not start: {e}\n{}", engine.display()));
    }
    // the app is gone: the brain too (its chat is saved after every answer)
    if let Some(b) = brain {
        let _ = no_window(Command::new("taskkill").args(["/F", "/T", "/PID", &b.id().to_string()]).stdout(Stdio::null()).stderr(Stdio::null())).status();
        let _ = std::fs::remove_file(dir.join("brain.pid"));
    }
}
