# Style: Vox paper cutout (the editor's own, from Adzim-Ai-V1 "cip-transistor")

The editor's reference piece: `cip-transistor_4k_vertical_v1.mp4` (93 s, 9:16), with its storyboard
`cip-transistor_storyboard_v1.jpg`. Both are in Google Drive `claude/motion-archive/Adzim-Ai-V1/Projects/cip-transistor/`
(a copy is in `~/Desktop/Wiser Edit/TRANSISTOR/`). Look at the storyboard before you design, and match it.

## Look
- **Palette ("Wiser"):** blue `#3B68D1`, yellow `#EBC317`, navy `#192D4D`, near-black `#080D12`, off-white
  `#ECECEC`, white `#FFFFFF`. Each scene has ONE flat background colour (blue, yellow, navy, near-black or
  off-white), with a faint circuit-line pattern and grain.
- **Cutouts:** photo-like illustrations (chip, wafer, machines, hands, people) cut out with a thick white paper
  border and a slightly torn edge, plus a soft drop shadow. Use `<Cutout>`, and add halftone and grain.
- **Labels:** heavy condensed caps on torn paper strips, slightly rotated (−3° to 3°). Navy strip with white text,
  white strip with navy text, or yellow strip with navy text. A key word takes the accent colour inside the label
  ("SUIS **ELEKTRIK**", "KECIL **GILA**"). Use `<TornLabel>`.
- **Small tags:** rounded pills (white with navy text, or blue with white text), with a hand-drawn arrow pointing at
  the thing.
- **Big type:** a giant word or number for the key idea ("EUV?", "2nm", "1987"), with a yellow "?" or accent.
- **Diagrams** (scales, nm sizes, beams, circuit patterns) are drawn in code, never AI images with text.

## Motion
- Pieces slide or pop in with springs (a slight overshoot), labels drop in rotated, and tags pop on the word.
- Slow push-in (scale 1 to 1.04) on each scene. Cuts on the beat of the voice, and one idea per scene
  (2 to 4 s).
- Paper-rip or slide transitions between scenes. The editor's After Effects pack "Kinetic Paper Rip Transitions"
  is in Drive `Assets/5_VIDEO/5.1_AfterEffect/`, as a reference only.

## Assets
- Cutout PNGs made for that video: `Projects/cip-transistor/Sumber/` (C1 finger+chip, C2 wafer, C3 switch,
  C4 EUV machine, C5 laser+tin, C6 mirrors, C7 cleanroom worker, C8 foundry, C9 phone inside, C10 magnifier).
  They sit on a flat grey background: pass them in `cutouts` (not `assets`) so the subject is cut out, then wrap
  them in `<Cutout>` for the white paper border.
- Paper textures: Drive `Assets/0_OVERLAY/01_Textures/Paper/` (Texturelabs). Torn paper sheets:
  `Assets/1_VECTOR/Paper/`.
- New cutouts: write an image prompt in the style of that project's `image-prompts.md` (it ends with the style
  line) for the editor to generate. Never take Google Images. Wikimedia Commons with its licence is fine.
- No brand logos: write brand names (ASML, TSMC, Huawei, SMIC) as text in labels.
