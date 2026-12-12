//! Привязка на шкале. Метки фиксируются при захвате, иначе перетаскиваемый
//! слой может «догонять» собственный край при обрезке или вставке паузы.
use super::*;

#[derive(Clone, Copy)]
struct Mark {
    time: f64,    // в единицах перетаскиваемой дорожки
    screen: f64,  // секунда на линейке с учётом стоп-кадров
}

#[derive(Clone, Copy)]
struct Catch {
    mark: Mark,
    right: bool,
    until: f64,
}

#[derive(Default)]
pub(super) struct Magnet {
    marks: Vec<Mark>,
    caught: Option<Catch>,
    first_start: Option<f64>,
}

impl EditorUi {
    pub(super) fn drag_marks(&self, drag: LineDrag) -> Magnet {
        use LineDrag::*;
        let e = &self.e;
        let (a,b) = (e.a,e.b);
        let mut magnet = Magnet::default();
        if drag == Pos { return magnet; }
        let banner = if let Banner(i,..) = drag { Some(i) } else { None };
        // До паузы в самом начале нет ни одного исходного кадра.
        // Для более позднего по порядку баннера первый доступный стык —
        // после предшествующих вставок в нулевой точке.
        if let Banner(i,0 | 1,..) = drag {
            let leading: f64 = e.banners[..i].iter()
                .filter(|bn| bn.pause && bn.t == 0. && !e.cut_inside(0.)).map(|bn| bn.d).sum();
            magnet.first_start = Some(a+leading);
        }
        // Если тянем правую ручку паузы, всё, что начинается после неё,
        // передвигается вместе с ручкой. Целью может быть только конец
        // уже идущего медиа, который останется на месте.
        if let Banner(i,2,..) = drag {
            let item = &e.banners[i];
            if item.pause && item.t < b-a && !e.cut_inside(item.t) {
                for (j,other) in e.banners.iter().enumerate() {
                    if (other.t,j) < (item.t,i) {
                        let time = a+other.t+e.shift(j)+other.d;
                        magnet.marks.push(Mark { time,screen:time });
                    }
                }
                magnet.marks.sort_unstable_by(|a,b| a.screen.total_cmp(&b.screen));
                return magnet;
            }
        }
        let pauses = e.pauses_except(banner);
        let shown = |t| inserted_time(t,a,&pauses);
        let mut mark = |time: f64, screen:f64| {
            if screen.is_finite() && screen >= 0. {
                magnet.marks.push(Mark { time: if banner.is_some() { screen } else { time }, screen });
            }
        };
        let mut source = |t:f64| mark(t,shown(t));
        if !matches!(drag,A(_)) { source(a); }
        if !matches!(drag,B(_)) { source(b); }
        if !self.watching() && !matches!(drag,A(_) | B(_)) {
            source(self.player.now_pos());
        }
        for (i,p) in e.subs.iter().enumerate() {
            if !matches!(drag,Sub(j,..) if j==i) { source(p.t0); source(p.t1); }
        }
        for (i,r) in e.ranges.iter().enumerate() {
            if !matches!(drag,Range(j,..) if j==i) { source(a+r.t0); source(a+r.t1); }
        }
        for layer in (0..e.texts.len()).map(Layer::Text).chain((0..e.blurs.len()).map(Layer::Blur)) {
            if matches!(drag,Overlay(other,..) if other==layer) { continue; }
            if let Some(t) = self.timing(layer) {
                let (lo,hi) = t.bounds((b-a).max(0.));
                if hi > lo {
                    if lo > 0. { source(a+lo); }
                    if a+hi < b { source(a+hi); }
                }
            }
        }
        if !matches!(drag,Music(..) | A(_)) {
            if let Some(m) = e.music.as_ref() {
                source(a+m.at);
                if a+m.at+m.plays() < b { source(a+m.at+m.plays()); }
            }
        }
        for (i,item) in e.banners.iter().enumerate() {
            if Some(i)==banner || matches!(drag,A(_)) { continue; }
            let mut start = (a+item.t).min(b)+e.shift(i);
            if let Some(j) = banner {
                let own = &e.banners[j];
                if own.pause && own.t < b-a && !e.cut_inside(own.t) && (own.t,j)<(item.t,i) {
                    start -= own.d;
                }
            }
            for screen in [start,start+item.d] {
                let t = source_time(screen,a,&pauses);
                // Внутри чужого стоп-кадра для обычной дорожки времени нет.
                if banner.is_some() || (shown(t)-screen).abs()<1e-7 { mark(t,screen); }
            }
        }
        magnet.marks.sort_unstable_by(|a,b| a.screen.total_cmp(&b.screen));
        magnet
    }

    /// Обе границы переносимого блока участвуют в поиске, но к курсору
    /// применяется ровно одно смещение, чтобы не менять длину блока.
    fn moving_edges(&self, drag:LineDrag, t:f64, px:f64) -> Option<(u8,f64,f64)> {
        use LineDrag::*;
        let e = &self.e;
        Some(match drag {
            Pos => return None,
            A(off) | B(off) => (1,t-off,0.),
            Sub(i,mode,off) => {
                let ph = e.subs.get(i)?;
                (mode,t-off,ph.t1-ph.t0)
            }
            Range(i,mode,off) => {
                let r = e.ranges.get(i)?;
                (mode,t-off,r.t1-r.t0)
            }
            Overlay(_,mode,off,time) => {
                let (a,b) = time.bounds(e.span().max(0.));
                (mode,t-off,if time.length.is_none() && t-off >= e.a+a {0.} else {b-a})
            }
            Music(mode,off) => (mode,t-off,e.music.as_ref()?.plays()),
            Banner(i,mode,grab,x,scale) => {
                let bn = e.banners.get(i)?;
                // Со стоп-кадром всё справа сдвигается на длину вставки.
                (mode,e.a+grab+(px-x)*scale,if bn.pause {0.} else {bn.d})
            }
        })
    }

    pub(super) fn snap_delta(&mut self, drag:LineDrag, t:f64, px:f64, scale:f64,
                             pauses:&[(f64,f64)], now:f64, alt:bool) -> f64 {
        let Some((mode,edge,len)) = self.moving_edges(drag,t,px) else { return 0. };
        let previous = self.magnet.caught.take();
        if alt { return 0.; }
        // Порог задаём в экранных точках. На обзоре длинной записи
        // ограничиваем его, чтобы не утащить фрагмент на десятки секунд.
        let near = (6.*scale).min(0.35_f64.max(scale));
        let mut best = near;
        let mut delta = 0.;
        let mut chosen = None;
        for right in [false,true] {
            if right && (mode!=0 || len<=0. || !len.is_finite()) { continue; }
            let raw = if right {edge+len} else {edge};
            let screen = if matches!(drag,LineDrag::Banner(..)) {raw} else {inserted_time(raw,self.e.a,pauses)};
            if let Some(lock) = previous {
                if lock.right==right && now < lock.until && (lock.mark.screen-screen).abs() <= near*1.75 {
                    self.magnet.caught = Some(lock);
                    return lock.mark.time-raw;
                }
            }
            let marks = &self.magnet.marks;
            let at = marks.partition_point(|m| m.screen < screen);
            for &mark in &marks[at.saturating_sub(1)..(at+1).min(marks.len())] {
                let start = if right {mark.time-len} else {mark.time};
                if self.magnet.first_start.is_some_and(|min| start<min-1e-8) { continue; }
                let distance = (mark.screen-screen).abs();
                if distance <= best {
                    best = distance;
                    delta = mark.time-raw;
                    chosen = Some(Catch { mark,right,until:now+1. });
                }
            }
        }
        self.magnet.caught = chosen;
        delta
    }

    /// Если ограничение длины, соседняя фраза или пауза помешали
    /// совместить края, не показываем ложную линию стыка.
    pub(super) fn snap_guide(&self, drag:LineDrag) -> Option<f64> {
        use LineDrag::*;
        let lock = self.magnet.caught?;
        let e = &self.e;
        let edge = |mode,a,b| if mode==2 || lock.right {b} else {a};
        let actual = match drag {
            Pos => return None,
            A(_) => e.a,
            B(_) => e.b,
            Sub(i,m,_) => { let p=e.subs.get(i)?; edge(m,p.t0,p.t1) }
            Range(i,m,_) => { let r=e.ranges.get(i)?; e.a+edge(m,r.t0,r.t1) }
            Music(m,_) => { let a=e.music.as_ref()?; e.a+edge(m,a.at,(a.at+a.plays()).min(e.span())) }
            Overlay(layer,m,..) => {
                let (a,b) = self.timing(layer)?.bounds(e.span().max(0.));
                e.a+edge(m,a,b)
            }
            Banner(i,m,..) => { let b=e.banners.get(i)?; e.a+e.shift(i)+edge(m,b.t,b.t+b.d) }
        };
        ((actual-lock.mark.time).abs()<1e-6).then_some(lock.mark.screen)
    }
}

impl Magnet {
    pub(super) fn engaged(&self) -> bool { self.caught.is_some() }
}
