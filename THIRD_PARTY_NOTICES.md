# Third-Party Notices

`suyori-project/client-desktop` is licensed under `GPL-3.0-or-later` (see [LICENSE](LICENSE)).

## Runtime Media Engine (`libmpv` / FFmpeg) Binary Audit Notice

`suyori-desktop` dynamically loads `libmpv` at runtime (`libmpv.so.2` on Linux, `mpv-2.dll` on Windows) via the C render API (`vo=libmpv`).

Per Suyori licensing policy (ADR-0010):

- Upstream `mpv` / `libmpv` defaults to `GPL-2.0-or-later`; LGPL-only builds require explicit build-time flags disabling GPL components (`-Dgpl=false`) and linking against an LGPL-configured `FFmpeg` build.
- Linked `FFmpeg` libraries carry either `LGPL-2.1-or-later` or `GPL-2.0-or-later`/`GPL-3.0-or-later` obligations depending on enabled codecs, filters, and `--enable-gpl` / `--enable-version3` configure flags.
- **Before distributing any release bundle, installer, AppImage, Flatpak, or Windows archive that packages `libmpv` or `FFmpeg` binaries**, maintainers MUST:
  1. Audit the exact compile-time license flags of the bundled `libmpv`, `FFmpeg`, `libass`, and transitive codec libraries (`mpv --version` / build manifest).
  2. Verify compatibility with `GPL-3.0-or-later` (ensuring no GPLv2-only incompatibilities or non-redistributable codec flags are present).
  3. Ship corresponding license texts, copyright notices, and Complete Corresponding Source offers alongside the distributed binaries.

## Rust Crate Dependencies

All direct and transitive Rust dependencies are verified via `deny.toml` and `cargo-deny` in CI:

- `suyori-client-core`, `suyori-contracts` (`MIT OR Apache-2.0`) — Shared Suyori client primitives and generated ConnectRPC v1 contracts
- `connectrpc`, `buffa`, `buffa-types` (`Apache-2.0`) — ConnectRPC and pure-Rust Protocol Buffers runtimes
- `libloading` (`ISC`) — Dynamic shared-library loading for `libmpv`
- `tokio`, `http`, `serde`, `serde_json`, `thiserror`, `time`, `uuid` (`MIT` / `MIT OR Apache-2.0`)
- `eframe`, `egui` and `glow` (MIT or Apache-2.0) provide the window, UI and OpenGL integration. `raw-window-handle` and `url` are MIT or Apache-2.0.
- `rustls` and AWS-LC provide TLS via the shared native client. See [AWS-LC's licenses](https://github.com/aws/aws-lc/blob/main/LICENSE) for the bundled cryptographic library notices.
- The default UI fonts from `epaint_default_fonts` include [Hack](licenses/fonts/Hack-Regular.txt), [Ubuntu](licenses/fonts/UFL.txt), [Noto Emoji](licenses/fonts/OFL.txt) and the [emoji icon font](licenses/fonts/emoji-icon-font-mit-license.txt).

## Playback test dependencies

The source build loads a separately installed libmpv. It does not bundle a media runtime. The Windows test runner downloads [mpv and FFmpeg](https://github.com/shinchiro/mpv-winbuild-cmake/releases/tag/20261210) and [Mesa](https://github.com/pal1000/mesa-dist-win/releases/tag/26.3.2) using the SHA-256 digests in [windows.ps1](tests/media/windows.ps1). The FFmpeg executable includes GPL, version 3, libx265 and libass support. These files stay on the test runner. The generated media and its attached font are also local test inputs. Test setup does not establish redistribution rights for a release package.
