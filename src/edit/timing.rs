//! Связь времени исходника и готового ролика. Вырезки, паузы и смещения.
use super::*;

impl Edit {
    /// Участки одного вида внутри отрезка, по порядку, пересекающиеся склеены.
    pub(super) fn merged(&self, cut: bool) -> Vec<(f64, f64)> {
        let span = self.span();
        let mut v: Vec<(f64, f64)> = self
            .ranges
            .iter()
            .filter(|r| r.cut == cut)
            .map(|r| (r.t0.clamp(0.0, span), r.t1.clamp(0.0, span)))
            .filter(|r| r.1 - r.0 > 0.04)
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let mut out: Vec<(f64, f64)> = vec![];
        for (a, b) in v {
            match out.last_mut() {
                Some(l) if a <= l.1 + 0.01 => l.1 = l.1.max(b),
                _ => out.push((a, b)),
            }
        }
        out
    }

    pub fn cuts(&self) -> Vec<(f64, f64)> {
        self.merged(true)
    }

    #[cfg(test)]
    pub fn mutes(&self) -> Vec<(f64, f64)> {
        self.merged(false)
    }

    pub fn cut_total(&self) -> f64 {
        self.cuts().iter().map(|c| c.1 - c.0).sum()
    }

    /// Секунда отрезка → секунда клипа после вырезки: всё, что вырезано раньше, вычитается.
    /// Место внутри вырезанного участка попадает на его стык.
    pub fn cm(&self, t: f64) -> f64 {
        t - self
            .cuts()
            .iter()
            .map(|(a, b)| (t.min(*b) - a).max(0.0))
            .sum::<f64>()
    }

    pub(super) fn mapped_pauses(&self) -> Vec<(f64, f64)> {
        self.pauses()
            .into_iter()
            .map(|(t, d)| (self.cm(t), Self::frames(d)))
            .collect()
    }

    pub(super) fn mapped_with(&self, rel: f64, pauses: &[(f64, f64)]) -> f64 {
        let r = self.cm(rel.clamp(0., self.span().max(0.)));
        r + pauses
            .iter()
            .filter(|(t, _)| *t < r)
            .map(|(_, d)| *d)
            .sum::<f64>()
    }

    /// Секунды от начала отрезка → время слоя после вырезок и остановок.
    /// Скорость применяется к уже собранному видео с его слоями.
    pub fn mapped_time(&self, rel: f64) -> f64 {
        self.mapped_with(rel, &self.mapped_pauses())
    }

    /// Use the same pre-speed timeline and output frame count as text_frames.
    /// The inspector and canvas must agree even at a held frame or the last tick.
    pub(crate) fn chat_schedule(&self, chat:&crate::chat_lines::ChatGroup, at:f64)
        -> (crate::chat_lines::Schedule, u16, bool) {
        let span=self.span();
        let pauses=self.mapped_pauses();
        let total=span-self.cut_total()+pauses.iter().map(|p|p.1).sum::<f64>();
        let schedule=chat.schedule_on(at,self,&|s|self.mapped_with(s,&pauses));
        let (encoded,late)=schedule.on_frames(total);
        (schedule,encoded,late)
    }

    /// Вырезан ли этот момент отрезка; если да — где участок кончается.
    pub fn cut_at(&self, t: f64) -> Option<f64> {
        self.cuts()
            .into_iter()
            .find(|(a, b)| t >= *a && t < *b - 0.02)
            .map(|c| c.1)
    }

    /// Попало ли начало медиа внутрь вырезанного куска. Ровно на его начале — нет: в готовом клипе это стык,
    /// и медиа, поставленное туда кнопкой «Здесь», должно остаться.
    pub fn cut_inside(&self, t: f64) -> bool {
        self.cuts().iter().any(|(a, b)| t > *a + 0.02 && t < *b - 0.02)
    }

    #[cfg(test)]
    pub fn muted_at(&self, t: f64) -> bool {
        self.mutes().iter().any(|(a, b)| t >= *a && t < *b)
    }

    /// Сколько длится готовый клип: отрезок без вырезанного плюс остановки под медиа.
    pub fn out_dur(&self) -> f64 {
        (self.span() - self.cut_total() + self.stop_total()) / self.speed
    }

    /// Остановки клипа под баннеры: [(секунда отрезка, сколько стоим)], совпавшие склеены.
    pub fn pauses(&self) -> Vec<(f64, f64)> {
        self.pauses_except(None)
    }

    pub fn pauses_except(&self, skip: Option<usize>) -> Vec<(f64, f64)> {
        let span = self.span();
        let mut v: Vec<(f64, f64)> = self
            .banners
            .iter()
            .enumerate()
            .filter(|(i, b)| Some(*i) != skip && b.pause && b.t < span && !self.cut_inside(b.t))
            .map(|(_, b)| (b.t, b.d))
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let mut out: Vec<(f64, f64)> = vec![];
        for (t, d) in v {
            match out.last_mut() {
                Some(l) if (l.0 - t).abs() < 0.05 => l.1 += d,
                _ => out.push((t, d)),
            }
        }
        out
    }

    pub(super) fn frames(d: f64) -> f64 {
        (d * 30.0).round().max(1.0) / 30.0
    }

    pub fn stop_total(&self) -> f64 {
        self.pauses().iter().map(|p| Self::frames(p.1)).sum()
    }

    /// На сколько секунд баннер k уезжает позже из-за остановок перед ним.
    pub fn shift(&self, k: usize) -> f64 {
        let me = (self.banners[k].t, k);
        let span = self.span();
        self.banners
            .iter()
            .enumerate()
            .filter(|(j, b)| *j != k && b.pause && b.t < span && !self.cut_inside(b.t) && (b.t, *j) < me)
            .map(|(_, b)| b.d)
            .sum()
    }
}
