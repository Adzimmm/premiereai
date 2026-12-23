# AI Suite on the Mac

AI Suite for the Mac is one small app. It installs, opens, updates and uninstalls the other apps, as on Windows.

Everything here was written on Windows. It compiles for the Mac, but it has not run on a Mac yet. Please go through the
checklist below the first time.

| File | What it does |
|---|---|
| `build-suite-mac.sh` | makes `AI Suite.app` and its `.dmg`. Publishes nothing. |
| `publish-mac.sh` | puts one app (or AI Suite itself) in the Mac's list on GitHub. Without `--publish` it only shows what would change. |
| `publish_mac.py` | the work of `publish-mac.sh` |
| `tests/` | tests that also run on Windows |

The app list for the Mac is `suite-mac.json`, in the same release as the one for Windows (`../SUITE-FORMAT.md`, section 4).

## Before you start

You need a Mac with Apple silicon (M1 or newer). In Terminal:

1. Apple's Command Line Tools (git, python3, codesign, lipo, iconutil):
   ```
   xcode-select --install
   ```
2. Rust 1.95 or newer, from https://rustup.rs. Close Terminal and open it again. If you have Rust already: `rustup update`.
3. GitHub's program `gh`, only for publishing:
   ```
   brew install gh
   gh auth login
   ```
4. All repos side by side, on the branch `adzim`. `cd` to the folder that holds them, then:
   ```
   for r in filmcraft vektorkraf wordkraf effectkraf gridkraf fotokraf suarakraf; do git -C $r-adzim pull; done
   git -C adzim-agent pull
   ```

## 1. Test and build AI Suite

```
cd filmcraft-adzim
cargo test --locked --manifest-path apps/aiclient-hub/Cargo.toml
bash adzim/suite-mac/build-suite-mac.sh
open dist/suite-mac
```

`cargo test` tries the installing, updating and uninstalling with the Mac's own `ditto` and `codesign`, in a temporary folder.
If one test fails, stop there.

The result is `dist/suite-mac/AI-Suite-<version>-mac.dmg`. Open it and drag AI Suite into Applications.

- `--skip-build` uses the last build, if it is of the same commit.
- `--universal` makes one that also runs on Intel Macs.

The first start on another Mac has to be allowed by hand, unless you have a paid Apple Developer account. The text in the
disk image says how. With an account, set `MACOS_SIGN_IDENTITY` and `MACOS_NOTARY_PROFILE` first, as
`../installer/README.md` explains.

## 2. Build the apps, one at a time

For each app, in its own repo:

```
cd ../fotokraf-adzim
bash adzim/installer/build-mac.sh
```

This makes a `.dmg` for people, and a `.zip` with a `.json` for AI Suite, in `dist/installer`. Build only the app that changed.

## 3. Publish, one app at a time

The Windows apps must be published first: they start the release `suite`. Commit and push everything before you build, or
the script refuses.

```
cd ../filmcraft-adzim
bash adzim/suite-mac/publish-mac.sh PhotoAI
bash adzim/suite-mac/publish-mac.sh PhotoAI --publish
```

The first line only shows what would change. Read it, then run the second. For AI Suite itself:

```
bash adzim/suite-mac/publish-mac.sh --launcher
bash adzim/suite-mac/publish-mac.sh --launcher --publish
```

`--text-only` changes only an app's name, texts and icon (`../apps.json`), so nobody downloads the app again.

The script changes only the app you name. It never changes a Windows file, never deletes anything, and stops if somebody else
published at the same time. If it says that there may be no public list now, it also prints the one command that puts the old
list back. The names of old files are printed at the end. Remove those some days later.

## Good to know

- Apps go into `/Applications`, or into `~/Applications` when you may not write to the first.
- AI Suite touches only an app that says in its own `build.json` that it is ours. Uninstall removes the `.app`. Projects, chats
  and settings in `~/Library` stay.
- Claude Code is installed by the first Claude sign-in, with Anthropic's own installer. Codex, for ChatGPT, does not come
  with the Mac apps: install it yourself, for example with `npm install -g @openai/codex`.
- The Agent in the apps needs Python 3, which comes with the Command Line Tools.
- To remove AI Suite: uninstall the apps in it, quit it, and move it to the Trash. Its own data is in
  `~/Library/Application Support/AI Suite Data`.
- To look at the app list without the window: `"/Applications/AI Suite.app/Contents/MacOS/AI Suite" --list`

## Checklist for the first time on a Mac

The window:

- [ ] The round red, yellow and green buttons are at the top left, over the dark top bar, and do not cover the name.
- [ ] The top bar moves the window. A double click on it makes the window large, and a second one small again.
- [ ] The window resizes from its edges. In full screen the top bar looks right.
- [ ] The text is sharp and in the Mac's own font, with bold titles. The robot is in the Dock.
- [ ] The menu bar says AI Suite. Cmd+Q quits, Cmd+W closes, Cmd+M minimises. Esc does not close the window.
- [ ] VoiceOver (Cmd+F5) reads the buttons on a card.

Apps (after step 3, or with the apps that are published):

- [ ] Install one app. It appears in Applications, and Open starts it without a warning from macOS.
- [ ] Turn Wi-Fi off in the middle of a download, then on: it goes on. Cancel works too, and Install then goes on from there.
- [ ] While an app is open its card says Open now, and Show window brings it to the front. Update and Uninstall ask you to
      close it first.
- [ ] Update an app that is installed. If macOS asks about, or blocks, changing other apps: allow AI Suite in System Settings,
      Privacy & Security, App Management, then try again.
- [ ] Uninstall an app: only the `.app` is gone. Install it again: your settings and chats are still there.
- [ ] Recent projects are listed. See if macOS asks to allow the Documents folder. A click opens the file in its app, when
      the app is closed and when it is open. (PremiereAI cannot take a file while it is open: AI Suite says so.)
- [ ] Start without the internet: the cards are still there.

Accounts:

- [ ] On a Mac without Claude Code: Sign in installs it, then opens the browser. Cancel during the install really stops it.
- [ ] Sign in, Test and Sign out work for Claude and for ChatGPT, also when Codex was installed with npm or Homebrew.

Other Macs:

- [ ] An account that may not write to `/Applications`: the apps go to `~/Applications` and open.
- [ ] An Intel Mac (only with `--universal`): an app made for Apple silicon says Not available for this Mac.
- [ ] With a Developer ID: `spctl -a -vv "/Applications/AI Suite.app"` says accepted.
