//! Root-window close policy. Minimize never enters the drain-and-exit path.
mod state;
pub(crate) use state::{Status, Task};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use state::{Decision, Drain};
#[cfg(windows)]
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[cfg(windows)]
pub(crate) fn restore_existing() -> bool {
    windows::restore_existing()
}

#[cfg(windows)]
#[derive(PartialEq, Eq)]
enum Action {
    Wait,
    Open,
    Queue,
    Unavailable,
}

#[cfg(windows)]
struct Session {
    icon: windows::Icon,
    drain: Drain,
    exit_posted: bool,
}

#[cfg(windows)]
impl Drop for Session {
    fn drop(&mut self) {
        crate::performance::set_quiet(false);
    }
}

#[cfg(windows)]
#[derive(Default)]
pub(crate) struct Controller {
    session: Option<Session>,
    startup: Option<Instant>,
}

#[cfg(windows)]
impl Controller {
    fn restore(&mut self, ctx: &egui::Context, app: &mut crate::app::App, action: Action) {
        if let Some(session) = self.session.take() {
            session
                .icon
                .show(matches!(action, Action::Open | Action::Queue));
            drop(session);
        }
        app.leave_tray(ctx, action == Action::Queue);
        if action == Action::Unavailable {
            app.tray_unavailable();
        }
        ctx.request_repaint();
    }

    /// Runs before both close handlers, including the logic-only path Windows
    /// uses for a hidden, minimized or occluded root window.
    pub(crate) fn tick(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        app: &mut crate::app::App,
    ) -> bool {
        use egui::ViewportCommand::{CancelClose, Close};
        let closing = ctx.input(|i| i.viewport().close_requested());
        let now = Instant::now();
        if self.session.is_none() {
            if (!closing && self.startup.is_none()) || app.normal_exit_requested() {
                self.startup = None;
                return false;
            }
            let status = app.tray_status();
            if status != Status::Idle {
                // A job may have arrived after the update button was pressed.
                crate::update::RESTART_REQUESTED.store(false, Ordering::Release);
            }
            if status == Status::Running(Task::Starting) {
                // Starting the queue reader isn't an export. Wait briefly
                // for its first snapshot, with no flash of a tray icon.
                if closing {
                    ctx.send_viewport_cmd(CancelClose);
                }
                if now.duration_since(*self.startup.get_or_insert(now)) < Duration::from_secs(5) {
                    ctx.request_repaint_after(Duration::from_millis(80));
                    return true;
                }
                self.startup = None;
                app.tray_needs_input();
                ctx.request_repaint();
                return closing;
            }
            self.startup = None;
            if status == Status::Idle {
                if closing {
                    return false;
                }
                ctx.send_viewport_cmd(Close);
                ctx.request_repaint();
                return true;
            }
            if closing {
                ctx.send_viewport_cmd(CancelClose);
            }
            ctx.request_repaint();
            let Status::Running(task) = status else {
                app.tray_needs_input();
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                return true;
            };
            let Some(icon) = windows::Icon::install(frame, task) else {
                app.tray_unavailable();
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                return true;
            };
            self.session = Some(Session {
                icon,
                drain: Drain::default(),
                exit_posted: false,
            });
            crate::performance::set_quiet(true);
            app.enter_tray(ctx);
            return true;
        }

        let session = self.session.as_mut().unwrap();
        let status = app.tray_tick(ctx);
        let task = if let Status::Running(task) = status {
            Some(task)
        } else {
            None
        };
        let action = session.icon.poll(task, app.tray_has_queue());
        let decision = session.drain.observe(now, status, action != Action::Wait);
        if closing && session.exit_posted && decision == Decision::Close {
            // Recheck on the actual close pass. A queued receipt or a new
            // capture may have arrived after we posted the request.
            match app
                .eng
                .clone()
                .close_if_live_idle(|| app.handle_exit(ctx, true))
            {
                Some(true) => {
                    self.session = None;
                    return true;
                }
                Some(false) if !app.closing_after_jobs() => {
                    self.restore(ctx, app, Action::Wait);
                    return true;
                }
                _ => {}
            }
        }
        if closing {
            ctx.send_viewport_cmd(CancelClose);
        }
        session.exit_posted = false;
        match decision {
            Decision::Restore => self.restore(ctx, app, action),
            Decision::Close if !closing => {
                session.exit_posted = true;
                ctx.send_viewport_cmd(Close);
                ctx.request_repaint();
            }
            _ => ctx.request_repaint_after(Duration::from_millis(250)),
        }
        true
    }
}
