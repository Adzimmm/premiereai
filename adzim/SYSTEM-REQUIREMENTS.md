## System requirements

### Windows (AILauncher-Setup-*.exe)

| | Minimum | Recommended |
|---|---|---|
| System | Windows 10 or Windows 11, 64-bit (x64) | Windows 11, 64-bit |
| Processor | 64-bit (x64), 4 cores | 8 cores or more for video and effects |
| Memory | 8 GB | 16 GB or more (PremiereAI and EffectAI with 4K footage) |
| Graphics | A graphics card or chip that supports DirectX 12 or Vulkan | A separate graphics card with 4 GB of its own memory |
| Disk space | 1 GB for the download, and up to 3.7 GB for PremiereAI 0.9 GB, EffectAI 1.0 GB, VectorAI 1.0 GB and WordAI 0.75 GB, plus GridAI (not measured on Windows yet) | 10 GB free for projects, media and renders |
| Screen | 1366 × 768 | 1920 × 1080 or larger |

- **No administrator rights needed:** the setup installs for your Windows account only (in `%LOCALAPPDATA%\Programs\AILauncher`).
- **Internet:** needed for the Agent. The first time it opens, each app downloads Python 3.12 (about 30 MB), and Claude Code if you sign in to Claude.
- **The Agent:** you need your own Claude account (the Agent uses Claude Code) or ChatGPT account (the Agent uses Codex). Your plan must include Claude Code or Codex. You sign in from the Agent panel; no API key is needed.
- **Windows on Arm:** the apps are built for x64. Windows 11 on Arm runs them through its x64 emulation, but this has not been tested.

### macOS (the `.app` builds)

| | Minimum | Recommended |
|---|---|---|
| System | macOS 11 Big Sur or later | The latest macOS |
| Processor | Apple silicon (M1 or later) | M2 or later for video and effects |
| Memory | 8 GB | 16 GB or more |
| Disk space | About 1 GB for each app | 10 GB free for projects, media and renders |

- **Python 3:** the Agent needs `python3`. It comes with Apple's Command Line Tools (`xcode-select --install`) or Homebrew (`brew install python`).
- **First start:** the apps are ad-hoc signed. Right-click the app and choose **Open** the first time.
- **The Agent:** the same accounts as on Windows (Claude or ChatGPT).
