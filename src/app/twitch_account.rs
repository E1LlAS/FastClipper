//! Browser consent stays on the UI thread, all Twitch requests run off it.
use super::App;
use crate::twitch::{
    TokenInfo,
    oauth::{self, Failure, Snapshot},
};
use crossbeam_channel::{Receiver, Sender, TryRecvError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

type Response = Result<TokenInfo, Failure>;
const CHECK_EVERY: Duration = Duration::from_secs(55 * 60);
const RETRY_AFTER: Duration = Duration::from_secs(2 * 60);

fn has_network_profile() -> bool {
    !cfg!(test) && std::env::var_os("FC_TEST").is_none()
}
fn release(access: String) {
    if has_network_profile() {
        let _ = std::thread::Builder::new()
            .name("twitch-disconnect".into())
            .spawn(move || oauth::revoke(&access));
    }
}

struct Pending {
    stop: Arc<AtomicBool>,
    result: Receiver<Response>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(Ok(reply)) = self.result.try_recv() {
            release(reply.token);
        }
    }
}

#[derive(Default)]
pub(super) struct Connection {
    pending: Option<Pending>,
    checking: Option<Receiver<Result<(), Failure>>>,
    next_check: Option<Instant>,
}

impl App {
    pub(super) fn twitch_signing_in(&self) -> bool {
        self.account.pending.is_some()
    }
    pub(super) fn twitch_needs_login(&self) -> bool {
        self.eng.twitch_account.needs_login()
    }

    fn begin_wait(&mut self) -> (Sender<Response>, Arc<AtomicBool>) {
        let (sender, result) = crossbeam_channel::bounded(1);
        let stop = Arc::new(AtomicBool::new(false));
        self.account.pending = Some(Pending {
            stop: stop.clone(),
            result,
        });
        self.token_state = Default::default();
        (sender, stop)
    }

    pub(super) fn start_twitch_login(&mut self, ctx: &egui::Context) {
        if self.twitch_signing_in()
            || !self.cfg(|c| c.twitch_connect_available())
            || !has_network_profile()
        {
            return;
        }
        let client = match oauth::SignIn::start() {
            Ok(client) => client,
            Err(error) => {
                self.token_state = (error.message().into(), false);
                return;
            }
        };
        let url = client.url();
        let (sender, stop) = self.begin_wait();
        let repaint = ctx.clone();
        let result = std::thread::Builder::new()
            .name("twitch-login".into())
            .spawn(move || {
                let reply = client.finish(&stop);
                if let Err(crossbeam_channel::SendError(Ok(info))) = sender.send(reply) {
                    oauth::revoke(&info.token);
                }
                repaint.request_repaint();
            });
        if result.is_err() {
            self.account.pending = None;
            self.token_state = (Failure::Unavailable.message().into(), false);
            return;
        }
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }

    pub(super) fn cancel_twitch_login(&mut self) {
        self.account.pending = None;
        self.token_state = Default::default();
    }

    fn accept_twitch_login(&mut self, info: TokenInfo) -> Result<(), Failure> {
        let mut current = self.store.lock().unwrap();
        let prior = Snapshot::from_cfg(&current.cfg);
        let switching = prior.managed() && current.cfg.token_user_id != info.user_id;
        let access = info.token.clone();
        if current.connect_twitch(info).is_err() {
            drop(current);
            if prior.access != access {
                release(access);
            }
            return Err(Failure::Storage);
        }
        self.eng.twitch_account.reset();
        drop(current);
        self.account.checking = None;
        self.account.next_check = Some(Instant::now() + CHECK_EVERY);
        if switching {
            release(prior.access);
        }
        Ok(())
    }

    pub(super) fn disconnect_account(&mut self) {
        self.cancel_twitch_login();
        let mut current = self.store.lock().unwrap();
        let prior = Snapshot::from_cfg(&current.cfg);
        if current.disconnect_twitch().is_err() {
            self.token_state = (Failure::Storage.message().into(), false);
            return;
        }
        self.eng.twitch_account.reset();
        drop(current);
        self.account.checking = None;
        self.account.next_check = None;
        if prior.managed() {
            release(prior.access);
        }
    }

    pub(super) fn poll_twitch_account(&mut self) {
        if let Some(pending) = &self.account.pending {
            let reply = match pending.result.try_recv() {
                Ok(reply) => reply,
                Err(TryRecvError::Disconnected) => Err(Failure::Unavailable),
                Err(TryRecvError::Empty) => return,
            };
            self.account.pending = None;
            self.token_state = match reply.and_then(|info| self.accept_twitch_login(info)) {
                Ok(()) => Default::default(),
                Err(error) => (error.message().into(), false),
            };
        }
        if !has_network_profile() {
            return;
        }
        let now = Instant::now();
        if let Some(check) = self.account.checking.as_ref() {
            let delay = match check.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(())) => CHECK_EVERY,
                Ok(Err(Failure::Storage)) => {
                    self.token_state = (Failure::Storage.message().into(), false);
                    RETRY_AFTER
                }
                _ => RETRY_AFTER,
            };
            self.account.checking = None;
            self.account.next_check = Some(now + delay);
        }
        if self.twitch_needs_login() {
            if self.token_state.0.is_empty() {
                self.token_state = (Failure::Reconnect.message().into(), false);
            }
            return;
        }
        if self.account.next_check.is_some_and(|at| at > now) {
            return;
        }
        self.account.next_check = Some(now + RETRY_AFTER);
        let previous = self.cfg(|c| (!c.token.is_empty()).then(|| Snapshot::from_cfg(c)));
        let Some(previous) = previous else {
            return;
        };
        let store = self.store.clone();
        let session = self.eng.twitch_account.clone();
        let (sender, result) = crossbeam_channel::bounded(1);
        if std::thread::Builder::new()
            .name("twitch-validation".into())
            .spawn(move || {
                let _ = sender.send(session.ensure(&store, &previous, false).map(|_| ()));
            })
            .is_ok()
        {
            self.account.checking = Some(result);
        }
    }
}

#[cfg(all(test, windows))]
mod tests;
