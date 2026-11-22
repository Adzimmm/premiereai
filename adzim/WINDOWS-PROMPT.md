# Prompt: VideoKraf + ChatGPT on Windows

Paste everything below the line into Codex or Claude Code on the Windows PC, in a folder such as
`%USERPROFILE%\Developer`. Put `filmcraft-adzim.bundle` in that same folder first.

---

You are setting up **VideoKraf with its ChatGPT panel** on this Windows PC. It already works on my Mac, and you are making the
Windows version. Work step by step. Check that each step really works before moving on, and never say "done"
without having checked. Ask me only when you are truly blocked. Explain to me in Malay what you did and what is
left. Everything inside the app (interface, logs, docs) stays in English.

## What this is

- **VideoKraf** belongs to **AdzimKraf**, my own brand. It is my fork of **FilmCraft**, an open-source Rust video
  editor (github.com/storytold/filmcraft, MIT OR Apache-2.0, forked at v0.20.1, commit `cedf0c9b`).
- The ArtCraft name, logos and wordmark are trademarks: never use them. Keep FilmCraft's licence and NOTICE files.
- **Adzim** is the AI chat panel inside VideoKraf (`crates/ui-egui/src/panels/adzim_ai.rs`). The panel has no AI of
  its own. A separate "brain" program (`adzim/adzim_otak.py`) talks to VideoKraf over its local control channel
  (`--control PORT`, `127.0.0.1` only, with a fresh 64-hex token on every start).
- **On Windows the assistant is called "ChatGPT", not "Adzim".** The UI stays exactly like mine (same layout, look,
  colours, menu and features); only the name changes. See step 4b.
- **This Windows version uses ChatGPT only:** the **Codex CLI** (`codex exec`) on my own ChatGPT sign-in, with
  **no API keys**. There is no Claude brain on Windows.
- **No Adzim-Ai-V1:** that is my separate cloud studio. Leave out everything that depends on it:
  - the `cloud_brief` and `cloud_status` tools;
  - cloning the Adzim-Ai-V1 repo;
  - copying its Remotion guide;
  - asset paths in my Google Drive under `motion-archive/Adzim-Ai-V1`.
- **Keep Remotion, Node.js and ffmpeg, and add three.js:** Adzim makes motion graphics locally and puts them on the
  timeline.
- **Panel features already in the fork:**
  - Model and effort pickers.
  - Shift+Enter for a new line.
  - Media references through "+" or drag-and-drop.
  - A clickable usage ring.
  - The Adzim logo opens a menu with a proxy switch (showing %) and **Transcribe (Whisper)** with a language
    picker.
  - Adzim replies in the user's language (Malay, English or a mix).
- **Look:** palette "Malam neon": accent `#E8445F`, VideoKraf neon `#FF5470`, icon body `#15151C`. There is no
  updater and no Discord button, and app data lives in `%APPDATA%\VideoKraf`.

## 1. Get the code

`filmcraft-adzim.bundle` holds only my commits on top of FilmCraft v0.20.1. Start from upstream:

```
git clone https://github.com/storytold/filmcraft filmcraft-adzim
cd filmcraft-adzim
git remote rename origin upstream
git bundle verify ..\filmcraft-adzim.bundle
git fetch ..\filmcraft-adzim.bundle adzim:adzim
git checkout adzim
git switch -c adzim-windows
```

Commit on `adzim-windows` in small steps.

## 2. Tools (check first; install only what is missing, and tell me what you install)

- Rust (MSVC toolchain), Visual Studio Build Tools with C++, git.
- Python 3.11 or newer, and `uv`.
- **Node.js 22 or newer** (npm/npx) and **ffmpeg** on the PATH.
- **Codex CLI**, signed in: check with `codex exec "say ok"`. Prefer the real `codex.exe` binary over an npm
  `.cmd` shim.

## 3. Build

`cargo build --release -p filmcraft -p filmcraft-cli`. Fix any Windows-only build errors in the fork's changes
without changing behaviour. Upstream FilmCraft builds on Windows; its packaging is in `packaging/windows/`.

## 4. Make it ChatGPT-only

- **Panel (`adzim_ai.rs`):** on Windows, show only ChatGPT. Hide the Claude/ChatGPT switch, or show ChatGPT alone.
  Make `chatgpt` the default brain, and make the usage ring show Codex usage.
- **Brain (`adzim_otak.py`):** on Windows, never call `claude`. The brain is always `chatgpt`. The catalog comes
  from `codex debug models`.
- **Codex flags stay exactly as they are:**
  - `codex exec --json --ignore-user-config --skip-git-repo-check -s read-only`
  - `approval_policy="never"`
  - the `videokraf` and `studio` MCP servers with `default_tools_approval_mode="approve"`
  - `tool_timeout_sec` long enough for renders
- Read Codex usage from `%USERPROFILE%\.codex\sessions`.

## 4b. Name the assistant "ChatGPT" (same UI as mine)

- Add ONE setting for the assistant's display name, for example `ASSISTANT_NAME` in `adzim_ai.rs`: "ChatGPT" on
  Windows, "Adzim" on macOS (`cfg!(target_os = "windows")`). The brain gets the same name from the
  `ADZIM_ASSISTANT_NAME` environment variable, which the launcher sets. Never hard-code the name in more places.
- Wherever the user sees the name, show "ChatGPT":
  - the dock panel's title (`PanelKind::AdzimAi` in `dock.rs`);
  - the header and status text;
  - the avatar letter ("C" instead of "A");
  - the welcome text and suggestions;
  - the menu, tooltips and automation labels;
  - the brain's system messages ("Sorry, ChatGPT ran into a problem: …", "Transcribed N clips.").
- Instructions: `ADZIM.md` must say "You are **ChatGPT**, the AI assistant inside VideoKraf", with the same rules
  (bilingual replies, how to work, references, motion graphics). `STUDIO.md` says "ChatGPT" wherever it says
  "Adzim".
- Keep internal names as they are, so the code stays shared with the Mac: `adzim.*` control methods, file and
  module names, `ADZIM_DIR`, and the `%APPDATA%\VideoKraf\adzim` folder. The user never sees these.
- Leave out the Claude/ChatGPT brain switch (there is one brain), but keep the model and effort pickers, the usage
  ring and the logo menu exactly as they are.

## 5. Port the macOS-only parts (keep the Mac versions working: choose by platform)

1. **Launcher:** write `adzim/videokraf.ps1`, the Windows twin of `adzim/videokraf` and `adzim/app-launcher.zsh`.
   It must:
   - Use `%APPDATA%\VideoKraf\adzim` as its folder (`ADZIM_DIR`), private to the current user.
   - Refuse to start if port 9877 is taken.
   - Write the `port` file.
   - Make a new token from 32 random bytes (`RandomNumberGenerator`), written as hex to the `token` file. Lock that
     file with `icacls`: remove inheritance and grant only the current user.
   - Stop an old brain process. Find it by its command line (`Get-CimInstance Win32_Process`), never by name
     alone.
   - Start `filmcraft.exe --control 9877`, with `FILMCRAFT_CONTROL_TOKEN` set only for that process.
   - Start the brain with `pythonw` (no console window) about 3 s later, logging to `otak.log`.
   - Never print the token, and never put it on any command line.
2. **MCP launcher:** replace `mcp-videokraf.sh` with a cross-platform `adzim/mcp_videokraf.py`. It reads `port` and
   `token`, puts the token only in the child's environment, and runs `filmcraft-cli mcp --bridge 127.0.0.1:<port>`.
   Codex starts it through `sys.executable`.
3. **The brain:**
   - Default `DIR` = `%APPDATA%\VideoKraf\adzim`.
   - Resolve `codex` with `shutil.which`, and prefer an `.exe`. Running `.cmd` shims through `cmd.exe` mangles
     prompts that hold quotes or newlines.
   - Use UTF-8 pipes and `CREATE_NO_WINDOW`.
   - `textutil` (Word references) is macOS-only: use `python-docx`, or skip those files with a note.
4. **Whisper:** `adzim/whisper_worker.py` uses mlx-whisper, which runs on Apple silicon only. On Windows use
   **faster-whisper** with `large-v3-turbo`: CUDA float16 on an NVIDIA GPU, otherwise CPU int8. Choose the
   dependencies with `sys_platform` markers in the uv script header. Keep **exactly** the same output protocol:
   `STAGE download`, `STAGE transcribe`, `PCT 0.42`, then `RESULT {"language", "words": [{"w", "s", "e"}]}`.
   Then Transcribe in Adzim's menu works unchanged. Malay must work when "Malay" is picked.
5. **Cutouts:** `adzim/cutout.swift` uses macOS Vision. On Windows, add `adzim/cutout.py`, a uv script with
   **rembg** (`birefnet-general` or `isnet-general-use`). It runs locally and uploads nothing. It writes a PNG with
   alpha, cropped to the subject. `cutout_tool()` in `studio_mcp.py` picks the tool by platform.
6. **Studio (`studio_mcp.py`):**
   - On Windows, list and serve only `overlay_render`: remove `cloud_brief` and `cloud_status` there.
   - Run `npm`/`npx` through their resolved paths, and keep its own npm cache (`--cache <ADZIM_DIR>\npm-cache`).
   - ffmpeg previews stay as they are.
7. **three.js in the overlay template (`adzim/overlay`):**
   - Add `@remotion/three@4.0.541`, `three@0.187.0` and `@react-three/fiber@9.8.2` (they fit React 19.3.1 and
     Remotion 4.0.541; tested on the Mac).
   - Render with `--gl=angle` whenever an overlay uses `ThreeCanvas`: add the flag in `overlay_render`, either
     always or when the code imports `@remotion/three`.
   - In `adzim/STUDIO.md`, tell Adzim:
     - Use `<ThreeCanvas width height camera>` from `@remotion/three`.
     - Drive every motion from `useCurrentFrame()`, never from `useFrame` or clocks.
     - A transparent background needs no `background` on the fill, and works for 3D overlays too.
   - Prove it with a small spinning-chip overlay (box meshes, lights, a `TornLabel` on top).
8. **Remove the Adzim-Ai-V1 parts on Windows:**
   - In `STUDIO.md`: drop the Cloud studio section and the "Remotion guide" lines.
   - In `adzim/styles/paper-cutout.md`: keep the look (palette, torn labels, white-border cutouts, motion), but
     drop the Drive asset paths. Pictures come from the editor's references or files they name.
   - In `adzim_otak.py`: drop the guide copy.
   - In `ADZIM.md`: no mention of a cloud studio.
9. **File dialogs (important):** on macOS, a modal file dialog shown inside the frame crashed winit while Adzim's
   brain polled the control channel ("tried to handle event while another event is currently being handled").
   The fork shows dialogs off the frame (`run_dialog_off_thread` in `apps/filmcraft/src/main.rs`, for Linux and
   macOS). On Windows, **test it**: open File > Import and leave it open for 30 s while the brain is running. If the
   app freezes or crashes, add `windows` to those `cfg`s.
10. **Installing:** write `adzim/make_app.ps1`, the twin of `adzim/make_app.sh`. It must:
    - Build release.
    - Copy into `%LOCALAPPDATA%\Programs\VideoKraf\`: the app, `filmcraft-cli.exe`, the brain files, `STUDIO.md`,
      `styles\`, and the overlay template without `node_modules`.
    - Create a **Start Menu shortcut "VideoKraf"** with the VideoKraf icon (`assets\app-icon\filmcraft.ico`). It runs
      the launcher hidden.
    - Check that Windows Search finds "VideoKraf", and that the window and taskbar show its icon and title.

## 6. Check it all (with real runs, not by reading code)

Do these checks on a separate test instance: port 9878, `FILMCRAFT_DATA_DIR` and `ADZIM_DIR` in a temp folder.

1. VideoKraf opens from the Start Menu. The panel is titled "ChatGPT", looks exactly like the Mac's Adzim panel,
   and says it is connected. "Adzim" appears nowhere the user can see (check the panel, its menu, tooltips and
   replies), and the Mac build still says "Adzim".
2. "Import <a short talking clip> and make a new sequence from it": the clip lands on the timeline.
3. The usage ring shows Codex numbers.
4. Proxy switch: the % rises to "All N clips ready".
5. Transcribe (Malay): words appear in the transcript (`transcript.inspect`).
6. "Buat overlay tajuk animasi untuk 3 saat pertama ikut suara": a `.mov` (ProRes 4444 with alpha) lands on V2,
   and an exported frame (`file.exportFrame`) shows the footage behind the title.
7. Paper style: an overlay with `cutouts` (any picture on a plain background), `TornLabel`, `Cutout` and
   `HandArrow`. The cutout has no background box.
8. three.js: a 3D overlay renders (`--gl=angle`), and its preview shows the model lit, not black.
9. File > Import is left open while the brain is running: no crash.

## Rules

- No API keys: only my own Codex sign-in.
- The control channel stays on `127.0.0.1`, with the token in a private file.
- The brain gets no shell tools. Codex keeps `-s read-only` and `--ignore-user-config`.
- Never commit tokens, `.env` files, `node_modules` or build output.
- "ChatGPT" is OpenAI's trademark; this is my personal build. Do not add OpenAI's logo; the avatar is a plain
  letter.
- Do not change how the Mac version works. If a shared file must change, keep the macOS path working.
