//! Построение цепочки фильтров FFmpeg и порядок дополнительных входов.
use super::*;

impl Edit {
    pub(super) fn crop_size(&self, r: Rect4) -> (u32, u32) {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let cw = (((r[2] - r[0]) * w) as u32 / 2 * 2).max(2);
        let ch = (((r[3] - r[1]) * h) as u32 / 2 * 2).max(2);
        (cw, ch)
    }

    pub(super) fn crop_pixels(&self, r: Rect4) -> [u32; 4] {
        let (w, h) = self.size;
        let (cw, ch) = self.crop_size(r);
        let x = (r[0] * w as f64) as u32;
        let y = (r[1] * h as f64) as u32;
        if self.mode == "fill" {
            // Make the 4:2:0 alignment explicit even on RGB/4:4:4 input.
            [
                x.min(w.saturating_sub(cw)) & !1,
                y.min(h.saturating_sub(ch)) & !1,
                cw,
                ch,
            ]
        } else {
            [x, y, cw, ch]
        }
    }

    pub(super) fn px(&self, r: Rect4) -> String {
        let [x, y, cw, ch] = self.crop_pixels(r);
        format!("crop={cw}:{ch}:{x}:{y}")
    }

    /// Цепочка фильтров ffmpeg и дополнительные входы (после клипа) в том же порядке.
    #[cfg(test)]
    pub(super) fn graph(&self, work: &Path, imgs: &[Option<String>]) -> (String, Vec<String>, String) {
        self.try_graph(work, imgs).unwrap()
    }

    #[cfg(test)]
    pub(crate) fn try_graph(
        &self,
        work: &Path,
        banner_imgs: &[Option<String>],
    ) -> Result<(String, Vec<String>, String), String> {
        self.try_graph_studio(
            work,
            banner_imgs,
            &std::sync::atomic::AtomicBool::new(false),
            &|_| {},
        )
    }

    pub(crate) fn try_graph_studio(
        &self,
        work: &Path,
        banner_imgs: &[Option<String>],
        stop: &std::sync::atomic::AtomicBool,
        step: &dyn Fn(String),
    ) -> Result<(String, Vec<String>, String), String> {
        self.graph_layers(
            banner_imgs,
            studio::render::Export {
                work,
                stop,
                step,
                frames: &|_, _| {},
            },
            None,
        )
    }

    pub(super) fn layout_graph(&self, mh: u32) -> String {
        if let Some((canvas, crop, bounds)) = self.single_layout() {
            self.placed_graph(canvas, crop, bounds)
        } else {
            match self.mode.as_str() {
                mode if mode != "split" && self.shape != FrameShape::Rect => {
                    let crop = if matches!(mode, "fill" | "crop") {
                        self.fill_rect()
                    } else {
                        self.crop.unwrap_or([0., 0., 1., 1.])
                    };
                    let canvas = if matches!(mode, "frame" | "wide") {
                        self.out_size()
                    } else {
                        (1080, mh)
                    };
                    let skin = self.look.skin_filter().map(|f| f + ",").unwrap_or_default();
                    self.shape.shaped_graph(
                        &format!("[0:v]{},{skin}", self.px(crop)),
                        "m",
                        canvas,
                        matches!(mode, "fit" | "wide").then(|| self.crop_size(crop)),
                        &self.edges.filter(canvas, !matches!(mode, "fit" | "wide"), self.shape, 6),
                        "(W-w)/2",
                        "(H-h)/2",
                        None,
                    )
                }
                "fill" | "crop" => format!(
                    "[0:v]{},{}scale=1080:{mh}:flags=lanczos,setsar=1[m]",
                    self.px(self.fill_rect()),
                    self.look.skin_filter().map(|f| f + ",").unwrap_or_default()
                ),
                "split" => self.scene_graph(mh),
                "fit" | "wide" => {
                    let (width, mh) = if self.mode == "wide" {
                        self.out_size()
                    } else {
                        (1080, mh)
                    };
                    let pre = self.crop.map(|c| format!("{},", self.px(c))).unwrap_or_default();
                    let skin = self.look.skin_filter().map(|f| f + ",").unwrap_or_default();
                    let fg = format!("scale={width}:{mh}:force_original_aspect_ratio=decrease:flags=lanczos");
                    if self.edges == EdgeFill::Black {
                        // Fitting without a moving backdrop needs just one pass.
                        format!("[0:v]{pre}{skin}{fg},pad={width}:{mh}:(ow-iw)/2:(oh-ih)/2:black,setsar=1[m]")
                    } else {
                        let bg = self.edges.filter((width,mh), false, FrameShape::Rect, 6);
                        format!("[0:v]{pre}{skin}split[a][b];[a]{bg}[bg];[b]{fg}[fg];[bg][fg]overlay=(W-w)/2:(H-h)/2,setsar=1[m]")
                    }
                }
                _ => {
                    let pre = self.crop.map(|c| format!("{},", self.px(c))).unwrap_or_default();
                    format!(
                        "[0:v]{pre}{}scale=trunc(iw/2)*2:trunc(ih/2)*2,setsar=1[m]",
                        self.look.skin_filter().map(|f| f + ",").unwrap_or_default()
                    )
                }
            }
        }
    }

    pub(super) fn graph_layers(
        &self,
        banner_imgs: &[Option<String>],
        studio: studio::render::Export<'_>,
        progress: Option<&Progress>,
    ) -> Result<(String, Vec<String>, String), String> {
        let work = studio.work;
        studio::check(studio.stop)?;
        let camera = if self.studio.needs_frames() {
            Some(studio.camera(self)?)
        } else {
            None
        };
        let mh = self.main_h();
        let mut inputs: Vec<String> = vec![];
        let mut chain = if camera.is_some() {
            "[0:v]null[m]".to_string()
        } else if self.portrait_canvas() && !self.scenes.is_empty() {
            self.scene_graph(mh)
        } else {
            self.layout_graph(mh)
        };
        // вырезка: кадры и звук вырезанных участков выбрасываются в самом начале, дальше вся цепочка
        // живёт во времени уже урезанного клипа, а секунды отрезка переводятся в него через cm
        let cuts = self.cuts();
        // полуоткрытый интервал с запасом на округление: between берёт обе границы, и на каждой вырезке
        // пропадал лишний кадр — картинка уезжала вперёд звука
        let between = |v: &[(f64, f64)]| {
            v.iter()
                .map(|(a, b)| format!("gte(t,{a:.3}-0.001)*lt(t,{b:.3}-0.001)"))
                .collect::<Vec<_>>()
                .join("+")
        };
        if !cuts.is_empty() {
            chain = format!(
                "[0:v]fps=30,select='not({})',setpts=N/(30*TB)[cv];{}",
                between(&cuts),
                chain.replace("[0:v]", "[cv]")
            );
        }
        if camera.is_none()
            && let Some(cf) = self.look.color_filter()
        {
            chain = format!("[0:v]{cf}[cc];{}", chain.replace("[0:v]", "[cc]"));
        }
        // После обрезки может остаться меньше 40 мс закрытого слова.
        // Экспорт и плеер должны обрабатывать даже такой короткий хвост одинаково.
        let replacement = if self.has_audio {
            crate::censor::filter(&self.ranges, 0.0, self.span())
        } else {
            None
        };
        let mut abase = "[0:a]".to_string();
        if self.has_audio && (!cuts.is_empty() || replacement.is_some()) {
            // сначала глушим (время ещё исходное), потом вырезаем
            let mute = replacement.as_deref().unwrap_or("anull");
            // оставшиеся куски звука режутся точно по отсчётам и склеиваются: aselect выбрасывал звук целыми
            // кадрами по ~23 мс, и на каждой вырезке звук расходился с картинкой
            let mut keep: Vec<(f64, f64)> = vec![];
            let mut from = 0.0;
            for (a, b) in &cuts {
                if *a - from > 0.001 {
                    keep.push((from, *a));
                }
                from = *b;
            }
            if self.span() - from > 0.001 {
                keep.push((from, self.span()));
            }
            if cuts.is_empty() || keep.is_empty() {
                chain += &format!(";[0:a]{mute}[ab]");
            } else if keep.len() == 1 {
                chain += &format!(
                    ";[0:a]{mute},atrim=start={:.3}:end={:.3},asetpts=PTS-STARTPTS[ab]",
                    keep[0].0, keep[0].1
                );
            } else {
                let n = keep.len();
                chain += &format!(
                    ";[0:a]{mute},asplit={n}{}",
                    (0..n).map(|i| format!("[ck{i}]")).collect::<String>()
                );
                for (i, (a, b)) in keep.iter().enumerate() {
                    chain += &format!(";[ck{i}]atrim=start={a:.3}:end={b:.3},asetpts=PTS-STARTPTS[cp{i}]");
                }
                chain += &format!(
                    ";{}concat=n={n}:v=0:a=1[ab]",
                    (0..n).map(|i| format!("[cp{i}]")).collect::<String>()
                );
            }
            abase = "[ab]".into();
        }
        let mut cur = "m".to_string();
        if let (true, Some(stock)) = (self.has_sdvg(), &self.stock) {
            // The main track owns the end timestamp. vstack:shortest reports
            // EOF at the last frame's start, so a later fps filter discards
            // that frame. Give the background its own area on the main clock.
            let sh = self.stock_height();
            let [px, py] = self.sdvg_pan;
            let (main_y, stock_y) = if self.sdvg_top { (sh, 0) } else { (0, mh) };
            chain += &format!(
                ";[m]fps=30:start_time=0,pad=1080:1920:0:{main_y}[with_space];\
                 [1:v]scale=1080:{sh}:force_original_aspect_ratio=increase,\
                 crop=1080:{sh}:(iw-1080)*{px:.3}:(ih-{sh})*{py:.3},setsar=1,fps=30[s];\
                 [with_space][s]overlay=0:{stock_y}:eof_action=repeat:format=auto[ms]"
            );
            inputs.extend([
                "-stream_loop".into(),
                "-1".into(),
                "-t".into(),
                format!("{:.6}", self.span() + 0.1),
                "-i".into(),
                stock.clone(),
            ]);
            cur = "ms".into();
        }
        if let Some(path) = camera {
            let idx = 1 + inputs.iter().filter(|v| *v == "-i").count();
            inputs.extend(["-i".into(), path.to_string_lossy().to_string()]);
            chain = chain.replace("[0:v]", &format!("[{idx}:v]"));
        }
        let (ow, oh) = self.out_size();
        let span = self.span();
        let span_out = span - self.cut_total();
        let pauses = self.mapped_pauses();
        let late_all = |rel: f64| self.mapped_with(rel, &pauses);
        let total = span_out + pauses.iter().map(|x| x.1).sum::<f64>();
        let mut amap = if abase == "[0:a]" {
            "0:a?".to_string()
        } else {
            abase.clone()
        };
        if !pauses.is_empty() {
            // клип замирает на кадре, где начинается баннер: кадр повторяется, пока идёт баннер
            let (mut loops, mut acc) = (vec![], 0.0);
            for (t, d) in &pauses {
                let n = (d * 30.0).round().max(1.0) as u64;
                loops.push(format!(
                    "loop=loop={n}:size=1:start={}",
                    ((t + acc) * 30.0).round().max(0.0) as u64
                ));
                acc += n as f64 / 30.0;
            }
            chain += &format!(";[{cur}]fps=30,{},setpts=N/(30*TB)[fz]", loops.join(","));
            cur = "fz".into();
            if self.has_audio {
                let n = pauses.len();
                chain += &format!(
                    ";{abase}asplit={}{}",
                    n + 1,
                    (0..=n).map(|i| format!("[q{i}]")).collect::<String>()
                );
                let mut prev = 0.0;
                for (i, (t, d)) in pauses.iter().enumerate() {
                    if *t - prev < 0.000125 {
                        // При остановке на первом кадре или сразу после вырезки
                        // нет аудио до паузы. Пустой atrim лишает apad метки PTS.
                        // Одного обнулённого отсчёта хватает, чтобы сохранить формат.
                        chain += &format!(
                            ";[q{i}]atrim=end_sample=1,asetpts=PTS-STARTPTS,volume=0,apad=whole_dur={d:.6}[r{i}]"
                        );
                    } else {
                        chain += &format!(
                            ";[q{i}]atrim=start={prev:.6}:end={t:.6},asetpts=PTS-STARTPTS,apad=pad_dur={d:.6}[r{i}]"
                        );
                        prev = *t;
                    }
                }
                chain += &format!(";[q{n}]atrim=start={prev:.6},asetpts=PTS-STARTPTS[r{n}]");
                chain += &format!(
                    ";{}concat=n={}:v=0:a=1[aout]",
                    (0..=n).map(|i| format!("[r{i}]")).collect::<String>(),
                    n + 1
                );
                amap = "[aout]".into();
            }
        }
        // громкость клипа: тот же множитель, что слышен при просмотре
        if self.has_audio
            && (self.volume - 1.0).abs() > 0.01
            && self
                .studio
                .track(AnimationTarget::Sound, AnimationParam::Volume)
                .is_none()
        {
            let src = if amap == "0:a?" {
                "[0:a]".to_string()
            } else {
                amap.clone()
            };
            chain += &format!(";{src}volume={:.2}[avol]", self.volume.clamp(0.0, 3.0));
            amap = "[avol]".into();
        }
        let mut bsound: Vec<String> = vec![];
        let count_inputs = |v: &Vec<String>| v.iter().filter(|a| *a == "-i").count();
        // Рисуем от нижней дорожки к верхней. Файлы подключаются по мере
        // обхода, поэтому у видео и его звука всегда один и тот же индекс.
        // FFmpeg overlay samples the foreground only at the main video's frame times.
        // Establish the caption and chat clock before blending, otherwise a 24 fps
        // source drops or duplicates 30 fps cues. Retain all 60 frames at half speed.
        let timed_text = !self.texts.is_empty() || !self.subs.is_empty();
        let layer_fps = if self.speed < 0.999 { 60 } else { 30 };
        if timed_text {
            chain += &format!(";[{cur}]fps={layer_fps}:start_time=0[layer_base]");
            cur = "layer_base".into();
        }
        let mut tracks = self.video_tracks().into_iter().rev().peekable();
        while let Some(track) = tracks.next() {
            match track {
                VideoTrack::Blur(i) => {
                    let area = &self.blurs[i];
                    if self.blurs.len() > 16
                        && area.feather
                        && area.strength == 100.
                        && ow >= 64
                        && oh >= 64
                        && self
                            .studio
                            .track(AnimationTarget::Blur(i), AnimationParam::Strength)
                            .is_none()
                    {
                        let mut group = vec![i];
                        while let Some(&VideoTrack::Blur(j)) = tracks.peek() {
                            if !self.blurs[j].feather
                                || self.blurs[j].strength != 100.
                                || self
                                    .studio
                                    .track(AnimationTarget::Blur(j), AnimationParam::Strength)
                                    .is_some()
                            {
                                break;
                            }
                            group.push(j);
                            tracks.next();
                        }
                        let list = self
                            .blur_sequence(work, &group, total, &late_all)
                            .map_err(|reason| crate::tf!("Не удалось подготовить размытие: {reason}"))?;
                        let idx = 1 + count_inputs(&inputs);
                        inputs.extend([
                            "-f".into(),
                            "concat".into(),
                            "-safe".into(),
                            "0".into(),
                            "-i".into(),
                            list.to_string_lossy().into(),
                        ]);
                        let radius = (ow.min(oh) / 18).max(1);
                        let chroma = radius / 2;
                        chain += &format!(
                            ";[{cur}]split[main{i}][copy{i}];[copy{i}]boxblur={radius}:2:{chroma}:2[soft{i}];[{idx}:v]fps=30,scale={ow}:{oh}:flags=bilinear,format=gray[alpha{i}];[soft{i}][alpha{i}]alphamerge[hidden{i}];[main{i}][hidden{i}]overlay=eof_action=pass[blurred{i}]"
                        );
                        cur = format!("blurred{i}");
                        continue;
                    }
                    let Some(([x, y, right, bottom], pad)) = area.patch(ow, oh) else {
                        continue;
                    };
                    let Some((a, b)) = visible_interval(area.at, area.length, span) else {
                        continue;
                    };
                    let (start, end) = (late_all(a), late_all(b));
                    if end <= start {
                        continue;
                    }
                    let (w, h) = (right - x, bottom - y);
                    let active = format!("gte(t,{start:.9}-0.0000001)*lt(t,{end:.9}-0.0000001)");
                    let blur = self.blur_filter(i, start, end, &active);
                    let mask = if pad > 0 {
                        let [l, t, r, d] = area.pixel_rect(ow, oh).unwrap();
                        let dx = format!("max(0,max({}-X-0.5,X+0.5-{}))", l - x, r - x);
                        let dy = format!("max(0,max({}-Y-0.5,Y+0.5-{}))", t - y, d - y);
                        // Only evaluate the static alpha plane once. alphamerge repeats it.
                        format!(
                            "[soft{i}];nullsrc=s={w}x{h},trim=end_frame=1,format=gray,geq=lum='127.5*(1+cos(PI*min(1,hypot({dx},{dy})/{pad})))'[mask{i}];[soft{i}][mask{i}]alphamerge"
                        )
                    } else {
                        String::new()
                    };
                    chain += &format!(
                        ";[{cur}]split=2[base{i}][roi{i}];[roi{i}]crop={w}:{h}:{x}:{y},\
                         {blur}{mask}[patch{i}];\
                         [base{i}][patch{i}]overlay=x={x}:y={y}:enable='{active}':eof_action=pass[blurred{i}]"
                    );
                    cur = format!("blurred{i}");
                }
                VideoTrack::Banner(k) => {
                    let bn = &self.banners[k];
                    let Some(Some(img)) = banner_imgs.get(k) else {
                        continue;
                    };
                    // медиа, которое начинается внутри вырезанного куска, вырезано вместе с ним
                    if bn.t >= span || self.cut_inside(bn.t) {
                        continue;
                    }
                    let bw = even(bn.w * ow as f64);
                    let bh = even(bw as f64 / bn.aspect.max(0.01));
                    let x = (bn.x * ow as f64 - bw as f64 / 2.0) as i64;
                    let y = (bn.y * oh as f64 - bh as f64 / 2.0) as i64;
                    let t0 = self.cm(bn.t) + self.shift(k);
                    let t1 = t0 + bn.d;
                    let idx = 1 + count_inputs(&inputs);
                    let anim = bn.anim.as_str();
                    // «Выскакивает» у картинки — заранее посчитанные кадры: масштаб по времени ffmpeg в scale не берёт
                    let pop = anim == "Выскакивает" && !bn.video;
                    let same_out = bn.out != "Растворяется" && bn.out != "Без анимации";
                    let pop_list = if pop {
                        Self::pop_frames(work, k, img, bw as u32, bh, bn.d, same_out)
                    } else {
                        None
                    };
                    if bn.video {
                        if let Some(decoder) = ff::webm_decoder(&bn.path) {
                            inputs.extend(["-c:v".into(), decoder.into()]);
                        }
                        inputs.extend([
                            "-t".into(),
                            format!("{:.6}", bn.d + 0.1),
                            "-i".into(),
                            bn.path.clone(),
                        ]);
                    } else if let Some(list) = &pop_list {
                        inputs.extend([
                            "-f".into(),
                            "concat".into(),
                            "-safe".into(),
                            "0".into(),
                            "-i".into(),
                            list.to_string_lossy().into(),
                        ]);
                    } else {
                        inputs.extend([
                            "-loop".into(),
                            "1".into(),
                            "-framerate".into(),
                            "30".into(),
                            "-t".into(),
                            format!("{:.2}", bn.d),
                            "-i".into(),
                            img.clone(),
                        ]);
                    }
                    // звук видео-баннера идёт со своей секунды и со своей громкостью
                    // файл баннера могли заменить другим с тем же именем, поэтому звук проверяется ещё раз перед сборкой
                    if bn.video && bn.sound && bn.vol > 0.01 {
                        let needed = bn.d.min((total - t0).max(0.));
                        let end = if bn.max > 0. { needed.min(bn.max) } else { needed };
                        audio_source::require(&bn.path, end, crate::t("видеовставки"), studio.stop)?;
                        chain += &format!(
                            ";[{idx}:a]atrim=0:{:.2},asetpts=PTS-STARTPTS,adelay={}:all=1,volume={:.2}[ba{k}]",
                            bn.d,
                            (t0 * 1000.0).round() as u64,
                            bn.vol.clamp(0.0, 2.0)
                        );
                        bsound.push(format!("[ba{k}]"));
                    }
                    // баннер начинается на своей секунде, появляется за SLIDE секунд выбранной анимацией,
                    // а в конце уходит: так же, как появился, растворяясь или сразу
                    let lin_in = format!("min(1,max(0,(t-{t0:.9})/{SLIDE}))");
                    let lin = if same_out {
                        format!("min({lin_in},min(1,max(0,({t1:.9}-t)/{SLIDE})))")
                    } else {
                        lin_in
                    };
                    let out = format!("(1-pow(1-{lin},3))");
                    let (xe, ye) = match anim {
                        "Выезжает сверху" => {
                            (format!("{x}"), format!("{y}-({y}+{bh})*(1-{out})"))
                        }
                        "Выезжает сбоку" => {
                            (format!("{x}+({ow}-{x})*(1-{out})"), format!("{y}"))
                        }
                        "Проявляется" | "Выскакивает" | "Без анимации" => {
                            (format!("{x}"), format!("{y}"))
                        }
                        _ => (format!("{x}"), format!("{y}+({oh}-{y})*(1-{out})")),
                    };
                    let slide = (
                        anim == "Выезжает сбоку",
                        matches!(anim, "Выезжает сверху" | "Выезжает снизу"),
                        out.as_str(),
                    );
                    let (xe, ye) = self.studio.banner_expr(k, t0, (ow, oh), xe, ye, slide);
                    let fades_in = anim == "Проявляется" || (anim == "Выскакивает" && pop_list.is_none());
                    let mut fade = if fades_in {
                        format!(",fade=t=in:st={t0:.9}:d={SLIDE}:alpha=1")
                    } else {
                        String::new()
                    };
                    if bn.out == "Растворяется" || (same_out && fades_in) {
                        fade += &format!(",fade=t=out:st={:.2}:d={SLIDE}:alpha=1", (t1 - SLIDE).max(t0));
                    }
                    // Размываем уже собранный нижний план, пока идёт этот баннер.
                    // Интервал [t0,t1) общий с overlay, включая смежные остановки.
                    let active = format!("gte(t,{t0:.9}-0.0000001)*lt(t,{t1:.9}-0.0000001)");
                    if bn.pause && bn.blur {
                        chain += &format!(
                            ";[{cur}]boxblur=luma_radius='min(26,min(w,h)/2)':luma_power=2:chroma_radius='min(13,min(cw,ch)/2)':chroma_power=2:enable='{active}'[fog{k}]"
                        );
                        cur = format!("fog{k}");
                    }
                    let key = bn.chroma.map(|c| c.filter(k)).unwrap_or_default();
                    let fps = if pop_list.is_some() { "fps=30," } else { "" };
                    chain += &format!(
                        ";[{idx}:v]{fps}scale={bw}:{bh},format=rgba,{key}settb=AVTB,setpts=PTS-STARTPTS+floor({t0:.9}/TB){fade}[bn{k}];[{cur}][bn{k}]overlay=x='{xe}':y='{ye}':eof_action=pass:eval=frame:enable='{active}'[l{k}]"
                    );
                    cur = format!("l{k}");
                }
                VideoTrack::Text(i) => {
                    let mut group = vec![i];
                    while let Some(&VideoTrack::Text(j)) = tracks.peek() {
                        group.push(j);
                        tracks.next();
                    }
                    if let Some(list) = self.text_frames(work, ow, oh, total, &late_all, &group)? {
                        let idx = 1 + count_inputs(&inputs);
                        inputs.extend([
                            "-f".into(),
                            "concat".into(),
                            "-safe".into(),
                            "0".into(),
                            "-i".into(),
                            list.to_string_lossy().into(),
                        ]);
                        chain += &format!(
                            ";[{idx}:v]fps={layer_fps},format=rgba[tx{i}];[{cur}][tx{i}]overlay=0:0:eof_action=pass:format=auto[tv{i}]"
                        );
                        cur = format!("tv{i}");
                    }
                }
                VideoTrack::Subs => {
                    // субтитры: готовые картинки одной дорожкой
                    if !self.subs.is_empty() {
                        if let Some(meter) = progress {
                            meter.begin(Stage::Captions);
                        }
                        let list = self.sub_frames(work, ow, total, &late_all, &|done, count| {
                            studio::check(studio.stop)?;
                            if let Some(meter) = progress {
                                meter.frames(done, count);
                            }
                            Ok(())
                        })?;
                        if let Some(meter) = progress {
                            meter.begin(if self.studio.privacy.areas.is_empty() {
                                Stage::Prepare
                            } else {
                                Stage::Assemble
                            });
                        }
                        if let Some(list) = list {
                            let sh = self.sub_strip_h(ow) as i64;
                            let sy =
                                ((self.sub.y * oh as f64) as i64 - sh / 2).clamp(0, (oh as i64 - sh).max(0));
                            let idx = 1 + count_inputs(&inputs);
                            inputs.extend([
                                "-f".into(),
                                "concat".into(),
                                "-safe".into(),
                                "0".into(),
                                "-i".into(),
                                list.to_string_lossy().into(),
                            ]);
                            chain += &format!(
                                ";[{idx}:v]fps={layer_fps},format=rgba[sbt];[{cur}][sbt]overlay=0:{sy}:eof_action=pass:format=auto[sv]"
                            );
                            cur = "sv".into();
                        }
                    }
                }
            }
        }
        if !bsound.is_empty() {
            let primary = self.has_audio.then_some(amap.as_str());
            audio_source::mix(&mut chain, primary, &bsound, total, self.has_audio, "[amx]");
            amap = "[amx]".into();
        }
        // своё аудио: идёт по кругу до конца клипа, начинается со своей секунды, подмешивается к звуку клипа
        if let Some((m, at, end)) = self.music_window(total, &pauses) {
            audio_source::require(
                &m.path,
                m.required_end(end - at),
                crate::t("добавленной дорожки"),
                studio.stop,
            )?;
            let idx = 1 + count_inputs(&inputs);
            if m.repeat {
                inputs.extend([
                    "-stream_loop".into(),
                    "-1".into(),
                    "-t".into(),
                    format!("{:.6}", m.from.max(0.) + end - at + 0.1),
                ]);
            }
            inputs.extend(["-i".into(), m.path.clone()]);
            chain += &format!(
                ";[{idx}:a]atrim=start={:.2},asetpts=PTS-STARTPTS,volume={:.2},adelay={}:all=1,atrim=0:{end:.2}[mus]",
                m.from.max(0.0),
                m.vol.clamp(0.0, 3.0),
                (at * 1000.0).round() as u64
            );
            let primary = (self.has_audio || amap != "0:a?").then_some(amap.as_str());
            audio_source::mix(&mut chain, primary, &["[mus]".into()], total, true, "[amu]");
            amap = "[amu]".into();
        }
        studio.privacy(self, total, &mut chain, &mut inputs, &mut cur)?;
        let retimed = (self.speed - 1.0).abs() > 0.001;
        if retimed {
            // Use an integral number of ticks per 30/60 fps sample. A microsecond
            // clock rounds the same cue in opposite directions on successive frames.
            let tb = if timed_text { "1/300000" } else { "AVTB" };
            chain += &format!(
                ";[{cur}]settb={tb},setpts=(PTS-STARTPTS)/{:.4}[speedv]",
                self.speed
            );
            cur = "speedv".into();
            let aud = if amap == "0:a?" {
                self.has_audio.then_some("[0:a]")
            } else {
                Some(amap.as_str())
            };
            if let Some(aud) = aud {
                chain += &format!(";{aud}{}[speeda]", ff::tempo_filter(self.speed));
                amap = "[speeda]".into();
            }
        }
        // Align the output grid to the clip clock. Otherwise a fractional
        // source frame after -ss can shift an entire recovered section.
        // Use the last composed sample at or before the playhead, not the next cue.
        let rounding = if timed_text && retimed { ":round=up" } else { "" };
        chain += &format!(";[{cur}]fps=30:start_time=0{rounding},format=yuv420p[v]");
        // Здесь уже собраны все ветки, включая музыку, ускорение и цензуру.
        // Выбор относится только к исходному файлу, индекс 0.
        if let Some(track) = self.audio_track.filter(|_| self.has_audio) {
            chain = chain.replace("[0:a]", &format!("[0:a:{track}]"));
            if amap == "0:a?" {
                amap = format!("0:a:{track}");
            }
        }
        if self.has_audio && self.improve_audio {
            let input = self
                .audio_track
                .map_or_else(|| "[0:a]".to_string(), |t| format!("[0:a:{t}]"));
            if chain.contains(&input) {
                chain = format!(
                    "{input}{}[cleanvoice];{}",
                    audio_tools::ENHANCE,
                    chain.replace(&input, "[cleanvoice]")
                );
            } else {
                chain += &format!(";{input}{}[cleanvoice]", audio_tools::ENHANCE);
                amap = "[cleanvoice]".into();
            }
        }
        self.studio_audio(&mut chain, &mut amap)?;
        Ok((chain, inputs, amap))
    }
}
