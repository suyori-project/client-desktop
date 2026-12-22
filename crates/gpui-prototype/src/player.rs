//! Safe cross-platform zero-copy video surface controller over `libmpv`.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use gpui::GpuCanvasContext;

use crate::PrototypeError;
use crate::interop::mpv_client::MpvClient;
use crate::mpv::MpvState;

#[cfg(target_os = "linux")]
use crate::interop::linux_bridge::{LinuxBridge, LinuxFrame};
#[cfg(target_os = "windows")]
use crate::interop::windows_d3d11::WindowsBridge;
#[cfg(target_os = "linux")]
use crate::mpv::abi::Handle;
#[cfg(target_os = "linux")]
use crate::probe_renderer::ProbeRendererMetrics;

/// Zero-copy `libmpv` playback controller composited inside a GPUI `gpu_canvas`.
pub(crate) struct VideoPlayer {
    mpv: MpvClient,
    pub(crate) state: MpvState,
    pending_source: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    wl_display: Option<Handle>,
    #[cfg(target_os = "linux")]
    probe_metrics: Option<ProbeRendererMetrics>,
    #[cfg(target_os = "linux")]
    bridge: Option<LinuxBridge>,
    #[cfg(target_os = "windows")]
    bridge: Option<WindowsBridge>,
    target_size: [u32; 2],
    resize_count: u64,
}

impl VideoPlayer {
    /// Initialize `libmpv` (without creating any child windows) and queue `source` to load
    /// as soon as GPUI's GPU renderer device becomes available on the first paint.
    pub(crate) fn new(source: PathBuf) -> Result<Self, PrototypeError> {
        let mpv = MpvClient::new()?;
        Ok(Self {
            mpv,
            state: MpvState::default(),
            pending_source: Some(source),
            #[cfg(target_os = "linux")]
            wl_display: None,
            #[cfg(target_os = "linux")]
            probe_metrics: None,
            bridge: None,
            target_size: [0, 0],
            resize_count: 0,
        })
    }

    /// Attach probe-mode Wayland metrics (`wl_display*` + capture-device bridge for `OPAQUE_FD`).
    #[cfg(target_os = "linux")]
    pub(crate) fn set_probe_metrics(&mut self, metrics: ProbeRendererMetrics) {
        self.wl_display = metrics.wl_display();
        self.probe_metrics = Some(metrics);
    }

    /// Poll `libmpv` events into [`Self::state`].
    pub(crate) fn poll(&mut self) -> Result<(), PrototypeError> {
        self.mpv.poll(&mut self.state)
    }

    /// Toggle pause state.
    pub(crate) fn toggle_pause(&self) -> Result<(), PrototypeError> {
        self.mpv.command(&["cycle", "pause"])
    }

    /// Toggle styled ASS subtitle visibility.
    pub(crate) fn toggle_subtitles(&self) -> Result<(), PrototypeError> {
        self.mpv.command(&["cycle", "sub-visibility"])
    }

    /// Seek to an exact absolute timestamp in seconds.
    pub(crate) fn seek_exact(&self, seconds: f64) -> Result<(), PrototypeError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(PrototypeError::Mpv("invalid seek timestamp".into()));
        }
        self.mpv
            .command(&["seek", &seconds.to_string(), "absolute+exact"])
    }

    /// Seek relative to the current position in seconds.
    pub(crate) fn seek_relative(&self, delta: f64) -> Result<(), PrototypeError> {
        if !delta.is_finite() {
            return Err(PrototypeError::Mpv("invalid seek delta".into()));
        }
        self.mpv.command(&["seek", &delta.to_string(), "relative"])
    }

    /// Stop active playback cleanly.
    pub(crate) fn stop(&self) -> Result<(), PrototypeError> {
        self.mpv.command(&["stop"])
    }

    /// Current GPU video render target dimensions in physical pixels.
    pub(crate) fn target_size(&self) -> [u32; 2] {
        self.target_size
    }

    /// Number of times the GPU video target was reallocated after initial creation.
    pub(crate) fn resize_count(&self) -> u64 {
        self.resize_count
    }

    /// Zero-copy GPU transport identifier once initialized.
    pub(crate) fn transport(&self) -> &'static str {
        self.bridge
            .as_ref()
            .map_or("uninitialized", |b| b.transport())
    }

    /// GPU adapter description reported by the platform bridge.
    pub(crate) fn adapter_name(&self) -> String {
        self.bridge
            .as_ref()
            .map_or_else(|| "uninitialized".to_owned(), |b| b.adapter_name())
    }

    /// Paint the latest GPU-resident video frame into GPUI's `gpu_canvas` with zero CPU readback.
    pub(crate) fn paint(
        &mut self,
        gpu: &mut GpuCanvasContext<'_, '_>,
    ) -> Result<(), PrototypeError> {
        self.mpv.poll(&mut self.state)?;

        if self.bridge.is_none() {
            self.attach_bridge(gpu)?;
            if let Some(path) = self.pending_source.take() {
                self.load_file(&path)?;
            }
        }

        let bounds = gpu.bounds();
        let scale = gpu.scale_factor();
        let width = (f32::from(bounds.size.width) * scale).round().max(1.0) as u32;
        let height = (f32::from(bounds.size.height) * scale).round().max(1.0) as u32;
        if self.target_size != [0, 0] && self.target_size != [width, height] {
            self.resize_count += 1;
        }
        self.target_size = [width, height];

        let changed = self.draw_platform(gpu, width, height)?;
        if changed && self.state.loaded && self.state.has_video {
            self.state.frames += 1;
        }
        Ok(())
    }

    /// Release the `libmpv` render context before GPUI tears down its GPU device.
    pub(crate) fn shutdown(&mut self) {
        if let Some(mut bridge) = self.bridge.take() {
            bridge.shutdown(&mut self.mpv);
        } else {
            self.mpv.free_render_context();
        }
    }

    fn load_file(&mut self, path: &Path) -> Result<(), PrototypeError> {
        self.mpv.load_local(path, &mut self.state)
    }

    #[cfg(target_os = "linux")]
    fn attach_bridge(&mut self, gpu: &mut GpuCanvasContext<'_, '_>) -> Result<(), PrototypeError> {
        let (device, _queue) = gpu
            .try_device::<crate::probe_renderer::ProbeWaylandRenderer>()
            .or_else(|| gpu.try_device::<gpui_wgpu::WgpuRenderer>())
            .or_else(|| gpu.try_device::<gpui_wgpu::WgpuHeadlessRenderer>())
            .ok_or_else(|| {
                PrototypeError::GpuInterop(
                    "GPUI Linux window did not lend a Vulkan wgpu device".into(),
                )
            })?;
        self.bridge = Some(LinuxBridge::new(
            device,
            &mut self.mpv,
            self.wl_display,
            self.probe_metrics.clone(),
        )?);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn draw_platform(
        &mut self,
        gpu: &mut GpuCanvasContext<'_, '_>,
        width: u32,
        height: u32,
    ) -> Result<bool, PrototypeError> {
        let bridge = self
            .bridge
            .as_mut()
            .ok_or_else(|| PrototypeError::GpuInterop("Linux GPU bridge not initialized".into()))?;
        let (frame, changed) = bridge.draw(&self.mpv, width, height)?;
        if self.state.loaded && self.state.has_video {
            match frame {
                LinuxFrame::DmaBuf(handle) => gpu.paint_surface(handle),
                LinuxFrame::ImportedTexture(handle) => {
                    gpu.paint_texture(handle, gpui::Corners::default(), 1.0, false);
                }
            }
        }
        Ok(changed)
    }

    #[cfg(target_os = "windows")]
    fn attach_bridge(&mut self, gpu: &mut GpuCanvasContext<'_, '_>) -> Result<(), PrototypeError> {
        let device = gpu
            .try_device::<gpui_windows::DirectXRenderer>()
            .ok_or_else(|| {
                PrototypeError::GpuInterop(
                    "GPUI Windows window did not lend an ID3D11Device".into(),
                )
            })?;
        self.bridge = Some(WindowsBridge::new(device, &mut self.mpv)?);
        Ok(())
    }

    #[cfg(target_os = "windows")]
    fn draw_platform(
        &mut self,
        gpu: &mut GpuCanvasContext<'_, '_>,
        width: u32,
        height: u32,
    ) -> Result<bool, PrototypeError> {
        let bridge = self.bridge.as_mut().ok_or_else(|| {
            PrototypeError::GpuInterop("Windows D3D11 bridge not initialized".into())
        })?;
        let (surface, changed) = bridge.draw(&self.mpv, width, height)?;
        if self.state.loaded && self.state.has_video {
            gpu.paint_surface(surface);
        }
        Ok(changed)
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.shutdown();
    }
}
