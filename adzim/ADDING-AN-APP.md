# Adding a new app to AI Suite

A new app is one entry in `adzim/apps.json` and two commands. You do not build the other apps, the launcher or the setup
again: everyone who has AI Suite 0.24 or later sees the new app with an **Install** button.

## 1. What the app's repo needs

Put the repo beside the others (`Developer\chartkraf-adzim`). It needs:

| In the repo | What it is |
|---|---|
| `Cargo.toml` | the version at the top (`version = "0.1.0"`) |
| `adzim\launcher\` | the small program that opens the app (`ChartAI.exe`). Copy it from another app, such as GridAI, and change the names |
| `adzim\brand\` | the logo: a 256 x 256 PNG, or the Mac `.icns` |
| `adzim\CHARTAI.md` | the guide the Agent reads |
| `NOTICE`, `LICENSE-MIT`, `LICENSE-APACHE` | the licences |

The Agent's brain is not in the repo. The build copies it from `adzim-agent\brain`.

## 2. The entry in `adzim/apps.json`

```json
{
  "name": "ChartAI",
  "title": "ChartAI",
  "tagline": "Charts",
  "description": "Make clear charts from your numbers.",
  "order": 80,
  "repo": "chartkraf-adzim",
  "github": "chartai",
  "crates": ["chartcraft", "chartcraft-cli"],
  "engine": "chartcraft.exe",
  "cli": "chartcraft-cli.exe",
  "launcher": "chartai-launcher.exe",
  "port": 0,
  "icon": "adzim/brand/ChartAI.icns",
  "files": ["adzim/CHARTAI.md"]
}
```

What people see:

- `name`: the folder and the program. Letters and single spaces only. Never change it later.
- `title`, `tagline` (up to 60 characters), `description` (up to 240): the text on the card.
- `order`: the place in the list, lowest first.

How it is built:

- `repo`: the folder name of the repo. `github`: its name on GitHub, where the app's zips go. `crates`: what cargo builds. `launcher`: the program that `adzim\launcher` makes.
- `port`: the app's control port, or 0 if it has none.
- `files`: other files that go into the app's `adzim` folder.

Only if the app needs them:

- `features`: cargo features. `env`: settings for the build. `ico`: a ready `.ico`.
- `release_notes`: a script that prints the "What's new" text. `ffmpeg`: `true` puts ffmpeg into the app's own zip (`-Zips`).
- `needs`: what must be installed first. Without it, the shared tools: `["tools"]`.
- `min_suite`: the oldest AI Suite that can install the app.

The app's repo on GitHub must be public: AI Suite downloads the app from its releases. Add its name to `public_repos`.

## 3. Build it and publish it

Commit and push first, in the app's repo and in `adzim-agent`. Then, in `filmcraft-adzim`:

```powershell
pwsh adzim\build-windows.ps1 -Apps ChartAI
pwsh adzim\publish-apps.ps1 -Apps ChartAI
```

The second command publishes nothing yet. It shows what would change. If it looks right:

```powershell
pwsh adzim\publish-apps.ps1 -Apps ChartAI -Publish
```

It makes a release in the app's own repo with the zip, then changes the list in `Adzimmm/AI-Suite`. Only the list tells AI
Suite about it: a push alone brings nobody an update.

Try the app from `dist\windows\AI Suite` before you publish it.

## 4. What people see

- AI Suite reads the list when it starts. ChartAI is there with its logo, text, size and **Install**.
- Without the internet, AI Suite shows the last list it saved.
- AI Suite 0.23 and older does not show new apps. It says that a newer AI Suite is out.

## Later

| You want to | Command |
|---|---|
| Update an app | the same commands. Raise the version in its `Cargo.toml` and commit first |
| Move an app out of the release `suite` into its own repo | `publish-apps.ps1 -Apps ChartAI -Move`, then again with `-Publish` (the same zip; nobody downloads it again) |
| Change only a text or the logo | `pwsh adzim\publish-apps.ps1 -Apps ChartAI -TextOnly -Publish` (a new logo must be in `dist` first: build the app) |
| Publish newer shared tools | `build-windows.ps1 -Tools`, then `publish-apps.ps1 -Apps tools -Publish` (everyone downloads about 310 MB) |
| Publish a new AI Suite | raise the version in `apps\aiclient-hub\Cargo.toml` and commit, then `build-windows.ps1 -Launcher -Setup`, then `publish-apps.ps1 -Launcher -Publish` |
| Publish everything that is newer | `publish-apps.ps1 -All`, then again with `-Publish` |

- **A change in `adzim-agent`'s panel** (`src\`) reaches people only with new builds of the apps. Each app's repo needs a
  new commit too, because AI Suite tells builds apart by the app's commit. A new brain has a release of its own.
- **Old files:** the script names the files that are no longer used. Remove them after some days, not at once: someone
  may be downloading one.
- **Other releases** in `Adzimmm/AI-Suite`, such as one for the Mac, must not be the "Latest": use
  `gh release create ... --latest=false`. AI Suite reads only the latest release, and that must stay `suite`.
