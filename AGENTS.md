# Repository Instructions (`client-desktop`)

## Scope
Pure-Rust native desktop client (`suyori-desktop`, `GPL-3.0-or-later`) for Linux (Wayland) and Windows consuming only the Suyori Public Client API (`suyori.api.v1.*`) via `suyori-client-core`.

## Rules
- Preserve the seamless GPU scene-graph video composition invariant: always configure `libmpv` with `vo=libmpv` and render into compositor textures; never embed child HWNDs/XIDs (`wid`).
- Keep `unsafe` strictly isolated to the `libmpv` C-ABI bindings in `src/video/mpv_render.rs` with `// SAFETY:` comments, and keep `#![forbid(unsafe_code)]` on all other modules.
- Maintain `#![warn(missing_docs)]` and zero `.unwrap()`/`.expect()` calls in production code paths.
- Never introduce `chrono`, `serde_yml`, or `openssl`.
- Never call `suyori.ops.v1.OpsService` or expose operator/server administration controls in the desktop client.
- Remain strictly protocol-generic and respect the public legal boundary.

## Validation
- Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --locked`, and `cargo-deny check` before pushing.
- Sign commits with SSH (`git commit -S`).
