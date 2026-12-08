# Prompt: build AiClient on Windows (PremiereAI (Client) + VectorAI (Client), my own Windows build)

Paste everything below the line into Codex or Claude Code on the Windows PC. Open it in a folder such as
`%USERPROFILE%\Developer`.

---

You are building **AiClient** on this Windows PC: my own installer for my Windows PC (not for sale), holding two apps.
- **PremiereAI (Client)** is a video editor, from my fork `filmcraft-adzim`.
- **VectorAI (Client)** is a vector editor, from my fork `vektorkraf-adzim`.

Both have an AI chat panel ("Adzim") with two brains, picked automatically per message:
- motion graphics (PremiereAI) and design work such as logos and illustrations (VectorAI) go to **Claude Opus 5.5** (medium effort), through Claude Code;
- everything else goes to **ChatGPT Sol** (default effort), through the Codex CLI.

I sign in to my own accounts with the app's buttons. There are no API keys.

How to work:
- Go step by step, and check that each step really works before moving on.
- Never say "done" without having checked.
- Explain to me in Malay what you did and what is left.
- Everything inside the apps stays in English.
- Ask me only when you are truly blocked. Logins (GitHub, ChatGPT) are mine: ask me to do them.
- Never push to `upstream` (storytold).
- Commit only on branch `adzim`. Push to `origin` only when I say so.
- Never use the ArtCraft name or logos. Keep LICENSE and NOTICE files in every app.

## What is already in the code (made on my Mac)
- **Client flag in `adzim\build.json`.** With `"client": true`:
  - the panel shows "Auto" instead of a brain switch and model pickers. The Adzim menu has "Log in to Claude" and
    "Sign out of Claude";
  - the local-repo self-update is replaced by a check of `latest.json` in the PRIVATE repo
    `Adzimmm/aiclient-releases`, and a newer version shows a "Download" button.
  - Because the repo is private, the check and the download fall back to the GitHub CLI (`gh api`,
    `gh release download`) when plain curl gets a 404. So `gh auth login` must be done once on this PC.
- **Windows launcher, `adzim\launcher`** (Rust, std only). It becomes `PremiereAI (Client).exe`. When started it:
  1. keeps the app's data in `%APPDATA%\PremiereAI (Client)`, and writes the control port (9879) and a fresh token
     to that folder's `adzim\`;
  2. puts `tools\` first on PATH;
  3. starts the brain with `tools\uv.exe run --python 3.12 adzim\adzim_otak.py` (no console window);
  4. starts `filmcraft.exe --control 9879`;
  5. ends the brain when the app quits.
- **The brain (`adzim\adzim_otak.py`) on Windows:**
  - `ADZIM_CLIENT=1` means automatic routing: motion graphics go to Claude, everything else to ChatGPT;
  - the MCP bridge is `mcp_videokraf.py` (the Mac uses a bash script);
  - Whisper is faster-whisper on the CPU;
  - the Apple-only cutout tool is hidden.
- **`adzim\build-client.ps1`** builds everything into `dist\aiclient\`:
  - the `AiClient\` folder;
  - `AiClient-<ver>.zip`;
  - `AiClient-Setup-<ver>.exe`, a per-user Inno Setup installer that needs no admin;
  - `latest.json`.
  It downloads `uv.exe`, `codex.exe` and `ffmpeg.exe` (the LGPL build) into each app's `tools\`. It calls
  `vektorkraf-adzim\adzim\build-client-part.ps1` to stage VectorAI (Client), and skips it with a warning if that file
  isn't there yet.

## Steps
1. **Tools.** Install what is missing, then check each with `--version`:
   - Git, GitHub CLI and PowerShell 7: `winget install Git.Git GitHub.cli Microsoft.PowerShell`.
   - Rust: `winget install Rustlang.Rustup`, then `rustup default stable-msvc`.
   - The Visual Studio 2022 Build Tools with "Desktop development with C++":
     `winget install Microsoft.VisualStudio.2022.BuildTools`, and add that workload in the Visual Studio Installer.
   - Inno Setup 6: `winget install JRSoftware.InnoSetup`.
2. **Code.**
   - Ask me to run `gh auth login`.
   - Clone both forks side by side and check out branch `adzim` in each:
     `gh repo clone Adzimmm/premiereai filmcraft-adzim -- -b adzim` and the VectorAI fork (ask me its repo name).
   - FilmCraft's build may need `craft-fonts` and `craft-i18n` checked out inside the repo (see
     `.github/workflows/nightly-build.yml`). If the build asks for them, clone them the same way the workflow does.
3. **Build.** In `filmcraft-adzim`, run `pwsh adzim\build-client.ps1 -Version 1.0 -Notes "First release"`.
   - The first build is long (30–60 min).
   - Fix real build errors in the code. Keep each fix small and explain it to me.
   - If a GitHub asset name changed (codex, uv, ffmpeg), update the pattern in build-client.ps1.
4. **Test as a client.** Do this on a Windows user that has no developer tools if possible. Otherwise do it here,
   but don't rely on anything outside the app's `tools\`.
   - Run `AiClient-Setup-1.0.exe`. SmartScreen will warn, because the installer is unsigned: More info → Run anyway.
   - Open **PremiereAI (Client)** from the Start menu:
     - the window opens;
     - the Adzim panel shows "ChatGPT · Ready" within about a minute (the first start downloads Python);
     - there is no Claude/ChatGPT switch, only "Auto".
   - The panel shows a "Sign in to ChatGPT" screen. Press **Log in with ChatGPT**: the sign-in page opens in the browser, with no command window. Ask me to sign in there; the panel then switches to the chat by itself. Then send "tambah satu sequence baru" and check
     that a sequence appears.
   - Import a short video, place it on the timeline, and ask Adzim to cut it in half.
   - Adzim menu → Transcribe: a short clip gets captions (the first time downloads the model).
   - Close the app and check that no `python`, `uv` or `codex` process is left (Task Manager).
   - Check that the data is in `%APPDATA%\PremiereAI (Client)` and nowhere else.
   - Do the same for **VectorAI (Client)**, if it was packaged.
   - Logs, if something fails: `%APPDATA%\PremiereAI (Client)\adzim\otak.log` and `app.log`.
5. **Update check and Update now.**
   - The repo `Adzimmm/aiclient-releases` exists and is private.
   - Build a 1.1 too (`-Version 1.1`), and upload its installer as release `v1.1` when I say so. Put the 1.1
     `latest.json` that build wrote (it has `installer`, `sha256` and `size`) in the repo's main branch.
   - With 1.0 installed, open PremiereAI (Client): a "PremiereAI (Client) 1.1 is available" banner shows
     **Update now**, Download and Later.
   - Press **Update now**:
     - the download shows a %;
     - the app closes (asking to save first if work is open);
     - the installer runs on its own, closes VectorAI (Client) if it is open, and opens PremiereAI (Client) again;
     - the Adzim menu then says 1.1.
   - Check the same from VectorAI (Client).
   - Then put back the `latest.json` that matches what clients really have.
6. **Release.**
   - Show me the files and sizes before uploading anything.
   - Then, when I say so: `gh release create v1.0 dist\aiclient\AiClient-Setup-1.0.exe --repo Adzimmm/aiclient-releases`,
     and commit `latest.json` to that repo.
7. **Report back:**
   - what works;
   - what you changed (commit it on `adzim` with a clear message);
   - what doesn't work yet on Windows.

## AiClient Monitor (on my Mac)
- Every client app checks in with my monitor backend (Supabase project `aiclient-monitor`):
  - on start, every 5 minutes, and before each message;
  - it sends one usage row per message (which brain, how long; never the text).
- This PC's id and secret are in `%APPDATA%\AiClient\device.json`, shared by both apps.
- From the **AiClient Monitor** app on my Mac I can:
  - see each PC's use;
  - set a daily message limit and a daily motion-graphics (Claude) limit;
  - pause access.
- A paused PC stays paused while it is offline (it keeps the last answer in `adzim\monitor.json`).
- To check after installing:
  - this PC shows up in AiClient Monitor within a minute of opening PremiereAI (Client);
  - pausing it there makes Adzim answer "Adzim is paused on this computer."

## Known limits (tell clients)
- The installer is unsigned: SmartScreen warns once. A code-signing certificate removes that later.
- Motion graphics (three.js, rendered in headless Chrome) need Node.js LTS installed. Without it, Adzim says so and the rest works.
- The subject cutout (Apple Vision) is Mac-only and is not in the Windows build.
- Motion graphics need Claude signed in (Adzim menu → Log in to Claude); everything else needs ChatGPT signed in.

## Build 1.1 (an update on a PC that built 1.0)
Paste this part alone into Codex or Claude Code on the Windows PC:

> Update AiClient to **1.1** on this PC. 1.0 was built here before from `filmcraft-adzim` and `vektorkraf-adzim`.
> 1. In both folders: `git checkout adzim`, then `git pull origin adzim`. If either has local changes, show them to me first.
> 2. VectorAI is now merged with the newest VectorCraft, so its build is long again. PremiereAI is FilmCraft v0.21.1.
> 3. In `filmcraft-adzim`: `pwsh adzim\build-client.ps1 -Version 1.1 -Notes "Both AI brains in VectorAI, AiClient Monitor, Bots"`.
>    Fix only real build errors, in small commits on `adzim`, and tell me each one in Malay.
> 4. Install `dist\aiclient\AiClient-Setup-1.1.exe` over 1.0, then check in both apps:
>    - the panel is called **Bots** and shows "Auto", with no brain switch and no model pickers;
>    - the Bots menu shows two rows, **Claude** and **ChatGPT**, each signed in, or with a Log in button that opens the browser;
>    - PremiereAI (Client): "tambah satu sequence baru" works (ChatGPT); a motion graphic goes to Claude;
>    - VectorAI (Client): "tukar warna objek ni jadi biru" works (ChatGPT); "buat logo ringkas" goes to Claude;
>    - this PC shows up in AiClient Monitor on my Mac (I will check), with app and version 1.1.
> 5. Show me the installer's name and size. When I say so:
>    `gh release create v1.1 dist\aiclient\AiClient-Setup-1.1.exe --repo Adzimmm/aiclient-releases --title "AiClient 1.1" --notes "..."`,
>    and commit the `latest.json` this build wrote to that repo's main branch.
> 6. Report in Malay: what works, what you changed, what doesn't work yet.
