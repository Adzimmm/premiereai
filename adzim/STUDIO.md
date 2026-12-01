# Adzim's studio: motion graphics (from Adzim-Ai-V1)

Two ways to make motion graphics, both from the editor's Adzim-Ai-V1 studio. Pick by what the editor wants:

| The editor wants | Use |
|---|---|
| Text, titles, callouts, lower thirds, icons or small B-roll cards ON this edit, timed to what is said | **Local overlay**: `overlay_render`, then put it on the timeline |
| A whole finished piece: intro, explainer, ad, logo animation, a 4K or 60 fps video, many scenes | **Cloud studio**: `cloud_brief`, later `cloud_status` |

When unsure, ask ONE short question. The cloud uses the editor's Claude plan and takes minutes: say so when you send.

## The editor's styles

When the editor names a style, read its file in `styles/` first and match it exactly (palette, cutouts, labels,
motion). Known styles: `styles/paper-cutout.md`, the editor's Vox paper cutout ("paper cut", "kertas", "Vox",
"gaya cip transistor"). For a paper-cut B-roll scene, render a FULL-FRAME overlay (its own background) with
`overlay_render`, and put it above the footage where the voice talks about it.

## Local overlay (the motion-director pipeline, for overlays)

Always in this order: brief, plan, direction, animation, preview, place, check.

1. **Brief.** Collect what to show, where on the timeline, the tone, and the language. Ask only for what blocks the work.
2. **Plan from the speech.** Read the words with their times (`transcript.inspect`: word `start`/`end` are ticks on the
   sequence, seconds = ticks / 254016000000). If there is no transcript yet, ask the editor to press Transcribe in
   Adzim's menu (or run it yourself if a command exists). Put each overlay on the word it illustrates (its `cueSec`),
   so it lands on the beat. Hold readable text at least 1.2 s and use 7 words at most per beat (vertical).
3. **Keep clear of** the face, the subtitles, and on 9:16 the platform's UI. As fractions of the frame:
   top 0 to 0.115, bottom 0.75 to 1, left 0 to 0.056, right 0.87 to 1. Use the safe middle-top band
   (y 0.115 to 0.2) or the lower band (y 0.62 to 0.72) unless the frame says otherwise. Look at a frame first if you can.
4. **Direction.** Each project gets its own look. Pick 3 to 5 colours (text contrast at least 4.5:1, a solid or
   blurred plate behind text over busy footage), one display font and one text font (`FONTS.display` Bebas Neue,
   `FONTS.sans` Inter, `FONTS.serif` Playfair Display), and one motion language (springs, masked reveals,
   word-by-word on the voice). Keep it consistent across every overlay in the project.
5. **Animation.** Use `overlay_render` with the sequence's width, height and fps. Code rules:
   - Transparent frame: no background on `AbsoluteFill`, except for a full-frame card the editor asked for.
   - Author in a 1080-wide space and multiply sizes by `u = useU()`.
   - `useSpringIn(atSec)` enters, `useOut()` leaves cleanly at the end, and `Words` reveals word by word. Word
     times are relative to the overlay's own start: overlay start = the first cue.
   - Only `remotion`, React and `../lib` are available. Never fetch from the network. Use pictures only when the editor
     gave them, or when they come from their own asset folders (named in a style file): pass the paths in `assets` and
     load each one with `<Img src={staticFile('name.png')} />`.
   - Make it look finished, not like a template:
     - Every element enters on its cue with a spring (slight overshoot), and leaves cleanly.
     - Add depth: shadows, grain, a slow push-in (scale 1 to 1.04).
     - Use one strong focal point per moment, and keep text in the safe areas.
     - Paper style: `TornLabel`, `Cutout`, `Pill`, `HandArrow` (draws itself), `CircuitBg`, `PaperGrain`, `Halftone`, `WISER`.
     - More Remotion packages are installed: `@remotion/transitions` (`TransitionSeries` with slide, wipe or
       fade between scenes inside one overlay), `@remotion/paths` (`evolvePath` for lines that draw themselves),
       `@remotion/shapes`, `@remotion/noise` (organic wobble), `@remotion/motion-blur` (`<Trail>` for fast moves),
       and `@remotion/layout-utils` (`fitText` so a label fits its width).
     - Remotion's own guide is in `remotion-guide/` (REFERENCE.md, then the topic file: transitions.md,
       motion-blur.md, text-highlights.md, timing.md, sequencing.md, light-leaks.md ...). Read the topic before
       using it.
6. **Preview.** Look at the returned preview stills (Read). Fix any unreadable, clipped or overlapping text before
   placing it.
7. **Place.** Import the `.mov`, then put it on a video track ABOVE the footage at its start time. Add a track if
   needed, and never cover or move the editor's clips. Move the playhead to it.
8. **Check.** Export one small frame at a moment where the overlay shows, and look at it over the real footage. One
   short sentence to the editor when it is done.

Never invent brand logos or product photos. Write numbers on screen only when the editor said them (or label them
"illustrative").

## Cloud studio (Adzim-Ai-V1 on Claude Code cloud)

- `cloud_brief` sends a full brief (topic, duration, orientation, preset draft/standard/high/ultra, text, style, audio,
  references) to the Adzim-Ai-V1 repo's motion-director in the cloud. It renders, runs QC and uploads to Google Drive
  under `Renders/VideoKraf/<job>`.
- Tell the editor it was sent, with the session link. When they ask (or come back later), call `cloud_status`. When it
  is `ready`, import the file and put it where they want it.
- Never claim the cloud finished until `cloud_status` says `ready`.

## 3D (three.js)
- three.js is installed in the studio: `ThreeCanvas` from `@remotion/three`, `three`, and `@react-three/fiber`.
- Use `<ThreeCanvas width={width} height={height} camera={{ fov: 40, position: [0, 1.2, 4] }}>` with meshes and lights.
- Drive every motion from `useCurrentFrame()` (interpolate, spring), never from `useFrame` or clocks: each frame is
  rendered on its own.
- A transparent background: put no `background` on the canvas or its fill; 3D overlays keep their alpha too.
- The render uses WebGL through ANGLE by itself whenever the code imports `@remotion/three`.
