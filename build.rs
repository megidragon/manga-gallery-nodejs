use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/WebView2Loader.def");

    // Embeds the icon into the .exe (resource id 1, also used for the window icon).
    embed_resource::compile("assets/app.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();

    // On the GNU toolchain WebView2Loader.dll is linked dynamically, which
    // would force us to ship the DLL next to the exe. Instead we link against
    // a *delay-load* import library: the DLL is embedded in the exe and
    // extracted + loaded at startup (see `load_webview2_loader` in main.rs),
    // so the program stays a single file.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let status = Command::new("dlltool")
            .args(["--input-def", "assets/WebView2Loader.def", "--output-delaylib"])
            .arg(out_dir.join("libWebView2Loader.dll.a"))
            .status()
            .expect("dlltool not found (it ships with MinGW-w64)");
        assert!(status.success(), "dlltool failed");
        println!("cargo:rustc-link-search=native={}", out_dir.display());
    }
}
