fn main() {
    // One compilation unit for the whole UI: ui/main.slint imports every area and the gallery.
    slint_build::compile("ui/main.slint").expect("Slint build failed");

    // Guard: Slint inlines function calls by substituting their arguments, so nested calls in
    // .slint code can blow the generated Rust up exponentially, and rustc then takes all the
    // machine's RAM (it happened: 104 MB of Rust, 60 GB of RAM). Stop here instead.
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("main.rs");
    if let Ok(meta) = std::fs::metadata(&out) {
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

    // hangar.exe's icon (the same icon.ico the Tauri build embeds, first icon resource).
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/hangar.rc");
        println!("cargo:rerun-if-changed=assets/app-icon.ico");
        let _ = embed_resource::compile("assets/hangar.rc", embed_resource::NONE);
    }
}
