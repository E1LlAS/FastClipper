//! Keep the workspace usable on a scaled Windows desktop, including after
//! dragging the window between monitors. The user's Ctrl +/- preference is
//! restored once there is room again.
use egui::{Context, Vec2, ViewportCommand, vec2};

const WORKSPACE: Vec2 = Vec2::new(1100., 680.);

#[derive(Default, Clone, Copy)]
pub struct Display {
    preference: Option<f32>,
    last_zoom: Option<f32>,
    min_size: Vec2,
    #[cfg(windows)]
    icon_sizes: Option<(u32, u32)>,
    #[cfg(windows)]
    icons_after_activation: bool,
}

fn fit(physical: Vec2, native: f32, requested: f32) -> f32 {
    let room = physical / WORKSPACE;
    requested.min(room.x.min(room.y) / native).max(0.25)
}

impl Display {
    // eframe initially resamples one large bitmap for both handles. Use
    // individual resources once available, including when moving monitors.
    // The title and taskbar icons belong to winit for the window's lifetime.
    #[cfg(windows)]
    pub(crate) fn update_icons(&mut self, frame: &eframe::Frame, ctx: &Context) {
        use winit::{
            dpi::PhysicalSize,
            platform::windows::{IconExtWindows, WindowExtWindows},
            window::Icon,
        };
        let (scale, active) = ctx.input(|i| (i.viewport().native_pixels_per_point, i.focused));
        let Some(scale) = scale.filter(|v| v.is_finite() && *v > 0.) else { return };
        let sizes = ((16. * scale).round() as u32, (32. * scale).round() as u32);
        if self.icon_sizes == Some(sizes) && (!active || self.icons_after_activation) {
            return;
        }
        let Some(window) = frame.winit_window() else { return };
        // winresource::set_icon stores the app group at resource ordinal 1.
        let variant = |px| Icon::from_resource(1, Some(PhysicalSize::new(px, px)));
        if let Ok(large) = variant(sizes.1) {
            window.set_taskbar_icon(Some(large));
        }
        if let Ok(small) = variant(sizes.0) {
            window.set_window_icon(Some(small));
        }
        self.icon_sizes = Some(sizes);
        self.icons_after_activation |= active;
    }

    /// Returns true only for the transition frame of an undersized window.
    pub fn adapt(&mut self, ctx: &Context, test: Option<(Vec2, f32)>) -> bool {
        let (monitor, os, minimized, maxed) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.monitor_size,
                v.native_pixels_per_point.unwrap_or(1.0),
                v.minimized == Some(true),
                v.maximized == Some(true) || v.fullscreen == Some(true),
            )
        });
        let unit = ctx.pixels_per_point();
        let size = ctx.content_rect().size() * unit;
        if minimized
            || !size.is_finite()
            || size.x.min(size.y) < 120.
            || !unit.is_finite()
            || !(os > 0.)
        {
            return false;
        }
        let current = ctx.zoom_factor();
        let first = self.preference.is_none();
        if self.last_zoom.is_none_or(|v| (v - current).abs() > 0.001) {
            self.preference = Some(current);
        }
        let desired = test.map_or_else(|| self.preference.unwrap_or(1.), |(_, dpi)| dpi / os);
        if let Some(desktop) = monitor.filter(|m| m.is_finite() && m.x.min(m.y) > 0.) {
            let screen = desktop * unit;
            // Keep space for the taskbar, the native title bar and frame.
            let good = (screen - vec2(36., 96.) * os).max(vec2(480., 290.));
            if first
                && !maxed
                && test.is_none()
                && (size.y > good.y + 16. * os || size.x > good.x + 16. * os)
            {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
            }
            let factor = if test.is_some() {
                0.42
            } else {
                fit(good, os, 1.) * os
            };
            let min = WORKSPACE * factor;
            if (min - self.min_size).length() > 1. {
                ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(min / unit));
                self.min_size = min;
            }
        }
        let target = fit(size, os, desired);
        if (target - current).abs() > 0.0007 {
            self.last_zoom = Some(target);
            ctx.set_zoom_factor(target);
            return ctx.content_rect().width() < 1098. || ctx.content_rect().height() < 678.;
        }
        self.last_zoom = Some(current);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adapt_to_client_size_and_native_dpi() {
        for (x, y) in [(1366, 768), (1920, 1080), (2560, 1440), (3840, 2160)] {
            for native in [1., 1.25, 1.5, 1.75, 2.] {
                for reserved in [0., 88.] {
                    let px = vec2(x as f32, y as f32 - reserved * native);
                    let zoom = fit(px, native, 1.);
                    let logical = px / (zoom * native);
                    assert!(
                        logical.x >= 1099.98 && logical.y >= 679.98,
                        "{px:?} {native} {logical:?}"
                    );
                    assert!(zoom <= 1.);
                    if px.x >= WORKSPACE.x * native && px.y >= WORKSPACE.y * native {
                        assert_eq!(zoom, 1.);
                    }
                }
            }
        }
        assert_eq!(fit(vec2(1920., 1080.), 1.25, 0.9), 0.9);
        assert!(fit(vec2(1366., 768.), 1.5, 1.5) < 1.);
    }
}
