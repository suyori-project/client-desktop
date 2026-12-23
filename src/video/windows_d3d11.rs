//! Zero-copy Windows Direct3D 11 bridge between `libmpv` 0.42+ (`MPV_RENDER_API_TYPE_D3D11`)
//! and GPUI's `DirectXRenderer` (`DirectXSource::Texture`).
//!
//! All `unsafe` Direct3D 11 and DXGI calls are isolated to this module.
//! `libmpv` renders directly into `DXGI_FORMAT_B8G8R8A8_UNORM` textures created on
//! GPUI's own `ID3D11Device` — zero copies, zero CPU pixel readbacks, zero child windows.

#![cfg(target_os = "windows")]
#![allow(unsafe_code)]

use gpui::{DirectXSource, SurfaceSource};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice};
use windows::core::Interface as _;

use super::mpv_client::MpvClient;
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

const SLOTS: usize = 3;

/// Zero-copy `libmpv` D3D11 -> GPUI `DirectXRenderer` bridge on a shared `ID3D11Device`.
pub(crate) struct WindowsBridge {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    adapter_name: String,
    size: [u32; 2],
    slots: Vec<ID3D11Texture2D>,
    current: usize,
}

impl WindowsBridge {
    /// Attach `libmpv`'s `MPV_RENDER_API_TYPE_D3D11` renderer to GPUI's own `ID3D11Device`.
    pub(crate) fn new(device: ID3D11Device, mpv: &mut MpvClient) -> Result<Self> {
        // SAFETY: `device` is a valid COM `ID3D11Device` lent by GPUI's `DirectXRenderer`.
        let context = unsafe { device.GetImmediateContext() }.map_err(|e| {
            DesktopError::GpuInterop(format!("ID3D11Device::GetImmediateContext failed: {e}"))
        })?;
        let adapter_name = query_adapter_name(&device);

        // `libmpv` calls `AddRef` on `device` inside `mpv_render_context_create`.
        mpv.init_d3d11_render(device.as_raw())?;

        Ok(Self {
            device,
            context,
            adapter_name,
            size: [0, 0],
            slots: Vec::new(),
            current: 0,
        })
    }

    /// Return `true` if this bridge is bound to the exact same `ID3D11Device` COM object.
    pub(crate) fn matches_device(&self, current: &ID3D11Device) -> bool {
        self.device.as_raw() == current.as_raw()
    }

    /// Physical or WARP D3D11 adapter identity reported for verification evidence.
    pub(crate) fn adapter_name(&self) -> String {
        self.adapter_name.clone()
    }

    /// Zero-copy GPU transport identifier.
    pub(crate) fn transport(&self) -> &'static str {
        "windows-d3d11-shared-device"
    }

    /// Render any updated `libmpv` frame directly into a GPU-resident `ID3D11Texture2D`.
    pub(crate) fn draw(
        &mut self,
        mpv: &MpvClient,
        width: u32,
        height: u32,
    ) -> Result<(SurfaceSource, bool)> {
        let width = width.max(1);
        let height = height.max(1);

        let resized = self.size != [width, height] || self.slots.is_empty();
        if resized {
            self.reallocate_ring(width, height)?;
        }

        let changed = mpv.update_frame();
        if changed || resized {
            self.current = (self.current + 1) % self.slots.len();
            let tex = &self.slots[self.current];
            // SAFETY: `render_d3d11.h` requires default immediate-context state before
            // `mpv_render_context_render` and does not restore state on return. GPUI's
            // `DirectXRenderer::pre_draw` rebinds its full pipeline before drawing the scene.
            unsafe { self.context.ClearState() };
            let render_res = mpv.render_d3d11_texture(tex.as_raw());
            // SAFETY: Leave immediate context in clean default state for GPUI's render pass.
            unsafe { self.context.ClearState() };
            render_res?;
        }

        Ok((
            SurfaceSource::DirectX(DirectXSource::Texture(self.slots[self.current].clone())),
            changed,
        ))
    }

    /// Free `libmpv`'s D3D11 render context before releasing shared textures.
    pub(crate) fn shutdown(&mut self, mpv: &mut MpvClient) {
        // SAFETY: Clear immediate context before mpv destroys its D3D11 resources.
        unsafe { self.context.ClearState() };
        mpv.free_render_context();
        self.slots.clear();
        self.size = [0, 0];
    }

    fn reallocate_ring(&mut self, width: u32, height: u32) -> Result<()> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut next = Vec::with_capacity(SLOTS);
        for _ in 0..SLOTS {
            let mut texture: Option<ID3D11Texture2D> = None;
            // SAFETY: `desc` is valid, single-sampled, non-mipmapped `B8G8R8A8_UNORM`
            // matching both `mpv/render_d3d11.h` and `bite-gp-windows`'s `DirectXRenderer`.
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }.map_err(
                |e| DesktopError::GpuInterop(format!("CreateTexture2D({width}x{height}): {e}")),
            )?;
            let texture = texture.ok_or_else(|| {
                DesktopError::GpuInterop("CreateTexture2D returned no texture".into())
            })?;
            next.push(texture);
        }
        self.slots = next;
        self.size = [width, height];
        self.current = 0;
        Ok(())
    }
}

fn query_adapter_name(device: &ID3D11Device) -> String {
    let Ok(dxgi) = device.cast::<IDXGIDevice>() else {
        return "D3D11".to_owned();
    };
    // SAFETY: Standard DXGI COM queries on the live `ID3D11Device`.
    let Ok(adapter) = (unsafe { dxgi.GetAdapter() }) else {
        return "D3D11".to_owned();
    };
    let Ok(adapter1) = adapter.cast::<IDXGIAdapter1>() else {
        return "D3D11".to_owned();
    };
    // SAFETY: Reads immutable DXGI_ADAPTER_DESC1 metadata.
    let Ok(desc) = (unsafe { adapter1.GetDesc1() }) else {
        return "D3D11".to_owned();
    };
    let name = String::from_utf16_lossy(&desc.Description)
        .trim_end_matches('\0')
        .to_owned();
    let sw = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0;
    if sw {
        format!("{name} (WARP software D3D11)")
    } else {
        name
    }
}
