//! The sections of Color Grading that follow its basic grade: the LUTs, the procedural looks, the
//! colour wheels, the curves and HSL Secondary.
//!
//! Like [`crate::gpufx::FxOp`], each section is evaluated once ([`Grade::eval`], [`Hsl::eval`]) into
//! plain numbers and tables, and then applied: here by the CPU reference, on the GPU by the passes of
//! `filmcraft_gpu` that mirror it. One evaluation keeps the two on the same parameters.

use std::sync::Arc;

use filmcraft_color::{GradeSpace, Lut, hsl_to_rgb, rgb_to_hsl};
use filmcraft_project::EffectInstance;
use rayon::prelude::*;

use crate::effects::{
    FxCtx, apply_look, b, blur_plane, choice, curve_lut, curve_param, f, hue_lut, is_identity_curve, median_filter, on, text, vs_sat_lut, wheel_rgb,
    within_unit,
};
use crate::image::Image;

/// Entries of a curve table.
pub const CURVE_N: usize = 1024;
/// The largest cube edge the GPU samples; a larger one is graded on the CPU.
pub const GPU_CUBE_MAX: usize = 128;

/// A parsed LUT, compared by identity ([`crate::luts::resolve`] caches them by content).
#[derive(Clone)]
pub struct LutRef(pub Arc<Lut>);

impl PartialEq for LutRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for LutRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Lut({:?})", self.0.title)
    }
}

impl LutRef {
    /// The table the GPU samples: a single 3D cube of a size and domain it can hold.
    pub fn gpu_cube(&self) -> Option<&filmcraft_color::Lut3d> {
        let c = self.0.cube.as_ref().filter(|_| self.0.shaper.is_none())?;
        let domain = (0..3).all(|k| c.domain_min[k].is_finite() && c.domain_max[k].is_finite() && c.domain_max[k] > c.domain_min[k]);
        let whole = (2..=GPU_CUBE_MAX).contains(&c.size) && c.data.len() == c.size.pow(3);
        (domain && whole).then_some(c)
    }
}

/// Which table of [`Grade::curves`] is which.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Luma,
    Red,
    Green,
    Blue,
    HueSat,
    HueHue,
    HueLuma,
    LumaSat,
    SatSat,
}

/// Look, colour wheels and curves, evaluated.
#[derive(Clone, Debug, PartialEq)]
pub struct Grade {
    /// Creative ▸ Look as a LUT; it takes precedence over the procedural `look`.
    pub look_lut: Option<LutRef>,
    pub look: u32,
    pub look_k: f32,
    /// Shadows, midtones and highlights: the wheel's RGB offset and its level.
    pub wheels: Option<[[f32; 4]; 3]>,
    /// By [`Curve`]: [`CURVE_N`] entries each; `None` leaves the colour alone.
    pub curves: [Option<Vec<f32>>; 9],
}

impl Grade {
    /// `None` when nothing in these sections changes the picture.
    pub(crate) fn eval(e: &EffectInstance, cx: &FxCtx) -> Option<Self> {
        let (creative_on, curves_on, wheels_on) = (on(e, "creative_on"), on(e, "curves_on"), on(e, "wheels_on"));
        let lut = |id: &str| curve_param(e, id).filter(|c| curves_on && !is_identity_curve(c)).map(|c| curve_lut(&c, CURVE_N));
        let hue = |id: &str| curve_param(e, id).filter(|_| curves_on).and_then(|c| hue_lut(&c, CURVE_N));
        let vs_sat = |id: &str| curve_param(e, id).filter(|_| curves_on).and_then(|c| vs_sat_lut(&c, CURVE_N));
        let curves = [
            lut("curve_luma"),
            lut("curve_red"),
            lut("curve_green"),
            lut("curve_blue"),
            hue("hue_vs_sat"),
            hue("hue_vs_hue"),
            hue("hue_vs_luma"),
            vs_sat("luma_vs_sat"),
            vs_sat("sat_vs_sat"),
        ];
        // Creative ▸ Look: a LUT ("Browse…" / built-in) takes precedence over the procedural menu
        let look_lut = if creative_on { crate::luts::resolve(cx.project, text(e, "look_lut")).map(LutRef) } else { None };
        let look = if creative_on && look_lut.is_none() { choice(e, "look") } else { 0 };
        let wheel = |id: &str, level: &str| {
            let w = wheel_rgb(e.param(id).map(|p| p.vec2_at(cx.t)).unwrap_or_default());
            [w[0], w[1], w[2], f(e, level, cx) / 100.0]
        };
        let w = [wheel("wheel_shadows", "wheel_shadows_l"), wheel("wheel_midtones", "wheel_midtones_l"), wheel("wheel_highlights", "wheel_highlights_l")];
        let turned = w.iter().any(|w| w[..3].iter().any(|v| v.abs() > 1e-5)) || w.iter().map(|w| w[3].abs()).sum::<f32>() > 1e-5;
        let wheels = (wheels_on && turned).then_some(w);
        let any = look_lut.is_some() || look > 0 || wheels.is_some() || curves.iter().any(Option::is_some);
        any.then(|| Self { look_lut, look, look_k: f(e, "look_intensity", cx) / 100.0, wheels, curves })
    }

    pub fn curve(&self, c: Curve) -> Option<&[f32]> {
        self.curves.get(c as usize)?.as_deref()
    }

    pub fn gpu_ok(&self) -> bool {
        self.look_lut.as_ref().is_none_or(|l| l.gpu_cube().is_some())
            && self.look_k.is_finite()
            && self.wheels.iter().flatten().flatten().all(|v| v.is_finite())
            && self.curves.iter().flatten().all(|c| c.len() == CURVE_N && c.iter().all(|v| v.is_finite()))
    }

    pub(crate) fn apply(&self, img: &mut Image, gs: GradeSpace) {
        const N: usize = CURVE_N;
        let hdr = gs.is_hdr();
        let (look, look_k) = (self.look, self.look_k);
        let sample = |l: &[f32], x: f32| {
            // above HDR White a curve continues with slope 1 from its end point
            if hdr && x > 1.0 {
                return l[N - 1] + (x - 1.0);
            }
            let p = x.clamp(0.0, 1.0) * (N - 1) as f32;
            let i = p as usize;
            let j = (i + 1).min(N - 1);
            l[i] + (l[j] - l[i]) * (p - i as f32)
        };
        let [luma_c, red_c, green_c, blue_c, hvs, hvh, hvl, lvs, svs] = &self.curves;
        img.map_rgb(|c, _, _| {
            let mut v = gs.encode(c);
            if let Some(l) = &self.look_lut {
                let lk = within_unit(v, hdr, |u| l.0.apply(u));
                v = [v[0] + (lk[0] - v[0]) * look_k, v[1] + (lk[1] - v[1]) * look_k, v[2] + (lk[2] - v[2]) * look_k];
            } else if look > 0 {
                let lk = if hdr { within_unit(v, true, |u| apply_look(look, u)) } else { apply_look(look, v) };
                v = [v[0] + (lk[0] - v[0]) * look_k, v[1] + (lk[1] - v[1]) * look_k, v[2] + (lk[2] - v[2]) * look_k];
            }
            if let Some([ws, wm, wh]) = &self.wheels {
                let l = (0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]).clamp(0.0, 1.0);
                let wsh = (1.0 - l).powi(2);
                let whi = l * l;
                let wmid = (1.0 - wsh - whi).max(0.0);
                for k in 0..3 {
                    // lift (shadows), gamma-ish (midtones), gain (highlights)
                    v[k] += (ws[k] * 0.3 + ws[3] * 0.3) * wsh;
                    v[k] += (wm[k] * 0.3 + wm[3] * 0.3) * wmid;
                    v[k] *= 1.0 + (wh[k] * 0.5 + wh[3] * 0.5) * whi;
                }
            }
            if let Some(l) = luma_c {
                v = v.map(|q| sample(l, q));
            }
            for (v, l) in v.iter_mut().zip([red_c, green_c, blue_c]) {
                if let Some(l) = l {
                    *v = sample(l, *v);
                }
            }
            if hvs.is_some() || hvh.is_some() || hvl.is_some() || lvs.is_some() || svs.is_some() {
                v = within_unit(v, hdr, |u| {
                    let mut h = rgb_to_hsl(u[0], u[1], u[2]);
                    let (h0, s0, l0) = (h[0], h[1], h[2]);
                    if let Some(t) = hvh {
                        h[0] = (h[0] + (sample(t, h0) - 0.5)).rem_euclid(1.0);
                    }
                    let mut sm = 1.0;
                    for (t, x) in [(hvs, h0), (lvs, l0), (svs, s0)] {
                        if let Some(t) = t {
                            sm *= sample(t, x) * 2.0;
                        }
                    }
                    h[1] = (h[1] * sm).clamp(0.0, 1.0);
                    if let Some(t) = hvl {
                        h[2] = (h[2] + (sample(t, h0) - 0.5) * 0.5).clamp(0.0, 1.0);
                    }
                    hsl_to_rgb(h[0], h[1], h[2])
                });
            }
            gs.decode(v)
        });
    }
}

/// HSL Secondary, evaluated: key on hue / saturation / lightness, Refine (Denoise, Blur) the key, then
/// correct inside it (or show the mask).
///
/// - **Denoise** removes speckle from the key: a median filter (radius 1–3 px at full
///   resolution, scaled with the playback resolution) mixed in by the amount.
/// - **Blur** softens the key's edges: a Gaussian (σ up to 20 px at full resolution, three box
///   passes) on the key.
#[derive(Clone, Debug, PartialEq)]
pub struct Hsl {
    pub hue: f32,
    pub hue_range: f32,
    pub sat_min: f32,
    pub luma_min: f32,
    pub luma_max: f32,
    pub soft: f32,
    pub show_mask: u32,
    pub temp: f32,
    pub tint: f32,
    pub sat: f32,
    pub hue_shift: f32,
    pub denoise: f32,
    pub blur: f32,
}

impl Hsl {
    pub(crate) fn eval(e: &EffectInstance, cx: &FxCtx) -> Option<Self> {
        b(e, "hsl_on").then(|| Self {
            hue: f(e, "hsl_hue", cx) / 360.0,
            hue_range: (f(e, "hsl_hue_range", cx) / 360.0).max(1e-3),
            sat_min: f(e, "hsl_sat_min", cx) / 100.0,
            luma_min: f(e, "hsl_luma_min", cx) / 100.0,
            luma_max: f(e, "hsl_luma_max", cx) / 100.0,
            soft: (f(e, "hsl_soft", cx) / 100.0 * 0.3).max(0.01),
            show_mask: choice(e, "hsl_show_mask"),
            temp: f(e, "hsl_temp", cx) / 100.0,
            tint: f(e, "hsl_tint", cx) / 100.0,
            sat: f(e, "hsl_sat", cx) / 100.0,
            hue_shift: f(e, "hsl_hue_shift", cx) / 360.0,
            denoise: f(e, "hsl_denoise", cx).clamp(0.0, 100.0) / 100.0,
            blur: f(e, "hsl_blur", cx).clamp(0.0, 100.0) / 100.0,
        })
    }

    /// The GPU keys and corrects in one pass; a refined key needs the CPU.
    pub fn gpu_ok(&self) -> bool {
        self.denoise == 0.0
            && self.blur == 0.0
            && [self.hue, self.hue_range, self.sat_min, self.luma_min, self.luma_max, self.soft, self.temp, self.tint, self.sat, self.hue_shift]
                .iter()
                .all(|v| v.is_finite())
    }

    /// The key of one pixel's grading signal (0…1 per channel).
    #[inline]
    fn key(&self, v: [f32; 3]) -> f32 {
        let h = rgb_to_hsl(v[0], v[1], v[2]);
        let dh = (h[0] - self.hue).abs().min(1.0 - (h[0] - self.hue).abs());
        let mh = 1.0 - ((dh - self.hue_range / 2.0) / self.soft).clamp(0.0, 1.0);
        let ms = ((h[1] - self.sat_min) / self.soft).clamp(0.0, 1.0);
        let ml = ((h[2] - self.luma_min) / self.soft).clamp(0.0, 1.0).min(((self.luma_max - h[2]) / self.soft).clamp(0.0, 1.0));
        mh * ms * ml
    }

    pub(crate) fn apply(&self, img: &mut Image, gs: GradeSpace, px_scale: f32) {
        let hdr = gs.is_hdr();
        let (w, h) = (img.w, img.h);
        let unit = |c: [f32; 3]| {
            let v = gs.encode(c);
            if hdr {
                let m = v[0].max(v[1]).max(v[2]).max(1.0);
                v.map(|q| (q / m).max(0.0))
            } else {
                v.map(|q| q.clamp(0.0, 1.0))
            }
        };
        let mut mask: Vec<f32> =
            img.px.par_chunks(4).map(|p| if p[3] <= 1e-6 { 0.0 } else { self.key(unit(Image::unpremul([p[0], p[1], p[2], p[3]]))) }).collect();
        if self.denoise > 0.0 {
            let r = ((1.0 + 2.0 * self.denoise) * px_scale).round().max(1.0) as usize;
            let med = median_filter(&mask, w, h, r);
            mask.iter_mut().zip(med).for_each(|(m, d)| *m += (d - *m) * self.denoise.min(1.0));
        }
        if self.blur > 0.0 {
            let sigma = self.blur * 20.0 * px_scale;
            if sigma >= 0.3 {
                blur_plane(&mut mask, w, h, sigma);
            }
        }
        let mask = &mask;
        img.map_rgb(|c, x, y| {
            let m = mask[y * w + x];
            let v = gs.encode(c);
            let u = unit(c);
            let scale = if hdr { v[0].max(v[1]).max(v[2]).max(1.0) } else { 1.0 };
            let out = match self.show_mask {
                1 => {
                    let g = rgb_to_hsl(u[0], u[1], u[2])[2];
                    [g + (u[0] - g) * m, g + (u[1] - g) * m, g + (u[2] - g) * m]
                }
                2 => u.map(|q| q * m),
                3 => [m, m, m],
                _ => {
                    let mut hh = rgb_to_hsl(u[0], u[1], u[2]);
                    hh[0] = (hh[0] + self.hue_shift).rem_euclid(1.0);
                    hh[1] = (hh[1] * self.sat).clamp(0.0, 1.0);
                    let mut c2 = hsl_to_rgb(hh[0], hh[1], hh[2]);
                    c2[0] *= 1.0 + 0.25 * self.temp;
                    c2[2] *= 1.0 - 0.25 * self.temp;
                    c2[1] *= 1.0 - 0.2 * self.tint;
                    [u[0] + (c2[0] - u[0]) * m, u[1] + (c2[1] - u[1]) * m, u[2] + (c2[2] - u[2]) * m]
                }
            };
            // the mask views are display images (no HDR scaling)
            let out = if self.show_mask == 0 { out.map(|q| q * scale) } else { out };
            gs.decode(out)
        });
    }
}

/// Color Grading's Sharpen: the unsharp mask it runs last.
#[derive(Clone, Debug, PartialEq)]
pub struct Sharpen {
    pub rx: Vec<u32>,
    pub ry: Vec<u32>,
    pub amount: f32,
}

impl Sharpen {
    pub(crate) fn eval(e: &EffectInstance, cx: &FxCtx, w: usize, h: usize) -> Option<Self> {
        let amount = if on(e, "creative_on") { f(e, "sharpen", cx) / 100.0 } else { 0.0 };
        // (NaN sharpens nothing)
        if amount.is_nan() || amount.abs() <= 1e-3 {
            return None;
        }
        let r = 1.2 * cx.px_scale.max(0.35);
        let (rx, ry) = crate::effects::gaussian_boxes(w, h, r, r);
        Some(Self { rx, ry, amount: amount.max(-1.0) })
    }
}

/// What Color Grading does around its basic grade, in order: the Input LUT before it; the look, wheels and
/// curves, HSL Secondary and Sharpen after it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sections {
    pub input_lut: Option<LutRef>,
    pub grade: Option<Grade>,
    pub hsl: Option<Hsl>,
    pub sharpen: Option<Sharpen>,
}

impl Sections {
    /// `None` when the basic grade is all there is.
    pub(crate) fn eval(e: &EffectInstance, cx: &FxCtx, w: usize, h: usize) -> Option<Self> {
        let input_lut = if on(e, "basic_on") { crate::luts::resolve(cx.project, text(e, "input_lut")).map(LutRef) } else { None };
        let s = Self { input_lut, grade: Grade::eval(e, cx), hsl: Hsl::eval(e, cx), sharpen: Sharpen::eval(e, cx, w, h) };
        (s.input_lut.is_some() || s.grade.is_some() || s.hsl.is_some() || s.sharpen.is_some()).then_some(s)
    }

    pub fn gpu_ok(&self) -> bool {
        self.input_lut.as_ref().is_none_or(|l| l.gpu_cube().is_some())
            && self.grade.as_ref().is_none_or(Grade::gpu_ok)
            && self.hsl.as_ref().is_none_or(Hsl::gpu_ok)
            && self.sharpen.as_ref().is_none_or(|s| s.amount.is_finite())
    }

    /// What comes before the basic grade (SDR).
    pub(crate) fn apply_before(&self, img: &mut Image) {
        if let Some(l) = &self.input_lut {
            let gs = GradeSpace::Sdr;
            img.map_rgb(|c, _, _| gs.decode(within_unit(gs.encode(c), false, |v| l.0.apply(v))));
        }
    }

    /// What comes after it (SDR; `gpu_ok` sections only, whose HSL key is not refined).
    pub(crate) fn apply_after(&self, img: &mut Image) {
        if let Some(g) = &self.grade {
            g.apply(img, GradeSpace::Sdr);
        }
        if let Some(h) = &self.hsl {
            h.apply(img, GradeSpace::Sdr, 1.0);
        }
        if let Some(s) = &self.sharpen {
            crate::effects::unsharp_boxes(img, &s.rx, &s.ry, s.amount, 0.0);
        }
    }
}
