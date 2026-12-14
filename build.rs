// Embed the app icon (assets/icon.ico) into the Windows exe so Explorer,
// shortcuts and the taskbar show the gauge icon instead of the default.
// winresource finds rc.exe (MSVC CI) or windres (llvm-mingw local build).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Compact Hardware Gauges");
        res.set("FileDescription", "Compact Hardware Gauges");
        res.set("CompanyName", "Mohamed Atef");
        if let Err(e) = res.compile() {
            // Icon embedding must never break the build.
            println!("cargo:warning=icon embed failed: {e}");
        }
    }
}
