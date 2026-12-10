// The agent's robot mark as pixels (the Agent panel's `avatar`, `crates/ui-egui/src/panels/adzim_ai.rs`): a disc with
// a robot's head (antenna, ears, eyes and a smile). Plain std, so `build.rs` includes it too for the exe's icon.

/// `size` square RGBA pixels (straight alpha), 4x4 samples a pixel, the disc in `disc`.
pub fn robot_rgba(size: u32, disc: [u8; 3]) -> Vec<u8> {
    let r = size as f32 / 2.0;
    let (cx, cy) = (r, r + r * 0.12);
    // a point's distance outside a rounded box (negative inside)
    let rbox = |x: f32, y: f32, bx: f32, hw: f32, hh: f32, rad: f32| {
        let qx = (x - bx).abs() - hw + rad;
        let qy = (y - cy).abs() - hh + rad;
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad
    };
    let seg = |x: f32, y: f32, a: (f32, f32), b: (f32, f32)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - a.0 - t * dx).hypot(y - a.1 - t * dy)
    };
    let top = cy - r * 0.41;
    // 0 outside, 1 the disc's colour, 2 white
    let sample = |x: f32, y: f32| -> u8 {
        if (x - r).hypot(y - r) > r {
            return 0;
        }
        let head = rbox(x, y, cx, r * 0.53, r * 0.41, r * 0.22) <= 0.0;
        let eye = [-1.0f32, 1.0].iter().any(|d| (x - cx - d * r * 0.22).hypot(y - cy + r * 0.08) <= r * 0.11);
        let smile = seg(x, y, (cx - r * 0.16, cy + r * 0.18), (cx + r * 0.16, cy + r * 0.18)) <= r * 0.04;
        if head && (eye || smile) {
            return 1;
        }
        let ear = [-1.0f32, 1.0].iter().any(|d| rbox(x, y, cx + d * r * 0.62, r * 0.07, r * 0.17, r * 0.06) <= 0.0);
        let antenna = seg(x, y, (cx, top), (cx, top - r * 0.2)) <= r * 0.045 || (x - cx).hypot(y - top + r * 0.26) <= r * 0.1;
        if head || ear || antenna { 2 } else { 1 }
    };
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut col, mut white) = (0.0f32, 0.0f32);
            for sy in 0..4 {
                for sx in 0..4 {
                    match sample(px as f32 + (sx as f32 + 0.5) / 4.0, py as f32 + (sy as f32 + 0.5) / 4.0) {
                        1 => col += 1.0,
                        2 => white += 1.0,
                        _ => {}
                    }
                }
            }
            let a = (col + white) / 16.0;
            let mix = |c: u8| if a > 0.0 { ((c as f32 * col + 255.0 * white) / (col + white)).round() as u8 } else { 0 };
            rgba.extend_from_slice(&[mix(disc[0]), mix(disc[1]), mix(disc[2]), (a * 255.0).round() as u8]);
        }
    }
    rgba
}
