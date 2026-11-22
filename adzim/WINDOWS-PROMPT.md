# Prompt: VideoKraf + Adzim on Windows

Paste everything below the line into Claude Code (or Codex) on the Windows PC, in an empty folder such as
`%USERPROFILE%\Developer`.

---

You are setting up **VideoKraf with Adzim** on this Windows PC. It already works on the owner's Mac, and you are
porting it here. Work step by step. Check each step really works before you move on, and never say "done" without
having checked. Ask me only when you are truly blocked.

## What this is

- **VideoKraf** belongs to **AdzimKraf**, my own brand. It is my fork of **FilmCraft**, an open-source Rust video
  editor (github.com/storytold/filmcraft, MIT OR Apache-2.0, forked at v0.20.1).
- The ArtCraft name, logos and wordmark are trademarks: never use them. Keep FilmCraft's licence and NOTICE files.
- **Adzim** is the AI chat panel inside VideoKraf (`crates/ui-egui/src/panels/adzim_ai.rs`). The panel has no AI of
  its own. A separate "brain" program (`adzim/adzim_otak.py`) talks to VideoKraf over its local control channel
  (`--control PORT`, `127.0.0.1` only, with a fresh 64-hex token on every start). The brain answers with:
  - **Claude**: Claude Code CLI, `claude -p`, Opus by default.
  - **ChatGPT**: Codex CLI, `codex exec`.

  Both run locally on the user's own plan, with **no API keys**. Each one gets only two MCP servers:
  `videokraf` (`filmcraft-cli mcp --bridge`) and `studio` (`adzim/studio_mcp.py`). They get no shell.
- **Panel features**, all already in the fork:
  - Brain switch (Claude or ChatGPT), plus model and effort pickers.
  - Shift+Enter for a new line.
  - Media references through "+" or drag-and-drop.
  - A clickable usage ring.
  - The Adzim logo opens a menu with a proxy switch (showing %) and **Transcribe (Whisper)** with a language
    picker.
  - The UI and system text are in **English**. Adzim replies in the user's language (Malay, English or a mix).
- **Look:** palette "Malam neon": accent `#E8445F`, VideoKraf neon `#FF5470`, icon body `#15151C`. There is no
  updater, no Discord button, and the app data lives in `%APPDATA%\VideoKraf`.
- **Studio (from my Adzim-Ai-V1 repo):**
  - `overlay_render` renders Remotion overlays as **ProRes 4444 with alpha** and returns preview stills. Adzim then
    puts them on a track above the footage, timed to the Whisper word timings.
  - `cloud_brief` / `cloud_status` send a brief to the Adzim-Ai-V1 cloud studio (Claude Code cloud), which delivers
    the render through Google Drive.
  - Style guide: `adzim/styles/paper-cutout.md` (my Vox paper cutout).

## 1. Get the code

Use the first source that exists:

1. **My private fork on GitHub:** `git clone -b adzim https://github.com/Adzimmm/filmcraft-adzim.git`
2. **A git bundle** I copied to this PC (`filmcraft-adzim.bundle`). It holds only my commits on top of FilmCraft
   v0.20.1 (commit `cedf0c9b`), so start from upstream:
   `git clone https://github.com/storytold/filmcraft filmcraft-adzim`, then `cd filmcraft-adzim`,
   `git remote rename origin upstream`, `git bundle verify ..\filmcraft-adzim.bundle`,
   `git fetch ..\filmcraft-adzim.bundle adzim:adzim`, `git checkout adzim`.

If neither exists, stop and ask me. Do not rebuild it from memory.

Then clone my studio repo next to it: `git clone https://github.com/Adzimmm/Adzim-Ai-V1.git` (private). It holds the
Remotion guide that Adzim reads and the cloud studio. Make a branch `adzim-windows` in the fork and commit there,
with small commits.

## 2. Tools (check what is installed first; install only what is missing, and tell me what you install)

- Rust (MSVC toolchain), Visual Studio Build Tools with C++, git.
- Python 3.11 or newer, and `uv`.
- Node 22 or newer (with npm/npx), and `ffmpeg` on the PATH.
- **Claude Code**, the native Windows installer (`claude.exe`, not only an npm `.cmd` shim), and the
  **Codex CLI**. Check that both are signed in: `claude -p "say ok"` and `codex exec "say ok"`.
- Google Drive for desktop, for the cloud studio's renders. Note where "My Drive" is mounted (often `G:\My Drive`).

## 3. Build

`cargo build --release -p filmcraft -p filmcraft-cli`. Fix any Windows-only build errors in the fork's changes
without changing behaviour. Upstream FilmCraft builds on Windows; its packaging is in `packaging/windows/`.

## 4. Port the macOS-only parts (keep the Mac versions working: choose by platform)

1. **Launcher:** write `adzim/videokraf.ps1`, the Windows twin of `adzim/videokraf` and `adzim/app-launcher.zsh`.
   It must:
   - Use `%APPDATA%\VideoKraf\adzim` as its folder (`ADZIM_DIR`), and make it private to the current user.
   - Refuse to start if port 9877 is taken.
   - Write the `port` file.
   - Make a new token from 32 random bytes (`RandomNumberGenerator`), written as hex to the `token` file. Lock that
     file to the current user with `icacls`: remove inheritance and grant only the user.
   - Stop an old brain process. Find it by its command line (`Get-CimInstance Win32_Process`), never by name
     alone.
   - Start `filmcraft.exe --control 9877`, with `FILMCRAFT_CONTROL_TOKEN` set only for that process.
   - Start the brain with `pythonw` (no console window) about 3 s later, logging to `otak.log`.
   - Never print the token, and never put it on any command line.
2. **MCP launcher:** replace `mcp-videokraf.sh` with a cross-platform `adzim/mcp_videokraf.py`. It reads `port` and
   `token`, puts the token only in the child's environment, and runs `filmcraft-cli mcp --bridge 127.0.0.1:<port>`.
   Point both brains at it through `sys.executable`. Keep the `.sh` for macOS, or switch the Mac to the `.py` too.
3. **The brain (`adzim_otak.py`):**
   - Default `DIR` = `%APPDATA%\VideoKraf\adzim`.
   - Resolve `claude` and `codex` with `shutil.which`, and prefer real `.exe` files. Running `.cmd` shims through
     `cmd.exe` mangles arguments that hold quotes or newlines, and prompts do.
   - Use UTF-8 pipes and `CREATE_NO_WINDOW`.
   - Codex usage is read from `%USERPROFILE%\.codex\sessions`.
   - `textutil` (Word documents) is macOS-only: use `python-docx`, or skip those files with a note.
4. **Whisper:** `adzim/whisper_worker.py` uses mlx-whisper, which runs on Apple silicon only. On Windows use
   **faster-whisper** with `large-v3-turbo`: CUDA float16 on an NVIDIA GPU, otherwise CPU int8. Choose the
   dependencies with `sys_platform` markers in the uv script header. Keep **exactly** the same output protocol:
   `STAGE download`, `STAGE transcribe`, `PCT 0.42`, then `RESULT {"language", "words": [{"w", "s", "e"}]}`.
   Then Transcribe in Adzim's menu works unchanged. Malay must work when "Malay" is picked.
5. **Cutouts:** `adzim/cutout.swift` uses macOS Vision. On Windows, add `adzim/cutout.py`, a uv script with
   **rembg** (`birefnet-general` or `isnet-general-use`). It runs locally and uploads nothing. It writes a PNG with
   alpha, cropped to the subject. In `studio_mcp.py`, `cutout_tool()` picks Swift on macOS and this on Windows.
6. **Studio (`studio_mcp.py`):**
   - Run `npm`/`npx` through their resolved paths.
   - Keep its own npm cache (`--cache <ADZIM_DIR>\npm-cache`).
   - ffmpeg previews stay as they are.
   - `drive_root()` checks `ADZIM_DRIVE_ROOT`, then searches every drive for
     `My Drive\claude\motion-archive\Adzim-Ai-V1`.
   - **Cloud:** creating a new cloud session (`claude --cloud "<brief>"`) needs a real terminal, and there is no
     `script` on Windows. So use a saved session: `cloud_session` in `settings.json` (a `session_…` or `cse_…`
     ID or URL) with `claude --cloud <id> -p "<brief>"`, which needs no terminal. If no session is saved, say so
     plainly. Do not fake it.
   - Make the paths in `adzim/styles/paper-cutout.md` work on both systems: relative to the Drive root, not
     `~/Desktop`.
7. **File dialogs (important):** on macOS, a modal file dialog shown inside the frame crashed winit when Adzim's
   brain polled the control channel ("tried to handle event while another event is currently being handled").
   The fork now shows dialogs off the frame (`run_dialog_off_thread` in `apps/filmcraft/src/main.rs`, for Linux and
   macOS). On Windows, **test it**: open File > Import and leave it open for 30 s while the brain is running. If the
   app freezes or crashes, add `windows` to those `cfg`s. rfd's Windows dialogs can run on their own thread.
8. **Installing:** write `adzim/make_app.ps1`, the twin of `adzim/make_app.sh`. It must:
   - Build release.
   - Copy into `%LOCALAPPDATA%\Programs\VideoKraf\`: the app, `filmcraft-cli.exe`, the brain files, `STUDIO.md`,
     `styles\`, and the overlay template without `node_modules`.
   - Create a **Start Menu shortcut "VideoKraf"** with the VideoKraf icon (`assets\app-icon\filmcraft.ico`, which
     the fork already replaced with the VideoKraf icon). It runs the launcher hidden.
   - Then Windows Search finds "VideoKraf". Check that the window and taskbar show the VideoKraf icon and title.

## 5. Check it all (with real runs, not by reading code)

Do these checks on a separate test instance: port 9878, `FILMCRAFT_DATA_DIR` and `ADZIM_DIR` in a temp folder.
Never touch my real session while testing.

1. VideoKraf opens from the Start Menu, and the Adzim panel says the brain is connected.
2. **ChatGPT:** "import <a short talking clip> and make a new sequence from it". The clip lands on the timeline.
   Then do the same edit with **Claude**. Use a cheap model for tests.
3. The usage ring shows numbers for both brains.
4. Proxy switch: the % rises to "All N clips ready".
5. Transcribe (Malay): words appear in the transcript (`transcript.inspect`).
6. "Buat overlay tajuk animasi untuk 3 saat pertama ikut suara": a `.mov` (ProRes 4444 with alpha) lands on V2, and
   an exported frame (`file.exportFrame`) shows the footage behind the title.
7. Paper style: an overlay using `cutouts` with a picture from Drive
   `Projects\cip-transistor\Sumber\C2_wafer.png`, `TornLabel`, `Cutout` and `HandArrow`. The cutout has no grey
   box.
8. File > Import is left open while the brain is running: no crash.
9. `cloud_status` finds a test file in a fake Drive folder (use `ADZIM_DRIVE_ROOT`).

## Rules

- No API keys: only the user's own Claude Code and Codex sign-ins.
- The control channel stays on `127.0.0.1`, with the token in a private file.
- The brains get no shell tools, and Codex keeps `-s read-only` and `--ignore-user-config`.
- Never commit tokens, `.env` files, `node_modules` or build output.
- The interface, logs and docs are in English. Explain to me in Malay what you did and what is left.
- Do not change how the Mac version works. If a shared file must change, keep the macOS path working.
