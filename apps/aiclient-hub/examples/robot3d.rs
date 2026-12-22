//! Draws AI Suite's logo, a 3D robot on a rounded tile, and writes `art/robot.png` (512 px, the launcher's window) and
//! `art/robot.ico` (the exe, the shortcuts and the setup). Our own work: the robot is distance functions, ray-marched
//! here, so there is no model or picture from elsewhere. Run it after a change to the robot:
//!   cargo run --release -p aiclient-hub --example robot3d
use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Default)]
struct V(f32, f32, f32);
impl Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        V(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
}
impl Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        V(self.0 - o.0, self.1 - o.1, self.2 - o.2)
    }
}
impl Mul<f32> for V {
    type Output = V;
    fn mul(self, k: f32) -> V {
        V(self.0 * k, self.1 * k, self.2 * k)
    }
}
impl Mul for V {
    type Output = V;
    fn mul(self, o: V) -> V {
        V(self.0 * o.0, self.1 * o.1, self.2 * o.2)
    }
}
impl V {
    fn dot(self, o: V) -> f32 {
        self.0 * o.0 + self.1 * o.1 + self.2 * o.2
    }
    fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    fn unit(self) -> V {
        self * (1.0 / self.len().max(1e-6))
    }
    fn mix(self, o: V, t: f32) -> V {
        self * (1.0 - t) + o * t
    }
}
fn cross(a: V, b: V) -> V {
    V(a.1 * b.2 - a.2 * b.1, a.2 * b.0 - a.0 * b.2, a.0 * b.1 - a.1 * b.0)
}
/// 0 below `a`, 1 above `b`, smooth between.
fn step(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// An sRGB colour as light.
fn rgb(hex: u32) -> V {
    let c = |s: u32| (((hex >> s) & 255) as f32 / 255.0).powf(2.2);
    V(c(16), c(8), c(0))
}

// ---- the robot
#[derive(Clone, Copy, PartialEq)]
enum Mat {
    Shell,
    Visor,
    Coral,
    Bulb,
    Dark,
}
fn rbox(p: V, h: V, r: f32) -> f32 {
    let q = V(p.0.abs() - h.0 + r, p.1.abs() - h.1 + r, p.2.abs() - h.2 + r);
    V(q.0.max(0.0), q.1.max(0.0), q.2.max(0.0)).len() + q.0.max(q.1).max(q.2).min(0.0) - r
}
fn rrect(x: f32, y: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let (qx, qy) = (x.abs() - hx + r, y.abs() - hy + r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}
fn capsule(p: V, a: V, b: V, r: f32) -> f32 {
    let (pa, ba) = (p - a, b - a);
    (pa - ba * (pa.dot(ba) / ba.dot(ba)).clamp(0.0, 1.0)).len() - r
}
/// A disc across x, `hw` thick, with soft edges.
fn disc_x(p: V, r: f32, hw: f32, e: f32) -> f32 {
    let (dx, dr) = (p.0.abs() - hw + e, p.1.hypot(p.2) - r + e);
    dx.max(0.0).hypot(dr.max(0.0)) + dx.max(dr).min(0.0) - e
}
fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}
fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}
const FACE_Y: f32 = -0.03;
fn map(p: V) -> (f32, Mat) {
    let head = rbox(p, V(1.12, 0.86, 0.80), 0.50);
    let cut = rrect(p.0, p.1 - FACE_Y, 0.90, 0.60, 0.40);
    let front = -p.2 + 0.15;
    // the shell, with a soft seat for the glass; the glass stands a little proud in it
    let shell = smax(head, -cut.max(front).max(-(head + 0.09)), 0.05);
    let visor = smax(smax(head + 0.012, cut + 0.035, 0.07), front, 0.04);
    let side = V(p.0.abs(), p.1, p.2);
    let ear = disc_x(side - V(1.20, -0.03, 0.0), 0.36, 0.13, 0.08);
    let ear_cap = disc_x(side - V(1.33, -0.03, 0.0), 0.21, 0.07, 0.06);
    let stem = capsule(p, V(0.0, 0.8, 0.0), V(0.0, 1.14, 0.0), 0.055);
    let base = disc_x(V(p.1 - 0.88, p.0, p.2), 0.20, 0.07, 0.05);
    let bulb = (p - V(0.0, 1.27, 0.0)).len() - 0.17;
    let neck = disc_x(V(p.1 + 0.95, p.0, p.2), 0.34, 0.16, 0.04);
    let q = p - V(0.0, -1.92, -0.05);
    let body = smin(rbox(q, V(0.98, 0.86, 0.66), 0.60), (V(q.0 * 0.95, q.1 + 0.2, q.2) - V(0.0, 0.0, 0.0)).len() - 0.9, 0.3);
    let badge = (V(p.0, p.1 + 1.52, (p.2 - 0.60) * 1.6)).len() - 0.15;
    let mut best = (shell, Mat::Shell);
    for c in [
        (visor, Mat::Visor),
        (ear, Mat::Coral),
        (ear_cap, Mat::Shell),
        (stem, Mat::Shell),
        (base, Mat::Coral),
        (bulb, Mat::Bulb),
        (neck, Mat::Dark),
        (body, Mat::Shell),
        (badge, Mat::Coral),
    ] {
        if c.0 < best.0 {
            best = c;
        }
    }
    best
}
fn normal(p: V) -> V {
    let e = 0.0015;
    let d = |v: V| map(p + v).0 - map(p - v).0;
    V(d(V(e, 0.0, 0.0)), d(V(0.0, e, 0.0)), d(V(0.0, 0.0, e))).unit()
}
fn march(o: V, d: V, max: f32) -> Option<(V, Mat)> {
    let mut t = 0.0;
    for _ in 0..160 {
        let p = o + d * t;
        let (h, m) = map(p);
        if h < 0.0008 {
            return Some((p, m));
        }
        t += h * 0.85;
        if t > max {
            break;
        }
    }
    None
}
fn shadow(p: V, l: V) -> f32 {
    let (mut t, mut s) = (0.04, 1.0f32);
    for _ in 0..40 {
        let h = map(p + l * t).0;
        s = s.min(7.0 * h / t);
        t += h.clamp(0.03, 0.25);
        if s < 0.01 || t > 4.0 {
            break;
        }
    }
    step(0.0, 1.0, s)
}
fn occlusion(p: V, n: V) -> f32 {
    let (mut o, mut w) = (0.0, 1.0);
    for i in 1..6 {
        let h = i as f32 * 0.07;
        o += (h - map(p + n * h).0).max(0.0) * w;
        w *= 0.72;
    }
    (1.0 - 1.5 * o).clamp(0.0, 1.0)
}
/// The studio the shell and the glass mirror: a violet room, a big softbox above, a strip on each side.
fn studio(d: V) -> V {
    let mut c = rgb(0x2a1a5e).mix(rgb(0xc9c2ff), step(-0.5, 0.9, d.1));
    c = c.mix(rgb(0xff6f8c), step(0.1, -0.9, d.1) * 0.55);
    let top = step(0.55, 0.75, d.1) * step(0.75, 0.45, (d.0 + 0.25).abs());
    let left = step(0.10, 0.03, (d.0 + 0.78).abs()) * step(0.6, 0.4, (d.1 - 0.1).abs());
    let right = step(0.09, 0.03, (d.0 - 0.86).abs()) * step(0.7, 0.4, d.1.abs());
    c + V(1.0, 0.98, 0.96) * (top * 3.2 + left * 2.2) + rgb(0xff9ab0) * (right * 2.0)
}
/// How much of the face's light is at a point of the glass: two eyes and a smile (1 in them, a glow around).
fn face(p: V) -> (f32, f32) {
    let y = p.1 - FACE_Y;
    let eye = rrect(p.0.abs() - 0.36, y - 0.10, 0.135, 0.20, 0.135);
    let (sx, sy) = (p.0, y + 0.10);
    let ring = (sx.hypot(sy) - 0.24).abs() - 0.042;
    let ang = sy.atan2(sx.abs());
    let ends = V(sx.abs() - 0.24 * (-0.45f32).cos(), sy - 0.24 * (-0.45f32).sin(), 0.0).len() - 0.042;
    let smile = if ang < -0.45 { ring } else { ends };
    let d = eye.min(smile);
    (step(0.012, -0.012, d), (-(d.max(0.0)) * 9.0).exp())
}
fn shade(p: V, d: V, m: Mat) -> V {
    let n = normal(p);
    let r = d - n * (2.0 * d.dot(n));
    let fres = (1.0 + d.dot(n)).clamp(0.0, 1.0).powi(5);
    let ao = occlusion(p, n);
    let (key, rim) = (V(-0.55, 0.85, 0.75).unit(), V(0.9, 0.15, -0.35).unit());
    let lit = n.dot(key).max(0.0) * shadow(p + n * 0.01, key);
    let sky = rgb(0x9d8cff).mix(rgb(0xffffff), 0.5 + 0.5 * n.1) * 0.55;
    let bounce = rgb(0xff5f7d) * (0.35 * (0.5 - 0.5 * n.1));
    let light = V(1.0, 0.97, 0.93) * (lit * 1.25) + (sky + bounce) * ao + rgb(0xff7a96) * (n.dot(rim).max(0.0) * 0.9);
    let mirror = studio(r) * (0.35 + 0.65 * ao);
    let glint = r.dot(key).max(0.0);
    match m {
        Mat::Shell => rgb(0xf1effa) * 0.80 * light + mirror * (0.05 + 0.55 * fres) + V(1.0, 1.0, 1.0) * (glint.powi(60) * 0.8 * lit),
        Mat::Coral => rgb(0xff4867) * light + mirror * (0.06 + 0.5 * fres) + V(1.0, 1.0, 1.0) * (glint.powi(50) * 0.7 * lit),
        Mat::Dark => rgb(0x2b2740) * light + mirror * (0.05 + 0.4 * fres),
        Mat::Bulb => rgb(0xff5a78) * (1.1 + 0.9 * n.2.max(0.0)) + mirror * (0.08 + 0.5 * fres),
        Mat::Visor => {
            let (on, glow) = face(p);
            let glass = rgb(0x120f24) * light + mirror * (0.045 + 0.6 * fres);
            (glass + rgb(0x3bd8ff) * (glow * 0.30)).mix(rgb(0x8ff0ff) * 1.9, on)
        }
    }
}

// ---- the picture
const TILE: f32 = 0.94;
/// One point of the picture (-1 to 1 each way): its light and how solid it is. `close` moves in on the head, for small icons.
fn sample(x: f32, y: f32, close: bool) -> (V, f32) {
    // a rounded tile (a superellipse), lit from the top left
    let e = ((x / TILE).abs().powi(5) + (y / TILE).abs().powi(5)).powf(0.2);
    if e > 1.0 {
        return (V::default(), 0.0);
    }
    let t = ((x - y) * 0.5 / TILE * 0.62 + 0.5).clamp(0.0, 1.0);
    let mut bg = rgb(0x6a4dff).mix(rgb(0xc63fd0), step(0.0, 0.62, t)).mix(rgb(0xff4d6b), step(0.45, 1.0, t));
    bg = bg + rgb(0xb9a6ff) * (0.75 * (-(V(x + 0.15, y - 0.25, 0.0).len() * 1.75).powi(2)).exp());
    bg = bg + V(1.0, 1.0, 1.0) * (0.30 * step(0.955, 1.0, e) * step(-0.3, 1.0, y - x * 0.4));
    let (target, dist, fov) = if close { (V(0.0, 0.10, 0.0), 7.2, 0.235) } else { (V(0.0, -0.16, 0.0), 7.2, 0.268) };
    let dir = V(0.34, 0.16, 1.0).unit();
    let eye = target + dir * dist;
    let right = cross(V(0.0, 1.0, 0.0), dir).unit();
    let up = cross(dir, right);
    let d = (right * (x * fov) + up * (y * fov) - dir).unit();
    let c = match march(eye, d, 12.0) {
        Some((p, m)) => shade(p, d, m),
        None => {
            // the bulb's glow in the air round it
            let b = V(0.0, 1.27, 0.0) - eye;
            let off = (b - d * b.dot(d)).len();
            bg + rgb(0xff8fa6) * (0.55 * (-(off * 3.2).powi(2)).exp())
        }
    };
    (c, 1.0)
}
/// `size` square straight-alpha RGBA pixels, `n` by `n` samples each, on every core.
fn render(size: usize, n: usize, close: bool) -> Vec<u8> {
    let cores = std::thread::available_parallelism().map_or(4, |c| c.get());
    let mut out = vec![0u8; size * size * 4];
    std::thread::scope(|s| {
        for (k, rows) in out.chunks_mut(size * 4 * size.div_ceil(cores)).enumerate() {
            let first = k * size.div_ceil(cores);
            s.spawn(move || {
                for (i, px) in rows.chunks_mut(4).enumerate() {
                    let (ix, iy) = (i % size, first + i / size);
                    let (mut c, mut a) = (V::default(), 0.0);
                    for j in 0..n * n {
                        let f = |i: usize, s: usize| (i as f32 + (s as f32 + 0.5) / n as f32) / size as f32 * 2.0 - 1.0;
                        let (l, o) = sample(f(ix, j % n), -f(iy, j / n), close);
                        // tone-mapped before the average, so bright edges stay smooth
                        let tone = |v: f32| (v * (1.0 + v * 0.12) / (1.0 + v * 0.42)).clamp(0.0, 1.0);
                        c = c + V(tone(l.0), tone(l.1), tone(l.2)) * o;
                        a += o;
                    }
                    let to = |v: f32| ((v / a.max(1e-6)).clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
                    px.copy_from_slice(&[to(c.0), to(c.1), to(c.2), (a / (n * n) as f32 * 255.0).round() as u8]);
                }
            });
        }
    });
    out
}
fn png_of(size: usize, rgba: &[u8]) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, size as u32, size as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::High);
    e.write_header()?.write_image_data(rgba)?;
    Ok(out)
}
/// A bitmap as an .ico holds it: BGRA, bottom row first, then an all-clear mask.
fn bitmap_of(size: usize, rgba: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [40u32, size as u32, size as u32 * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    for row in rgba.chunks(size * 4).rev() {
        b.extend(row.chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]));
    }
    b.extend(std::iter::repeat_n(0u8, size.div_ceil(32) * 4 * size));
    b
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let art = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("art");
    std::fs::write(art.join("robot.png"), png_of(512, &render(512, 4, false))?)?;
    // the small ones closer in, with more samples a pixel; only 256 px as a PNG (what every reader of icons takes)
    let sizes = [256usize, 128, 64, 48, 32, 24, 16];
    let mut images = Vec::new();
    for s in sizes {
        let px = render(s, if s > 64 { 5 } else { 10 }, s <= 48);
        images.push(if s == 256 { png_of(s, &px)? } else { bitmap_of(s, &px) });
    }
    let mut ico = Vec::new();
    for v in [0u16, 1, sizes.len() as u16] {
        ico.extend(v.to_le_bytes());
    }
    let mut at = 6 + 16 * sizes.len();
    for (s, img) in sizes.iter().zip(&images) {
        let d = (*s % 256) as u8; // 0 means 256
        ico.extend([d, d, 0, 0, 1, 0, 32, 0]);
        ico.extend((img.len() as u32).to_le_bytes());
        ico.extend((at as u32).to_le_bytes());
        at += img.len();
    }
    ico.extend(images.concat());
    std::fs::write(art.join("robot.ico"), ico)?;
    Ok(())
}
