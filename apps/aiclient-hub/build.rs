//! On Windows: the exe's own icon (what File Explorer and a shortcut show), `art/robot.ico`, and its name. Elsewhere it
//! does nothing.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=art/robot.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed();
    }
}

#[cfg(windows)]
fn embed() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("art/robot.ico").set("ProductName", "AI Suite").set("FileDescription", "AI Suite");
    if let Err(e) = res.compile() {
        println!("cargo:warning=AI Suite's exe was built without its icon: {e}");
    }
}

/// Cross-compiling for Windows from macOS or Linux: `winresource` is not available on this host.
#[cfg(not(windows))]
fn embed() {
    println!("cargo:warning=AI Suite's exe has no icon: build it on Windows for one");
}
