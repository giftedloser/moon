// Embed the app icon and version info into Moon.exe (native Windows builds).
fn main() {
    println!("cargo:rerun-if-changed=../assets/icon/moon.ico");
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("../assets/icon/moon.ico");
            res.set("ProductName", "Moon");
            res.set("FileDescription", "Moon: Markdown, HTML and text");
            if let Err(e) = res.compile() {
                println!("cargo:warning=could not embed icon: {e}");
            }
        }
    }
}
