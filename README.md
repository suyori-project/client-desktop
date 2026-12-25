# Suyori Desktop

A native player for [Suyori](https://github.com/suyori-project) on Linux Wayland and Windows. Connect to your server, sign in through your browser, choose a profile, then browse shelves or search for a title.

## Install

For x86-64, look for the AppImage or portable ZIP in [Releases](https://github.com/suyori-project/client-desktop/releases). Signed builds of the default branch are also available as the `signed-release` artifact of successful [desktop package runs](https://github.com/suyori-project/client-desktop/actions/workflows/packages.yml). Both downloads use [FFmpeg](https://ffmpeg.org) under the [LGPL 2.1 or later](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html). The matching source download is `suyori-desktop-source.tar.gz` in the same release or artifact.

Use the [GitHub CLI](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations) to check the download's signed build provenance. Run these commands in the download directory, replacing the filename with `suyori-desktop-windows-x86_64.zip` for Windows.

```sh
gh attestation verify suyori-desktop-linux-x86_64.AppImage -R suyori-project/client-desktop
```

For a complete download, also check `sha256sum --check SHA256SUMS`. The build signature covers the package and checksum files. Windows may still display an unknown publisher prompt because the EXE does not carry an Authenticode certificate.

- **Linux Wayland** requires a recent x86-64 Linux desktop, Vulkan, EGL, ALSA, Fontconfig, GnuTLS and the C++ runtime. Make the AppImage executable with `chmod +x suyori-desktop-linux-x86_64.AppImage` and run it. Add `--appimage-extract-and-run` if FUSE is unavailable.
- **Windows** requires 64-bit Windows with Direct3D 11 support. Extract the ZIP and open `Suyori/suyori-desktop.exe`. Keep `libmpv-2.dll` beside the executable.
- **Nix** users on x86-64 Linux can run `nix run github:suyori-project/client-desktop`. The flake resolves the media libraries from its locked Nixpkgs input.

Use `--version` to check the application version and platform without opening a window. See [packaging](packaging/README.md) for build instructions, binary checks and the scope of the signature.

## Run from source

Use a stable Rust toolchain and a Vulkan/Wayland (Linux) or Direct3D 11 (Windows) desktop. On Linux, install the Wayland, Vulkan, EGL, and font development libraries plus `libmpv` 2 (mpv 0.37 or later). On Windows, place a trusted 64-bit `libmpv-2.dll` or `mpv-2.dll` built with `libass` and `d3d11` support (mpv 0.42 or later) beside the executable.

```sh
cargo build --locked
cargo run --locked -- --server-url https://suyori.example.org
```

## Connect and play

You can also enter the HTTPS address when the window opens. Check the identity provider shown before opening your browser. Sign-in uses a temporary loopback address, and credentials stay in memory for the session.

- Set `SUYORI_OIDC_LOOPBACK_PORT` (or `oidc_loopback_port` in `config.json`) to a port between `1024` and `65535` if your identity provider requires a fixed `http://127.0.0.1:<port>/callback` redirect URI.

- `--ca-file PATH` selects a PEM bundle for a server and media endpoints using a private certificate authority. The Windows package uses the Windows trust store for media, so the media certificate must also be trusted by Windows.
- `--queue-file PATH` keeps pending playback progress across restarts. Use a separate file for each account and server. The file contains viewing history, so keep it in a private directory.
- `--capabilities` prints the client profile used to request playback. It does not open a window or test the runtime.

During playback, press Space or K to pause or resume, use the arrow keys to seek ten seconds, and press C to toggle subtitles. F toggles full screen, V opens stream versions, S toggles audio/subtitle tracks, and I toggles Stats for Nerds. Escape leaves full screen or returns to the title.

## Verify playback

The player composites `libmpv` frames directly inside GPUI's GPU scene graph with zero child windows and zero per-frame CPU pixel readbacks (Wayland DMA-BUF / Vulkan opaque-FD on Linux, shared `ID3D11Device` on Windows). The fixture check reads the composited window pixels, verifies alpha-blended overlays, live resize, styled ASS subtitles visible and hidden, seeking, resume, and teardown.

On Linux, install FFmpeg with libx265, fontconfig, DejaVu Sans, Vulkan, and `labwc`. Run the check in a private headless compositor with these commands.

```sh
bash tests/media/make.sh target/probe.mkv
SUYORI_WAYLAND_COMPOSITOR=labwc bash tests/media/wayland.sh target/debug/suyori-desktop --probe-compositor target/probe.mkv
```

The [CI workflow](.github/workflows/ci.yml) includes the Windows procedure. Both jobs can use software GPU drivers (`llvmpipe` / WARP) to measure playback and composition independently of hardware acceleration.

For details on the zero-copy GPU interop design, see [`docs/gpui-prototype.md`](docs/gpui-prototype.md).

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo-deny check
```

See the [API contracts](https://github.com/suyori-project/contracts), [open issues](https://github.com/suyori-project/client-desktop/issues) and [third-party notices](THIRD_PARTY_NOTICES.md). Suyori Desktop is licensed under [GPL-3.0-or-later](LICENSE).
