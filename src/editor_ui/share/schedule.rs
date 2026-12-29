//! Schedules use wall-clock time in the user's time zone. Persist a concrete
//! UTC second so changing the PC's time zone does not move an existing post.
use super::*;
use chrono::{DateTime, Local, NaiveDate, NaiveTime, TimeZone};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct When {
    pub later: bool,
    pub date: String,
    pub clock: String,
}
impl Default for When {
    fn default() -> Self {
        Self::at(Local::now() + chrono::Duration::minutes(30), false)
    }
}
impl When {
    fn at(local: DateTime<Local>, later: bool) -> Self {
        Self {
            later,
            date: local.format("%d.%m.%Y").to_string(),
            clock: local.format("%H:%M").to_string(),
        }
    }
    pub fn from_due(time: i64) -> Self {
        let now = Local::now();
        let date = Local
            .timestamp_opt(time, 0)
            .single()
            .filter(|v| *v > now)
            .unwrap_or(now + chrono::Duration::minutes(30));
        Self::at(date, true)
    }
    pub fn due(&self, now: i64) -> Result<Option<i64>, String> {
        if !self.later {
            return Ok(None);
        }
        let date = NaiveDate::parse_from_str(self.date.trim(), "%d.%m.%Y")
            .map_err(|_| crate::t("Введи дату в формате ДД.ММ.ГГГГ."))?;
        let clock = NaiveTime::parse_from_str(self.clock.trim(), "%H:%M")
            .map_err(|_| crate::t("Введи время в формате ЧЧ:ММ."))?;
        let value = Local
            .from_local_datetime(&date.and_time(clock))
            .single()
            .ok_or(crate::t(
                "Время совпадает с переводом часов. Выбери другое.",
            ))?
            .timestamp();
        if value <= now {
            return Err(crate::t("Выбери время в будущем.").into());
        }
        Ok(Some(value))
    }
    pub fn text(&self) -> String {
        if self.later {
            match (
                NaiveDate::parse_from_str(self.date.trim(), "%d.%m.%Y"),
                NaiveTime::parse_from_str(self.clock.trim(), "%H:%M"),
            ) {
                (Ok(d), Ok(t)) => d.and_time(t).format("%d.%m · %H:%M").to_string(),
                _ => crate::t("Уточни время").into(),
            }
        } else {
            crate::t("Сейчас").into()
        }
    }
    pub fn controls(&mut self, ui: &mut Ui, p: &Pal, multiple_accounts: bool) {
        let caption = crate::t("Публикация позже");
        let hint = crate::t("Местное время. Нажми на время у аккаунта.");
        let mut hint_below = false;
        ui.horizontal_wrapped(|ui| {
            if w::check(ui, p, &mut self.later, caption).changed()
                && self.later
                && self.due(Local::now().timestamp()).is_err()
            {
                *self = Self::from_due(0);
            }
            if self.later {
                w::input(ui, p, &mut self.date, "ДД.ММ.ГГГГ", 106.)
                    .on_hover_text(crate::t("Дата по часам компьютера"));
                w::input(ui, p, &mut self.clock, "ЧЧ:ММ", 70.)
                    .on_hover_text(crate::t("Местное время, 24 часа"));
                if quiet(ui, p, crate::t("Завтра")).clicked() {
                    self.date = (Local::now().date_naive() + chrono::Days::new(1))
                        .format("%d.%m.%Y")
                        .to_string()
                }
                if multiple_accounts {
                    let width = ui
                        .painter()
                        .layout_no_wrap(hint.into(), w::f(w::T_HINT), p.muted)
                        .size()
                        .x;
                    hint_below = width > ui.available_size_before_wrap().x;
                    if !hint_below {
                        w::label(ui, p, hint, w::T_HINT, true);
                    }
                }
            }
        });
        if hint_below {
            w::wrap(ui, p, hint, w::T_HINT, true);
        }
        if self.later
            && let Err(reason) = self.due(Local::now().timestamp())
        {
            ui.colored_label(p.danger, reason);
        }
    }
}

pub(super) fn short(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%d.%m · %H:%M").to_string())
        .unwrap_or_default()
}

pub(super) fn formatted(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%d.%m.%Y · %H:%M").to_string())
        .unwrap_or_default()
}
pub(super) fn countdown(delta: i64) -> String {
    if delta <= 0 {
        return crate::t("Начинаю отправку…").into();
    }
    let (days, hours, minutes, seconds) = (
        delta / 86400,
        (delta / 3600) % 24,
        (delta / 60) % 60,
        delta % 60,
    );
    if days > 0 {
        crate::tf!("{days} дн. {hours} ч. {minutes} мин.")
    } else {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn date_and_clock_are_strict_and_past_times_are_rejected() {
        let mut d = When {
            later: true,
            date: "31.02.2030".into(),
            clock: "09:10".into(),
        };
        assert!(d.due(0).is_err());
        d.date = "10.02.2030".into();
        d.clock = "23:60".into();
        assert!(d.due(0).is_err());
        d.clock = "15:45".into();
        let instant = d.due(0).unwrap().unwrap();
        assert_eq!(formatted(instant), "10.02.2030 · 15:45");
        assert!(d.due(instant).is_err());
        assert_eq!(countdown(3665), "01:01:05");
        d.later = false;
        assert_eq!(d.due(instant).unwrap(), None);
    }
}
