//! Windows: build the app icon into heyra.exe, for the taskbar and Explorer.
//! (`cfg(windows)` here is the machine building it, which is where winresource is.)

fn main() {
    println!("cargo:rerun-if-changed=assets/heyra.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/heyra.ico");
        res.compile().expect("couldn't build the Windows icon into the exe");
    }
}
