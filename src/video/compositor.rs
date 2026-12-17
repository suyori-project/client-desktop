//! Seamless scene-graph video composition pipeline (ADR-0002).
//!
//! Video frames rendered by `libmpv` (`vo=libmpv`) are uploaded into GPU textures owned by the
//! desktop UI scene graph rather than embedded inside native child windows (`HWND` / `XID`). This
//! guarantees that floating OSD controls, ASS subtitle layers, intro/outro skip prompts, and
//! Watch Together banners composite seamlessly above video on both Linux (Wayland) and Windows
//! without DirectComposition or Wayland subsurface airspace issues.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::DesktopError;

/// Base scene-graph z-index assigned to the video texture node.
pub const VIDEO_NODE_BASE_Z_INDEX: u16 = 0;

/// Minimum z-index required for floating overlays composited above video frames.
pub const OVERLAY_MIN_Z_INDEX: u16 = 10;

/// GPU texture target backed by the host windowing compositor (never a child window).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case")]
pub enum CompositorTarget {
    /// Linux Wayland DMA-BUF zero-copy texture import target.
    WaylandDmaBuf {
        /// Active Wayland display socket name (e.g. `wayland-0`).
        display: String,
        /// Target surface width in physical pixels.
        width: u32,
        /// Target surface height in physical pixels.
        height: u32,
        /// Whether HDR colorspace signaling is enabled.
        hdr_enabled: bool,
    },
    /// Linux Wayland EGL / OpenGL ES offscreen FBO texture target.
    WaylandEgl {
        /// Active Wayland display socket name.
        display: String,
        /// Target surface width in physical pixels.
        width: u32,
        /// Target surface height in physical pixels.
        height: u32,
        /// Whether HDR colorspace signaling is enabled.
        hdr_enabled: bool,
    },
    /// Cross-platform `wgpu` foreign texture import target inside the UI scene graph.
    WgpuTexture {
        /// GPU adapter label.
        adapter_label: String,
        /// Target surface width in physical pixels.
        width: u32,
        /// Target surface height in physical pixels.
        height: u32,
        /// Whether HDR colorspace signaling is enabled.
        hdr_enabled: bool,
    },
    /// Windows Direct3D 11 shared DXGI texture target composited via DirectComposition.
    WindowsD3D11 {
        /// GPU adapter label.
        adapter_label: String,
        /// Target surface width in physical pixels.
        width: u32,
        /// Target surface height in physical pixels.
        height: u32,
        /// Whether HDR colorspace signaling is enabled.
        hdr_enabled: bool,
    },
    /// Windows OpenGL / WGL_NV_DX_interop FBO texture target inside the UI scene graph.
    WindowsOpenGl {
        /// GPU adapter label.
        adapter_label: String,
        /// Target surface width in physical pixels.
        width: u32,
        /// Target surface height in physical pixels.
        height: u32,
        /// Whether HDR colorspace signaling is enabled.
        hdr_enabled: bool,
    },
    /// Headless texture surface used in CI or `--probe-compositor` diagnostics.
    HeadlessSurface {
        /// Target surface width in physical pixels.
        width: u32,
        /// Target surface height in physical pixels.
        height: u32,
        /// Whether HDR colorspace signaling is enabled.
        hdr_enabled: bool,
    },
}

impl CompositorTarget {
    /// Always `false`: ADR-0002 forbids embedding video inside native child windows (`HWND`/`XID`).
    pub const fn uses_child_window(&self) -> bool {
        false
    }

    /// Return `(width, height)` of the render target surface.
    pub const fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::WaylandDmaBuf { width, height, .. }
            | Self::WaylandEgl { width, height, .. }
            | Self::WgpuTexture { width, height, .. }
            | Self::WindowsD3D11 { width, height, .. }
            | Self::WindowsOpenGl { width, height, .. }
            | Self::HeadlessSurface { width, height, .. } => (*width, *height),
        }
    }

    /// Return `true` when HDR colorspace passthrough/signaling is active on this target.
    pub const fn hdr_enabled(&self) -> bool {
        match self {
            Self::WaylandDmaBuf { hdr_enabled, .. }
            | Self::WaylandEgl { hdr_enabled, .. }
            | Self::WgpuTexture { hdr_enabled, .. }
            | Self::WindowsD3D11 { hdr_enabled, .. }
            | Self::WindowsOpenGl { hdr_enabled, .. }
            | Self::HeadlessSurface { hdr_enabled, .. } => *hdr_enabled,
        }
    }

    /// Return a stable backend name for diagnostics and telemetry.
    pub const fn backend_name(&self) -> &'static str {
        match self {
            Self::WaylandDmaBuf { .. } => "wayland_dmabuf",
            Self::WaylandEgl { .. } => "wayland_egl",
            Self::WgpuTexture { .. } => "wgpu_texture",
            Self::WindowsD3D11 { .. } => "windows_d3d11",
            Self::WindowsOpenGl { .. } => "windows_opengl",
            Self::HeadlessSurface { .. } => "headless_surface",
        }
    }

    /// Return the target platform family (`"linux"`, `"windows"`, or `"portable"`).
    pub const fn platform_label(&self) -> &'static str {
        match self {
            Self::WaylandDmaBuf { .. } | Self::WaylandEgl { .. } => "linux-wayland",
            Self::WindowsD3D11 { .. } | Self::WindowsOpenGl { .. } => "windows",
            Self::WgpuTexture { .. } => "wgpu-portable",
            Self::HeadlessSurface { .. } => "headless",
        }
    }
}

/// Video frame colorspace hint carried from `libmpv` into the scene-graph shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorspaceHint {
    /// Standard Dynamic Range (BT.709).
    SdrBt709,
    /// HDR10 (BT.2020 / PQ ST 2084).
    Hdr10Pq,
    /// Hybrid Log-Gamma (BT.2020 / HLG).
    Hlg,
    /// Dolby Vision dynamic metadata passthrough.
    DolbyVision,
}

/// GPU texture frame produced by `libmpv`'s render context for scene-graph sampling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoFrameTexture {
    /// Monotonically increasing rendered frame number.
    pub frame_id: u64,
    /// Opaque GPU texture/FBO identifier managed by the compositor backend.
    pub texture_handle: u64,
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Presentation timestamp of this frame in seconds.
    pub pts_seconds: f64,
    /// Colorspace hint configured via `target-colorspace-hint=yes`.
    pub colorspace: ColorspaceHint,
    /// Whether the OpenGL/DMA-BUF origin requires vertical flip in the UI shader.
    pub flip_y: bool,
}

/// Normalized or pixel-space layout rectangle inside the UI scene graph.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SceneRect {
    /// Left offset.
    pub x: f32,
    /// Top offset.
    pub y: f32,
    /// Rectangle width.
    pub width: f32,
    /// Rectangle height.
    pub height: f32,
}

impl SceneRect {
    /// Construct a full-viewport scene rectangle for the supplied pixel dimensions.
    pub const fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: height as f32,
        }
    }
}

/// Semantic category for floating UI overlays composited directly above video frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayKind {
    /// Translucent playback transport controls and seek bar.
    OsdControls,
    /// Crisp ASS/SSA subtitle overlay layer.
    AssSubtitles,
    /// Floating intro/outro/recap skip prompt.
    SkipSegmentPrompt,
    /// Watch Together room state & drift indicator pill.
    WatchTogetherBanner,
    /// Playback `FallbackTrace` diagnostics drawer.
    FallbackTraceInspector,
}

/// Floating UI overlay node rendered directly above [`VideoSceneNode`] in the same scene graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayLayer {
    /// Unique identifier for updating or removing this overlay layer.
    pub id: String,
    /// Semantic role of the overlay.
    pub kind: OverlayKind,
    /// Z-order index (strictly greater than [`VIDEO_NODE_BASE_Z_INDEX`]).
    pub z_index: u16,
    /// Whether this overlay is currently rendered.
    pub visible: bool,
    /// Concise display text rendered by the overlay.
    pub label: String,
    /// Layout rectangle within the UI viewport.
    pub bounds: SceneRect,
}

/// Scene-graph node holding the latest GPU video texture and floating overlays composited above it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoSceneNode {
    /// Stable node identifier inside the desktop UI tree.
    pub node_id: String,
    /// Layout rectangle of the video quad inside the UI viewport.
    pub bounds: SceneRect,
    /// Z-order index of the video quad (always beneath floating overlays).
    pub z_index: u16,
    /// Node opacity (`0.0..=1.0`).
    pub opacity: f32,
    /// Static guarantee that this node uses scene-graph texture composition, never a child window.
    pub uses_child_window: bool,
    /// Most recently uploaded GPU video texture frame.
    pub latest_frame: VideoFrameTexture,
    /// Ordered floating UI overlays composited on top of `latest_frame`.
    pub overlays: Vec<OverlayLayer>,
}

/// Snapshot emitted for each completed scene-graph composite pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompositedFrame {
    /// Monotonic compositor frame sequence counter.
    pub sequence: u64,
    /// Active compositor backend identifier.
    pub backend: String,
    /// Video scene node identifier.
    pub video_node_id: String,
    /// Z-order index of the video frame layer.
    pub video_z_index: u16,
    /// Z-order indices of all visible overlays rendered above the video layer.
    pub overlay_z_indices: Vec<u16>,
    /// Semantic kinds of all visible overlays composited above the video layer.
    pub active_overlay_kinds: Vec<OverlayKind>,
    /// Always `false` (no HWND/XID child-window embedding).
    pub uses_child_window: bool,
    /// Composited video frame width in pixels.
    pub width: u32,
    /// Composited video frame height in pixels.
    pub height: u32,
    /// Presentation timestamp of the composited video frame.
    pub pts_seconds: f64,
    /// Active HDR/SDR colorspace hint.
    pub colorspace: ColorspaceHint,
}

/// Runtime diagnostic report returned by [`probe_compositor_target`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositorProbeReport {
    /// Host operating system (`linux`, `windows`, etc.).
    pub os: String,
    /// Detected desktop session type (`wayland`, `windows-dcomp`, `headless`, etc.).
    pub session_type: String,
    /// Value of `WAYLAND_DISPLAY` when running on Linux Wayland.
    pub wayland_display: Option<String>,
    /// Recommended GPU texture compositor target.
    pub recommended_target: CompositorTarget,
    /// True when the recommended pipeline guarantees zero child-window airspace issues.
    pub zero_airspace_guaranteed: bool,
}

/// Scene-graph video compositor trait decoupling `libmpv` texture output from UI toolkits.
pub trait RenderSurfaceCompositor {
    /// Return the configured GPU compositor target.
    fn target(&self) -> &CompositorTarget;

    /// Upload a freshly rendered [`VideoFrameTexture`] into the scene graph's [`VideoSceneNode`].
    fn upload_frame(&mut self, frame: VideoFrameTexture) -> Result<&VideoSceneNode, DesktopError>;

    /// Insert or update a floating [`OverlayLayer`] composited above the video node.
    fn upsert_overlay(&mut self, overlay: OverlayLayer) -> Result<(), DesktopError>;

    /// Remove an overlay layer by `id`, returning `true` if one existed.
    fn remove_overlay(&mut self, overlay_id: &str) -> bool;

    /// Remove all attached floating overlay layers.
    fn clear_overlays(&mut self);

    /// Composite the current [`VideoSceneNode`] and all visible floating overlays in z-order.
    fn composite_frame(&mut self) -> Result<CompositedFrame, DesktopError>;

    /// Inspect the current [`VideoSceneNode`], if at least one frame has been uploaded.
    fn scene_node(&self) -> Option<&VideoSceneNode>;

    /// Total number of composited scene frames emitted so far.
    fn composited_frame_count(&self) -> u64;
}

/// Default scene-graph compositor enforcing ADR-0002 zero-child-window video composition.
#[derive(Debug, Clone)]
pub struct SceneGraphCompositor {
    target: CompositorTarget,
    node_id: String,
    overlays: Vec<OverlayLayer>,
    scene_node: Option<VideoSceneNode>,
    composited_frames: u64,
}

impl SceneGraphCompositor {
    /// Create a new [`SceneGraphCompositor`] for the given GPU [`CompositorTarget`].
    pub fn new(target: CompositorTarget) -> Self {
        Self {
            target,
            node_id: "suyori-video-surface".to_owned(),
            overlays: Vec::new(),
            scene_node: None,
            composited_frames: 0,
        }
    }

    /// Create a compositor targeting the host environment detected by [`probe_compositor_target`].
    pub fn from_host_probe() -> Self {
        Self::new(probe_compositor_target().recommended_target)
    }

    /// Return all currently registered overlay layers (sorted by ascending `z_index`).
    pub fn overlays(&self) -> &[OverlayLayer] {
        &self.overlays
    }

    fn sync_node_overlays(&mut self) {
        if let Some(node) = &mut self.scene_node {
            node.overlays.clone_from(&self.overlays);
        }
    }
}

impl RenderSurfaceCompositor for SceneGraphCompositor {
    fn target(&self) -> &CompositorTarget {
        &self.target
    }

    fn upload_frame(&mut self, frame: VideoFrameTexture) -> Result<&VideoSceneNode, DesktopError> {
        if frame.width == 0 || frame.height == 0 {
            return Err(DesktopError::Compositor(
                "video frame dimensions must be non-zero".to_owned(),
            ));
        }
        if !frame.pts_seconds.is_finite() || frame.pts_seconds < 0.0 {
            return Err(DesktopError::Compositor(
                "video frame PTS must be finite and non-negative".to_owned(),
            ));
        }
        if self.target.uses_child_window() {
            return Err(DesktopError::Compositor(
                "child-window video embedding is forbidden by ADR-0002".to_owned(),
            ));
        }

        let (surf_w, surf_h) = self.target.dimensions();
        let node = VideoSceneNode {
            node_id: self.node_id.clone(),
            bounds: SceneRect::full(surf_w.max(frame.width), surf_h.max(frame.height)),
            z_index: VIDEO_NODE_BASE_Z_INDEX,
            opacity: 1.0,
            uses_child_window: false,
            latest_frame: frame,
            overlays: self.overlays.clone(),
        };
        self.scene_node = Some(node);
        self.scene_node.as_ref().ok_or_else(|| {
            DesktopError::Compositor("failed to retain uploaded video scene node".to_owned())
        })
    }

    fn upsert_overlay(&mut self, overlay: OverlayLayer) -> Result<(), DesktopError> {
        if overlay.id.trim().is_empty() {
            return Err(DesktopError::Compositor(
                "overlay id must not be empty".to_owned(),
            ));
        }
        if overlay.z_index == VIDEO_NODE_BASE_Z_INDEX {
            return Err(DesktopError::Compositor(format!(
                "overlay `{}` z_index ({}) must be strictly greater than video z_index ({})",
                overlay.id, overlay.z_index, VIDEO_NODE_BASE_Z_INDEX
            )));
        }

        if let Some(existing) = self.overlays.iter_mut().find(|o| o.id == overlay.id) {
            *existing = overlay;
        } else {
            self.overlays.push(overlay);
        }
        self.overlays.sort_by_key(|o| o.z_index);
        self.sync_node_overlays();
        Ok(())
    }

    fn remove_overlay(&mut self, overlay_id: &str) -> bool {
        let before = self.overlays.len();
        self.overlays.retain(|o| o.id != overlay_id);
        let removed = self.overlays.len() != before;
        if removed {
            self.sync_node_overlays();
        }
        removed
    }

    fn clear_overlays(&mut self) {
        self.overlays.clear();
        self.sync_node_overlays();
    }

    fn composite_frame(&mut self) -> Result<CompositedFrame, DesktopError> {
        let node = self.scene_node.as_ref().ok_or_else(|| {
            DesktopError::Compositor("cannot composite before a video frame is uploaded".to_owned())
        })?;
        if node.uses_child_window {
            return Err(DesktopError::Compositor(
                "video scene node violated zero-child-window invariant".to_owned(),
            ));
        }

        let mut overlay_z_indices = Vec::new();
        let mut active_overlay_kinds = Vec::new();
        for overlay in &node.overlays {
            if overlay.visible {
                if overlay.z_index <= node.z_index {
                    return Err(DesktopError::Compositor(format!(
                        "overlay `{}` rendered behind video node",
                        overlay.id
                    )));
                }
                overlay_z_indices.push(overlay.z_index);
                active_overlay_kinds.push(overlay.kind);
            }
        }

        self.composited_frames = self.composited_frames.saturating_add(1);
        Ok(CompositedFrame {
            sequence: self.composited_frames,
            backend: self.target.backend_name().to_owned(),
            video_node_id: node.node_id.clone(),
            video_z_index: node.z_index,
            overlay_z_indices,
            active_overlay_kinds,
            uses_child_window: false,
            width: node.latest_frame.width,
            height: node.latest_frame.height,
            pts_seconds: node.latest_frame.pts_seconds,
            colorspace: node.latest_frame.colorspace,
        })
    }

    fn scene_node(&self) -> Option<&VideoSceneNode> {
        self.scene_node.as_ref()
    }

    fn composited_frame_count(&self) -> u64 {
        self.composited_frames
    }
}

/// Probe the current desktop environment and select the best seamless GPU compositor target.
pub fn probe_compositor_target() -> CompositorProbeReport {
    let wayland_display = std::env::var("WAYLAND_DISPLAY")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let xdg_session = std::env::var("XDG_SESSION_TYPE")
        .ok()
        .filter(|value| !value.trim().is_empty());

    probe_compositor_target_from_env(
        std::env::consts::OS,
        wayland_display.as_deref(),
        xdg_session.as_deref(),
    )
}

/// Deterministic helper implementing host compositor target selection from explicit environment inputs.
pub fn probe_compositor_target_from_env(
    os: &str,
    wayland_display: Option<&str>,
    xdg_session_type: Option<&str>,
) -> CompositorProbeReport {
    if os == "windows" {
        return CompositorProbeReport {
            os: os.to_owned(),
            session_type: "windows-dcomp".to_owned(),
            wayland_display: None,
            recommended_target: CompositorTarget::WindowsD3D11 {
                adapter_label: "DXGI Direct3D 11 Shared Texture".to_owned(),
                width: 1920,
                height: 1080,
                hdr_enabled: true,
            },
            zero_airspace_guaranteed: true,
        };
    }

    if let Some(display) = wayland_display.filter(|d| !d.trim().is_empty()) {
        return CompositorProbeReport {
            os: os.to_owned(),
            session_type: xdg_session_type.unwrap_or("wayland").to_owned(),
            wayland_display: Some(display.to_owned()),
            recommended_target: CompositorTarget::WaylandDmaBuf {
                display: display.to_owned(),
                width: 1920,
                height: 1080,
                hdr_enabled: true,
            },
            zero_airspace_guaranteed: true,
        };
    }

    if xdg_session_type.is_some_and(|s| s.eq_ignore_ascii_case("wayland")) {
        return CompositorProbeReport {
            os: os.to_owned(),
            session_type: "wayland".to_owned(),
            wayland_display: Some("wayland-0".to_owned()),
            recommended_target: CompositorTarget::WaylandEgl {
                display: "wayland-0".to_owned(),
                width: 1920,
                height: 1080,
                hdr_enabled: true,
            },
            zero_airspace_guaranteed: true,
        };
    }

    CompositorProbeReport {
        os: os.to_owned(),
        session_type: xdg_session_type.unwrap_or("headless").to_owned(),
        wayland_display: None,
        recommended_target: CompositorTarget::HeadlessSurface {
            width: 1920,
            height: 1080,
            hdr_enabled: true,
        },
        zero_airspace_guaranteed: true,
    }
}
