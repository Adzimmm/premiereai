# AdzimKraf: brand

Palette **B, "Malam neon"** (neon night): every icon is a dark rounded square with a neon symbol, and a small fold in
the top-right corner as the AdzimKraf family mark.

| App | Symbol | Neon colour |
|---|---|---|
| VideoKraf | film strip + play mark | `#FF5470` |
| FotoKraf | mountain + sun | `#FFC233` |
| VektorKraf | bezier curve + nodes | `#4D8DFF` |
| AudioKraf | sound wave | `#A066FF` |
| EfekKraf | sparkle | `#2EE6B0` |

- Icon body: `#15151C`. VideoKraf's accent in the app (the default highlight): `#E8445F`, a little deeper than its
  neon so white text on it stays readable; FilmCraft tints the playhead, timecodes and focus to match.
- Language: the interface and system messages are in English; Adzim replies in the editor's language (Malay, English
  or a mix).
- Regenerate every icon (SVG, 1024 px PNG, and VideoKraf's app icons in `assets/app-icon`):
  `python3 -I adzim/brand/make_icons.py`

## VideoKraf.app

`adzim/make_app.sh` builds VideoKraf (release) and installs `/Applications/VideoKraf.app`, so it shows in Spotlight,
Launchpad and the Dock. The app holds VideoKraf, the CLI and its own copy of Adzim's brain; opening it starts both
(`adzim/app-launcher.zsh`). Rerun the script after changing the code; `--skip-build` reuses the last build.
