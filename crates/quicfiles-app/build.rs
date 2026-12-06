fn main() {
    slint_build::compile("ui/app.slint").expect("the user interface compiles");

    // The Windows program carries the app's icon (for its window, the taskbar, the Start menu shortcut the
    // installer makes and Explorer) and the name Task Manager shows. The target, not this build script's own
    // platform, decides: the Windows build may be cross-compiled.
    //
    // windows/quicfiles.ico is the site's app/icon.png (the Mac app's icon) at 16 to 256 pixels.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows/quicfiles.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("windows/quicfiles.ico")
            .set("ProductName", "QuicFiles")
            .set("FileDescription", "QuicFiles");
        res.compile().expect("the Windows resources compile");
    }
}
