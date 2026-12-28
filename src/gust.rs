//! Порыв ветра для переходов: старый экран сдувает, он тянется за ветром и рассыпается в дым
//! своего цвета, а под ним уже новый. Это настоящая жидкость: ветер бьёт, закручивается и
//! несёт с собой и картинку, и дым, поэтому двух одинаковых порывов не бывает.

use crate::paint;
use crate::smoke::noise;
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Откуда дует, в точках экрана.
#[derive(Clone, Copy, Debug)]
pub enum Wind {
    /// Во все стороны из точки.
    From([f32; 2]),
    /// Через весь экран: −1 справа налево, 1 слева направо.
    Side(f32),
}

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// Клеток картинки по ширине окна (на слабом процессоре и на обычном) и во сколько раз реже
/// считается ветер.
const FINE: [f32; 2] = [330.0, 440.0];
const K: usize = 4;
/// Шаг крупнее рвёт дым в песок: ветер за него уносит дальше, чем размер завитка.
const STEP: f32 = 0.0095;

pub struct Gust {
    pic: Pixels,
    /// Точек экрана в клетке.
    cell: f32,
    w: usize,
    h: usize,
    vw: usize,
    vh: usize,
    /// За сколько секунд порыв проходит экран.
    time: f32,
    t: f32,
    seed: [f32; 2],
    /// Когда ветер придёт в клетку и куда он там дует: крупная сетка.
    wind: Vec<[f32; 3]>,
    /// То же «когда», но с рваным краем, на частой сетке.
    due: Vec<f32>,
    /// Цвет старого экрана в клетке, 0…1.
    tone: Vec<[f32; 3]>,
    lit: [f32; 3],
    u: Vec<f32>,
    v: Vec<f32>,
    p: Vec<f32>,
    tmp: [Vec<f32>; 3],
    /// Насколько картинка в клетке унесена с места (x, y), сколько её рассыпалось, и дым:
    /// цвет, умноженный на густоту, и густота. Восьмое число пустое: по восемь считается быстрее.
    now: Vec<Cell>,
    next: Vec<Cell>,
}

type Cell = [f32; 8];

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

fn strong() -> bool {
    std::thread::available_parallelism().is_ok_and(|n| n.get() > 4)
}

impl Gust {
    /// `lit` — цвет дыма 0…255, `time` — за сколько секунд порыв проходит экран.
    pub fn new(pic: Pixels, wind: Wind, lit: [f32; 3], time: f32, seed: u32) -> Gust {
        let (pw, ph) = (pic.width() as f32, pic.height() as f32);
        let cell = (pw / FINE[strong() as usize]).max(1.5);
        let (w, h) = (((pw / cell).ceil() as usize).max(16), ((ph / cell).ceil() as usize).max(16));
        let (vw, vh) = (w / K + 2, h / K + 2);
        let seed = [(seed % 7919) as f32 * 0.37, (seed / 7919 % 7919) as f32 * 0.41];
        let far = match wind {
            Wind::From([x, y]) => [(0.0, 0.0), (pw, 0.0), (0.0, ph), (pw, ph)].map(|(cx, cy)| (cx - x).hypot(cy - y)).into_iter().fold(1.0, f32::max),
            Wind::Side(_) => pw,
        };
        // Путь ветра до точки, доля от самого длинного, и направление.
        let way = move |x: f32, y: f32| match wind {
            Wind::From([fx, fy]) => {
                let (dx, dy) = (x - fx, y - fy);
                let r = dx.hypot(dy);
                (r / far, dx / (r + 30.0), dy / (r + 30.0))
            }
            Wind::Side(s) => (if s < 0.0 { 1.0 - x / pw } else { x / pw }, s, 0.0),
        };
        // Языки фронта: ветер идёт не стеной.
        let unit = ph.min(pw) / 3.2;
        let late = move |x: f32, y: f32| 0.42 * (fbm(x / unit + seed[0], y / unit + seed[1], 3) - 0.5);
        let at = move |x: f32, y: f32| {
            let (d, nx, ny) = way(x, y);
            ((d + late(x, y) * (0.25 + d).min(1.0)).max(0.0) * time, nx, ny)
        };
        let mut coarse = vec![[0.0; 3]; vw * vh];
        paint::rows(&mut coarse, vw, |j, row| {
            for (i, o) in row.iter_mut().enumerate() {
                let (due, nx, ny) = at(i as f32 * K as f32 * cell, j as f32 * K as f32 * cell);
                *o = [due, nx, ny];
            }
        });
        let mut due = vec![0.0; w * h];
        paint::rows(&mut due, w, |j, row| {
            for (i, o) in row.iter_mut().enumerate() {
                let (x, y) = ((i as f32 + 0.5) * cell, (j as f32 + 0.5) * cell);
                *o = at(x, y).0 + 0.12 * time * (fbm(x * 9.0 / unit + seed[1], y * 9.0 / unit, 2) - 0.3);
            }
        });
        let src = pic.as_slice();
        let stride = pic.width() as usize;
        let mut tone = vec![[0.0; 3]; w * h];
        paint::rows(&mut tone, w, |j, row| {
            for (i, o) in row.iter_mut().enumerate() {
                let (x0, y0) = ((i as f32 * cell) as usize, (j as f32 * cell) as usize);
                let (x1, y1) = (((x0 as f32 + cell) as usize).clamp(x0 + 1, stride.max(x0 + 1)), ((y0 as f32 + cell) as usize).max(y0 + 1));
                let (mut s, mut n) = ([0.0; 3], 0.0f32);
                for y in y0..y1.min(ph as usize) {
                    for p in &src[y * stride + x0.min(stride)..y * stride + x1.min(stride)] {
                        s = [s[0] + p.r as f32, s[1] + p.g as f32, s[2] + p.b as f32];
                        n += 255.0;
                    }
                }
                *o = s.map(|v| v / n.max(1.0));
            }
        });
        let zero = vec![0.0; vw * vh];
        Gust {
            pic,
            cell,
            w,
            h,
            vw,
            vh,
            time,
            t: 0.0,
            seed,
            wind: coarse,
            due,
            tone,
            lit: lit.map(|c| c / 255.0),
            u: zero.clone(),
            v: zero.clone(),
            p: zero.clone(),
            tmp: std::array::from_fn(|_| zero.clone()),
            now: vec![[0.0; 8]; w * h],
            next: vec![[0.0; 8]; w * h],
        }
    }

    /// Ветер в клетках частой сетки за секунду.
    fn blow(&mut self, dt: f32) {
        let Gust { vw, vh, w, time, t, seed, .. } = *self;
        let force = w as f32 / time * 0.62;
        let wind = &self.wind;
        let near = |x: usize, y: usize| {
            let [due, nx, ny] = wind[y * vw + x];
            // Удар короткий, за ним тянет слабее.
            let age = t - due;
            let push = if age < 0.0 { 0.0 } else { (-age / 0.045).exp() + 0.12 * (-age / 0.25).exp() };
            (push, nx, ny)
        };
        let eddy = |x: f32, y: f32, z: f32| fbm(x + seed[0] + z, y + seed[1] - z, 2) - 0.5;
        let gain = 1.0 - (-dt / 0.03).exp();
        for y in 1..vh - 1 {
            for x in 1..vw - 1 {
                let (push, nx, ny) = near(x, y);
                if push < 0.004 {
                    continue;
                }
                // Завихрения: ротор плавного шума, поэтому ветер крутит, а не сдавливает.
                let (fx, fy) = (x as f32 * 0.16, y as f32 * 0.16);
                let c = |x: f32, y: f32| eddy(x, y, t * 1.7);
                let (cx, cy) = ((c(fx, fy + 0.1) - c(fx, fy - 0.1)) * 5.0, -(c(fx + 0.1, fy) - c(fx - 0.1, fy)) * 5.0);
                let i = y * vw + x;
                let k = push * gain * force;
                self.u[i] += k * (nx + 1.5 * cx);
                self.v[i] += k * (ny + 1.5 * cy);
            }
        }
        // Завитки, потерянные на грубой сетке, подкручиваются обратно.
        let (u, v, curl) = (&mut self.u, &mut self.v, &mut self.tmp[0]);
        for y in 1..vh - 1 {
            for x in 1..vw - 1 {
                let i = y * vw + x;
                curl[i] = 0.5 * (v[i + 1] - v[i - 1] - u[i + vw] + u[i - vw]);
            }
        }
        for y in 1..vh - 1 {
            for x in 1..vw - 1 {
                let i = y * vw + x;
                let (gx, gy) = (curl[i + 1].abs() - curl[i - 1].abs(), curl[i + vw].abs() - curl[i - vw].abs());
                let k = 16.0 * dt * curl[i] / (gx * gx + gy * gy + 1e-3).sqrt();
                u[i] += gy * k;
                v[i] -= gx * k;
            }
        }
        // Давление: воздух не сжимается, а обтекает и закручивается. Края открыты.
        let (u, v, p) = (&mut self.u, &mut self.v, &mut self.p);
        let [div, ..] = &mut self.tmp;
        for y in 1..vh - 1 {
            for x in 1..vw - 1 {
                let i = y * vw + x;
                // Сам взрыв должен раздвинуть воздух, поэтому убирается не всё расхождение.
                div[i] = -0.5 * 0.72 * (u[i + 1] - u[i - 1] + v[i + vw] - v[i - vw]);
            }
        }
        for _ in 0..14 {
            for y in 1..vh - 1 {
                for x in 1..vw - 1 {
                    let i = y * vw + x;
                    p[i] += 1.7 * ((div[i] + p[i - 1] + p[i + 1] + p[i - vw] + p[i + vw]) * 0.25 - p[i]);
                }
            }
        }
        let drag = (-dt * 2.6).exp();
        for y in 1..vh - 1 {
            for x in 1..vw - 1 {
                let i = y * vw + x;
                u[i] = (u[i] - 0.5 * (p[i + 1] - p[i - 1])) * drag;
                v[i] = (v[i] - 0.5 * (p[i + vw] - p[i - vw])) * drag;
            }
        }
        // Края открыты: всё улетает за экран, а не копится у рамки.
        for f in [&mut *u, &mut *v] {
            f.copy_within(vw..2 * vw, 0);
            f.copy_within((vh - 2) * vw..(vh - 1) * vw, (vh - 1) * vw);
            for row in f.chunks_mut(vw) {
                (row[0], row[vw - 1]) = (row[1], row[vw - 2]);
            }
        }
        // Ветер несёт сам себя.
        let step = dt / K as f32;
        let [_, nu, nv] = &mut self.tmp;
        for y in 0..vh {
            for x in 0..vw {
                let i = y * vw + x;
                let (sx, sy) = ((x as f32 - self.u[i] * step).clamp(0.0, vw as f32 - 1.001), (y as f32 - self.v[i] * step).clamp(0.0, vh as f32 - 1.001));
                let (ix, iy) = (sx as usize, sy as usize);
                let (j, tx, ty) = (iy * vw + ix, sx - ix as f32, sy - iy as f32);
                let g = |f: &[f32]| {
                    let (a, b) = (f[j] + (f[j + 1] - f[j]) * tx, f[j + vw] + (f[j + vw + 1] - f[j + vw]) * tx);
                    a + (b - a) * ty
                };
                (nu[i], nv[i]) = (g(&self.u), g(&self.v));
            }
        }
        std::mem::swap(&mut self.u, nu);
        std::mem::swap(&mut self.v, nv);
    }

    /// Прошло `dt` секунд. Ложь — всё улетело.
    pub fn step(&mut self, dt: f32) -> bool {
        let n = (dt / STEP).ceil().clamp(1.0, 4.0);
        (0..n as usize).for_each(|_| self.fly(dt / n));
        self.t < self.time * 1.3 || (self.t < 1.6 && self.now.iter().step_by(3).any(|c| c[6] > 0.012 || c[2] < 0.98))
    }

    fn fly(&mut self, dt: f32) {
        self.t += dt;
        self.blow(dt);
        let Gust { w, h, vw, t, seed, lit, .. } = *self;
        let (u, v, now, due, tone) = (&self.u, &self.v, &self.now, &self.due, &self.tone);
        // Дым тает, под конец быстрее: хвост не должен висеть над новым экраном.
        let fade = (-dt / (0.26 - 0.19 * smooth(self.time * 1.1, self.time * 2.2, t))).exp();
        paint::rows(&mut self.next, w, |y, row| {
            let (fy, ty) = (y / K, (y % K) as f32 / K as f32);
            for (x, o) in row.iter_mut().enumerate() {
                let (fx, tx) = (x / K, (x % K) as f32 / K as f32);
                let j = fy * vw + fx;
                let g = |f: &[f32]| {
                    let (a, b) = (f[j] + (f[j + 1] - f[j]) * tx, f[j + vw] + (f[j + vw + 1] - f[j + vw]) * tx);
                    a + (b - a) * ty
                };
                let (dx, dy) = (g(u) * dt, g(v) * dt);
                let mut c = if dx * dx + dy * dy < 1e-4 {
                    now[y * w + x]
                } else {
                    let (sx, sy) = ((x as f32 - dx).clamp(0.0, w as f32 - 1.001), (y as f32 - dy).clamp(0.0, h as f32 - 1.001));
                    let (ix, iy) = (sx as usize, sy as usize);
                    let (i, tx, ty) = (iy * w + ix, sx - ix as f32, sy - iy as f32);
                    let ([a, b], [c, d]): (&[Cell; 2], &[Cell; 2]) = (now[i..i + 2].try_into().unwrap(), now[i + w..i + w + 2].try_into().unwrap());
                    let (ka, kb, kc, kd) = ((1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty);
                    std::array::from_fn(|n| a[n] * ka + b[n] * kb + c[n] * kc + d[n] * kd)
                };
                if dx * dx + dy * dy >= 1e-4 {
                    c[0] += dx;
                    c[1] += dy;
                }
                for s in &mut c[3..] {
                    *s *= fade;
                }
                let age = t - due[y * w + x];
                if age > 0.0 && c[2] < 1.0 {
                    // Рассыпается то, что было здесь до ветра: узор держится за картинку, а не за экран.
                    let (px, py) = (x as f32 - c[0], y as f32 - c[1]);
                    let n = fbm(px * 0.055 + seed[1], py * 0.055 + seed[0], 4);
                    // Унесённое далеко рассыпается совсем: растянутые буквы иначе рябят.
                    let far = 1.0 + 0.05 * c[0].hypot(c[1]);
                    let lost = (dt * (6.0 + 46.0 * n * n) * (0.3 + age * 12.0) * far).min(1.0 - c[2]);
                    c[2] += lost;
                    let i = (py.clamp(0.0, h as f32 - 1.0) as usize) * w + px.clamp(0.0, w as f32 - 1.0) as usize;
                    let tone = tone[i];
                    let light = tone[0].max(tone[1]).max(tone[2]);
                    // Дым рождается прядями. Тёмный фон даёт его чуть-чуть, яркое — много и своего цвета.
                    let strand = 1.0 - (2.0 * fbm(px * 0.085 + seed[0], py * 0.085 + seed[1], 3) - 1.0).abs();
                    let much = lost * (0.05 + 2.4 * smooth(0.72, 0.99, strand)) * (0.16 + 1.35 * light * light);
                    for k in 0..3 {
                        c[3 + k] += much * (tone[k] * 0.55 + lit[k] * 0.45);
                    }
                    c[6] += much;
                }
                *o = c;
            }
        });
        std::mem::swap(&mut self.now, &mut self.next);
    }

    /// Кадр в точках экрана, с умноженной прозрачностью. `half` — унесённое ветром считается
    /// квадратиками 2×2, вчетверо быстрее: на лету разницы не видно, а рывки видно. Размер кадра
    /// тот же: растягивать его самому окну вдесятеро дороже.
    pub fn draw(&self, out: &mut Pixels, half: bool) {
        let Gust { cell, w, h, .. } = *self;
        let z = if half { 2 } else { 1 };
        let (pw, sh) = (self.pic.width() as usize, self.pic.height() as usize);
        let sw = pw;
        let on = move |x: usize| ((x / z * z) as f32 + 0.5 * z as f32) - 0.5;
        let (src, now) = (self.pic.as_slice(), &self.now);
        let cols: Vec<(usize, f32)> = (0..pw)
            .map(|x| {
                let c = ((on(x) + 0.5) / cell - 0.5).clamp(0.0, w as f32 - 1.001);
                (c as usize, c - c as usize as f32)
            })
            .collect();
        // Точки, лежащие между одними и теми же клетками: клетка, начало и конец.
        let mut spans: Vec<(usize, usize, usize)> = Vec::with_capacity(w);
        for (x, &(ix, _)) in cols.iter().enumerate() {
            match spans.last_mut() {
                Some(s) if s.0 == ix => s.2 = x + 1,
                _ => spans.push((ix, x, x + 1)),
            }
        }
        paint::bands(out.make_mut_slice(), pw, |first, band| {
            let mut line = vec![[0.0f32; 8]; w];
            for (n, y) in (first..first + band.len() / pw).enumerate() {
                let (above, row) = band[..(n + 1) * pw].split_at_mut(n * pw);
                // Вторая строка квадратиков — та же, кроме нетронутых мест.
                let twin = (half && y % 2 == 1 && n > 0).then(|| &above[(n - 1) * pw..]);
                let c = ((on(y) + 0.5) / cell - 0.5).clamp(0.0, h as f32 - 1.001);
                let (iy, ty) = (c as usize, c - c as usize as f32);
                // Строка сетки на этой высоте; восьмым числом — свет на склонах клубов.
                let (a, b) = (&now[iy * w..(iy + 1) * w], &now[(iy + 1) * w..(iy + 2) * w]);
                let (up, down) = (&now[iy.saturating_sub(2) * w..][..w], &now[(iy + 3).min(h - 1) * w..][..w]);
                let mut still = true;
                for (x, o) in line.iter_mut().enumerate() {
                    for k in 0..7 {
                        o[k] = a[x][k] + (b[x][k] - a[x][k]) * ty;
                    }
                    let side = a[(x + 2).min(w - 1)][6] - a[x.saturating_sub(2)][6];
                    let d = a[x][6];
                    o[7] = (1.0 + 0.2 * (down[x][6] - up[x][6] - 0.6 * side) / (0.4 + d)).clamp(0.82, 1.2);
                    still &= o[2] < 0.002 && o[6] < 0.002 && o[0].abs() + o[1].abs() < 0.01;
                }
                if still {
                    row.copy_from_slice(&src[y * pw..(y + 1) * pw]);
                    continue;
                }
                let snap = &src[y * pw..(y + 1) * pw];
                for &(ix, x0, x1) in &spans {
                    let (a, b) = (&line[ix], &line[ix + 1]);
                    let part = &mut row[x0..x1];
                    // Куда ветер не дошёл — снимок как есть, где всё улетело — пусто.
                    if a[2] + b[2] + a[6] + b[6] < 0.002 && a[0].abs() + a[1].abs() + b[0].abs() + b[1].abs() < 0.02 {
                        part.copy_from_slice(&snap[x0..x1]);
                        continue;
                    }
                    if a[2].min(b[2]) > 0.9 && a[6].max(b[6]) < 0.004 {
                        part.fill(Rgba8Pixel::default());
                        continue;
                    }
                    if let Some(twin) = twin {
                        part.copy_from_slice(&twin[x0..x1]);
                        continue;
                    }
                    let step = if half { 2 } else { 1 };
                    for n in (0..part.len()).step_by(step) {
                        let x = x0 + n;
                        let tx = cols[x].1;
                        let c: [f32; 8] = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * tx);
                        // Старый экран там, куда его утащило.
                        let left = 1.0 - smooth(0.0, 0.9, c[2]);
                        let mut rgb = [0.0; 3];
                        let mut cover = 0.0;
                        if left > 0.003 {
                            let (sx, sy) = (on(x) - c[0] * cell, on(y) - c[1] * cell);
                            if sx >= 0.0 && sy >= 0.0 && sx < sw as f32 - 1.0 && sy < sh as f32 - 1.0 {
                                let (ix, iy) = (sx as usize, sy as usize);
                                let (tx, ty) = (sx - ix as f32, sy - iy as f32);
                                let i = iy * sw + ix;
                                let (a, b, c, d) = (src[i], src[i + 1], src[i + sw], src[i + sw + 1]);
                                let mix = |a: u8, b: u8, c: u8, d: u8| {
                                    let (p, q) = (a as f32 + (b as f32 - a as f32) * tx, c as f32 + (d as f32 - c as f32) * tx);
                                    p + (q - p) * ty
                                };
                                rgb = [mix(a.r, b.r, c.r, d.r) * left, mix(a.g, b.g, c.g, d.g) * left, mix(a.b, b.b, c.b, d.b) * left];
                                cover = left;
                            }
                        }
                        let thick = c[6].max(1e-4);
                        let a = 1.0 - 1.0 / (1.0 + 1.9 * thick + 1.2 * thick * thick);
                        let k = a / thick * 255.0 * c[7];
                        let keep = 1.0 - a;
                        let f = |i: usize| (rgb[i] * keep + (c[3 + i] * k).min(255.0 * a)) as u8;
                        let p = Rgba8Pixel { r: f(0), g: f(1), b: f(2), a: ((cover * keep + a) * 255.0) as u8 };
                        let end = (n + step).min(part.len());
                        part[n..end].fill(p);
                    }
                }
            }
        });
    }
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

/// Окно и поток договариваются через эти флажки.
#[derive(Default)]
pub struct Signals {
    /// Новый экран готов: дуть.
    pub go: AtomicBool,
    /// Окно ещё не показало прошлый кадр.
    pub busy: AtomicBool,
    pub stop: AtomicBool,
    /// Снимок нового экрана для тумана.
    pub fresh: Mutex<Option<Pixels>>,
}

/// Кадры порыва в своём потоке; `None` — всё улетело.
pub fn spawn(make: impl FnOnce() -> Gust + Send + 'static, signals: Arc<Signals>, show: impl Fn(Option<Pixels>) + Send + 'static) {
    std::thread::spawn(move || {
        let mut gust = make();
        while !signals.go.load(Relaxed) {
            if signals.stop.load(Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        let mut last = Instant::now();
        let mut pool = Pool::new(gust.pic.width(), gust.pic.height());
        let (mut dt, mut pace) = (0.016, 0.016f32);
        // На 2K и выше точка мельче, и квадратиков не видно вовсе. Слабому процессору — сразу так.
        let mut half = !strong() || gust.pic.width() * gust.pic.height() > 1_700_000;
        loop {
            if signals.stop.load(Relaxed) {
                return;
            }
            if !gust.step(dt) {
                show(None);
                return;
            }
            if !signals.busy.swap(true, Relaxed) {
                show(Some(pool.take(|px| gust.draw(px, half))));
            }
            std::thread::sleep(Duration::from_millis(15).saturating_sub(last.elapsed()).max(Duration::from_millis(1)));
            let spent = last.elapsed().as_secs_f32();
            // Не успевает — рисует мельче и уже не дёргается туда-сюда.
            pace += (spent - pace) * 0.5;
            half |= pace > 0.022;
            dt = spent.min(0.036);
            last = Instant::now();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Pixels {
        let mut p = Pixels::new(640, 360);
        for (i, p) in p.make_mut_slice().iter_mut().enumerate() {
            let v = if (i % 640 / 40 + i / 640 / 40) % 2 == 0 { 220 } else { 40 };
            *p = Rgba8Pixel { r: v, g: 90, b: 255 - v, a: 255 };
        }
        p
    }

    fn draw(g: &Gust, half: bool) -> Pixels {
        // Кадр переиспользуется: в нём лежит мусор от прошлого.
        let mut out = Pixels::new(640, 360);
        out.make_mut_slice().fill(Rgba8Pixel { r: 9, g: 9, b: 9, a: 9 });
        g.draw(&mut out, half);
        out
    }

    #[test]
    fn starts_as_the_old_screen_and_leaves_nothing() {
        for (wind, seed) in [(Wind::From([600.0, 20.0]), 1), (Wind::Side(-1.0), 2), (Wind::Side(1.0), 3), (Wind::From([320.0, 180.0]), 4)] {
            let mut g = Gust::new(picture(), wind, [200.0; 3], 0.3, seed);
            for half in [false, true] {
                assert!(draw(&g, half).as_slice() == picture().as_slice(), "до ветра снимок должен стоять точка в точку");
            }
            let mut steps = 1;
            while g.step(1.0 / 60.0) {
                steps += 1;
                let f = draw(&g, steps % 2 == 0);
                // Цвет с умноженной прозрачностью не ярче самой прозрачности: иначе засветы.
                assert!(f.as_slice().iter().all(|p| p.r.max(p.g).max(p.b) as u16 <= p.a as u16 + 1), "{wind:?}, шаг {steps}");
            }
            let left = draw(&g, false).as_slice().iter().map(|p| p.a).max().unwrap();
            assert!(left < 24, "{wind:?}: осталось {left}");
            assert!((20..=75).contains(&steps), "{wind:?}: {steps} кадров");
        }
    }

    #[test]
    fn every_gust_is_different() {
        let frame = |seed| {
            let mut g = Gust::new(picture(), Wind::Side(-1.0), [200.0; 3], 0.3, seed);
            (0..12).for_each(|_| { g.step(1.0 / 60.0); });
            draw(&g, false)
        };
        let (a, b) = (frame(10), frame(987_654));
        let differ = a.as_slice().iter().zip(b.as_slice()).filter(|(a, b)| a.a.abs_diff(b.a) > 20 || a.r.abs_diff(b.r) > 20).count();
        assert!(differ > 640 * 360 / 10, "{differ}");
    }
}
