# Suyori Desktop Client

> **Status: Pre-alpha terminal prototype — paused pending Milestone 1.** Follow project progress on the [Suyori Roadmap](https://github.com/orgs/suyori-project/projects/1) and see open tracking issues for remaining work.

Planned native Rust desktop client for [Suyori](https://github.com/suyori-project) on Linux (Wayland) and Windows, licensed under `GPL-3.0-or-later`.

## Current Implementation Reality

- **Implemented (partial):** Interactive terminal REPL (`src/main.rs`), `suyori-client-core` RPC controller wiring (`src/app.rs`), OIDC PKCE loopback TCP listener (`127.0.0.1:0`), persistent JSON offline progress queue, and a dynamic `libloading` C ABI wrapper for `libmpv` symbols (`src/video/mpv_render.rs`).
- **Not yet implemented:** Real native GUI windowing, Wayland/Windows GPU scene-graph compositing, attached OpenGL/Vulkan `libmpv` render context, TLS transport, and real media decoding/playback. `--probe-compositor` fails closed (`seamless_scene_graph_verified: false`) until a real GPU compositor and attached `libmpv` context exist.

## Validation

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo-deny check
```

## Documentation & Licensing

- User and developer guides: [`suyori-project/docs`](https://github.com/suyori-project/docs)
- Wire contracts (`suyori.api.v1.*`): [`suyori-project/contracts`](https://github.com/suyori-project/contracts)
- Third-party and `libmpv` binary audit requirements: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)
