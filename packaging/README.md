# Building desktop downloads

The [workflow](../.github/workflows/packages.yml) builds and tests x86-64 packages on pull requests. Only pushes to the default branch or matching version tags in the upstream repository request GitHub build attestations. The signed artifact includes the AppImage, Windows ZIP, source archive, SHA-256 manifests and Sigstore bundle. Publication to GitHub Releases additionally requires a version tag matching Cargo.toml at a commit on main.

## Source archive

In a clean checkout, run `bash packaging/source.sh /tmp/suyori-release` with Rust 1.100.1, Git, curl and GNU tar. This records the tracked code, revision and commit timestamp, vendors Cargo.lock and verifies the [native source downloads](sources.lock). The output includes the extracted tree in `/tmp/suyori-release/source` and its compressed archive.

For an existing release, download `suyori-desktop-source.tar.gz` next to the platform package and extract it into an empty directory. Run the following commands from the source directory. Cargo builds with `--frozen` and the media build runs without network access once the build tool image is available.

## Native libraries

On x86-64 Linux with Docker, run `bash packaging/build-media.sh /tmp/suyori-native`. For rootless Podman, set `CONTAINER_ENGINE=podman`. Use a fresh output directory. The [builder](Containerfile) uses Ubuntu 24.04 and MinGW-w64 for the Windows target. It builds the two media libraries from source, preserving platform audio, font and trust-store integration. It uses software decoding without vendor-specific video drivers. OpenGL composition still requires a working graphics driver.

[The audit](audit.py) checks generated headers, linkage and platform dependencies. It rejects GPL-only mpv components, GPL or nonfree FFmpeg options, missing required media features and unexpected runtime imports. Each staged runtime includes the build flags, system libraries, licenses and SHA-256 digest of the exact library. The full build recipe and source notices are distributed with the source archive. See [third-party notices](../THIRD_PARTY_NOTICES.md) for details.

You may modify and rebuild the sources. To use a replacement library, extract the AppImage with `--appimage-extract`, replace `squashfs-root/libmpv.so.2` and run `squashfs-root/AppRun`. In a Windows extraction, replace `Suyori/libmpv-2.dll`. The original signature applies only to the original downloads.

## Assemble and test

- On Ubuntu 24.04 with Rust 1.100.1, Python 3.12, squashfs-tools, Weston, FFmpeg with libx265, DejaVu Sans, Wayland and Mesa, run `bash packaging/linux.sh /tmp/suyori-native`. The AppImage is in `/tmp/suyori-native/linux/dist`. The test uses the AppImage runtime’s extraction mode and a private headless Wayland session.
- On Windows with the Rust 1.100.1 MSVC toolchain, Visual Studio C++ build tools, Python 3.12 or later, Git Bash, PowerShell 7 and 7-Zip, copy `/tmp/suyori-native/windows/runtime` to `../runtime`. From Git Bash, run `bash packaging/windows.sh ../runtime ../windows`. The ZIP is in `../windows/dist`. The playback check downloads checksum-pinned fixture tools and adds a software OpenGL driver to a temporary extraction of the ZIP.
- From a clean checkout on Linux, `nix flake check` builds and tests the Nix package. Start it with `nix run .`.

Both portable tests assemble the same binaries twice and require byte-identical packages. They run the packaged player, compare actual libmpv and FFmpeg versions to the audit and measure decoded video, subtitles and seeking. The archived source and dependency pins make the recipe repeatable. Updates to the compiler, host toolchain or system packages can change the resulting binaries.
