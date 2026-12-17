# Suyori Desktop Client

Native pure-Rust desktop client for [Suyori](https://github.com/suyori-project) on Linux (Wayland) and Windows, licensed under `GPL-3.0-or-later`.

`suyori-desktop` connects exclusively to the Suyori Public API (`suyori.api.v1.*`) via [`suyori-client-core`](https://github.com/suyori-project/client-core) and renders video directly inside the UI scene graph through the `libmpv` render API (`vo=libmpv`)—eliminating child-window HWND/XID airspace hacks while preserving native ASS/SSA subtitles, embedded fonts, chapters, and HDR colorspace hints.

## Features

- **Seamless GPU-Composited Playback**: Loads `libmpv.so.2` (Linux) or `mpv-2.dll` (Windows) dynamically at runtime with `vo=libmpv`, `hwdec=auto-safe`, `sub-ass=yes`, `embeddedfonts=yes`, and `target-colorspace-hint=yes`, compositing video textures beneath floating OSD, subtitle, skip-segment, and Watch Together overlays.
- **Sign-In**: OIDC Authorization Code with PKCE (S256) via a local loopback listener (`127.0.0.1:0`) and RFC 8628 Device Code sign-in.
- **Profiles & Server-Evaluated Shelves**: Multi-profile selection and Home, Anime, Shows, and Movies layouts served by `ViewService`.
- **Library & Offline Queue**: Six native watch statuses (`Watching`, `Rewatching`, `Paused`, `Completed`, `Plan to Watch`, `Dropped`) backed by a persistent coalescing `OfflineProgressQueue` with UUIDv7 idempotency keys.
- **Watch Together & Skip Controls**: Authoritative clock drift correction (`InSync`, `RateNudge`, `HardSeek`, `Play`, `Pause`) and intro/outro skip triggers.

## Usage

```bash
# Verify Wayland/Windows compositor target and libmpv runtime availability
cargo run -- --probe-compositor

# Launch interactive desktop runtime against a Suyori public server
cargo run -- --server-url http://127.0.0.1:8080
```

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
