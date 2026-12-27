//! Cross-platform, OS-agnostic & Cordis-pluggable Multi-Display / Multi-Window / High-DPI contract.
//!
//! Zero OS SDK, zero SDL3, zero Vulkan, zero UI coupling (depends ONLY on `serde`).
//! Any platform backend — Windows (SDL3 / Win32 Per-Monitor V2), macOS (AppKit / Retina /
//! CAMetalLayer), iOS (UIKit / ProMotion / Dynamic Island), Linux (Wayland fractional-scale-v1 / X11),
//! Android (ANativeWindow / DisplayCutout), or an embedded host — can live in its OWN independent
//! Cordis plugin providing `SVC_DISPLAY_WINDOW_HOST`.

#![forbid(unsafe_code)]

pub mod pointer_coverage;

use serde::{Deserialize, Serialize};

/// Canonical Cordis Exclusive(Replace) service key for the active multi-display / multi-window provider.
pub const SVC_DISPLAY_WINDOW_HOST: &str = "platform.display_window";

/// Canonical Cordis Exclusive(Replace) service key for the system clipboard provider.
pub const SVC_CLIPBOARD_PROVIDER: &str = "platform.clipboard";

/// Pure-safe OS-level IME pre-edit composition event (`SDL_EVENT_TEXT_EDITING` / TSF / NSTextInputClient / Fcitx5 / IBus).
///
/// `cursor_utf8` and `selection_len` are guaranteed UTF-8 byte boundaries inside `preedit_text`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImeCompositionEvent {
    pub preedit_text: String,
    pub cursor_utf8: usize,
    pub selection_len: usize,
}

impl ImeCompositionEvent {
    /// Creates an `ImeCompositionEvent` with `cursor_utf8` and `selection_len` clamped to valid UTF-8 char boundaries.
    pub fn new(preedit_text: impl Into<String>, cursor_utf8: usize, selection_len: usize) -> Self {
        let text = preedit_text.into();
        let c = clamp_utf8_boundary(&text, cursor_utf8.min(text.len()));
        let end = clamp_utf8_boundary(&text, c.saturating_add(selection_len).min(text.len()));
        Self {
            preedit_text: text,
            cursor_utf8: c,
            selection_len: end.saturating_sub(c),
        }
    }

    /// Converts SDL3 `SDL_TextEditingEvent` `(start_codepoints, length_codepoints)` into exact UTF-8 byte offsets.
    pub fn from_codepoint_span(
        preedit_text: impl Into<String>,
        start_chars: i32,
        length_chars: i32,
    ) -> Self {
        let text = preedit_text.into();
        if text.is_empty() {
            return Self::default();
        }
        let char_offsets: Vec<usize> = text
            .char_indices()
            .map(|(b, _)| b)
            .chain(std::iter::once(text.len()))
            .collect();
        let total_chars = char_offsets.len().saturating_sub(1);
        let start_cp = if start_chars < 0 {
            total_chars
        } else {
            (start_chars as usize).min(total_chars)
        };
        let end_cp = if length_chars <= 0 {
            start_cp
        } else {
            start_cp
                .saturating_add(length_chars as usize)
                .min(total_chars)
        };
        let cursor_utf8 = char_offsets[start_cp];
        let selection_len = char_offsets[end_cp].saturating_sub(cursor_utf8);
        Self {
            preedit_text: text,
            cursor_utf8,
            selection_len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.preedit_text.is_empty()
    }

    pub fn selected_clause(&self) -> &str {
        let s = clamp_utf8_boundary(
            &self.preedit_text,
            self.cursor_utf8.min(self.preedit_text.len()),
        );
        let e = clamp_utf8_boundary(
            &self.preedit_text,
            s.saturating_add(self.selection_len)
                .min(self.preedit_text.len()),
        );
        &self.preedit_text[s..e]
    }

    pub fn split_at_cursor(&self) -> (&str, &str) {
        let c = clamp_utf8_boundary(
            &self.preedit_text,
            self.cursor_utf8.min(self.preedit_text.len()),
        );
        self.preedit_text.split_at(c)
    }
}

fn clamp_utf8_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Logical DP text input caret/selection area passed to OS IME (`SDL_SetTextInputArea`)
/// so the OS CJK candidate popup window tracks the live text caret without covering edited text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextInputAreaRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl TextInputAreaRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Maps a Logical DP `TextInputAreaRect` and `cursor_offset_dp` (relative to `self.x`) into OS window coordinates
    /// `(window_rect_[x,y,w,h], window_cursor_offset)` honoring both Win32 Per-Monitor V2 and macOS/iOS Retina spaces.
    pub fn to_window_coords(
        self,
        cursor_offset_dp: f32,
        metrics: &WindowViewportMetrics,
    ) -> ([i32; 4], i32) {
        let (lw, lh) = metrics.logical_size();
        let sx = metrics.window_width.max(1) as f32 / lw.max(1.0);
        let sy = metrics.window_height.max(1) as f32 / lh.max(1.0);
        let wx = (self.x * sx).round() as i32;
        let wy = (self.y * sy).round() as i32;
        let ww = (self.w.max(1.0) * sx).round().max(1.0) as i32;
        let wh = (self.h.max(1.0) * sy).round().max(1.0) as i32;
        let wcur = (cursor_offset_dp.max(0.0) * sx).round() as i32;
        ([wx, wy, ww, wh], wcur)
    }
}

/// Pure, OS-agnostic UTF-8 Clipboard contract implemented by SDL3 (`SDL_GetClipboardText` / `SDL_SetClipboardText`)
/// or headless test providers.
pub trait ClipboardProvider: Send + Sync {
    fn get_text(&self) -> Result<String, String>;
    fn set_text(&self, text: &str) -> Result<(), String>;
    fn has_text(&self) -> bool {
        self.get_text().map(|s| !s.is_empty()).unwrap_or(false)
    }
}

/// Backend-agnostic tagged native window handle seam ready for Windows (Win32),
/// Android (`ANativeWindow`), Linux Desktop (`Xlib` / `Wayland`), and Apple (`AppKit` / `UIKit` / Metal).
///
/// Guarantees `rh_platform`, `RenderBackendService`, Vulkan WSI (`VK_KHR_win32_surface`,
/// `VK_KHR_android_surface`, `VK_KHR_xlib_surface`, `VK_KHR_wayland_surface`, `VK_EXT_metal_surface`),
/// and future `MetalBackendPlugin` (`RhMetalEscapeHatchV1`) never assume Win32 `(HWND, HINSTANCE)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeWindowHandle {
    #[default]
    Headless,
    Win32 {
        hwnd: isize,
        hinstance: isize,
    },
    Android {
        a_native_window: isize,
    },
    Xlib {
        window: u64,
        display: isize,
    },
    Wayland {
        surface: isize,
        display: isize,
    },
    AppKit {
        ns_view_or_metal_layer: isize,
    },
    UiKit {
        ui_view_or_metal_layer: isize,
    },
}

impl NativeWindowHandle {
    pub fn is_headless(self) -> bool {
        matches!(self, Self::Headless)
    }

    /// Converts legacy `(window_handle, instance_handle)` FFI pairs into a tagged handle
    /// for the current host OS (100% backward compatible with existing C-ABI callers).
    pub fn from_legacy_raw_pair(window_handle: isize, instance_handle: isize) -> Self {
        if window_handle == 0 {
            return Self::Headless;
        }
        #[cfg(target_os = "windows")]
        {
            Self::Win32 {
                hwnd: window_handle,
                hinstance: instance_handle,
            }
        }
        #[cfg(target_os = "android")]
        {
            let _ = instance_handle;
            Self::Android {
                a_native_window: window_handle,
            }
        }
        #[cfg(target_os = "macos")]
        {
            let _ = instance_handle;
            Self::AppKit {
                ns_view_or_metal_layer: window_handle,
            }
        }
        #[cfg(target_os = "ios")]
        {
            let _ = instance_handle;
            Self::UiKit {
                ui_view_or_metal_layer: window_handle,
            }
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "android",
            target_os = "macos",
            target_os = "ios"
        )))]
        {
            Self::Xlib {
                window: window_handle as u64,
                display: instance_handle,
            }
        }
    }

    /// Extracts legacy `(window_handle, instance_handle)` pair for C-ABI interop.
    pub fn legacy_raw_pair(self) -> (isize, isize) {
        match self {
            Self::Headless => (0, 0),
            Self::Win32 { hwnd, hinstance } => (hwnd, hinstance),
            Self::Android { a_native_window } => (a_native_window, 0),
            Self::Xlib { window, display } => (window as isize, display),
            Self::Wayland { surface, display } => (surface, display),
            Self::AppKit {
                ns_view_or_metal_layer,
            } => (ns_view_or_metal_layer, 0),
            Self::UiKit {
                ui_view_or_metal_layer,
            } => (ui_view_or_metal_layer, 0),
        }
    }
}

impl From<NativeSurfaceHandle> for NativeWindowHandle {
    fn from(h: NativeSurfaceHandle) -> Self {
        match h {
            NativeSurfaceHandle::Headless => Self::Headless,
            NativeSurfaceHandle::Win32 { hwnd, hinstance } => Self::Win32 { hwnd, hinstance },
            NativeSurfaceHandle::AndroidNativeWindow { a_native_window } => {
                Self::Android { a_native_window }
            }
            NativeSurfaceHandle::LinuxX11 { display, window } => Self::Xlib { window, display },
            NativeSurfaceHandle::LinuxWayland { display, surface } => {
                Self::Wayland { surface, display }
            }
            NativeSurfaceHandle::MacOsMetalLayer {
                ns_view,
                ca_metal_layer,
            } => Self::AppKit {
                ns_view_or_metal_layer: if ca_metal_layer != 0 {
                    ca_metal_layer
                } else {
                    ns_view
                },
            },
            NativeSurfaceHandle::IosMetalLayer {
                ui_view,
                ca_metal_layer,
            } => Self::UiKit {
                ui_view_or_metal_layer: if ca_metal_layer != 0 {
                    ca_metal_layer
                } else {
                    ui_view
                },
            },
        }
    }
}

impl From<NativeWindowHandle> for NativeSurfaceHandle {
    fn from(h: NativeWindowHandle) -> Self {
        match h {
            NativeWindowHandle::Headless => Self::Headless,
            NativeWindowHandle::Win32 { hwnd, hinstance } => Self::Win32 { hwnd, hinstance },
            NativeWindowHandle::Android { a_native_window } => {
                Self::AndroidNativeWindow { a_native_window }
            }
            NativeWindowHandle::Xlib { window, display } => Self::LinuxX11 { display, window },
            NativeWindowHandle::Wayland { surface, display } => {
                Self::LinuxWayland { display, surface }
            }
            NativeWindowHandle::AppKit {
                ns_view_or_metal_layer,
            } => Self::MacOsMetalLayer {
                ns_view: 0,
                ca_metal_layer: ns_view_or_metal_layer,
            },
            NativeWindowHandle::UiKit {
                ui_view_or_metal_layer,
            } => Self::IosMetalLayer {
                ui_view: 0,
                ca_metal_layer: ui_view_or_metal_layer,
            },
        }
    }
}

/// Platform-agnostic native graphics surface handle for zero-copy Vulkan / Metal swapchain attachment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeSurfaceHandle {
    #[default]
    Headless,
    Win32 {
        hwnd: isize,
        hinstance: isize,
    },
    MacOsMetalLayer {
        ns_view: isize,
        ca_metal_layer: isize,
    },
    IosMetalLayer {
        ui_view: isize,
        ca_metal_layer: isize,
    },
    LinuxWayland {
        display: isize,
        surface: isize,
    },
    LinuxX11 {
        display: isize,
        window: u64,
    },
    AndroidNativeWindow {
        a_native_window: isize,
    },
}

impl NativeSurfaceHandle {
    /// Extracts legacy `(window_handle, instance_handle)` pair used by Win32 / Android swapchain creators.
    pub fn legacy_raw_pair(self) -> (isize, isize) {
        match self {
            Self::Win32 { hwnd, hinstance } => (hwnd, hinstance),
            Self::AndroidNativeWindow { a_native_window } => (a_native_window, 0),
            Self::MacOsMetalLayer {
                ns_view,
                ca_metal_layer,
            } => (ca_metal_layer, ns_view),
            Self::IosMetalLayer {
                ui_view,
                ca_metal_layer,
            } => (ca_metal_layer, ui_view),
            Self::LinuxWayland { display, surface } => (surface, display),
            Self::LinuxX11 { display, window } => (window as isize, display),
            Self::Headless => (0, 0),
        }
    }
}

/// Safe-area insets in Logical DP (covers iOS Dynamic Island/Home Indicator, Android DisplayCutout,
/// TV overscan, and zero insets on standard desktop windows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DisplaySafeAreaInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// Snapshot of a physical or virtual monitor / screen attached to the OS.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DisplayMetrics {
    pub display_id: u32,
    pub name: String,
    pub is_primary: bool,
    /// Desktop bounds `[x, y, width, height]` in OS desktop coordinates.
    pub bounds: [i32; 4],
    /// Usable desktop bounds excluding taskbar / menu bar / dock `[x, y, width, height]`.
    pub usable_bounds: [i32; 4],
    /// Native physical backing resolution of the display.
    pub physical_width: u32,
    pub physical_height: u32,
    pub refresh_hz: f32,
    /// OS UI content scale factor (Windows 1.0..3.0, macOS 2.0, Wayland fractional, Android density, iOS scale).
    pub content_scale: f32,
    /// Backing-store pixel density (`pixel / window_point`, e.g. 2.0 on macOS/iOS Retina, 1.0 on Win32 PerMonitorV2).
    pub pixel_density: f32,
    pub safe_area: DisplaySafeAreaInsets,
}

impl Default for DisplayMetrics {
    fn default() -> Self {
        Self {
            display_id: 0,
            name: "Primary Display".into(),
            is_primary: true,
            bounds: [0, 0, 1920, 1080],
            usable_bounds: [0, 0, 1920, 1040],
            physical_width: 1920,
            physical_height: 1080,
            refresh_hz: 60.0,
            content_scale: 1.0,
            pixel_density: 1.0,
            safe_area: DisplaySafeAreaInsets::default(),
        }
    }
}

/// Authoritative per-window geometry & DPI metrics supporting both Primary and Secondary/Detached windows.
///
/// Enforces the cross-platform Two-Space Contract:
/// 1. `window_width/height` = OS window coordinate space (mouse/pointer event space; points on macOS/iOS, pixels on Win32)
/// 2. `pixel_width/height`  = Native GPU swapchain / framebuffer physical pixel space (e.g. 3840x2160)
/// 3. `logical_size()`      = Resolution-independent UI layout space (`pixel_size / effective_dpi_scale`)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowViewportMetrics {
    pub window_id: u32,
    pub display_id: u32,
    pub title: String,
    pub is_primary: bool,
    pub window_width: u32,
    pub window_height: u32,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub pos_x: i32,
    pub pos_y: i32,
    /// OS-reported per-monitor display scale (e.g. 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0).
    pub os_display_scale: f32,
    /// Backing-store pixel density (`pixel / window_coord`, 2.0 on macOS Retina, 1.0 on Win32).
    pub pixel_density: f32,
    /// Optional per-window user zoom preference multiplier (default 1.0).
    pub user_ui_scale: f32,
    pub safe_area: DisplaySafeAreaInsets,
    pub focused: bool,
    pub close_requested: bool,
    pub surface_handle: NativeSurfaceHandle,
}

impl Default for WindowViewportMetrics {
    fn default() -> Self {
        Self {
            window_id: 1,
            display_id: 0,
            title: "UI".into(),
            is_primary: true,
            window_width: 1600,
            window_height: 920,
            pixel_width: 1600,
            pixel_height: 920,
            pos_x: 0,
            pos_y: 0,
            os_display_scale: 1.0,
            pixel_density: 1.0,
            user_ui_scale: 1.0,
            safe_area: DisplaySafeAreaInsets::default(),
            focused: true,
            close_requested: false,
            surface_handle: NativeSurfaceHandle::Headless,
        }
    }
}

impl WindowViewportMetrics {
    /// Effective UI DPI scale (`os_display_scale * user_ui_scale`, clamped `[0.5, 4.0]`).
    pub fn effective_dpi_scale(&self) -> f32 {
        let os = if self.os_display_scale.is_finite() && self.os_display_scale > 0.1 {
            self.os_display_scale
        } else {
            self.pixel_density.max(1.0)
        };
        let user = if self.user_ui_scale.is_finite() && self.user_ui_scale > 0.1 {
            self.user_ui_scale.clamp(0.5, 2.5)
        } else {
            1.0
        };
        (os * user).clamp(0.5, 4.0)
    }

    /// Logical UI layout viewport `(width_dp, height_dp) = physical_px / effective_dpi_scale`.
    pub fn logical_size(&self) -> (f32, f32) {
        let s = self.effective_dpi_scale();
        (
            (self.pixel_width.max(1) as f32 / s).max(1.0),
            (self.pixel_height.max(1) as f32 / s).max(1.0),
        )
    }

    /// Normalizes a pointer position expressed in OS window coordinates into `[0, 1]`
    /// (works identically on Win32 `pixel == window` AND macOS/iOS Retina `pixel == 2 * window`!).
    pub fn window_point_to_norm(&self, wx: f32, wy: f32) -> (f32, f32) {
        let w = self.window_width.max(1) as f32;
        let h = self.window_height.max(1) as f32;
        ((wx / w).clamp(0.0, 1.0), (wy / h).clamp(0.0, 1.0))
    }

    /// Maps normalized pointer `[0, 1]` into Logical DP coordinates for `rh_ui` hit-testing.
    pub fn norm_to_logical_ui(&self, x_norm: f32, y_norm: f32) -> (f32, f32) {
        let (lw, lh) = self.logical_size();
        (x_norm * lw, y_norm * lh)
    }

    /// Maps normalized pointer `[0, 1]` into native physical framebuffer pixel coordinates.
    pub fn norm_to_physical_px(&self, x_norm: f32, y_norm: f32) -> (f32, f32) {
        (
            x_norm * self.pixel_width.max(1) as f32,
            y_norm * self.pixel_height.max(1) as f32,
        )
    }
}

/// Declarative, OS-agnostic descriptor for creating a secondary/detached/multi-monitor window.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DisplayWindowCreateDesc {
    pub title: String,
    /// Desired logical size in DP (scaled automatically on Win32/Wayland or kept in points on macOS).
    pub logical_width: u32,
    pub logical_height: u32,
    /// Optional target OS display ID (`None` = default/primary monitor).
    pub preferred_display_id: Option<u32>,
    pub hidden: bool,
    pub resizable: bool,
    pub user_ui_scale: f32,
}

impl Default for DisplayWindowCreateDesc {
    fn default() -> Self {
        Self {
            title: "Window".into(),
            logical_width: 960,
            logical_height: 640,
            preferred_display_id: None,
            hidden: false,
            resizable: true,
            user_ui_scale: 1.0,
        }
    }
}

/// Pure, OS-agnostic Cordis Service Contract for Multi-Display, Multi-Window & High-DPI management.
///
/// Any platform plugin (Windows SDL3, macOS AppKit, iOS UIKit, Linux Wayland/X11, Android Activity,
/// or custom embedded host) implements this trait and exposes it as `SVC_DISPLAY_WINDOW_HOST` in Cordis.
pub trait DisplayWindowHostService: Send + Sync {
    fn platform_backend_name(&self) -> &'static str;
    fn list_displays(&self) -> Vec<DisplayMetrics>;
    fn list_windows(&self) -> Vec<WindowViewportMetrics>;
    fn primary_window_metrics(&self) -> Option<WindowViewportMetrics>;
    fn window_metrics(&self, window_id: u32) -> Option<WindowViewportMetrics>;
    fn set_window_user_scale(
        &self,
        window_id: u32,
        user_scale: f32,
    ) -> Option<WindowViewportMetrics>;
    fn create_window(
        &self,
        desc: &DisplayWindowCreateDesc,
    ) -> Result<WindowViewportMetrics, String>;
    fn destroy_window(&self, window_id: u32) -> Result<(), String>;

    fn start_text_input(&self, _window_id: u32) -> bool {
        false
    }
    fn stop_text_input(&self, _window_id: u32) -> bool {
        false
    }
    fn is_text_input_active(&self, _window_id: u32) -> bool {
        false
    }
    fn set_text_input_area(
        &self,
        _window_id: u32,
        _rect: TextInputAreaRect,
        _cursor_offset_dp: f32,
    ) -> bool {
        false
    }
    fn text_input_area(&self, _window_id: u32) -> Option<(TextInputAreaRect, f32)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_composition_and_text_input_area_window_coords() {
        // CJK 3-byte codepoints: "雨廊夜班" (4 chars = 12 UTF-8 bytes)
        let ev = ImeCompositionEvent::from_codepoint_span("雨廊夜班", 2, 2);
        assert_eq!(ev.cursor_utf8, 6);
        assert_eq!(ev.selection_len, 6);
        assert_eq!(ev.selected_clause(), "夜班");
        assert_eq!(ev.split_at_cursor(), ("雨廊", "夜班"));

        // Mid-byte safety clamp: byte 4 clamps to 3 ("好" start), 3 + 5 = 8 clamps to 6 ("好" end)
        let safe = ImeCompositionEvent::new("你好世界", 4, 5);
        assert!(safe.preedit_text.is_char_boundary(safe.cursor_utf8));
        assert_eq!(safe.selected_clause(), "好");

        // Win32 4K @ 150% Per-Monitor V2: logical is 2560x1440, window is 3840x2160 (sx = 1.5)
        let win4k = WindowViewportMetrics {
            window_width: 3840,
            window_height: 2160,
            pixel_width: 3840,
            pixel_height: 2160,
            os_display_scale: 1.5,
            pixel_density: 1.0,
            user_ui_scale: 1.0,
            ..Default::default()
        };
        let area = TextInputAreaRect::new(200.0, 100.0, 300.0, 24.0);
        let (wrect, wcur) = area.to_window_coords(40.0, &win4k);
        assert_eq!(wrect, [300, 150, 450, 36]);
        assert_eq!(wcur, 60);

        // macOS Retina 2x: logical is 1728x1117, window points is 1728x1117 (sx = 1.0)
        let mac = WindowViewportMetrics {
            window_width: 1728,
            window_height: 1117,
            pixel_width: 3456,
            pixel_height: 2234,
            os_display_scale: 2.0,
            pixel_density: 2.0,
            user_ui_scale: 1.0,
            ..Default::default()
        };
        let (mrect, mcur) = area.to_window_coords(40.0, &mac);
        assert_eq!(mrect, [200, 100, 300, 24]);
        assert_eq!(mcur, 40);
    }

    #[test]
    fn two_space_coordinate_math_matches_win32_and_macos_retina() {
        // Case 1: Windows 4K @ 150% Per-Monitor V2 (window_size == pixel_size == 3840x2160)
        let win4k = WindowViewportMetrics {
            window_width: 3840,
            window_height: 2160,
            pixel_width: 3840,
            pixel_height: 2160,
            os_display_scale: 1.5,
            pixel_density: 1.0,
            user_ui_scale: 1.0,
            ..Default::default()
        };
        assert!((win4k.effective_dpi_scale() - 1.5).abs() < 1e-4);
        assert_eq!(win4k.logical_size(), (2560.0, 1440.0));
        let (nx, ny) = win4k.window_point_to_norm(1920.0, 1080.0);
        assert!((nx - 0.5).abs() < 1e-4 && (ny - 0.5).abs() < 1e-4);
        assert_eq!(win4k.norm_to_logical_ui(nx, ny), (1280.0, 720.0));

        // Case 2: macOS 16" Retina @ 2x (window points 1728x1117, physical backing 3456x2234)
        let mac = WindowViewportMetrics {
            window_width: 1728,
            window_height: 1117,
            pixel_width: 3456,
            pixel_height: 2234,
            os_display_scale: 2.0,
            pixel_density: 2.0,
            user_ui_scale: 1.0,
            surface_handle: NativeSurfaceHandle::MacOsMetalLayer {
                ns_view: 0x10,
                ca_metal_layer: 0x20,
            },
            ..Default::default()
        };
        assert_eq!(mac.logical_size(), (1728.0, 1117.0));
        let (mnx, mny) = mac.window_point_to_norm(864.0, 558.5);
        assert!((mnx - 0.5).abs() < 1e-3 && (mny - 0.5).abs() < 1e-3);
        let (ux, uy) = mac.norm_to_logical_ui(mnx, mny);
        assert!((ux - 864.0).abs() < 1e-2 && (uy - 558.5).abs() < 1e-2);
    }

    #[test]
    fn tagged_native_window_handle_roundtrip_all_platforms() {
        let cases = [
            NativeWindowHandle::Headless,
            NativeWindowHandle::Win32 {
                hwnd: 0x1010,
                hinstance: 0x2020,
            },
            NativeWindowHandle::Android {
                a_native_window: 0x3030,
            },
            NativeWindowHandle::Xlib {
                window: 0x4040,
                display: 0x5050,
            },
            NativeWindowHandle::Wayland {
                surface: 0x6060,
                display: 0x7070,
            },
            NativeWindowHandle::AppKit {
                ns_view_or_metal_layer: 0x8080,
            },
            NativeWindowHandle::UiKit {
                ui_view_or_metal_layer: 0x9090,
            },
        ];
        for h in cases {
            let surf: NativeSurfaceHandle = h.into();
            let back: NativeWindowHandle = surf.into();
            assert_eq!(back, h);
            assert_eq!(
                back.is_headless(),
                matches!(h, NativeWindowHandle::Headless)
            );
        }
        assert_eq!(
            NativeWindowHandle::from_legacy_raw_pair(0, 0),
            NativeWindowHandle::Headless
        );
    }
}
