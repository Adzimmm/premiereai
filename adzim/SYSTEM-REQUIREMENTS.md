## System requirements

### Windows (AI-Suite-Setup-*.exe)

| | Minimum | Recommended |
|---|---|---|
| System | Windows 10 or Windows 11, 64-bit (x64) | Windows 11, 64-bit |
| Processor | 64-bit (x64), 4 cores | 8 cores or more for video and effects |
| Memory | 8 GB | 16 GB or more (PremiereAI and EffectAI with 4K footage) |
| Graphics | A graphics card or chip that supports DirectX 12 or Vulkan | A separate graphics card with 4 GB of its own memory |
| Disk space | Under 1 GB for the download, and up to 2.7 GB for all seven apps: 0.8 GB for the tools they share, VectorAI 0.5 GB, PhotoAI 0.4 GB, WordAI and EffectAI 0.3 GB each, PremiereAI 0.2 GB, GridAI and AudioAI 0.1 GB each | 10 GB free for projects, media and renders |
| Screen | 1366 × 768 | 1920 × 1080 or larger |

- **No administrator rights needed:** the setup installs for your Windows account only (in `%LOCALAPPDATA%\Programs\AI Suite`).
- **Internet:** needed for the Agent. The setup checks whether this PC has Claude Code and offers to install it (about 300 MB); without it, your first Claude sign-in does. Codex (for ChatGPT) and Python come with the setup.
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
