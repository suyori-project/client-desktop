# GPUI + libmpv Zero-Copy GPU Composition Prototype

This document records the architecture, pinned versions, licensing audit, Nix build path, and migration risks validated by [`crates/gpui-prototype`](../crates/gpui-prototype) for moving `client-desktop` from `eframe`/`egui` to GPUI.

## 1. Framework Selection (`bite-gpui` vs. Upstream `zed-industries/gpui`)

Evaluating upstream `gpui` (`0.3.0` on crates.io) against zero-copy video composition requirements showed a hard gap on both desktop targets:

- **Linux (`wgpu` / Vulkan):** upstream `gpui 0.3.0` drops `PrimitiveBatch::Surfaces(_)` in `wgpu_renderer.rs` and exposes no `gpu_canvas` or Linux DMA-BUF import path (`SurfaceSource` is macOS/iOS `CVPixelBuffer` only).
- **Windows (Direct3D 11):** upstream `gpui 0.3.0` implements `draw_surfaces` as a no-op returning `Ok(())` and does not expose `ID3D11Device` or `DirectXSource::Texture`.

The prototype uses **`bite-gpui` `1.25.203`** (`Apache-2.0`, published on crates.io together with `bite-gp-wgpu`, `bite-gp-windows`, `bite-gp-engine`, and `bite-gp-platform`). It preserves the GPUI programming model while providing the required GPU composition primitives:

- `gpu_canvas` element callback exposing the active GPU device and `GpuCanvasContext::paint_surface` / `paint_texture`.
- Linux Vulkan `DmaBufHandle` (`VK_EXT_image_drm_format_modifier`, `VK_EXT_external_memory_dma_buf`) and `WgpuImportedTexture` (`wgpu::TextureView`) composition directly in GPUI's scene pass.
- Windows `DirectXRenderer` exposing its multithread-capable `ID3D11Device` (created without `D3D11_CREATE_DEVICE_SINGLETHREADED`) and sampling `DirectXSource::Texture(ID3D11Texture2D)` directly in its shader pass.
- `Window::render_to_image()` (and `WgpuHeadlessRenderer` on Linux) for compositor verification without perturbing normal onscreen presentation.

## 2. Zero-Copy GPU Composition Architecture

Both platforms uphold strict invariants enforced across [`crates/gpui-prototype/src`](../crates/gpui-prototype/src):

- **Zero child windows:** `libmpv` always runs with `vo=libmpv`, `hwdec=auto-safe`, `sub-ass=yes`, and `embeddedfonts=yes` (never `wid`, `HWND`, `XID`, or Wayland subsurfaces).
- **Zero per-frame CPU pixel readbacks in live playback:** video frames stay GPU-resident from decode through final GPUI presentation. If no zero-copy GPU sharing path succeeds, initialization fails closed (`PrototypeError::GpuInterop`). Frame capture via `Window::render_to_image()` exists strictly inside `--probe-compositor`.
- **Single-pass GPUI overlays:** opaque and semi-transparent GPUI elements render above `gpu_canvas` in the same GPU render pass, proving real alpha-blending over live video frames.
- **Strict `unsafe` isolation:** all C-ABI FFI and graphics interop lives under [`crates/gpui-prototype/src/interop/`](../crates/gpui-prototype/src/interop/) with `// SAFETY:` annotations; every non-interop module declares `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, and `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`.

### Linux Wayland (`wgpu`/Vulkan + offscreen EGL/OpenGL)

`libmpv 0.42.0` exposes `MPV_RENDER_API_TYPE_OPENGL` (and `d3d11` on Windows), with no native `MPV_RENDER_API_TYPE_VULKAN` render API yet. [`LinuxBridge`](../crates/gpui-prototype/src/interop/linux_bridge.rs) queries GPUI's `wgpu::Device` via `wgpu::Device::as_hal::<wgpu::hal::api::Vulkan>()` to identify the physical GPU's DRM render node (or CPU software Vulkan device), opens a matching offscreen EGL + OpenGL 3.3 Core context (`EGL_PLATFORM_DEVICE_EXT` / `EGL_PLATFORM_SURFACELESS_MESA`), and maintains a double-buffered GPU-resident ring (`SLOTS = 2`) using three zero-copy tiers in order:

1. **`wayland-egl-dmabuf`:** `glTexImage2D` (`GL_RGBA8`) -> `EGL_MESA_image_dma_buf_export` -> GPUI `DmaBufHandle` -> `gpu.paint_surface()`. Used on Mesa `llvmpipe`/`lavapipe` and Intel.
2. **`wayland-vk-dmabuf`:** Vulkan `vkCreateImage` with explicit DRM format modifier (`VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT`, trying tiled modifiers first for discrete GPU FBO compatibility, then `DRM_FORMAT_MOD_LINEAR`) -> `vkGetMemoryFdKHR(DMA_BUF_EXT)` -> `EGL_EXT_image_dma_buf_import` + `glEGLImageTargetTexture2DOES` FBO -> GPUI `DmaBufHandle`. Verified on NVIDIA RTX (with zero-copy `nvdec`, `pixel_format=cuda`, `hw_pixel_format=p010`) and AMD RADV.
3. **`wayland-vk-gl-opaque-fd`:** Vulkan `VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD_BIT` -> `GL_EXT_memory_object_fd` (`glImportMemoryFdEXT`, `glTexStorageMem2DEXT`) FBO + `wgpu::Device::create_texture_from_hal` -> GPUI `WgpuImportedTexture` (`gpu.paint_texture()`). Works without `/dev/udmabuf` when drivers expose opaque-FD sharing.

After each `mpv_render_context_render` call, `glFinish()` orders GL writes before Vulkan samples the shared backing memory. On viewport resize, the ring reallocates cleanly while the EGL context is current; on shutdown, `mpv_render_context_free` runs before destroying FBOs and the EGL context.

### Windows (`DirectXRenderer` + `libmpv` D3D11)

[`WindowsBridge`](../crates/gpui-prototype/src/interop/windows_d3d11.rs) acquires GPUI's live `ID3D11Device` from `GpuCanvasContext::gpu_device()`, passes it directly to `mpv_render_context_create` via `MPV_RENDER_API_TYPE_D3D11` (`MPV_RENDER_PARAM_D3D11_INIT_PARAMS = 21`, `render_d3d11.h`), and allocates a double-buffered ring of `DXGI_FORMAT_B8G8R8A8_UNORM` textures (`D3D11_USAGE_DEFAULT`, `D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE`).

Per frame, the bridge clears immediate-context pipeline state (`ID3D11DeviceContext::ClearState()`), invokes `mpv_render_context_render` (`MPV_RENDER_PARAM_D3D11_FBO = 22`) directly into the ring slot, clears state again, and submits `DirectXSource::Texture(slot)` to GPUI's `DirectXRenderer`. Because both `libmpv` and GPUI share the same multithread-protected `ID3D11Device`, no cross-device copies or CPU staging buffers occur in live playback, and `d3d11va` zero-copy hardware decoding works natively on hardware adapters (with WARP software D3D11 supported in CI).

## 3. Pinned Crate & Native Library Versions

| Component | Version | License | Role |
|---|---|---|---|
| `bite-gpui` / `bite-gp-wgpu` / `bite-gp-windows` / `bite-gp-engine` / `bite-gp-platform` | `1.25.203` | `Apache-2.0` | GPUI runtime, Wayland/wgpu & Windows/D3D11 renderers |
| `wgpu` / `wgpu-hal` | `30.0.2` | `MIT OR Apache-2.0` | Vulkan HAL interop (`as_hal`, external texture import) |
| `ash` | `0.38.0+1.3.281` | `MIT OR Apache-2.0` | Raw Vulkan external memory & DRM modifier queries (Linux) |
| `windows` | `0.62.2` | `MIT OR Apache-2.0` | Win32 Direct3D 11 & DXGI bindings (Windows) |
| `libloading` | `0.8.9` | `ISC` | Runtime loading of `libmpv`, `libEGL`, and GL symbols |
| `image` | `0.25.10` | `MIT OR Apache-2.0` | Probe-mode composited frame inspection only |
| `libmpv` (packaged / Nix) | `0.42.0` | `LGPL-2.1-or-later` (`-Dgpl=false`) | Playback engine, `render_gl.h`, `render_d3d11.h` |
| `FFmpeg` (packaged) | `8.1.3` | `LGPL-2.1-or-later` | Demuxing, decoding (`--disable-gpl --disable-nonfree`) |
| `libass` / `libplacebo` (packaged) | `0.17.5` / `7.387.0` | `ISC` / `LGPL-2.1-or-later` | Styled ASS/SSA rendering and color/tone mapping |

## 4. Licensing, Dependency Hygiene, and Packaging Notes

- **Client license:** `suyori-gpui-prototype` is licensed `GPL-3.0-or-later`, compatible with `Apache-2.0`/`MIT`/`ISC` crates and replaceable `LGPL-2.1-or-later` `libmpv` (`-Dgpl=false`).
- **`cargo-deny check`:** Passes cleanly across Linux and Windows targets with the existing [`deny.toml`](../deny.toml) and zero new license exceptions.
- **Forbidden direct dependencies check:** Zero `openssl`/`openssl-sys` and zero `serde_yml` anywhere in the workspace lockfile. `suyori-gpui-prototype` has no direct `chrono` dependency (uses `std::time`). However, `bite-gp-authoring`, `bite-gp-platform`, and `bite-gp-scheduler` (`1.25.203`) still pull in `chrono 0.4.46` transitively. Track removal as `bite-gpui` / upstream `gpui` converges on `jiff`.
- **Packaged Rust notices (`packaging/notices.py`):** During the prototype phase, `Cargo.toml` sets `default-members = ["."]` and `packaging/notices.py` walks the resolved dependency graph from `suyori-desktop` so existing release packages remain unaffected. When switching the packaged app to GPUI, add an explicit notice mapping for `harfrust 0.5.2` (which declares `MIT` without an embedded `LICENSE` file in its published crate tarball).
- **Windows packaged `libmpv-2.dll` (`packaging/media.sh`):** The existing LGPL Windows cross-build compiles mpv with `-Dgl=enabled -Dplain-gl=enabled`. Before shipping the full GPUI desktop app on Windows, add pinned `shaderc` and `spirv-cross` sources to [`packaging/sources.lock`](../packaging/sources.lock) and enable `-Dd3d11=enabled` in [`packaging/media.sh`](../packaging/media.sh) so the self-contained LGPL `libmpv-2.dll` exposes `MPV_RENDER_API_TYPE_D3D11` (the CI `Windows playback` test runtime already includes D3D11 support).

## 5. Nix Flake Build & Development Path

[`flake.nix`](../flake.nix) exposes:

- `nix build .#gpui-prototype` (and `nix flake check`) — builds and unit-tests `suyori-gpui-prototype` with `wrapProgram` providing `LD_LIBRARY_PATH` for `mpv-unwrapped`, `wayland`, `libxkbcommon`, `vulkan-loader`, `libglvnd`, `fontconfig`, `freetype`, and `libxcb`.
- `nix develop` — interactive shell with `rustc`, `cargo`, `rustfmt`, `clippy`, `cargo-deny`, `weston`, `ffmpeg`, `jq`, and all GPUI/`libmpv` native libraries pre-wired.

```sh
nix develop
bash tests/media/make.sh target/probe.mkv
bash tests/media/wayland.sh target/debug/suyori-gpui-prototype --probe-compositor target/probe.mkv
```

## 6. Risk Assessment & Fallback Mitigation

| Risk | Likelihood | Mitigation |
|---|---|---|
| Fork divergence if `bite-gpui` lags upstream `zed-industries/gpui` | Medium | Keep all GPUI surface/renderer calls isolated behind `src/player.rs` and `src/interop/`. Once upstream `gpui` ships Linux DMA-BUF and Windows `DirectXSource::Texture`, swap the Cargo dependency back with minimal churn (which also eliminates transitive `chrono`). |
| Explicit-sync / tearing edge cases on Wayland drivers without implicit DMA-BUF sync | Low–Medium | Current `glFinish()` ensures producer completion before Vulkan sampling. For high-refresh-rate production playback, upgrade to `EGL_ANDROID_native_fence_sync` + `VK_KHR_external_semaphore_fd` sync-file handoff. |
| Future `libmpv` `MPV_RENDER_API_TYPE_VULKAN` or `libplacebo` direct render API | Low (positive) | `LinuxBridge` is cleanly separated from UI code; migrating from offscreen EGL+DMA-BUF to direct Vulkan-on-Vulkan rendering removes the EGL context without changing GPUI view or player state code. |
| Headless Windows environments without DirectComposition | Low | `bite-gp-windows` honors `GPUI_DISABLE_DIRECT_COMPOSITION=1` to use a classic `IDXGISwapChain1` HWND swapchain while preserving the same `ID3D11Device` zero-copy video pipeline. |
