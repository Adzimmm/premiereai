// The stage: makes the renderer, loads the scene module, and draws one frame at a time for render.mjs.
import * as THREE from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { SVGLoader } from 'three/addons/loaders/SVGLoader.js';
import { FontLoader } from 'three/addons/loaders/FontLoader.js';

const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
// easing: all take 0..1 and give 0..1
const ease = {
  linear: (x) => clamp(x),
  inOut: (x) => { x = clamp(x); return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2; },
  out: (x) => 1 - Math.pow(1 - clamp(x), 3),
  in: (x) => Math.pow(clamp(x), 3),
  outBack: (x) => { x = clamp(x); const c = 1.70158; return 1 + (c + 1) * Math.pow(x - 1, 3) + c * Math.pow(x - 1, 2); },
  outElastic: (x) => { x = clamp(x); return x === 0 || x === 1 ? x : Math.pow(2, -10 * x) * Math.sin((x * 10 - 0.75) * (2 * Math.PI) / 3) + 1; },
};
// 0..1 progress of t through [start, start + dur]
const progress = (t, start, dur) => clamp((t - start) / dur);
// a seeded random (the same numbers every render)
function random(seed = 1) {
  let s = seed >>> 0 || 1;
  return () => { s ^= s << 13; s ^= s >>> 17; s ^= s << 5; return ((s >>> 0) % 1e9) / 1e9; };
}

// text drawn with a web font onto a canvas, as a plane (width in world units); text(...).userData.redraw(newText)
function makeText(opts = {}) {
  const o = { text: '', font: 'Inter Variable', weight: 800, size: 160, color: '#ffffff', width: 4, align: 'center',
              stroke: 0, strokeColor: '#000000', shadow: 0, shadowColor: 'rgba(0,0,0,0.6)', padding: 0.15, ...opts };
  const cv = document.createElement('canvas'), g = cv.getContext('2d');
  const tex = new THREE.CanvasTexture(cv); tex.colorSpace = THREE.SRGBColorSpace; tex.anisotropy = 8;
  const mat = new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthWrite: false });
  const mesh = new THREE.Mesh(new THREE.PlaneGeometry(1, 1), mat);
  function draw(text) {
    const lines = String(text).split('\n');
    g.font = `${o.weight} ${o.size}px "${o.font}"`;
    const pad = o.size * o.padding, lh = o.size * 1.15;
    const w = Math.ceil(Math.max(...lines.map((l) => g.measureText(l).width)) + pad * 2 + o.stroke * 2);
    const h = Math.ceil(lh * lines.length + pad * 2);
    cv.width = w; cv.height = h;
    g.font = `${o.weight} ${o.size}px "${o.font}"`; g.textBaseline = 'middle'; g.textAlign = o.align;
    const x = o.align === 'left' ? pad : o.align === 'right' ? w - pad : w / 2;
    lines.forEach((l, i) => {
      const y = pad + lh * (i + 0.5);
      if (o.shadow) { g.shadowColor = o.shadowColor; g.shadowBlur = o.shadow; g.shadowOffsetY = o.shadow / 3; }
      if (o.stroke) { g.lineWidth = o.stroke * 2; g.strokeStyle = o.strokeColor; g.lineJoin = 'round'; g.strokeText(l, x, y); }
      g.shadowColor = 'transparent'; g.fillStyle = o.color; g.fillText(l, x, y);
    });
    tex.needsUpdate = true;
    mesh.scale.set(o.width, o.width * h / w, 1);
  }
  draw(o.text);
  mesh.userData.redraw = draw;
  return mesh;
}

const gltf = new GLTFLoader(), svg = new SVGLoader(), tex = new THREE.TextureLoader(), fonts = new FontLoader();
// a file the editor gave (assets/), or a three.js typeface: 'font:helvetiker_bold'
async function load(name) {
  if (name.startsWith('font:')) return fonts.loadAsync(`/node_modules/three/examples/fonts/${name.slice(5)}.typeface.json`);
  const url = `/assets/${encodeURIComponent(name)}`, ext = name.split('.').pop().toLowerCase();
  if (ext === 'glb' || ext === 'gltf') return gltf.loadAsync(url);
  if (ext === 'svg') return svg.loadAsync(url);
  const t = await tex.loadAsync(url); t.colorSpace = THREE.SRGBColorSpace; return t;
}

let stage;
window.adzimInit = async (sceneUrl, width, height, fps, duration) => {
  await document.fonts.ready;
  await Promise.all(['Inter Variable', 'Playfair Display Variable', 'Bebas Neue'].map((f) => document.fonts.load(`700 40px "${f}"`)));
  const renderer = new THREE.WebGLRenderer({ alpha: true, antialias: true, preserveDrawingBuffer: true, premultipliedAlpha: false });
  renderer.setPixelRatio(1); renderer.setSize(width, height); renderer.setClearColor(0x000000, 0);
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  document.body.appendChild(renderer.domElement);
  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(35, width / height, 0.1, 1000); camera.position.set(0, 0, 10);
  // the visible area at z = 0 with this camera, in world units (x from -view.width/2 to +view.width/2)
  const vh = 2 * 10 * Math.tan(THREE.MathUtils.degToRad(35 / 2));
  const view = { width: vh * width / height, height: vh };
  const mod = await import(sceneUrl);
  const ctx = { THREE, scene, camera, renderer, width, height, fps, duration, view, load, text: makeText, ease, progress, clamp, random };
  const got = await mod.default(ctx);
  const update = typeof got === 'function' ? got : got?.update;
  const render = got?.render || (() => renderer.render(scene, ctx.camera));
  if (!update) throw new Error('the scene module must return an update function (t, frame) => {...}');
  stage = { renderer, update, render, width, height, buf: new Uint8Array(width * height * 4) };
  return true;
};

// one frame: straight (not premultiplied) RGBA, bottom row first, as base64
window.adzimFrame = async (t, frame) => {
  const s = stage;
  await s.update(t, frame);
  s.render();
  const gl = s.renderer.getContext();
  gl.readPixels(0, 0, s.width, s.height, gl.RGBA, gl.UNSIGNED_BYTE, s.buf);
  let bin = '';
  for (let i = 0; i < s.buf.length; i += 0x8000) bin += String.fromCharCode.apply(null, s.buf.subarray(i, i + 0x8000));
  return btoa(bin);
};
