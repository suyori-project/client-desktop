# Third-party notices

Suyori Desktop is licensed under [GPL-3.0-or-later](LICENSE). The AppImage and portable ZIP include a replaceable libmpv library. Its exact digest, build options, component versions and system imports are in `media-audit.json` in each package. Extract the AppImage with `--appimage-extract` to inspect these files.

## Media build

Both platform builds use the same [source manifest](packaging/sources.lock) and [build recipe](packaging/media.sh). They use code from [FFmpeg](https://ffmpeg.org) under the [GNU LGPL 2.1 or later](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html). Obtain the matching sources in `suyori-desktop-source.tar.gz` alongside the binaries in [Releases](https://github.com/suyori-project/client-desktop/releases) or in the same signed build artifact. It includes the application, Cargo dependencies, native source archives and build scripts. See [rebuilding and replacing libmpv](packaging/README.md).

| Component | Build and applicable notices |
|---|---|
| [mpv 0.42.0](https://github.com/mpv-player/mpv/blob/v0.42.0/Copyright) | Shared library with `-Dlibmpv=true -Dcplayer=false -Dgpl=false -Dgl=enabled -Dplain-gl=enabled`. The LGPL build excludes the GPL-only sources. See `licenses/media/mpv/Copyright` and `LICENSE.LGPL` for the project’s license terms and exceptions. |
| [FFmpeg 8.1.3](https://ffmpeg.org/legal.html) | Statically linked into libmpv with `--disable-gpl --disable-version3 --disable-nonfree --disable-autodetect --enable-libdav1d --enable-zlib`. The generated license must be LGPL version 2.1 or later. Linux uses GnuTLS and Windows uses Schannel. |
| libass 0.17.5 | ISC. Assembly enabled. Uses Fontconfig on Linux and DirectWrite on Windows. |
| libplacebo 7.387.0 and FriBidi 1.0.18 | LGPL 2.1 or later. |
| dav1d 1.5.3, HarfBuzz 15.2.0, FreeType 2.15.0, zlib 1.4, fast_float and Vulkan headers | See the project-specific copyright notices in `licenses/media/`. Portions of this software are copyright © 2026 The FreeType Project (www.freetype.org). All rights reserved. |
| Platform support | Linux uses the AppImage type-2 runtime dated 2025-11-08. Its license and the libfuse and squashfuse notices are included. Windows includes the MinGW-w64 and GCC runtime notices. |

No media source patches are applied. Build scripts select static or shared linkage and adjust installed package configuration for the C++ runtime. The AppImage runtime includes its upstream libfuse patch in the source archive. To obtain the original dependency archives directly, see the download URLs and SHA-256 digests in `sources.lock`.

The Nix package uses the media libraries provided by Nixpkgs. Its own versions, options and Nixpkgs revision are in `share/doc/suyori-desktop/nix-runtime.json`. The portable build flags above apply only to the AppImage and ZIP.

## Rust and fonts

The portable packages include the target's Cargo dependency inventory and license texts in `licenses/rust.txt`. These cover the public client library and contracts, ConnectRPC, Tokio, eframe, egui, glow, rustls, AWS-LC and other dependencies. The default UI fonts include [Hack](licenses/fonts/Hack-Regular.txt), [Ubuntu](licenses/fonts/UFL.txt), [Noto Emoji](licenses/fonts/OFL.txt) and the [emoji icon font](licenses/fonts/emoji-icon-font-mit-license.txt).

The workspace prototype crate ([`crates/gpui-prototype`](crates/gpui-prototype), not yet included in the AppImage or portable ZIP) additionally depends on `bite-gpui` 1.25.203 (Apache-2.0), `wgpu` 30.0.2 (MIT OR Apache-2.0), `ash` 0.38 (MIT OR Apache-2.0, Linux), and `windows` 0.62 (MIT OR Apache-2.0, Windows), audited via [`deny.toml`](deny.toml) and documented in [`docs/gpui-prototype.md`](docs/gpui-prototype.md).

## Playback test dependencies

The Windows test runner downloads [mpv and FFmpeg](https://github.com/shinchiro/mpv-winbuild-cmake/releases/tag/20261210) and [Mesa](https://github.com/pal1000/mesa-dist-win/releases/tag/26.3.2) using the SHA-256 digests in [windows.ps1](tests/media/windows.ps1). The FFmpeg executable includes GPL, version 3, libx265 and libass support. It generates local media with an attached font. The test binaries, media and font stay on the test runner. The portable ZIP test loads the packaged libmpv and supplies only a test OpenGL driver in the disposable extraction directory.
