fn main() {
    // The UI is compiled by the hangar-ui crate (ui/build.rs, which also has the generated-code
    // size guard). It compiles ui/with-gallery.slint, the UI plus the widget gallery
    // (`--gallery`), in debug builds or with HANGAR_GALLERY=1, and says so through `links`
    // metadata; cfg `hangar_gallery` follows it, so the app's gallery code is there exactly when
    // the UI has the GalleryWindow.
    println!("cargo::rustc-check-cfg=cfg(hangar_gallery)");
    println!("cargo::rerun-if-env-changed=HANGAR_GALLERY");
    if std::env::var("DEP_HANGAR_UI_GALLERY").as_deref() == Ok("1") {
        println!("cargo::rustc-cfg=hangar_gallery");
    }

    // hangar.exe's icon (the same icon.ico the Tauri build embeds, first icon resource) and its
    // version resource (assets/hangar.rc with the version filled in).
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/hangar.rc");
        println!("cargo:rerun-if-changed=assets/app-icon.ico");
        let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let icon = dir.join("assets").join("app-icon.ico").to_string_lossy().replace('\\', "\\\\");
        let env = |k: &str| std::env::var(k).unwrap();
        let rc = std::fs::read_to_string(dir.join("assets").join("hangar.rc"))
            .expect("assets/hangar.rc")
            .replace("@ICON@", &icon)
            .replace("@VERSION@", &env("CARGO_PKG_VERSION"))
            .replace("@V1@", &env("CARGO_PKG_VERSION_MAJOR"))
            .replace("@V2@", &env("CARGO_PKG_VERSION_MINOR"))
            .replace("@V3@", &env("CARGO_PKG_VERSION_PATCH"));
        let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("hangar.rc");
        std::fs::write(&out, rc).expect("write hangar.rc");
        embed_resource::compile(&out, embed_resource::NONE).manifest_required().expect("hangar.rc (icon and version) didn't compile");
    }
}
