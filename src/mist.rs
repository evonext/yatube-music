//! Переходы через туман и клубы: старый экран заволакивает, под этим он меняется на новый, и
//! пелена расходится. Рисунок считается на редкой сетке, до точек экрана его тянет `paint` —
//! здесь, в потоках: само окно рисует один поток, и сглаженное растягивание стоит ему вдесятеро
//! дороже, чем готовый кадр точка в точку.

use crate::gust::{Pixels, Pool, Signals};
use crate::paint;
use crate::smoke::noise;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// Экран запотевает, как стекло, и проясняется уже новым.
    Fog,
    /// Плотные клубы закрывают всё и расходятся прядями.
    Clouds,
}

pub enum Step {
    /// Кадр и непрозрачен ли он.
    Frame(Pixels, bool),
    /// Старого экрана больше не видно: нужен снимок нового.
    Ready,
    Done,
}

pub struct Mist {
    look: Look,
    old: Pixels,
    cell: f32,
    w: usize,
    h: usize,
    /// Старый и новый экран, размытые до сетки, 0…255.
    was: Vec<[f32; 3]>,
    now: Vec<[f32; 3]>,
    /// Фон под клубами, тёмный и освещённый дым.
    ink: [[f32; 3]; 3],
    from: [f32; 2],
    seed: [f32; 2],
    unit: f32,
    far: f32,
    bend: Vec<[f32; 2]>,
    body: Vec<f32>,
    /// Готовая пелена: цвет, умноженный на густоту, и густота, 0…255.
    cells: Vec<[f32; 4]>,
}

const COARSE: usize = 4;

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn fbm(mut x: f32, mut y: f32, layers: usize) -> f32 {
    let (mut sum, mut k, mut all) = (0.0, 0.5, 0.0);
    for _ in 0..layers {
        sum += noise(x, y) * k;
        all += k;
        k *= 0.5;
        (x, y) = (1.62 * x + 1.21 * y + 11.7, -1.21 * x + 1.62 * y + 5.3);
    }
    sum / all
}

/// Снимок, размытый до сетки.
fn blur(pic: &Pixels, w: usize, h: usize, cell: f32) -> Vec<[f32; 3]> {
    let (pw, ph, src) = (pic.width() as usize, pic.height() as usize, pic.as_slice());
    let mut out = vec![[0.0; 3]; w * h];
    paint::rows(&mut out, w, |j, row| {
        let (y0, y1) = ((j as f32 * cell) as usize, ((j + 1) as f32 * cell) as usize);
        for (i, o) in row.iter_mut().enumerate() {
            let (x0, x1) = ((i as f32 * cell) as usize, ((i + 1) as f32 * cell) as usize);
            let (mut s, mut n) = ([0u32; 3], 0u32);
            // Каждая вторая строка: на глаз то же, а читать вдвое меньше.
            for y in (y0..y1.max(y0 + 1)).step_by(2) {
                let line = &src[y.min(ph - 1) * pw..][..pw];
                for p in &line[x0.min(pw - 1)..x1.clamp(x0.min(pw - 1) + 1, pw)] {
                    s = [s[0] + p.r as u32, s[1] + p.g as u32, s[2] + p.b as u32];
                    n += 1;
                }
            }
            *o = s.map(|v| v as f32 / n as f32);
        }
    });
    // Сглаживание туда и обратно: ширина не влияет на цену.
    const S: f32 = 0.66;
    for row in out.chunks_mut(w) {
        for x in 1..w { for k in 0..3 { row[x][k] += (row[x - 1][k] - row[x][k]) * S; } }
        for x in (0..w - 1).rev() { for k in 0..3 { row[x][k] += (row[x + 1][k] - row[x][k]) * S; } }
    }
    for i in w..w * h { for k in 0..3 { out[i][k] += (out[i - w][k] - out[i][k]) * S; } }
    for i in (0..w * (h - 1)).rev() { for k in 0..3 { out[i][k] += (out[i + w][k] - out[i][k]) * S; } }
    out
}

impl Mist {
    /// `from` — откуда идут клубы, в точках экрана; `ink` — цвета 0…255; `scale` — точек экрана
    /// в логической.
    pub fn new(look: Look, old: Pixels, from: [f32; 2], ink: [[f32; 3]; 3], scale: f32, seed: u32) -> Mist {
        let (pw, ph) = (old.width() as f32, old.height() as f32);
        let cell = (pw / if look == Look::Fog { 200.0 } else { 400.0 }).max(2.0);
        let (w, h) = (((pw / cell).ceil() as usize).max(8), ((ph / cell).ceil() as usize).max(8));
        let was = if look == Look::Fog { blur(&old, w, h, cell) } else { Vec::new() };
        let far = [(0.0, 0.0), (pw, 0.0), (0.0, ph), (pw, ph)].map(|(x, y)| (x - from[0]).hypot(y - from[1])).into_iter().fold(1.0, f32::max);
        Mist {
            look,
            old,
            cell,
            w,
            h,
            was,
            now: Vec::new(),
            ink,
            from,
            seed: [(seed % 7919) as f32 * 0.37, (seed / 7919 % 7919) as f32 * 0.41],
            unit: 210.0 * scale,
            far,
            bend: vec![[0.0; 2]; (w / COARSE + 2) * (h / COARSE + 2)],
            body: vec![0.0; w * h],
            cells: vec![[0.0; 4]; w * h],
        }
    }

    /// Новый экран: туман проясняется уже в его цвета.
    pub fn arrive(&mut self, new: &Pixels) {
        if self.look == Look::Fog && (new.width(), new.height()) == (self.old.width(), self.old.height()) {
            self.now = blur(new, self.w, self.h, self.cell);
        }
    }

    /// Пелена в момент `t`: `hide` — насколько закрыто, `turn` — насколько она уже в цветах
    /// нового экрана, `rise` — сгущается или расходится.
    pub fn shape(&mut self, t: f32, hide: f32, turn: f32, rise: bool) {
        match self.look {
            Look::Fog => self.fog(t, hide, turn),
            Look::Clouds => self.clouds(t, hide, rise),
        }
    }

    fn fog(&mut self, t: f32, hide: f32, turn: f32) {
        let Mist { w, cell, seed, unit, ink: [_, _, lit], .. } = *self;
        let (was, now) = (&self.was, if self.now.is_empty() { &self.was } else { &self.now });
        let k = cell / unit;
        paint::rows(&mut self.cells, w, |j, row| {
            for (i, o) in row.iter_mut().enumerate() {
                let (x, y) = (i as f32 * k + seed[0], j as f32 * k + seed[1]);
                // Две волны тумана плывут навстречу: рисунок всё время меняется.
                let n = 0.5 * (fbm(x * 0.8 + t * 0.9, y * 0.8 - t * 0.25, 3) + fbm(x * 1.3 - t * 0.7, y * 1.3 + 7.7, 3));
                let n = smooth(0.25, 0.75, n);
                let a = smooth(0.0, 0.55, hide * 1.45 - 0.9 * (1.0 - n)) * 255.0;
                let thick = 0.1 + 0.34 * n;
                let (p, q) = (was[j * w + i], now[j * w + i]);
                let c = |k: usize| {
                    let c = p[k] + (q[k] - p[k]) * turn;
                    (c + (lit[k] - c) * thick) * a / 255.0
                };
                *o = [c(0), c(1), c(2), a];
            }
        });
    }

    fn clouds(&mut self, t: f32, c: f32, rise: bool) {
        let Mist { w, h, cell, unit, far, from, seed, ink: [back, deep, lit], .. } = *self;
        // Клубы разлетаются от источника: рисунок растягивается вокруг него и плывёт вверх.
        let grow = 1.0 / (1.0 + 0.55 * t);
        let at = move |x: f32, y: f32| {
            let (dx, dy) = ((x + 0.5) * cell - from[0], (y + 0.5) * cell - from[1]);
            (dx, dy, dx * grow / unit + seed[0], dy * grow / unit + t * 0.35 + seed[1])
        };
        let bw = w / COARSE + 2;
        paint::rows(&mut self.bend, bw, |j, row| {
            for (i, b) in row.iter_mut().enumerate() {
                let (.., x, y) = at((i * COARSE) as f32, (j * COARSE) as f32);
                let (a1, a2) = (fbm(x + t * 0.25, y, 2) - 0.5, fbm(x + 5.2, y + 1.3 - t * 0.2, 2) - 0.5);
                let (x, y) = (x + 2.6 * a1, y + 2.6 * a2);
                *b = [3.0 * (fbm(x + 1.7, y + 9.2 + t * 0.3, 3) - 0.5), 3.0 * (fbm(x + 8.3 - t * 0.2, y + 2.8, 3) - 0.5)];
            }
        });
        let bend = &self.bend;
        paint::rows(&mut self.body, w, |j, row| {
            let (fy, ty) = (j / COARSE, (j % COARSE) as f32 / COARSE as f32);
            for (i, o) in row.iter_mut().enumerate() {
                let (fx, tx) = (i / COARSE, (i % COARSE) as f32 / COARSE as f32);
                let b = |k: usize| {
                    let g = |x: usize, y: usize| bend[y * bw + x][k];
                    let (a, b) = (g(fx, fy) + (g(fx + 1, fy) - g(fx, fy)) * tx, g(fx, fy + 1) + (g(fx + 1, fy + 1) - g(fx, fy + 1)) * tx);
                    a + (b - a) * ty
                };
                let (.., x, y) = at(i as f32, j as f32);
                *o = smooth(0.18, 0.82, fbm(x * 1.5 + b(0), y * 1.5 + b(1), 4));
            }
        });
        let body = &self.body;
        paint::rows(&mut self.cells, w, |j, row| {
            for (i, o) in row.iter_mut().enumerate() {
                let n = body[j * w + i];
                let (dx, dy, ..) = at(i as f32, j as f32);
                let r = dx.hypot(dy);
                let a = if rise {
                    smooth(0.0, 0.34, c * 1.62 - 0.8 * r / far - 0.46 * (1.0 - n))
                } else {
                    // Пряди держатся дольше просветов и под конец тают все вместе.
                    smooth(0.0, 0.42, c * 1.44 - 1.02 * (1.0 - n)) * smooth(0.0, 0.3, c)
                };
                // Свет идёт из источника: обращённые к нему склоны клубов светлее.
                let g = |x: usize, y: usize| body[y * w + x];
                let slope = [g((i + 2).min(w - 1), j) - g(i.saturating_sub(2), j), g(i, (j + 2).min(h - 1)) - g(i, j.saturating_sub(2))];
                let l = (0.42 + 0.36 * n - 1.5 * (slope[0] * dx + slope[1] * dy) / (r + 60.0)).clamp(0.0, 1.0);
                let thick = 0.64 * smooth(0.08, 1.0, n);
                let c = |k: usize| (back[k] + (deep[k] + (lit[k] - deep[k]) * l - back[k]) * thick) * a;
                *o = [c(0), c(1), c(2), a * 255.0];
            }
        });
    }

    /// Кадр в точках экрана. `over` — поверх старого экрана, иначе прозрачный. Пелена мягкая,
    /// поэтому на больших экранах считается квадратиками 2×2; снимок под ней остаётся чётким.
    pub fn draw(&self, out: &mut Pixels, over: bool) {
        let Mist { w, h, cell, .. } = *self;
        let (pw, cells, old) = (self.old.width() as usize, &self.cells, self.old.as_bytes());
        let z = if pw * self.old.height() as usize > 1_700_000 { 2 } else { 1 };
        let at = |x: usize, n: usize| {
            let c = ((x * z) as f32 + 0.5 * z as f32) / cell - 0.5;
            let c = c.clamp(0.0, n as f32 - 1.001);
            (c as usize, c - c as usize as f32)
        };
        // Отрезки между клетками: клетка, сколько на нём квадратиков, где первый и как часто они.
        // Дальше на квадратик — одно сложение целых, в них 16 бит после запятой.
        const ONE: f32 = 65_536.0;
        let nw = pw.div_ceil(z);
        let mut spans: Vec<(usize, usize, f32)> = Vec::with_capacity(w);
        for x in 0..nw {
            let (ix, tx) = at(x, w);
            match spans.last_mut() {
                Some(s) if s.0 == ix => s.1 += 1,
                _ => spans.push((ix, 1, tx)),
            }
        }
        // За крайними клетками цвет не меняется.
        let first_flat = (0..nw).take_while(|&x| ((x * z) as f32 + 0.5 * z as f32) / cell < 0.5).count();
        let last_flat = (0..nw).rev().take_while(|&x| ((x * z) as f32 + 0.5 * z as f32) / cell - 0.5 > w as f32 - 1.001).count();
        const N: usize = paint::GRAIN;
        let grain: Vec<i32> = paint::grain().iter().step_by(4).map(|g| ((g + 0.5).clamp(0.0, 0.999) * ONE) as i32).collect();
        paint::bands(out.make_mut_bytes(), pw * 4, |first, band| {
            let mut line = vec![[0.0f32; 4]; w];
            // Строка пелены и сколько старого экрана сквозь неё видно, 0…256: по числу на байт
            // кадра, целые. Так на точку уходят доли наносекунды.
            let (mut haze, mut keep) = (vec![0u16; pw * 4], vec![0u16; pw * 4]);
            let mut done = usize::MAX;
            for (n, y) in (first..first + band.len() / (pw * 4)).enumerate() {
                let (above, row) = band[..(n + 1) * pw * 4].split_at_mut(n * pw * 4);
                if std::mem::replace(&mut done, y / z) != y / z {
                    let (iy, ty) = at(y / z, h);
                    let (a, b) = (&cells[iy * w..][..w], &cells[(iy + 1) * w..][..w]);
                    for (o, (a, b)) in line.iter_mut().zip(a.iter().zip(b)) {
                        *o = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * ty);
                    }
                    let grain = &grain[y / z % N * N..][..N];
                    let mut out = haze.chunks_mut(4 * z).zip(keep.chunks_mut(4 * z)).enumerate();
                    for &(ix, n, tx) in &spans {
                        let (a, b) = (&line[ix], &line[ix + 1]);
                        let d = z as f32 / cell;
                        let mut c: [i32; 4] = std::array::from_fn(|k| ((a[k] + (b[k] - a[k]) * tx) * ONE) as i32);
                        let step: [i32; 4] = std::array::from_fn(|k| ((b[k] - a[k]) * d * ONE) as i32);
                        for (x, (haze, keep)) in out.by_ref().take(n) {
                            let g = grain[x % N];
                            // Дрожание последнего бита прячет ступени; оно же округляет. Цвет не
                            // ярче прозрачности, иначе на стыках засветы.
                            let alpha = (c[3] + g).clamp(0, 0xFF_FFFF);
                            let p: [u16; 4] = std::array::from_fn(|k| ((c[k] + g).clamp(0, alpha) >> 16) as u16);
                            let k = 256 - ((alpha >> 16) + (alpha >> 23)) as u16;
                            for (h, u) in haze.chunks_exact_mut(4).zip(keep.chunks_exact_mut(4)) {
                                h.copy_from_slice(&p);
                                u.fill(k);
                            }
                            if x >= first_flat && x + 1 + last_flat < nw {
                                c = std::array::from_fn(|k| c[k] + step[k]);
                            }
                        }
                    }
                } else if !over {
                    row.copy_from_slice(&above[(n - 1) * pw * 4..]);
                    continue;
                }
                if over {
                    for (((o, h), k), p) in row.iter_mut().zip(&haze).zip(&keep).zip(&old[y * pw * 4..][..pw * 4]) {
                        *o = (h + ((*p as u16 * k) >> 8)).min(255) as u8;
                    }
                    for p in row.chunks_exact_mut(4) {
                        p[3] = 255;
                    }
                } else {
                    for (o, h) in row.iter_mut().zip(&haze) {
                        *o = *h as u8;
                    }
                }
            }
        });
    }
}

/// Провести переход в своём потоке: `close` секунд сгущается, `open` расходится.
pub fn spawn(make: impl FnOnce() -> Mist + Send + 'static, [close, open]: [f32; 2], signals: Arc<Signals>, show: impl Fn(Step) + Send + 'static) {
    std::thread::spawn(move || {
        let mut mist = make();
        let mut pool = Pool::new(mist.old.width(), mist.old.height());
        // Туман сначала перекрашивается в новый экран, клубам это не нужно.
        let turn = if mist.look == Look::Fog { 0.11 } else { 0.0 };
        let mut last = Instant::now();
        let (mut t, mut dt, mut back) = (0.0f32, 0.012f32, None::<f32>);
        loop {
            if signals.stop.load(Relaxed) {
                return;
            }
            t += dt;
            match back {
                None if t >= close => {
                    // Всё закрыто. Ждём, пока новый экран соберётся, и просим его снимок.
                    mist.shape(t, 1.0, 0.0, true);
                    let px = pool.take(|px| mist.draw(px, true));
                    show(Step::Frame(px, true));
                    let since = Instant::now();
                    while !signals.go.load(Relaxed) && !signals.stop.load(Relaxed) && since.elapsed() < Duration::from_secs(1) {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    let fog = mist.look == Look::Fog;
                    if fog {
                        show(Step::Ready);
                    }
                    let since = Instant::now();
                    let new = loop {
                        if let Some(new) = signals.fresh.lock().unwrap_or_else(|e| e.into_inner()).take() {
                            break Some(new);
                        }
                        if !fog || signals.stop.load(Relaxed) || since.elapsed() > Duration::from_millis(300) {
                            break None;
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    };
                    if let Some(new) = new {
                        mist.arrive(&new);
                    }
                    back = Some(0.0);
                    signals.busy.store(false, Relaxed);
                    last = Instant::now();
                }
                None => {
                    if !signals.busy.swap(true, Relaxed) {
                        let k = t / close;
                        mist.shape(t, k * (2.0 - k), 0.0, true);
                        show(Step::Frame(pool.take(|px| mist.draw(px, true)), true));
                    }
                }
                Some(s) => {
                    let s = s + dt;
                    back = Some(s);
                    if s >= turn + open {
                        show(Step::Done);
                        return;
                    }
                    if !signals.busy.swap(true, Relaxed) {
                        let k = 1.0 - ((s - turn) / open).clamp(0.0, 1.0);
                        mist.shape(t, k * k * (3.0 - 2.0 * k), if turn > 0.0 { smooth(0.0, turn, s) } else { 1.0 }, false);
                        show(Step::Frame(pool.take(|px| mist.draw(px, false)), false));
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(9).saturating_sub(last.elapsed()).max(Duration::from_millis(1)));
            dt = last.elapsed().as_secs_f32().min(0.05);
            last = Instant::now();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Rgba8Pixel;

    fn picture(w: u32, h: u32, k: usize) -> Pixels {
        let mut p = Pixels::new(w, h);
        for (i, p) in p.make_mut_slice().iter_mut().enumerate() {
            let v = if (i % w as usize / 37 + i / w as usize / 37) % 2 == k { 220 } else { 40 };
            *p = Rgba8Pixel { r: v, g: 90, b: 255 - v, a: 255 };
        }
        p
    }

    #[test]
    fn covers_the_old_screen_and_clears_to_the_new() {
        // И мелкое окно, и большое, где пелена считается квадратиками; нечётный размер.
        for (w, h) in [(641, 363), (1701, 1003)] {
            for look in [Look::Fog, Look::Clouds] {
                let old = picture(w, h, 0);
                let mut m = Mist::new(look, old.clone(), [w as f32, 50.0], [[60.0, 40.0, 70.0], [90.0; 3], [200.0; 3]], 1.0, 12_345);
                let mut out = Pixels::new(w, h);
                out.make_mut_slice().fill(Rgba8Pixel { r: 9, g: 9, b: 9, a: 9 });
                m.shape(0.0, 0.0, 0.0, true);
                m.draw(&mut out, true);
                let far = out.as_slice().iter().zip(old.as_slice()).map(|(a, b)| a.r.abs_diff(b.r).max(a.b.abs_diff(b.b))).max().unwrap();
                assert!(far <= 1 && out.as_slice().iter().all(|p| p.a == 255), "в начале старый экран как есть, а не {far}");
                m.arrive(&picture(w, h, 1));
                for rise in [true, false] {
                    m.shape(0.3, 1.0, 0.5, rise);
                    m.draw(&mut out, false);
                    assert!(out.as_slice().iter().all(|p| p.a >= 254), "под пеленой ничего не видно");
                }
                m.shape(0.5, 0.5, 1.0, false);
                m.draw(&mut out, false);
                assert!(out.as_slice().iter().all(|p| p.r.max(p.g).max(p.b) <= p.a), "засветы");
                m.shape(0.6, 0.0, 1.0, false);
                m.draw(&mut out, false);
                assert!(out.as_slice().iter().all(|p| p.a <= 1), "ничего не осталось");
            }
        }
    }

    #[test]
    fn a_transition_asks_for_the_new_screen_once_and_ends() {
        for look in [Look::Fog, Look::Clouds] {
            let signals = Arc::new(Signals::default());
            signals.go.store(true, Relaxed);
            let (tx, rx) = std::sync::mpsc::channel();
            let s = signals.clone();
            spawn(move || Mist::new(look, picture(200, 120, 0), [0.0, 0.0], [[60.0; 3]; 3], 1.0, 7), [0.06, 0.08], signals, move |step| {
                let _ = tx.send(match step {
                    Step::Frame(..) => { s.busy.store(false, Relaxed); 0 }
                    Step::Ready => { *s.fresh.lock().unwrap() = Some(picture(200, 120, 1)); 1 }
                    Step::Done => 2,
                });
            });
            let steps: Vec<i32> = rx.iter().collect();
            assert_eq!(steps.iter().filter(|s| **s == 1).count(), (look == Look::Fog) as usize);
            assert_eq!((steps.last(), steps.iter().filter(|s| **s == 2).count()), (Some(&2), 1));
        }
    }
}
