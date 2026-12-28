//! Дымовая завеса для переходов: клубы закрывают место, под ними меняется экран, и дым
//! расходится уже над новым. Живёт в своём потоке ровно один переход. Дым здесь рисуется, а не
//! моделируется, как в `smoke`: завеса обязана закрыть всё к сроку, а настоящий дым не обязан.

use crate::paint::{self, Scene};
use crate::smoke::noise;
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Что закрыть, всё в точках экрана.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    /// Где рисовать: x, y, ширина, высота.
    pub area: [f32; 4],
    /// Что обязано скрыться целиком; дальше дым сходит на нет за `soft` точек.
    pub solid: [f32; 4],
    pub soft: f32,
    /// Откуда идёт дым.
    pub from: [f32; 2],
}

/// Цвета 0…255: фон под дымом, тёмный и освещённый дым.
pub type Look = [[f32; 3]; 3];

/// Окно и поток договариваются через эти флажки.
#[derive(Default)]
pub struct Signals {
    /// Окно сменило экран под завесой: можно расходиться. Снят посреди расхождения — закрыть снова.
    pub swapped: AtomicBool,
    /// Окно ещё не показало прошлый кадр: следующий ему не нужен.
    busy: AtomicBool,
    stopped: AtomicBool,
}

pub enum Step {
    Frame(SharedPixelBuffer<Rgba8Pixel>),
    /// Кадр, под которым ничего не видно: пора менять экран.
    Covered(SharedPixelBuffer<Rgba8Pixel>),
    Done,
}

/// Клеток по длинной стороне: дым мягкий, до точек его дотягивает `paint`.
const LONG: f32 = 440.0;
/// Во сколько раз реже считаются завитки, гнущие дым.
const COARSE: usize = 4;

pub struct Veil {
    spot: Spot,
    look: Look,
    w: usize,
    h: usize,
    /// Точек экрана в клетке.
    cell: f32,
    /// Единица рисунка дыма в точках экрана: клубы одного размера в любом окне.
    unit: f32,
    far: f32,
    bend: Vec<[f32; 2]>,
    /// Густота дыма и крупный шум для рваных краёв.
    body: Vec<[f32; 2]>,
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Шум в несколько слоёв, около 0…1 со средним 0,5.
fn fbm(mut x: f32, mut y: f32, layers: usize) -> f32 {
    let (mut sum, mut k, mut all) = (0.0, 0.5, 0.0);
    for _ in 0..layers {
        sum += noise(x, y) * k;
        all += k;
        k *= 0.5;
        // Поворот между слоями прячет решётку шума.
        (x, y) = (1.62 * x + 1.21 * y + 11.7, -1.21 * x + 1.62 * y + 5.3);
    }
    sum / all
}

impl Veil {
    /// `scale` — точек экрана в логической: клубы не мельчают на плотных экранах.
    pub fn new(spot: Spot, look: Look, scale: f32) -> Veil {
        let [_, _, aw, ah] = spot.area;
        let cell = (aw.max(ah) / LONG).max(1.0);
        let (w, h) = (((aw / cell).ceil() as usize).max(8), ((ah / cell).ceil() as usize).max(8));
        let [x, y, ..] = spot.area;
        let far = [(x, y), (x + aw, y), (x, y + ah), (x + aw, y + ah)]
            .map(|(cx, cy)| (cx - spot.from[0]).hypot(cy - spot.from[1]))
            .into_iter()
            .fold(1.0, f32::max);
        Veil { spot, look, w, h, cell, unit: 210.0 * scale, far, bend: vec![[0.0; 2]; (w / COARSE + 2) * (h / COARSE + 2)], body: vec![[0.0; 2]; w * h] }
    }

    /// Кадр: `t` — секунды перехода, `c` — насколько закрыто, 0…1. Закрывает волной от `from`
    /// (`rise`), расходится прядями.
    pub fn draw(&mut self, t: f32, c: f32, rise: bool, out: &mut Vec<[f32; 4]>) {
        let Veil { spot, look: [back, deep, lit], w, h, cell, unit, far, .. } = *self;
        let [ax, ay, ..] = spot.area;
        let [sx, sy, sw, sh] = spot.solid;
        out.resize(w * h, [0.0; 4]);
        // Клубы разлетаются от источника: рисунок растягивается вокруг него и плывёт вверх.
        let grow = 1.0 / (1.0 + 0.55 * t);
        let at = move |x: f32, y: f32| {
            let (px, py) = (ax + (x + 0.5) * cell, ay + (y + 0.5) * cell);
            let (dx, dy) = (px - spot.from[0], py - spot.from[1]);
            (px, py, dx, dy, dx * grow / unit, dy * grow / unit + t * 0.35)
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
                let (u, v) = (b(0), b(1));
                *o = [smooth(0.18, 0.82, fbm(x * 1.5 + u, y * 1.5 + v, 4)), smooth(-0.9, 0.9, u + v)];
            }
        });
        let body = &self.body;
        paint::rows(out, w, |j, row| {
            for (i, o) in row.iter_mut().enumerate() {
                let [n, ragged] = body[j * w + i];
                let (px, py, dx, dy, ..) = at(i as f32, j as f32);
                let r = dx.hypot(dy);
                // Край завесы рваный: где дым гуще, она впереди.
                let hide = if rise {
                    smooth(0.0, 0.34, c * 1.62 - 0.8 * r / far - 0.46 * (1.0 - n))
                } else {
                    // Пряди держатся дольше просветов и под конец тают все вместе.
                    smooth(0.0, 0.42, c * 1.44 - 1.02 * (1.0 - n)) * smooth(0.0, 0.3, c)
                };
                // За пределами закрываемого дым редеет, тоже неровно.
                let out_x = (sx - px).max(px - sx - sw).max(0.0);
                let out_y = (sy - py).max(py - sy - sh).max(0.0);
                let start = spot.soft * (0.5 * ragged + 0.12 * n);
                let a = hide * (1.0 - smooth(start, start + 0.38 * spot.soft, out_x.hypot(out_y)));
                // Свет идёт из источника: обращённые к нему склоны клубов светлее.
                let g = |x: usize, y: usize| body[y * w + x][0];
                let slope = [g((i + 2).min(w - 1), j) - g(i.saturating_sub(2), j), g(i, (j + 2).min(h - 1)) - g(i, j.saturating_sub(2))];
                let l = (0.42 + 0.36 * n - 1.5 * (slope[0] * dx + slope[1] * dy) / (r + 60.0)).clamp(0.0, 1.0);
                let thick = 0.64 * smooth(0.08, 1.0, n);
                let color = |k: usize| (back[k] + (deep[k] + (lit[k] - deep[k]) * l - back[k]) * thick) * a;
                *o = [color(0), color(1), color(2), a * 255.0];
            }
        });
    }
}

/// Кадр завесы в точках экрана. На очень больших экранах — вдвое мельче, окно растянет само.
pub fn frame(cells: &[[f32; 4]], v: &Veil) -> SharedPixelBuffer<Rgba8Pixel> {
    let [_, _, w, h] = v.spot.area;
    let k = if w * h > 2_600_000.0 { 0.5 } else { 1.0 };
    let place = [0.0, 0.0, v.w as f32 * v.cell * k, v.h as f32 * v.cell * k];
    paint::compose(cells, v.w, place, &Scene { size: [(w * k).round() as usize, (h * k).round() as usize], back: None, dark: [0.0; 2] })
}

/// Провести переход: закрыть за `close` секунд, дождаться смены экрана, разойтись за `open`.
/// `show` возвращает занятость окна, когда кадр показан.
pub fn spawn(mut veil: Veil, [close, open]: [f32; 2], signals: Arc<Signals>, show: impl Fn(Step) + Send + 'static) {
    std::thread::spawn(move || {
        let mut cells = Vec::new();
        let (mut t, mut c, mut rise) = (0.0, 0.0f32, true);
        let mut last = Instant::now();
        // Первый кадр сразу: на нажатие должно быть видно ответ.
        let mut dt = 0.016;
        loop {
            t += dt;
            if signals.stopped.load(Relaxed) {
                return;
            }
            let swapped = signals.swapped.load(Relaxed);
            c = if swapped { c - dt / open } else { c + dt / close };
            if swapped && c <= 0.0 {
                show(Step::Done);
                return;
            }
            let covered = !swapped && c >= 1.0;
            c = c.min(1.0);
            // Глухой дым на экране не задерживается: просветы открываются сразу.
            let eased = 1.0 - (1.0 - c).powf(if rise { 1.25 } else { 0.7 });
            if covered || !signals.busy.swap(true, Relaxed) {
                veil.draw(t, eased, rise, &mut cells);
                let px = frame(&cells, &veil);
                show(if covered { Step::Covered(px) } else { Step::Frame(px) });
            }
            if covered {
                rise = false;
                // Окно занято: ждём, но не вечно — завеса не должна остаться навсегда.
                let since = Instant::now();
                while !signals.swapped.load(Relaxed) {
                    if since.elapsed() > Duration::from_secs(3) {
                        show(Step::Done);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                last = Instant::now();
            }
            let spent = last.elapsed();
            std::thread::sleep(Duration::from_millis(16).saturating_sub(spent).max(Duration::from_millis(1)));
            // На слабом процессоре переход идёт дольше, а не рывком.
            dt = last.elapsed().as_secs_f32().min(0.06);
            last = Instant::now();
        }
    });
}

impl Signals {
    pub fn shown(&self) {
        self.busy.store(false, Relaxed);
    }

    /// Завеса больше не нужна: поток уходит без последнего слова.
    pub fn stop(&self) {
        self.stopped.store(true, Relaxed);
        self.swapped.store(true, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Look = [[60.0, 40.0, 40.0], [90.0; 3], [200.0; 3]];

    #[test]
    fn hides_everything_and_leaves_nothing() {
        let window = [0.0, 0.0, 1280.0, 800.0];
        let cover = Spot { area: [300.0, 0.0, 700.0, 700.0], solid: [440.0, 140.0, 400.0, 400.0], soft: 130.0, from: [640.0, 340.0] };
        for (spot, whole) in [(Spot { area: window, solid: window, soft: 1.0, from: [1000.0, 600.0] }, true), (cover, false)] {
            let mut v = Veil::new(spot, LOOK, 1.0);
            let mut out = Vec::new();
            for rise in [true, false] {
                for t in [0.1, 0.4, 1.0] {
                    v.draw(t, 1.0, rise, &mut out);
                    for (i, p) in out.iter().enumerate() {
                        let (x, y) = (spot.area[0] + (i % v.w) as f32 * v.cell, spot.area[1] + (i / v.w) as f32 * v.cell);
                        let [sx, sy, sw, sh] = spot.solid;
                        if x > sx && y > sy && x < sx + sw - v.cell && y < sy + sh - v.cell {
                            assert!(p[3] > 254.0, "просвет в {x}, {y}: {}", p[3]);
                        }
                    }
                    // Своих границ у завесы не видно: к краям она сходит на нет.
                    let edge = out.iter().enumerate().filter(|(i, _)| i % v.w == 0 || i % v.w == v.w - 1 || i / v.w == v.h - 1);
                    assert!(whole || edge.map(|(_, p)| p[3]).fold(0.0, f32::max) < 1.0, "обрезанный край");
                    v.draw(t, 0.0, rise, &mut out);
                    assert!(out.iter().all(|p| p[3] < 1.0), "дым остался");
                }
            }
        }
    }

    #[test]
    fn a_transition_swaps_once_and_ends() {
        let area = [0.0, 0.0, 200.0, 120.0];
        let signals = Arc::new(Signals::default());
        let (tx, rx) = std::sync::mpsc::channel();
        let s = signals.clone();
        spawn(Veil::new(Spot { area, solid: area, soft: 1.0, from: [100.0, 60.0] }, LOOK, 1.0), [0.1, 0.1], signals, move |step| {
            tx.send(match step {
                Step::Frame(_) => { s.shown(); 0 }
                Step::Covered(p) => {
                    assert!(p.as_slice().iter().all(|p| p.a >= 254));
                    s.shown();
                    s.swapped.store(true, Relaxed);
                    1
                }
                Step::Done => 2,
            })
            .unwrap();
        });
        let steps: Vec<i32> = rx.iter().collect();
        assert_eq!(steps.iter().filter(|s| **s == 1).count(), 1);
        assert_eq!((steps.last(), steps.iter().filter(|s| **s == 2).count()), (Some(&2), 1));
        assert!(steps.len() > 5, "{steps:?}");
    }
}
