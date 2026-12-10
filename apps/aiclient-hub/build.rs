//! On Windows: the exe's own icon (what File Explorer and a shortcut show), the agent's robot mark drawn by
//! `src/robot_rgba.rs` into an .ico in OUT_DIR, so no image file is kept in the repo. Elsewhere it does nothing.

#[allow(dead_code)]
mod robot_rgba {
    include!("src/robot_rgba.rs");
}

/// An .ico of 32-bit bitmaps (BGRA, bottom-up, with an all-clear AND mask), one per size.
#[allow(dead_code)]
fn ico(sizes: &[u32]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&s| {
            let rgba = robot_rgba::robot_rgba(s, [0xe8, 0x44, 0x5f]);
            let mask_row = (s.div_ceil(32) * 4) as usize;
            let mut b = Vec::new();
            for v in [40u32, s, s * 2] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&32u16.to_le_bytes());
            b.extend_from_slice(&[0u8; 24]);
            for y in (0..s as usize).rev() {
                for x in 0..s as usize {
                    let p = &rgba[(y * s as usize + x) * 4..][..4];
                    b.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
                }
            }
            b.extend(std::iter::repeat_n(0u8, mask_row * s as usize));
            b
        })
        .collect();
    let mut out = Vec::new();
    for v in [0u16, 1, sizes.len() as u16] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (&s, img) in sizes.iter().zip(&images) {
        let d = if s >= 256 { 0 } else { s as u8 };
        out.extend_from_slice(&[d, d, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(img.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in images {
        out.extend(img);
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/robot_rgba.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    windows::embed();
}

#[cfg(windows)]
mod windows {
    pub fn embed() {
        let Some(out) = std::env::var_os("OUT_DIR") else { return };
        let path = std::path::Path::new(&out).join("ailauncher.ico");
        if let Err(e) = std::fs::write(&path, super::ico(&[256, 48, 32, 16])) {
            println!("cargo:warning=AILauncher's icon was not written: {e}");
            return;
        }
        let mut res = winresource::WindowsResource::new();
        res.set_icon(&path.to_string_lossy()).set("ProductName", "AILauncher").set("FileDescription", "AILauncher");
        if let Err(e) = res.compile() {
            println!("cargo:warning=AILauncher's exe was built without its icon: {e}");
        }
    }
}

/// Cross-compiling for Windows from macOS or Linux: `winresource` is not available on this host.
#[cfg(not(windows))]
mod windows {
    pub fn embed() {
        println!("cargo:warning=AILauncher's exe has no icon: build it on Windows for one");
    }
}
