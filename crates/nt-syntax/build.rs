//! Compiles the vendored BitBake (Yocto) grammar, written in C.
//!
//! See `vendor/tree-sitter-bitbake/README.md` for why it's vendored rather
//! than used from crates.io.

fn main() {
    let dir = std::path::Path::new("vendor/tree-sitter-bitbake/src");
    cc::Build::new()
        .include(dir)
        .file(dir.join("parser.c"))
        .file(dir.join("scanner.c"))
        // Generated parser code triggers warnings we can't fix upstream.
        .warnings(false)
        .compile("tree-sitter-bitbake");
    println!("cargo:rerun-if-changed={}", dir.display());
}
