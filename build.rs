fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        use embed_manifest::{embed_manifest, manifest::DpiAwareness, new_manifest};
        embed_manifest(new_manifest("GG.Browser").dpi_awareness(DpiAwareness::System))
            .expect("embed Windows application manifest");
        embed_resource::compile("assets/gg-browser.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed GG Browser application icon");
    }
    for path in ["build.rs", "assets/gg-browser.rc", "assets/GG-Browser.ico"] {
        println!("cargo:rerun-if-changed={path}");
    }
}
