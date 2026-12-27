#![forbid(unsafe_code)]
//! DPI and viewport scaling for host-provided window metrics.
use crate::display::{
    DisplayMetrics, DisplaySafeAreaInsets, DisplayWindowHostService, WindowViewportMetrics,
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Canonical Cordis Exclusive(Replace) service key for the UI viewport scaling coordinator.
pub const SVC_UI_VIEWPORT_SCALING: &str = "ui.viewport_scaling";

/// Responsive layout tier derived from logical DP width (resolution & DPI independent!).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiResponsiveBreakpoint {
    /// Narrow laptop (e.g. 1080p @ 150% = 1280dp) or compact floating tool window (< 1380dp).
    Compact,
    /// Standard desktop / 4K @ 200% (1920dp) / 2K @ 125% (2048dp) (1380dp..2199dp).
    Standard,
    /// Ultrawide / 4K @ 150% (2560dp) / 5K @ 200% (>= 2200dp).
    Ultrawide,
}

impl UiResponsiveBreakpoint {
    pub fn from_logical_width(logical_w: f32) -> Self {
        if logical_w < 1380.0 {
            Self::Compact
        } else if logical_w >= 2200.0 {
            Self::Ultrawide
        } else {
            Self::Standard
        }
    }
}

/// Complete resolved UI viewport state for a single OS window (primary OR detached secondary window).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiWindowViewportState {
    pub window_id: u32,
    pub display_id: u32,
    pub is_primary: bool,
    pub physical_width: u32,
    pub physical_height: u32,
    pub window_width: u32,
    pub window_height: u32,
    pub os_display_scale: f32,
    pub pixel_density: f32,
    pub user_ui_scale: f32,
    pub effective_dpi_scale: f32,
    pub logical_width: f32,
    pub logical_height: f32,
    pub safe_area: DisplaySafeAreaInsets,
    pub breakpoint: UiResponsiveBreakpoint,
}

impl UiWindowViewportState {
    pub fn from_window_metrics(
        m: &WindowViewportMetrics,
        user_scale_override: Option<f32>,
    ) -> Self {
        let mut copy = m.clone();
        if let Some(u) = user_scale_override {
            copy.user_ui_scale = u.clamp(0.5, 2.5);
        }
        let eff = copy.effective_dpi_scale();
        let (lw, lh) = copy.logical_size();
        Self {
            window_id: copy.window_id,
            display_id: copy.display_id,
            is_primary: copy.is_primary,
            physical_width: copy.pixel_width.max(1),
            physical_height: copy.pixel_height.max(1),
            window_width: copy.window_width.max(1),
            window_height: copy.window_height.max(1),
            os_display_scale: copy.os_display_scale.clamp(0.5, 4.0),
            pixel_density: copy.pixel_density.clamp(0.5, 4.0),
            user_ui_scale: copy.user_ui_scale.clamp(0.5, 2.5),
            effective_dpi_scale: eff,
            logical_width: lw,
            logical_height: lh,
            safe_area: copy.safe_area,
            breakpoint: UiResponsiveBreakpoint::from_logical_width(lw),
        }
    }
}

/// Thread-safe Cordis service managing multi-window & multi-monitor UI logical DP scaling.
pub struct UiViewportScalingService {
    display_host: RwLock<Option<Arc<dyn DisplayWindowHostService>>>,
    windows: RwLock<BTreeMap<u32, UiWindowViewportState>>,
    user_scales: RwLock<BTreeMap<u32, f32>>,
    /// Optional explicit scale override (used for CLI `--scale`, headless HiDPI verification, or Fixed policy).
    explicit_scale_override: RwLock<BTreeMap<u32, f32>>,
}

impl Default for UiViewportScalingService {
    fn default() -> Self {
        Self::new(None)
    }
}

impl UiViewportScalingService {
    pub fn new(display_host: Option<Arc<dyn DisplayWindowHostService>>) -> Self {
        let svc = Self {
            display_host: RwLock::new(display_host),
            windows: RwLock::new(BTreeMap::new()),
            user_scales: RwLock::new(BTreeMap::new()),
            explicit_scale_override: RwLock::new(BTreeMap::new()),
        };
        svc.sync_from_platform_host();
        svc
    }

    pub fn bind_display_host(&self, host: Arc<dyn DisplayWindowHostService>) {
        *self.display_host.write() = Some(host);
        self.sync_from_platform_host();
    }

    /// Pulls fresh multi-window & per-monitor DPI metrics from whichever platform Cordis plugin is mounted.
    pub fn sync_from_platform_host(&self) -> Vec<UiWindowViewportState> {
        let host_opt = self.display_host.read().clone();
        let Some(host) = host_opt else {
            return self.windows.read().values().cloned().collect();
        };
        let raw_wins = host.list_windows();
        let user_map = self.user_scales.read().clone();
        let ov_map = self.explicit_scale_override.read().clone();
        let mut out = Vec::with_capacity(raw_wins.len());
        let mut table = self.windows.write();
        table.clear();
        for w in raw_wins {
            let u_ov = user_map.get(&w.window_id).copied().or_else(|| {
                if w.is_primary {
                    user_map.get(&0).copied()
                } else {
                    None
                }
            });
            let mut resolved = UiWindowViewportState::from_window_metrics(&w, u_ov);
            if let Some(&ov) = ov_map
                .get(&w.window_id)
                .or_else(|| if w.is_primary { ov_map.get(&0) } else { None })
            {
                let clamped = ov.clamp(0.5, 4.0);
                resolved.user_ui_scale = 1.0;
                resolved.effective_dpi_scale = clamped;
                resolved.logical_width = (resolved.physical_width.max(1) as f32 / clamped).max(1.0);
                resolved.logical_height =
                    (resolved.physical_height.max(1) as f32 / clamped).max(1.0);
                resolved.breakpoint =
                    UiResponsiveBreakpoint::from_logical_width(resolved.logical_width);
            }
            table.insert(resolved.window_id, resolved.clone());
            out.push(resolved);
        }
        out
    }

    /// Updates or inserts a window's physical size & OS DPI directly (for headless / custom embedded hosts).
    pub fn update_window_direct(&self, metrics: &WindowViewportMetrics) -> UiWindowViewportState {
        let user_ov = {
            let u = self.user_scales.read();
            u.get(&metrics.window_id).copied().or_else(|| {
                if metrics.is_primary {
                    u.get(&0).copied()
                } else {
                    None
                }
            })
        };
        let mut state = UiWindowViewportState::from_window_metrics(metrics, user_ov);
        let ov_map = self.explicit_scale_override.read();
        if let Some(&ov) = ov_map.get(&metrics.window_id).or_else(|| {
            if metrics.is_primary {
                ov_map.get(&0)
            } else {
                None
            }
        }) {
            let clamped = ov.clamp(0.5, 4.0);
            state.user_ui_scale = 1.0;
            state.effective_dpi_scale = clamped;
            state.logical_width = (state.physical_width.max(1) as f32 / clamped).max(1.0);
            state.logical_height = (state.physical_height.max(1) as f32 / clamped).max(1.0);
            state.breakpoint = UiResponsiveBreakpoint::from_logical_width(state.logical_width);
        }
        self.windows.write().insert(state.window_id, state.clone());
        state
    }

    pub fn set_user_ui_scale(
        &self,
        window_id: u32,
        user_scale: f32,
    ) -> Option<UiWindowViewportState> {
        let clamped = user_scale.clamp(0.5, 2.5);
        self.user_scales.write().insert(window_id, clamped);
        self.explicit_scale_override.write().remove(&window_id);
        if let Some(host) = self.display_host.read().clone() {
            let _ = host.set_window_user_scale(window_id, clamped);
        }
        self.sync_from_platform_host();
        self.window_state(window_id)
    }

    pub fn set_explicit_dpi_scale(
        &self,
        window_id: u32,
        dpi_scale: f32,
    ) -> Option<UiWindowViewportState> {
        let clamped = dpi_scale.clamp(0.5, 4.0);
        self.explicit_scale_override
            .write()
            .insert(window_id, clamped);
        let mut wins = self.windows.write();
        let target_key = if window_id == 0 {
            wins.values()
                .find(|v| v.is_primary)
                .or_else(|| wins.values().next())
                .map(|v| v.window_id)
        } else {
            Some(window_id)
        };
        if let Some(st) = target_key.and_then(|k| wins.get_mut(&k)) {
            st.user_ui_scale = 1.0;
            st.effective_dpi_scale = clamped;
            st.logical_width = (st.physical_width.max(1) as f32 / clamped).max(1.0);
            st.logical_height = (st.physical_height.max(1) as f32 / clamped).max(1.0);
            st.breakpoint = UiResponsiveBreakpoint::from_logical_width(st.logical_width);
            return Some(st.clone());
        }
        None
    }

    pub fn clear_explicit_dpi_scale(&self, window_id: u32) {
        {
            let mut ov = self.explicit_scale_override.write();
            ov.remove(&window_id);
            if window_id == 0 {
                let wins_guard = self.windows.read();
                let primary_id = wins_guard
                    .values()
                    .find(|v| v.is_primary)
                    .or_else(|| wins_guard.values().next())
                    .map(|v| v.window_id);
                if let Some(pid) = primary_id {
                    ov.remove(&pid);
                }
            }
        }
        if self.display_host.read().is_some() {
            self.sync_from_platform_host();
            return;
        }
        let user_map = self.user_scales.read();
        let mut wins = self.windows.write();
        for st in wins.values_mut() {
            let matches = (window_id == 0 && st.is_primary) || st.window_id == window_id;
            if matches {
                let u_ov = user_map
                    .get(&st.window_id)
                    .copied()
                    .or_else(|| {
                        if st.is_primary {
                            user_map.get(&0).copied()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(1.0)
                    .clamp(0.5, 2.5);
                st.user_ui_scale = u_ov;
                st.effective_dpi_scale =
                    (st.os_display_scale.clamp(0.5, 4.0) * u_ov).clamp(0.5, 4.0);
                st.logical_width =
                    (st.physical_width.max(1) as f32 / st.effective_dpi_scale).max(1.0);
                st.logical_height =
                    (st.physical_height.max(1) as f32 / st.effective_dpi_scale).max(1.0);
                st.breakpoint = UiResponsiveBreakpoint::from_logical_width(st.logical_width);
            }
        }
    }

    pub fn list_displays(&self) -> Vec<DisplayMetrics> {
        self.display_host
            .read()
            .as_ref()
            .map(|h| h.list_displays())
            .unwrap_or_default()
    }

    pub fn list_windows(&self) -> Vec<UiWindowViewportState> {
        self.windows.read().values().cloned().collect()
    }

    pub fn primary_window(&self) -> Option<UiWindowViewportState> {
        let g = self.windows.read();
        g.values()
            .find(|w| w.is_primary)
            .or_else(|| g.values().next())
            .cloned()
    }

    pub fn window_state(&self, window_id: u32) -> Option<UiWindowViewportState> {
        let g = self.windows.read();
        if window_id == 0 {
            g.values()
                .find(|w| w.is_primary)
                .or_else(|| g.values().next())
                .cloned()
        } else {
            g.get(&window_id).cloned()
        }
    }
}
