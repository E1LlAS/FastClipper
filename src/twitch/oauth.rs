//! Optional Twitch sign-in for the Windows desktop app. The public client
//! and each user's consent are independent of anonymous stream playback.
use super::TokenInfo;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

mod browser;
mod provider;
mod session;
pub(crate) use browser::SignIn;
pub(crate) use provider::revoke;
pub(crate) use session::{Reject, Session, Snapshot, publish_with_grant};

const APP_ID: &str = "xtaeci8w23v0t8m2fpfvd4q02tclzp";
const REDIRECT: &str = "http://localhost:3000";
const SCOPE: &str = "clips:edit";
type Result<T, E = Failure> = std::result::Result<T, E>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    Busy,
    Unavailable,
    Denied,
    Cancelled,
    Timeout,
    Reconnect,
    Storage,
    Changed,
}

impl Failure {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Busy => crate::t(
                "Вход не запустился. Закрой приложение, которое занимает порт 3000, и повтори вход.",
            ),
            Self::Unavailable => crate::t("Нет ответа от Twitch. Проверь интернет и повтори вход."),
            Self::Denied => crate::t("Twitch не получил разрешение создавать клипы."),
            Self::Cancelled => crate::t("Вход отменён."),
            Self::Timeout => crate::t("Время ожидания истекло. Начни вход заново."),
            Self::Reconnect => crate::t("Сеанс Twitch закончился. Войди снова."),
            Self::Storage => {
                crate::t("Не удалось сохранить подключение. Проверь доступ к папке настроек.")
            }
            Self::Changed => crate::t("Подключение Twitch изменилось. Повтори вход."),
        }
    }
}

#[cfg(test)]
use browser::{Callback, Request, callback, receive, return_page};
#[cfg(test)]
use provider::{decode_grant, refresh_form, verify_pair};
#[cfg(test)]
use session::check_or_renew;
#[cfg(test)]
mod tests;
