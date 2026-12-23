# AI Suite: the app list, the shared brain and the alerts

What the launcher (`apps/aiclient-hub`), the scripts that publish, the brain (`adzim-agent`) and the Agent panels agree on.
Change this file first, then the code on both sides.

## 1. The app list: `suite.json`

One GitHub release of Adzimmm/AI-Suite, tag `suite`, is always "Latest". It holds the list, the shared tools and AI Suite's
setup. Each app's zip and icon are in a release of the app's own repo, one for each build, tag `v<version>-<first 8 of
commit>` on that commit. Updating an app adds a release to its repo and replaces `suite.json`; nothing else is uploaded.
AI Suite reads `https://github.com/Adzimmm/AI-Suite/releases/latest/download/suite.json`, then
`https://github.com/Adzimmm/<repo>/releases/download/<tag>/<file>`, or `file` beside the list when an entry has no `repo`.
The list alone says what is current: a push, or a release made in an app's repo by hand, brings nobody an update.
No other release of Adzimmm/AI-Suite may become "Latest" (the Mac's included).

AI Suite 0.24.0 and older look for every file beside the list. An entry with a `repo` therefore has a `min_suite` of at
least 0.24.1: 0.24.0 then says "Update AI Suite first". 0.23.x does not know `min_suite`; it finds the new AI Suite, but
its update of an app fails with "no longer on GitHub" once the app's zip is gone from the release `suite`.

`{"schema": 1, "revision": 12, "updated": "<time>", "packages": [...]}`. `schema` stays 1 (0.23.x refuses another number,
and ignores fields it does not know). `revision` goes up by one with each publish. Each package:

| Field | Needed | Meaning |
|---|---|---|
| `name` | yes | folder and exe name, letters and single spaces (`PhotoAI`) |
| `version`, `commit` (40 hex), `built` (`2026-12-22T11:00:00Z`) | yes | which build; an update is a later `built` with another `commit` |
| `file`, `size`, `unpacked`, `sha256` | yes | the zip in the release: plain name, bytes, bytes unpacked, lower-case hex |
| `repo`, `tag` | no | the public repo of Adzimmm and its release that hold `file` and `icon`; both or neither, plain names (an entry with a wrong one is left out). The owner is in the launcher, never in the list |
| `kind` | no | `app`, `tools` or `suite`; without it: `tools` and `AI Suite` by name, anything else is an app |
| `title` | no | what the card shows (default: `name`) |
| `tagline`, `description` | no | one short line (at most 60 characters); one or two sentences (at most 240) |
| `icon`, `icon_sha256` | no | a PNG in the same release as `file` (`PhotoAI-icon-<first 8 of its sha256>.png`, 256 px, at most 512 KB) |
| `needs` | no | packages to install first, such as `["tools"]` (default for an app: `["tools"]`) |
| `min_suite` | no | the oldest AI Suite that can install it; an older one shows "Update AI Suite first" |
| `order` | no | place in the list, lowest first (default 1000, then by title) |

An entry with a required field missing or wrong is left out; the others still work. A wrong optional field is ignored.
An app the launcher has never heard of is shown like any other: nothing about an app is compiled into the launcher
except a fallback icon and text for the first seven.

The zip holds the app's folder with its files at the top: `<name>.exe`, the engine, and `adzim\` with `build.json`
(`version`, `commit`, `built`, `app_name`, `port`, `engine`), `icon.png`, `icon.ico`, and the brain (section 2).

## 2. The brain

`adzim-agent/brain/` holds everything: `agent_boot.py` (what the apps start), `brain.json`, `kraf_otak.py`, PremiereAI's
`adzim_otak.py`, the shared modules, `agent_alert.py`, `agent_tray.py` and `sounds/`. Every app's build copies all of `brain/` except
`tests/` and `__pycache__/` into its `adzim\`: that copy is the fallback.

- `brain.json`: `{"version": "1.0.0", "protocol": 1, "needs_protocol": 1}`. `protocol` is the app side (panel, launcher,
  files in ADZIM_DIR) the copy was built with; `needs_protocol` is the oldest app side this brain works with. A downloaded
  brain runs only when its `needs_protocol` is not above the `protocol` in the app's own `brain.json`.
- Start: `python -I <app>\adzim\agent_boot.py kraf_otak` (or `adzim_otak` for PremiereAI), same environment as before
  (ADZIM_DIR, ADZIM_APP, ADZIM_PPID, ...). Files of the app itself (the guide, `build.json`) are found through
  `AGENT_APP_DIR`, which `agent_boot.py` sets to the app's `adzim` folder.
- Shared copy: Windows `%LOCALAPPDATA%\AI Suite Data\brain\<version>\`, Mac `~/Library/Application Support/AI Suite Data/brain/`.
- Releases of Adzimmm/adzim-agent made by the owner (never a push): assets `brain-<version>.zip`, `brain-release.json`
  (`{"schema": 1, "version", "needs_protocol", "file", "size", "sha256", "built"}`) and `brain-release.json.sig`
  (base64 Ed25519 signature of the JSON's exact bytes). The public key is a constant in `agent_boot.py`. The private
  key is never in a repo, a log or an app.
- The running brain is never replaced: a new one is downloaded and checked beside it and used at the next start.
- Anything wrong (no internet, bad signature or hash, does not start) means the fallback in the app; a version that fails
  to start is not tried again.

## 3. The Agent's outcome, the timer and the alerts

The brain tells how an answer ended, in `state.json` (kraf apps) or with the control call (PremiereAI):
`"outcome": {"id": <number that grows>, "kind": "done" | "failed" | "question" | "stopped", "secs": <seconds>}`.
`question` = the answer ends by asking the editor something. A panel with an older brain that sends none uses `done`, or
`stopped` when Stop was pressed.

`adzim-agent/src/alert.rs` needs only std and serde_json. PremiereAI and PhotoAI, which have panels of their own, keep a
copy of the file, the same byte for byte. Its API:

```rust
pub enum Outcome { Done, Failed, Question, Stopped }
pub struct Alerts { pub sound_on: bool, /* ... */ }
impl Alerts {
    pub fn load(dir: &Path) -> Self;            // ADZIM_DIR; the choice is kept in dir/alerts.json {"sound": true}
    pub fn set_sound(&mut self, on: bool);      // and saves it
    pub fn sent(&mut self);                     // the editor sent a prompt: the timer starts (a second prompt does not restart it)
    pub fn stop_pressed(&mut self);             // the editor pressed Stop: this run ends silently
    pub fn running(&self) -> Option<Duration>;  // the time so far, while the Agent works
    pub fn last(&self) -> Option<(Outcome, Duration)>; // the last run's end and total
    // call at every poll; when a run has ended, plays the sound and shows the notification as needed, once
    pub fn update(&mut self, busy: bool, outcome: Option<&serde_json::Value>, now: &Now);
}
pub struct Now<'a> { pub app: &'a str, pub focused: bool, pub recording: bool, pub python: &'a dyn Fn(&Path) -> Command, pub script: Option<PathBuf> }
pub fn clock(d: Duration) -> String;            // "0:07", "12:34", "1:02:03"
// also Alerts::fail(&Now): the brain died, the run ends as failed; Outcome::words(total): "Done in 1:24"
```

While AudioAI records it keeps its pid in the file `recording` in the `AI Suite Data` folder, and `agent_alert.py` is silent
in every app. Windows notifications use the key `HKCU\Software\Classes\AppUserModelId\AISuite.<app>`; uninstalling an app
in AI Suite removes it.

`python` makes the command that runs a script (each panel has one for the brain); `script` is `agent_alert.py` beside the
app's `agent_boot.py`. It is run as `agent_alert.py <done|failed|question> --app <title> --pid <app's pid> [--sound] [--notify]
[--text <line>]`: `--sound` when the sound is on and AudioAI is not recording, `--notify` when the app's window is not in
front. Nothing runs for `stopped`. A click on the notification brings that window to the front.

`agent_tray.py`, beside `agent_alert.py`, is the Agent's pill on the taskbar (Windows; nothing on the Mac). `alert.rs` starts
one for each run the editor asked for, as `agent_tray.py --app <title> --pid <app's pid> --secs <so far>`, and keeps its input
open. The pill is right before the notification area (the `^`): the app's name and the time, `1:24`, which runs. At the end one
line is written to it, `{"end": "done" | "failed" | "question", "text": "Done in 1:24"}`, and it shows a tick and `Done 1:24`, an
exclamation mark and `Failed`, or a question mark and `Asks you`, until the app is in front or the pill is clicked (a click also
brings the app to the front); 5 seconds when the app is in front already. Its input closing takes it away: Stop, the next run,
or the app gone in any way. Each app has at most one; the pills of several apps are side by side, the oldest nearest the `^`.
The sound choice does not change it.

The pill is a topmost window of our own that never takes the keys. It is not owned by the taskbar nor a child of it: Windows
would then join their input, and a helper that hangs would hang the taskbar. So it is covered while Start or Search is open.
It is away while something fills the taskbar's screen, and while the taskbar hides itself. With little room between the
taskbar's buttons and the notification area it is the sign and the time only. With no room, or where the taskbar's parts cannot
be read, an icon in the notification area stands in (`24s`, `3m`, then the sign), which Windows 11 may keep under the `^`.

The three sounds are the owner's own files; their `.attribution` files say what is still to be confirmed.

## 4. The Mac

The Mac's list is a file of its own, `suite-mac.json`, in the same release: the same shape as `suite.json` with its own
`revision`, so an AI Suite on Windows never sees a Mac package. Differences:

- `file` is `<App>-<first 8 of commit>-mac-<arch>.zip`, made with `ditto -c -k --keepParent`, and holds `<App>.app` at the
  top. `arch` (needed): `arm64` or `universal`; a Mac that cannot run it shows the app as not available for this Mac.
- `needs` is empty unless given: a Mac app carries what it needs.
- `build.json` is at `<App>.app/Contents/Resources/adzim/build.json`.
- Apps go into `/Applications` when the user can write there, else `~/Applications`. AI Suite manages only an app whose
  `build.json` has the `app_name` it expects; Uninstall moves nothing but that `.app`.
- Work in progress is in `.AI Suite updates` beside the apps (`/Applications` is shared), not `.updates`.
- AI Suite's own entry has `kind: "suite"` and a `.dmg` as its `file`; its data is in
  `~/Library/Application Support/AI Suite Data/`.

A `.dmg` is for a person to open by hand; the launcher installs from the `.zip`.

## 5. AI Suite's own update

On Windows the package named `AI Suite` is its setup (`.exe`). An AI Suite that was installed with its setup downloads it,
checks its size and SHA-256 like any package, runs it with `/SILENT /DIR=<folder> /REOPEN=<folder>` and closes. The setup
opens AI Suite again, the old one if it failed, and the window says which. AI Suite up to 0.24.1, a copy with no setup and the
Mac open the release page instead.

## 6. Other files in the release

`suite-<revision>.json` (earlier lists) and `suite-next-*.json` (a list on its way in) may be there too; nothing reads
them. A space in an app's name is a `-` in its file names. Any other release of Adzimmm/AI-Suite is made with
`--latest=false`.

## 7. The user's files

AI Suite writes the files of each package it installs to `.updates\files-<App>.json`. Before it replaces or removes an app,
every other file in the app's folder is moved to `%USERPROFILE%\Adzim\<App>\From the app folder <date>\`; if that fails,
the app stays as it is. The setup's uninstaller removes the apps through `AI Suite.exe --uninstall-all`, for the same reason.
