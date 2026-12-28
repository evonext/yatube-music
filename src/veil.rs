//! Переходы: кадр поверх окна, пока под ним меняется экран. Кадр собирается целиком, вместе со
//! старым и новым экраном, в рабочих потоках. Окно рисует один поток, и ему остаётся показать
//! готовую картинку: интерфейс под ней в это время не рисуется вовсе.
//! Сами эффекты — в `gust`, `clouds` и `burst`.

use crate::paint::{self, GRAIN};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// Клетка эффекта: дым (цвет, умноженный на густоту, 0…255), доля картинки, которую несёт,
/// доля неподвижной, на сколько точек экрана первую унесло (x, y) и густота дыма 0…1.
pub type Cell = [f32; 8];

/// Сетка эффекта: клеток в ширину и высоту, точек экрана в клетке и сколько точек сетки
/// вылезает за левый и верхний край.
#[derive(Clone, Copy)]
pub struct Grid {
    pub w: usize,
    pub h: usize,
    pub cell: f32,
    pub off: [f32; 2],
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    /// Ждёт нового экрана: старый уже закрыт или эффект без него не начать.
    Wait,
    Go,
    /// Новый экран на месте, поверх живого интерфейса тает остаток дыма.
    Tail,
    Over,
}

pub trait Act: Send {
    fn grid(&self) -> Grid;
    /// Появился снимок нового экрана.
    fn arrive(&mut self, _new: &Pixels) {}
    /// Прошло `dt` секунд.
    fn step(&mut self, dt: f32) -> Phase;
    fn cells(&self, out: &mut [Cell]);
    /// Что несёт дымом: новый экран или старый.
    fn moves_new(&self) -> bool {
        true
    }
}

pub enum Step {
    /// Кадр и закрывает ли он окно целиком.
    Frame(Pixels, bool),
    /// Нужен снимок нового экрана.
    Ready,
    Done,
}

/// Окно и поток договариваются через эти флажки.
#[derive(Default)]
pub struct Signals {
    /// Новый экран собран.
    pub go: AtomicBool,
    /// Окно ещё не показало прошлый кадр.
    pub busy: AtomicBool,
    pub stop: AtomicBool,
    /// Снимок нового экрана.
    pub fresh: Mutex<Option<Pixels>>,
}

/// Собрать кадр: `moving` — картинка, которую несёт, `still` — неподвижная. Без обеих кадр
/// прозрачный. `z` — сторона квадратика, которым считается дым; картинки всегда точка в точку.
pub fn compose(out: &mut Pixels, grid: Grid, cells: &[Cell], moving: Option<&Pixels>, still: Option<&Pixels>, z: usize) {
    /// Дробные числа — целыми, 16 бит после запятой: так на точку уходят доли наносекунды.
    const ONE: f32 = 65_536.0;
    let (pw, ph) = (out.width() as usize, out.height() as usize);
    let Grid { w, h, cell, off } = grid;
    let (nw, nh) = (pw.div_ceil(z), ph.div_ceil(z));
    // Поперёк строк выборка кубическая, вдоль линейная: отрезок между клетками — одно сложение
    // на квадратик.
    let lines = paint::taps(nh, -off[1] / z as f32, h as f32 * cell / z as f32, h);
    let mut spans: Vec<(usize, usize, f32)> = Vec::with_capacity(w);
    for x in 0..nw {
        let c = (((x * z) as f32 + 0.5 * z as f32 + off[0]) / cell - 0.5).clamp(0.0, w as f32 - 1.001);
        let ix = c as usize;
        match spans.last_mut() {
            Some(s) if s.0 == ix => s.1 += 1,
            _ => spans.push((ix, 1, c - ix as f32)),
        }
    }
    let clear = moving.is_none() && still.is_none();
    let (moving, still) = (moving.map(|p| p.as_bytes()), still.map(|p| p.as_bytes()));
    let grain: Vec<i32> = paint::grain().iter().step_by(4).map(|g| ((g + 0.5).clamp(0.0, 0.999) * ONE) as i32).collect();
    paint::bands(out.make_mut_bytes(), pw * 4 * z, |first, band| {
        let mut line = vec![[0.0f32; 8]; w];
        // Дым строки, растянутый до точек, и сколько сквозь него видно картинок, 0…256.
        let wide = nw * z * 4;
        let (mut haze, mut km, mut ks) = (vec![0u16; wide], vec![0u16; wide], vec![0u16; wide]);
        for (by, rows) in (first..).zip(band.chunks_mut(pw * 4 * z)) {
            let (at, k) = lines[by];
            let [a, b, c, d]: [&[Cell]; 4] = std::array::from_fn(|i| &cells[(at + i) * w..][..w]);
            // Куда дым не дошёл, картинка копируется как есть.
            let (mut calm, mut shift) = ([true; 2], false);
            for (x, o) in line.iter_mut().enumerate() {
                *o = std::array::from_fn(|i| a[x][i] * k[0] + b[x][i] * k[1] + c[x][i] * k[2] + d[x][i] * k[3]);
                let moved = o[5].abs() + o[6].abs() > 0.02;
                calm = [calm[0] && !moved && o[3] > 0.9985, calm[1] && o[4] > 0.9985];
                shift |= moved && o[3] > 0.002;
            }
            if let Some(pic) = moving.filter(|_| calm[0]).or(still.filter(|_| calm[1])) {
                let from = by * z * pw * 4;
                rows.copy_from_slice(&pic[from..from + rows.len()]);
                continue;
            }
            let grain = &grain[by % GRAIN * GRAIN..][..GRAIN];
            let mut out = haze.chunks_exact_mut(4 * z).zip(km.chunks_exact_mut(4 * z)).zip(ks.chunks_exact_mut(4 * z)).enumerate();
            for &(ix, n, t) in &spans {
                let (a, b) = (&line[ix], &line[(ix + 1).min(w - 1)]);
                // Цвет, густота, обе доли.
                const FROM: [usize; 6] = [0, 1, 2, 7, 3, 4];
                const UNIT: [f32; 6] = [ONE, ONE, ONE, 255.0 * ONE, 256.0 * ONE, 256.0 * ONE];
                let mut c: [i32; 6] = std::array::from_fn(|i| ((a[FROM[i]] + (b[FROM[i]] - a[FROM[i]]) * t) * UNIT[i]) as i32);
                let step: [i32; 6] = std::array::from_fn(|i| ((b[FROM[i]] - a[FROM[i]]) * UNIT[i] * z as f32 / cell) as i32);
                for (x, ((haze, km), ks)) in out.by_ref().take(n) {
                    // Дрожание последнего бита прячет ступени, оно же округляет.
                    let g = grain[x % GRAIN];
                    let alpha = if clear { (c[3] + g).clamp(0, 0xFF_FFFF) } else { 0xFF_FFFF };
                    let p = [0, 1, 2].map(|i| ((c[i] + g).clamp(0, alpha) >> 16) as u16);
                    let p = [p[0], p[1], p[2], (alpha >> 16) as u16];
                    let k = [4, 5].map(|i| ((c[i] + 0x8000) >> 16).clamp(0, 256) as u16);
                    for ((h, m), s) in haze.chunks_exact_mut(4).zip(km.chunks_exact_mut(4)).zip(ks.chunks_exact_mut(4)) {
                        h.copy_from_slice(&p);
                        m.fill(k[0]);
                        s.fill(k[1]);
                    }
                    c = std::array::from_fn(|i| c[i] + step[i]);
                }
            }
            let has = |k: &[u16]| k.iter().any(|k| *k > 0);
            let (use_m, use_s) = (moving.filter(|_| has(&km)), still.filter(|_| has(&ks)));
            for (y, row) in (by * z..).zip(rows.chunks_mut(pw * 4)) {
                let from = y * pw * 4;
                match (use_m.filter(|_| !shift), use_s) {
                    (None, None) => {
                        for (o, h) in row.iter_mut().zip(&haze) {
                            *o = *h as u8;
                        }
                    }
                    (Some(a), Some(b)) => {
                        let (a, b) = (&a[from..from + pw * 4], &b[from..from + pw * 4]);
                        for (((((o, h), km), ks), a), b) in row.iter_mut().zip(&haze).zip(&km).zip(&ks).zip(a).zip(b) {
                            *o = (h + ((*a as u16 * km) >> 8) + ((*b as u16 * ks) >> 8)).min(255) as u8;
                        }
                    }
                    (one, two) => {
                        let (pic, k) = one.map_or_else(|| (two.unwrap(), &ks), |p| (p, &km));
                        let pic = &pic[from..from + pw * 4];
                        for (((o, h), k), p) in row.iter_mut().zip(&haze).zip(k).zip(pic) {
                            *o = (h + ((*p as u16 * k) >> 8)).min(255) as u8;
                        }
                    }
                }
                let Some(pic) = use_m.filter(|_| shift) else { continue };
                // Картинку унесло: каждая точка берётся оттуда, где она была.
                let mut px = row.chunks_exact_mut(4).zip(km.chunks_exact(4)).enumerate();
                for &(ix, n, t) in &spans {
                    let (a, b) = (&line[ix], &line[(ix + 1).min(w - 1)]);
                    let (sx, sy) = ((b[5] - a[5]) / cell, (b[6] - a[6]) / cell);
                    let (mut dx, mut dy) = (a[5] + (b[5] - a[5]) * t, a[6] + (b[6] - a[6]) * t);
                    for (x, (o, k)) in px.by_ref().take(n * z) {
                        if k[0] > 0 {
                            let sx = ((x as f32 - dx).clamp(0.0, pw as f32 - 1.001) * 128.0) as usize;
                            let sy = ((y as f32 - dy).clamp(0.0, ph as f32 - 1.001) * 128.0) as usize;
                            let (tx, ty) = ((sx & 127) as u32, (sy & 127) as u32);
                            let i = ((sy >> 7) * pw + (sx >> 7)) * 4;
                            let (a, b): (&[u8; 8], &[u8; 8]) = (pic[i..i + 8].try_into().unwrap(), pic[i + pw * 4..i + pw * 4 + 8].try_into().unwrap());
                            let k = k[0] as u32;
                            for n in 0..3 {
                                let up = a[n] as u32 * (128 - tx) + a[n + 4] as u32 * tx;
                                let low = b[n] as u32 * (128 - tx) + b[n + 4] as u32 * tx;
                                o[n] = (o[n] as u32 + (((up * (128 - ty) + low * ty) >> 14) * k >> 8)).min(255) as u8;
                            }
                        }
                        (dx, dy) = (dx + sx, dy + sy);
                    }
                }
            }
        }
    });
}

/// Кадры по кругу: новый кусок памяти на каждый (на 2K это 15 МБ) стоит дороже самого рисунка.
pub struct Pool {
    frames: [Pixels; 3],
    next: usize,
}

impl Pool {
    pub fn new(w: u32, h: u32) -> Pool {
        Pool { frames: std::array::from_fn(|_| Pixels::new(w, h)), next: 0 }
    }

    pub fn take(&mut self, draw: impl FnOnce(&mut Pixels)) -> Pixels {
        self.next = (self.next + 1) % 3;
        let f = &mut self.frames[self.next];
        draw(f);
        f.clone()
    }
}

/// Провести переход в своём потоке. `speed` — во сколько раз быстрее обычного.
pub fn spawn(old: Pixels, make: impl FnOnce(&Pixels) -> Box<dyn Act> + Send + 'static, speed: f32, signals: Arc<Signals>, show: impl Fn(Step) + Send + 'static) {
    std::thread::spawn(move || {
        let mut act = make(&old);
        let mut pool = Pool::new(old.width(), old.height());
        let mut cells = Vec::new();
        // На 2K точка мельче, и квадратиков 2×2 в дыме не видно. Слабому процессору — сразу так.
        let z = if old.width() * old.height() > 1_700_000 || !paint::strong() { 2 } else { 1 };
        let speed = speed.clamp(0.25, 2.0);
        let (mut new, mut asked): (Option<Pixels>, Option<Instant>) = (None, None);
        let (mut last, mut dt, born) = (Instant::now(), 0.008f32, Instant::now());
        while !signals.stop.load(Relaxed) {
            let phase = act.step(dt * speed);
            if phase == Phase::Over {
                break;
            }
            if phase == Phase::Wait && new.is_none() {
                match asked {
                    // Экран так и не собрался или снимок не вышел: просто показать, что есть.
                    Some(at) if at.elapsed() > Duration::from_millis(600) => break,
                    None if signals.go.load(Relaxed) || born.elapsed() > Duration::from_secs(2) => {
                        asked = Some(Instant::now());
                        show(Step::Ready);
                    }
                    _ => {}
                }
                new = signals.fresh.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(p) = &new {
                    if (p.width(), p.height()) != (old.width(), old.height()) {
                        break;
                    }
                    act.arrive(p);
                    // Подготовка не должна обернуться скачком.
                    last = Instant::now();
                }
            }
            let tail = phase == Phase::Tail;
            if !signals.busy.swap(true, Relaxed) {
                let grid = act.grid();
                cells.resize(grid.w * grid.h, [0.0; 8]);
                act.cells(&mut cells);
                let under = if tail { [None; 2] } else if act.moves_new() { [new.as_ref().or(Some(&old)), Some(&old)] } else { [Some(&old), new.as_ref().or(Some(&old))] };
                show(Step::Frame(pool.take(|px| compose(px, grid, &cells, under[0], under[1], if tail { 2 } else { z })), !tail));
            }
            // Остаток дыма еле ползёт: ему хватает тридцати кадров, а живому интерфейсу легче.
            let pace = Duration::from_millis(if tail { 33 } else { 7 });
            std::thread::sleep(pace.saturating_sub(last.elapsed()).max(Duration::from_millis(1)));
            dt = last.elapsed().as_secs_f32().min(if tail { 0.15 } else { 0.04 });
            last = Instant::now();
        }
        if !signals.stop.load(Relaxed) {
            show(Step::Done);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{burst::Burst, clouds::Clouds, gust::{Gust, Wind}};

    fn picture(w: u32, h: u32, k: usize) -> Pixels {
        let mut p = Pixels::new(w, h);
        for (i, p) in p.make_mut_slice().iter_mut().enumerate() {
            let v = if (i % w as usize / 37 + i / w as usize / 37) % 2 == k { 220 } else { 40 };
            *p = Rgba8Pixel { r: v, g: 90, b: 255 - v, a: 255 };
        }
        p
    }

    fn act(kind: usize, old: &Pixels, seed: u32) -> Box<dyn Act> {
        let size = [old.width() as f32, old.height() as f32];
        let ink = [[60.0, 40.0, 70.0], [90.0; 3], [200.0; 3]];
        match kind {
            0 | 1 => Box::new(Burst::new(size, [ink[1], ink[2]], kind == 1, seed)),
            2 => Box::new(Gust::new(old, Wind::Side(-1.0), ink[2], 0.3, seed)),
            _ => Box::new(Clouds::new(size, [size[0], 50.0], ink, 1.0, seed)),
        }
    }

    fn frame(act: &dyn Act, old: &Pixels, new: &Pixels, tail: bool, z: usize) -> Pixels {
        // Кадр переиспользуется: в нём лежит мусор от прошлого.
        let mut out = Pixels::new(old.width(), old.height());
        out.make_mut_slice().fill(Rgba8Pixel { r: 9, g: 9, b: 9, a: 9 });
        let grid = act.grid();
        let mut cells = vec![[0.0; 8]; grid.w * grid.h];
        act.cells(&mut cells);
        let (a, b) = if act.moves_new() { (new, old) } else { (old, new) };
        compose(&mut out, grid, &cells, (!tail).then_some(a), (!tail).then_some(b), z);
        out
    }

    /// Насколько картинки расходятся в среднем и в самой непохожей точке.
    fn differ(a: &Pixels, b: &Pixels) -> (f32, u8) {
        let far = |(a, b): (&Rgba8Pixel, &Rgba8Pixel)| a.r.abs_diff(b.r).max(a.g.abs_diff(b.g)).max(a.b.abs_diff(b.b));
        let all = a.as_slice().iter().zip(b.as_slice()).map(far);
        (all.clone().map(|d| d as f32).sum::<f32>() / a.as_slice().len() as f32, all.max().unwrap())
    }

    #[test]
    fn every_move_starts_with_the_old_screen_and_ends_with_the_new() {
        // Размеры нечётные: квадратики 2×2 на краю неполные.
        for (w, h, z) in [(641, 363, 1), (1701, 1003, 2)] {
            for kind in 0..4 {
                let (old, new) = (picture(w, h, 0), picture(w, h, 1));
                let mut act = act(kind, &old, 12_345);
                assert_eq!(differ(&frame(&*act, &old, &old, false, z), &old).1, 0, "{kind}: до начала старый экран точка в точку");
                let (mut here, mut steps, mut tail) = (false, 0, 0);
                loop {
                    let phase = act.step(1.0 / 60.0);
                    if phase == Phase::Over {
                        break;
                    }
                    if phase == Phase::Wait {
                        if !std::mem::replace(&mut here, true) {
                            act.arrive(&new);
                        }
                        // Рассыпает новый экран другой поток.
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    steps += 1;
                    assert!(steps < 200, "{kind}: не кончается");
                    if phase == Phase::Tail {
                        tail += 1;
                        if tail % 30 == 1 {
                            let f = frame(&*act, &old, &new, true, 2);
                            assert!(f.as_slice().iter().all(|p| p.r.max(p.g).max(p.b) <= p.a), "{kind}: засветы");
                            let thick = f.as_slice().iter().map(|p| p.a as u64).sum::<u64>() / (w * h) as u64;
                            assert!(thick < 70, "{kind}: остаток дыма прячет экран, {thick}");
                        }
                    } else if steps % 6 == 0 {
                        let f = frame(&*act, &old, if here { &new } else { &old }, false, z);
                        assert!(f.as_slice().iter().all(|p| p.a == 255), "{kind}: кадр закрывает окно целиком");
                    }
                }
                let end = frame(&*act, &old, &new, tail > 0, z);
                if tail > 0 {
                    let left = end.as_slice().iter().map(|p| p.a).max().unwrap();
                    assert!(left < 30, "{kind}: остаток растаял, а не {left}");
                } else {
                    let left = differ(&end, &new);
                    assert!(left.0 < 3.0 && left.1 < 60, "{kind}: в конце новый экран, а не {left:?}");
                }
            }
        }
    }

    #[test]
    fn every_burst_is_different() {
        let old = picture(640, 360, 0);
        let run = |seed| {
            let mut a = act(0, &old, seed);
            (0..12).for_each(|_| { a.step(1.0 / 60.0); });
            frame(&*a, &old, &old, false, 1)
        };
        let (a, b) = (run(10), run(987_654));
        let far = a.as_slice().iter().zip(b.as_slice()).filter(|(a, b)| a.r.abs_diff(b.r) > 12).count();
        assert!(far > 640 * 360 / 10, "{far}");
    }

    #[test]
    fn a_move_asks_for_the_new_screen_once_and_ends() {
        for kind in 0..4 {
            let signals = Arc::new(Signals::default());
            signals.go.store(true, Relaxed);
            let (tx, rx) = std::sync::mpsc::channel();
            let s = signals.clone();
            spawn(picture(400, 240, 0), move |old| act(kind, old, 7), 2.0, signals, move |step| {
                let _ = tx.send(match step {
                    Step::Frame(..) => { s.busy.store(false, Relaxed); 0 }
                    Step::Ready => { *s.fresh.lock().unwrap() = Some(picture(400, 240, 1)); 1 }
                    Step::Done => 2,
                });
            });
            let steps: Vec<i32> = rx.iter().collect();
            assert_eq!(steps.iter().filter(|s| **s == 1).count(), 1);
            assert_eq!((steps.last(), steps.iter().filter(|s| **s == 2).count()), (Some(&2), 1));
        }
    }
}
