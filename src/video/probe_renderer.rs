//! Verification-only Wayland renderer wrapper for `--probe-compositor` and screenshot capture.
//!
//! Normal live playback uses GPUI's default `WgpuRenderer` directly with zero
//! readbacks and zero wrapper overhead. In `--probe-compositor` mode on Linux
//! Wayland, this wrapper presents every frame to the real Wayland `wl_surface`
//! via `WgpuRenderer`, mirrors `PlatformAtlas` uploads to BOTH onscreen and
//! capture atlases, and exposes `SceneRenderer::render_scene` / `read_pixels`
//! on the exact same physical GPU via `WgpuHeadlessRenderer`.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use gpui::{
    CustomRenderPrimitive, DevicePixels, GpuPreference, GpuRenderer, GpuSpecs,
    ImportedTextureHandle, Scene, Size,
};
use gpui_engine::{AtlasKey, AtlasTile, PixelBuffer, PlatformAtlas, SceneRenderer};
use gpui_platform::{PlatformRenderer, RendererFactory, RendererTarget};
use gpui_wgpu::{WgpuContextSlot, WgpuHeadlessRenderer, WgpuRenderer, WgpuSurfaceConfig};

use super::abi::Handle;
use super::wayland_handles::WaylandRawHandles;

/// Shared counters and capture-device handle for `--probe-compositor` verification.
#[derive(Clone, Default)]
pub(crate) struct ProbeRendererMetrics {
    presented_frames: Arc<AtomicU64>,
    wl_display: Arc<AtomicU64>,
    capture_device: Arc<Mutex<Option<Arc<wgpu::Device>>>>,
    capture_textures: Arc<Mutex<HashMap<usize, ImportedTextureHandle>>>,
}

impl ProbeRendererMetrics {
    /// Number of frames successfully presented to the real Wayland compositor.
    pub(crate) fn presented_frames(&self) -> u64 {
        self.presented_frames.load(Ordering::Relaxed)
    }

    /// Raw `wl_display*` recorded when the Wayland window was bound.
    pub(crate) fn wl_display(&self) -> Option<Handle> {
        let addr = self.wl_display.load(Ordering::Relaxed) as usize;
        (addr != 0).then_some(addr as Handle)
    }

    /// Return the same-GPU `WgpuHeadlessRenderer` device for zero-copy `OPAQUE_FD` probe capture.
    pub(crate) fn capture_device(&self) -> Option<Arc<wgpu::Device>> {
        self.capture_device
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    /// Register a zero-copy capture-device handle paired with an onscreen `ImportedTextureHandle`.
    pub(crate) fn register_capture_texture(
        &self,
        onscreen: &ImportedTextureHandle,
        capture: ImportedTextureHandle,
    ) {
        let key = handle_key(onscreen);
        if let Ok(mut map) = self.capture_textures.lock() {
            map.insert(key, capture);
        }
    }

    /// Remove a previously registered capture-device handle when a ring slot is freed.
    pub(crate) fn unregister_capture_texture(&self, onscreen: &ImportedTextureHandle) {
        let key = handle_key(onscreen);
        if let Ok(mut map) = self.capture_textures.lock() {
            map.remove(&key);
        }
    }

    fn resolve_capture_texture(&self, onscreen: &ImportedTextureHandle) -> ImportedTextureHandle {
        let key = handle_key(onscreen);
        self.capture_textures
            .lock()
            .ok()
            .and_then(|map| map.get(&key).cloned())
            .unwrap_or_else(|| onscreen.clone())
    }
}

fn handle_key(handle: &ImportedTextureHandle) -> usize {
    Arc::as_ptr(&handle.payload).cast::<()>() as usize
}

/// Mirrors every glyph, SVG, and image atlas upload to both onscreen and headless capture atlases.
struct MirroredAtlas {
    primary: Arc<dyn PlatformAtlas>,
    mirror: Arc<dyn PlatformAtlas>,
}

impl PlatformAtlas for MirroredAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> anyhow::Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> anyhow::Result<Option<AtlasTile>> {
        let mut cached: Option<Option<(Size<DevicePixels>, Vec<u8>)>> = None;
        let primary_tile = self.primary.get_or_insert_with(key.clone(), &mut || {
            let built = build()?;
            let cloned = built
                .as_ref()
                .map(|(size, bytes)| (*size, bytes.as_ref().to_vec()));
            cached = Some(cloned);
            Ok(built)
        })?;
        if let Some(Some((size, bytes))) = cached {
            let _ = self.mirror.get_or_insert_with(key, &mut || {
                Ok(Some((size, Cow::Borrowed(bytes.as_slice()))))
            });
        }
        Ok(primary_tile)
    }

    fn remove(&self, key: &AtlasKey) {
        self.primary.remove(key);
        self.mirror.remove(key);
    }

    fn contains(&self, key: &AtlasKey) -> bool {
        self.primary.contains(key)
    }
}

/// Factory passed via `WindowOptions::renderer_factory` in `--probe-compositor` mode.
pub(crate) struct ProbeWaylandRendererFactory {
    metrics: ProbeRendererMetrics,
}

impl ProbeWaylandRendererFactory {
    pub(crate) fn new(metrics: ProbeRendererMetrics) -> Self {
        Self { metrics }
    }
}

impl RendererFactory for ProbeWaylandRendererFactory {
    fn create(&self, target: RendererTarget<'_>) -> anyhow::Result<Box<dyn PlatformRenderer>> {
        let handles = WaylandRawHandles::from_raw(target.window_handle, target.display_handle)?;
        if let Some(wl_display) = handles.wl_display_ptr() {
            self.metrics
                .wl_display
                .store(wl_display as usize as u64, Ordering::Relaxed);
        }
        let config = match target
            .backend
            .and_then(|b| b.downcast_ref::<WgpuSurfaceConfig>())
        {
            Some(existing) => WgpuSurfaceConfig {
                size: existing.size,
                transparent: existing.transparent,
                preferred_present_mode: existing.preferred_present_mode,
            },
            None => WgpuSurfaceConfig {
                size: Size {
                    width: DevicePixels(
                        (f32::from(target.size.width) * target.scale_factor) as i32,
                    ),
                    height: DevicePixels(
                        (f32::from(target.size.height) * target.scale_factor) as i32,
                    ),
                },
                transparent: target.transparent,
                preferred_present_mode: Some(wgpu::PresentMode::Mailbox),
            },
        };

        let slot = WgpuContextSlot::default();
        let onscreen = WgpuRenderer::new(slot, &handles, config, None, GpuPreference::Auto)?;

        let preference = match onscreen.gpu_specs() {
            Some(specs) => {
                let target_name = specs.device_name;
                GpuPreference::Custom(Arc::new(move |adapters| {
                    adapters.iter().position(|a| a.name == target_name)
                }))
            }
            None => GpuPreference::Auto,
        };
        let capture = WgpuHeadlessRenderer::with_gpu_preference(preference)?;
        if let Some((capture_dev, _)) = GpuRenderer::device(&capture)
            && let Ok(mut guard) = self.metrics.capture_device.lock()
        {
            *guard = Some(capture_dev);
        }

        let mirror: Arc<dyn PlatformAtlas> = onscreen.sprite_atlas().clone();
        #[allow(clippy::arc_with_non_send_sync)]
        let atlas = Arc::new(MirroredAtlas {
            primary: capture.sprite_atlas(),
            mirror,
        });

        Ok(Box::new(ProbeWaylandRenderer {
            onscreen,
            capture,
            atlas,
            metrics: self.metrics.clone(),
        }))
    }
}

/// Dual-target Wayland renderer: presents live frames to the compositor and captures scenes on demand.
pub(crate) struct ProbeWaylandRenderer {
    onscreen: WgpuRenderer,
    capture: WgpuHeadlessRenderer,
    atlas: Arc<MirroredAtlas>,
    metrics: ProbeRendererMetrics,
}

impl SceneRenderer for ProbeWaylandRenderer {
    fn draw(&mut self, scene: &Scene) -> bool {
        let presented = self.onscreen.draw(scene);
        if presented {
            self.metrics
                .presented_frames
                .fetch_add(1, Ordering::Relaxed);
        }
        presented
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.atlas.clone()
    }

    fn set_viewport_size(&mut self, size: Size<DevicePixels>) {
        self.capture.set_viewport_size(size);
    }

    fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> anyhow::Result<()> {
        if scene.custom.is_empty() {
            return self.capture.render_scene(scene, size);
        }
        let mut remapped = Scene::default();
        remapped.shadows.clone_from(&scene.shadows);
        remapped.quads.clone_from(&scene.quads);
        remapped.paths.clone_from(&scene.paths);
        remapped.underlines.clone_from(&scene.underlines);
        remapped
            .monochrome_sprites
            .clone_from(&scene.monochrome_sprites);
        remapped
            .subpixel_sprites
            .clone_from(&scene.subpixel_sprites);
        remapped
            .polychrome_sprites
            .clone_from(&scene.polychrome_sprites);
        remapped.surfaces.clone_from(&scene.surfaces);
        remapped.custom = scene
            .custom
            .iter()
            .map(|primitive| match primitive {
                CustomRenderPrimitive::Texture {
                    order,
                    handle,
                    bounds,
                    content_mask,
                    radii,
                    opacity,
                    flip_v,
                } => CustomRenderPrimitive::Texture {
                    order: *order,
                    handle: self.metrics.resolve_capture_texture(handle),
                    bounds: *bounds,
                    content_mask: *content_mask,
                    radii: *radii,
                    opacity: *opacity,
                    flip_v: *flip_v,
                },
            })
            .collect();
        self.capture.render_scene(&remapped, size)
    }

    fn read_pixels(&mut self) -> anyhow::Result<PixelBuffer> {
        self.capture.read_pixels()
    }
}

impl PlatformRenderer for ProbeWaylandRenderer {
    fn update_drawable_size(&mut self, size: Size<DevicePixels>) {
        self.onscreen.update_drawable_size(size);
        self.capture.update_drawable_size(size);
    }

    fn max_texture_size(&self) -> u32 {
        self.onscreen
            .max_texture_size()
            .min(self.capture.max_texture_size())
    }

    fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.onscreen.gpu_specs()
    }

    fn set_subpixel_layout(&mut self, is_bgr: bool) {
        self.onscreen.set_subpixel_layout(is_bgr);
    }

    fn update_transparency(&mut self, transparent: bool) {
        self.onscreen.update_transparency(transparent);
    }

    fn destroy(&mut self) {
        self.onscreen.destroy();
    }

    fn device_lost(&self) -> bool {
        self.onscreen.device_lost()
    }

    fn needs_redraw(&mut self) -> bool {
        self.onscreen.needs_redraw()
    }

    fn recover(&mut self, target: RendererTarget<'_>) -> anyhow::Result<()> {
        let handles = WaylandRawHandles::from_raw(target.window_handle, target.display_handle)?;
        self.onscreen.recover(&handles)
    }
}

impl GpuRenderer for ProbeWaylandRenderer {
    type Device = (Arc<wgpu::Device>, Arc<wgpu::Queue>);

    fn device(&self) -> Option<Self::Device> {
        GpuRenderer::device(&self.onscreen)
    }
}
