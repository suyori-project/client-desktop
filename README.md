# Suyori Desktop

A native player for [Suyori](https://github.com/suyori-project) on Linux Wayland and Windows. Connect to your server, sign in through your browser, choose a profile, then browse shelves or search for a title.

## Run from source

Use a stable Rust toolchain and an OpenGL-capable desktop. On Linux, install the Wayland and EGL runtime libraries and libmpv 2 (mpv 0.37 or later). On Windows, place a trusted 64-bit `libmpv-2.dll` or `mpv-2.dll` beside the executable. The player requires a build with libass and OpenGL support.

```sh
cargo build --locked
cargo run --locked -- --server-url https://suyori.example.org
```

You can also enter the HTTPS address when the window opens. Check the identity provider shown before opening your browser. Sign-in uses a temporary loopback address, and credentials stay in memory for the session.

- `--ca-file PATH` selects a PEM bundle for a server and media endpoints using a private certificate authority.
- `--queue-file PATH` keeps pending playback progress across restarts. Use a separate file for each account and server. The file contains viewing history, so keep it in a private directory.
- `--capabilities` prints the client profile used to request playback. It does not open a window or test the runtime.

During playback, press Space to pause or resume, use the arrow keys to seek ten seconds, and press C to toggle subtitles. F toggles full screen. Escape leaves full screen or returns to the title.

## Verify playback

The player renders libmpv into an OpenGL texture in the same scene as the controls. The fixture check reads that window's composited pixels, compares a paused frame with styled subtitles visible and hidden, then seeks, resumes and stops. It requires a real Wayland or Windows window, a working GL context, and HEVC Main 10 decoding.

On Linux, install FFmpeg with libx265, fontconfig, DejaVu Sans and Weston. Run the check in a private headless compositor with these commands.

```sh
bash tests/media/make.sh target/probe.mkv
bash tests/media/wayland.sh target/debug/suyori-desktop --probe-compositor target/probe.mkv
```

The [CI workflow](.github/workflows/ci.yml) includes the Windows procedure. Both jobs can use Mesa software rendering. These checks measure playback and composition independently of hardware acceleration.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo-deny check
```

See the [API contracts](https://github.com/suyori-project/contracts), [open issues](https://github.com/suyori-project/client-desktop/issues) and [third-party notices](THIRD_PARTY_NOTICES.md). Suyori Desktop is licensed under [GPL-3.0-or-later](LICENSE).
