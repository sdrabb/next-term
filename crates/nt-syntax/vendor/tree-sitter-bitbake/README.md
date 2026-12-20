# Vendored: tree-sitter-bitbake 1.1.0

BitBake (Yocto) grammar by Amaan Qureshi, MIT licence (see `LICENSE`).
Source: https://github.com/amaanq/tree-sitter-bitbake (crates.io 1.1.0).

Only the generated parser (`src/`) and the highlight/injection queries are
copied, unchanged. The published crate can't be used directly: it targets
tree-sitter 0.20 and pins an old `cc` build dependency that conflicts with
tree-sitter 0.27. `nt-syntax/build.rs` compiles the C sources instead.
