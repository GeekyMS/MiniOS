//! Release settings for the loader's linker (D135).

fn main() {
    // WHY: a release loader must come out byte-for-byte the same wherever it
    // is built. The linker otherwise stamps it with the time of the build and
    // links a separate debug file whose ID depends on the build folder.
    // Development builds keep both, for debugging.
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo::rustc-link-arg=/DEBUG:NONE");
        println!("cargo::rustc-link-arg=/Brepro");
    }
}
