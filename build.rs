fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        use embed_manifest::{embed_manifest, manifest::DpiAwareness, new_manifest};
        embed_manifest(new_manifest("GG.Browser").dpi_awareness(DpiAwareness::System))
            .expect("embed Windows application manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
