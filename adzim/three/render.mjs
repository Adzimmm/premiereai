// Renders one three.js scene module to a ProRes 4444 .mov with alpha.
//   node render.mjs --scene scenes/x.js --out x.mov --width 1080 --height 1920 --fps 30 --duration 3 [--assets dir]
// Prints "frame N/M" as it goes. Needs ffmpeg on PATH.
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import puppeteer from 'puppeteer';

const ROOT = path.dirname(fileURLToPath(import.meta.url));
const arg = (k, d) => { const i = process.argv.indexOf(`--${k}`); return i > 0 ? process.argv[i + 1] : d; };
const scene = path.resolve(arg('scene')), out = path.resolve(arg('out'));
const W = +arg('width', 1080), H = +arg('height', 1920), FPS = +arg('fps', 30), DUR = +arg('duration', 3);
const ASSETS = path.resolve(arg('assets', path.join(ROOT, 'assets')));
const N = Math.max(1, Math.round(DUR * FPS));

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.json': 'application/json',
  '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.webp': 'image/webp', '.svg': 'image/svg+xml',
  '.glb': 'model/gltf-binary', '.gltf': 'model/gltf+json', '.woff2': 'font/woff2', '.woff': 'font/woff', '.bin': 'application/octet-stream' };
// the stage, three and the fonts from here; /scene.js is the scene; /assets/ the editor's files
const server = http.createServer((req, res) => {
  const u = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  let f;
  if (u === '/scene.js') f = scene;
  else if (u.startsWith('/assets/')) f = path.join(ASSETS, path.basename(u));
  else f = path.join(ROOT, path.normalize(u).replace(/^([/\\])+/, ''));
  if (!f.startsWith(ROOT) && f !== scene && !f.startsWith(ASSETS)) { res.writeHead(403).end(); return; }
  fs.readFile(f, (e, b) => {
    if (e) { res.writeHead(404).end(); return; }
    res.writeHead(200, { 'content-type': TYPES[path.extname(f).toLowerCase()] || 'application/octet-stream', 'cache-control': 'no-store' }).end(b);
  });
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}`;

const gl = process.platform === 'darwin' ? 'metal' : process.platform === 'win32' ? 'd3d11' : 'swiftshader';
const browser = await puppeteer.launch({ headless: true, args: [`--use-angle=${gl}`, '--enable-gpu', '--ignore-gpu-blocklist', '--enable-unsafe-swiftshader'] });
let ff;
try {
  const page = await browser.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
  await page.setViewport({ width: Math.min(W, 4096), height: Math.min(H, 4096) });
  await page.goto(`${base}/page.html`, { waitUntil: 'load' });
  await page.waitForFunction('window.adzimInit', { timeout: 30000 });
  try { await page.evaluate((u, w, h, f, d) => window.adzimInit(u, w, h, f, d), `${base}/scene.js`, W, H, FPS, DUR); }
  catch (e) { throw new Error(`the scene did not start: ${e.message}\n${errors.join('\n')}`); }

  ff = spawn('ffmpeg', ['-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgba', '-s', `${W}x${H}`, '-r', String(FPS), '-i', '-',
    '-vf', 'vflip', '-c:v', 'prores_ks', '-profile:v', '4444', '-pix_fmt', 'yuva444p10le', '-alpha_bits', '16', '-vendor', 'apl0', out],
    { stdio: ['pipe', 'inherit', 'inherit'] });
  const done = new Promise((r, j) => ff.on('close', (c) => (c ? j(new Error(`ffmpeg exited with ${c}`)) : r())));
  for (let i = 0; i < N; i++) {
    let b64;
    try { b64 = await page.evaluate((t, i) => window.adzimFrame(t, i), i / FPS, i); }
    catch (e) { throw new Error(`frame ${i} failed: ${e.message}\n${errors.join('\n')}`); }
    const px = Buffer.from(b64, 'base64');
    for (let p = 0; p < px.length; p += 4) {   // WebGL blending leaves colour premultiplied: straighten it for ProRes
      const a = px[p + 3];
      if (a && a < 255) { px[p] = Math.min(255, Math.round(px[p] * 255 / a)); px[p + 1] = Math.min(255, Math.round(px[p + 1] * 255 / a)); px[p + 2] = Math.min(255, Math.round(px[p + 2] * 255 / a)); }
    }
    if (!ff.stdin.write(px)) await new Promise((r) => ff.stdin.once('drain', r));
    process.stdout.write(`frame ${i + 1}/${N}\n`);
  }
  ff.stdin.end();
  await done;
  if (errors.length) process.stderr.write(`page messages:\n${errors.slice(0, 20).join('\n')}\n`);
} catch (e) {
  if (ff) ff.kill();
  process.stderr.write(`${e.message}\n`);
  process.exitCode = 1;
} finally {
  await browser.close();
  server.close();
}
