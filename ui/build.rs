// Gives jarvis-ui.exe its icon. GPUI uses icon resource number 1 for the window and the taskbar.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "J.A.R.V.I.S.");
        res.set("FileDescription", "JARVIS heads-up display");
        res.set("LegalCopyright", "abyss743");
        // A missing resource compiler must never stop the program from building.
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed the icon: {e}");
        }
    }
}
