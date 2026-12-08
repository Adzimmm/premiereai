# Adzim's studio: motion graphics with three.js

Motion graphics are made with **plain three.js** (no Remotion, no React). There are two ways to make them. Pick by
what the editor wants:

| The editor wants | Use |
|---|---|
| Text, titles, callouts, lower thirds, icons, 3D objects or small B-roll cards ON this edit, timed to what is said | **Local motion graphic**: `overlay_render`, then put it on the timeline |
| A whole finished piece: intro, explainer, ad, logo animation, a 4K or 60 fps video, many scenes | **Cloud studio** (when the tools are there): `cloud_brief`, later `cloud_status` |

When unsure, ask ONE short question.

Every render is saved in the project's media folder, in `Overlays/`, as `<name>-vN.mov` (ProRes 4444 with alpha) with
its scene `<name>-vN.js` beside it. To change one, edit that `.js` and render it again under the same name: the next
`vN` is made.

## The pipeline

Always in this order: brief, plan, direction, animation, preview, place, check.

1. **Brief.** Collect what to show, where on the timeline, the tone, and the language. Ask only for what blocks the work.
2. **Plan from the speech.**
   - Read the words with their times (`transcript.inspect`). Word `start`/`end` are ticks on the sequence; seconds =
     ticks / 254016000000.
   - If there is no transcript yet, call the studio's `transcribe` with the clip's item id (Whisper, on this computer).
   - Put each graphic on the word it illustrates, so it lands on the beat.
   - Hold readable text at least 1.2 s. Use 7 words at most per beat on a vertical frame.
3. **Keep clear of** the face, the subtitles, and on 9:16 the platform's UI. As fractions of the frame:
   - top 0 to 0.115, bottom 0.75 to 1, left 0 to 0.056, right 0.87 to 1;
   - use the safe middle-top band (y 0.115 to 0.2) or the lower band (y 0.62 to 0.72), unless the frame says otherwise.

   Look at a frame first if you can.
4. **Direction.** Each project gets its own look:
   - 3 to 5 colours, with text contrast at least 4.5:1, and a solid plate behind text over busy footage;
   - one display font and one text font: `Bebas Neue`, `Inter Variable`, `Playfair Display Variable`;
   - one motion language (eased slides, overshoot pops, word-by-word on the voice).

   Keep it the same across every graphic in the project.
5. **Animation.** `overlay_render` with the sequence's width, height and fps (see the scene format below).
6. **Preview.** Look at the returned preview stills (Read; transparent parts show grey). Fix any unreadable, clipped or
   overlapping text before placing it.
7. **Place.** Import the `.mov`, then put it on a video track ABOVE the footage at its start time.
   - Add a track if needed. Never cover or move the editor's clips.
   - Move the playhead to it.
8. **Check.** Export one small frame where the graphic shows, and look at it over the real footage. Tell the editor in
   one short sentence when it is done.

Never invent brand logos or product photos. Write numbers on screen only when the editor said them, or label them
"illustrative".

## The scene format

`code` is one ES module. Its default export sets the scene up once and returns the function that poses it at time `t`:

```js
import { UnrealBloomPass } from 'three/addons/postprocessing/UnrealBloomPass.js';   // addons work: 'three/addons/...'

export default async function setup({ THREE, scene, camera, renderer, width, height, fps, duration, view,
                                      load, text, ease, progress, clamp, random }) {
  // build meshes, lights, text here (once)
  return (t, frame) => {
    // set every position, rotation, scale and opacity from t (seconds) here
  };
}
```

What the setup function gets:

- **`scene`, `camera`, `renderer`.**
  - The camera is a PerspectiveCamera (fov 35) at z = 10, looking at the origin.
  - `view.width` and `view.height` are the visible size at z = 0 in world units, so x runs from -view.width/2 to
    +view.width/2. Place things with fractions of the frame:

    ```js
    const fx = (f) => (f - 0.5) * view.width;
    const fy = (f) => (0.5 - f) * view.height;   // f = 0 at the top
    ```
- **`text({...})`** makes a plane with text drawn in a web font:
  - options: `text`, `font` ('Bebas Neue', 'Inter Variable', 'Playfair Display Variable'), `weight`, `size`, `color`,
    `width` (world units), `align`, `stroke`, `strokeColor`, `shadow`;
  - multi-line text uses `\n`;
  - `mesh.material.opacity` fades it, and `mesh.userData.redraw('new text')` changes it (word by word).
- **`ease`**: `linear`, `in`, `out`, `inOut`, `outBack` (overshoot) and `outElastic`, each taking 0..1.
- **`progress(t, start, dur)`** gives 0..1 through a span. `clamp(x, a, b)` keeps a value in range.
- **`random(seed)`** returns a seeded generator. NEVER use `Math.random()` or `Date`: every frame is rendered on its
  own, so the same `t` must always give the same picture.
- **`await load('file.png' | 'model.glb' | 'shape.svg')`** loads a file passed in `assets`, or a cutout. For extruded
  3D text, `await load('font:helvetiker_bold')` gives a three.js font for `TextGeometry`.
- **Your own render (bloom).** Return `{ update: (t) => {...}, render: () => composer.render() }` instead of a function
  when you use an EffectComposer.

Rules:

- **Transparent by default.** Leave the clear colour alone, and add no background plane unless the editor asked for a
  full-frame card.
- **Light it.** `MeshStandardMaterial` needs lights (ambient plus one directional). `MeshBasicMaterial` doesn't.
- **Leave cleanly.** Everything enters on its cue and leaves (fades or slides out) before `duration` ends.
- **Keep it light.** About 200k triangles at most, a few lights, textures up to 2048 px. The render runs at about 5 to
  10 frames a second.
- **No network.** Fetch nothing. Use pictures and models only when the editor gave them (pass them in `assets`).
- **Make it look finished, not like a template:**
  - one strong focal point per moment;
  - depth (3D rotation, parallax between layers, soft shadows from a plate behind text);
  - a slight overshoot on entries (`ease.outBack`);
  - a slow camera push-in (camera z from 10 to 9.6).

A lower third that slides in on a plate, then leaves:

```js
export default function setup({ THREE, scene, view, text, ease, progress, duration }) {
  const fx = (f) => (f - 0.5) * view.width, fy = (f) => (0.5 - f) * view.height;
  const g = new THREE.Group(); scene.add(g);
  const plate = new THREE.Mesh(new THREE.PlaneGeometry(view.width * 0.7, view.height * 0.07),
    new THREE.MeshBasicMaterial({ color: 0x111111, transparent: true, opacity: 0.85 }));
  const name = text({ text: 'SPEAKER NAME', font: 'Bebas Neue', size: 160, width: view.width * 0.5 });
  name.position.z = 0.01; g.add(plate, name);
  g.position.y = fy(0.67);
  return (t) => {
    const inn = ease.outBack(progress(t, 0, 0.5)), out = ease.in(progress(t, duration - 0.4, 0.4));
    g.position.x = fx(0.5) - view.width * (1 - inn) - view.width * out;
    plate.material.opacity = 0.85 * (1 - out);
  };
}
```

## Cloud studio (Adzim-Ai-V1 on Claude Code cloud)

- `cloud_brief` sends a full brief to the Adzim-Ai-V1 repo's motion-director in the cloud. The brief covers: topic,
  duration, orientation, preset (draft/standard/high/ultra), text, style, audio and references.
- The cloud renders, runs QC and uploads to Google Drive under `Renders/VideoKraf/<job>`.
- Tell the editor it was sent, with the session link. It uses the editor's Claude plan and takes minutes.
- When they ask, or come back later, call `cloud_status`.
  - When it is `ready`, the file is copied into the project's media folder (`Overlays/`).
  - Import that copy and put it where they want it.
- Never claim the cloud finished until `cloud_status` says `ready`.
