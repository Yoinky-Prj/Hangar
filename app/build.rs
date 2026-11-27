fn main() {
    // One compilation unit for the whole UI: ui/main.slint imports every area. Debug builds
    // (or HANGAR_GALLERY=1) compile ui/with-gallery.slint, which adds the widget gallery
    // (`--gallery`, cfg `hangar_gallery`); release builds leave it out of the exe.
    println!("cargo::rustc-check-cfg=cfg(hangar_gallery)");
    println!("cargo:rerun-if-env-changed=HANGAR_GALLERY");
    let gallery = std::env::var("PROFILE").as_deref() == Ok("debug") || std::env::var("HANGAR_GALLERY").is_ok_and(|v| v == "1");
    if gallery {
        println!("cargo:rustc-cfg=hangar_gallery");
    }
    let root = if gallery { "with-gallery" } else { "main" };
    slint_build::compile(format!("ui/{root}.slint")).expect("Slint build failed");

    // Guard: Slint inlines function calls by substituting their arguments, so nested calls in
    // .slint code can blow the generated Rust up exponentially, and rustc then takes all the
    // machine's RAM (it happened: 104 MB of Rust, 60 GB of RAM). Stop here instead.
    // slint-build names the generated file after the root .slint file.
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join(format!("{root}.rs"));
    // A missing file fails the build: the guard must never pass by checking nothing.
    {
        let meta = std::fs::metadata(&out).unwrap_or_else(|e| panic!("size guard: {} not found ({e})", out.display()));
        const LIMIT_MB: u64 = 40;
        let mb = meta.len() / 1_000_000;
        if mb > LIMIT_MB {
            panic!(
                "Slint generated {mb} MB of Rust ({}), over the {LIMIT_MB} MB guard. Look for nested \
                 function calls in .slint code (f(g(x)) with x used several times inside) and \
                 pass intermediate results through `let` instead.",
                out.display()
            );
        }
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
