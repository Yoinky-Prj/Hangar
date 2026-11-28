//! Compiles the UI to Rust: main.slint and everything it imports, one compilation unit. Debug
//! builds (or HANGAR_GALLERY=1) compile with-gallery.slint instead, which adds the widget gallery
//! (`--gallery`); release builds leave it out of the exe. The app's build.rs reads that choice
//! (`DEP_HANGAR_UI_GALLERY`, through `links`) and sets `cfg(hangar_gallery)` to match.

fn main() {
    println!("cargo::rerun-if-env-changed=HANGAR_GALLERY");
    // HANGAR_GALLERY=0 leaves it out of a debug build too (16 % less generated code).
    let gallery = match std::env::var("HANGAR_GALLERY").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => std::env::var("PROFILE").as_deref() == Ok("debug"),
    };
    println!("cargo::metadata=gallery={}", if gallery { 1 } else { 0 });
    let root = if gallery { "with-gallery" } else { "main" };
    // `--features live-preview` (dev builds): slint-build generates a wrapper that loads the
    // .slint files at run time and reloads them when they change. slint-build reads the switch
    // from this process's environment.
    if std::env::var_os("CARGO_FEATURE_LIVE_PREVIEW").is_some() {
        // SAFETY: a build script is single-threaded; nothing else reads the environment here.
        unsafe { std::env::set_var("SLINT_LIVE_PREVIEW", "1") };
    }
    slint_build::compile(format!("{root}.slint")).expect("Slint build failed");

    // Guard: Slint inlines function calls by substituting their arguments, so nested calls in
    // .slint code can blow the generated Rust up exponentially, and rustc then takes all the
    // machine's RAM (it happened: 104 MB of Rust, 60 GB of RAM). Stop here instead.
    // slint-build names the generated file after the root .slint file. (With live preview it
    // is a small wrapper and rustc never sees the UI's code; the next normal build checks it.)
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join(format!("{root}.rs"));
    // A missing file fails the build: the guard must never pass by checking nothing.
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
