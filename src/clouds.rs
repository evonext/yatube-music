//! Переход «Клубы»: плотные клубы закрывают старый экран и расходятся прядями над новым.

use crate::paint;
use crate::smoke::noise;
use crate::veil::{Act, Cell, Grid, Phase};

const COARSE: usize = 4;
/// Сколько секунд сгущаются и сколько расходятся.
const RISE: f32 = 0.32;
const FALL: f32 = 0.55;

pub struct Clouds {
    grid: Grid,
    /// Фон под клубами, тёмный и освещённый дым, 0…255.
    ink: [[f32; 3]; 3],
    from: [f32; 2],
    seed: [f32; 2],
    unit: f32,
    far: f32,
    bend: Vec<[f32; 2]>,
    body: Vec<f32>,
    t: f32,
    /// Новый экран на месте: сколько уже расходятся.
    fall: Option<f32>,
}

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

impl Clouds {
    /// `from` — откуда идут клубы, в точках экрана; `scale` — точек экрана в логической.
    pub fn new([pw, ph]: [f32; 2], from: [f32; 2], ink: [[f32; 3]; 3], scale: f32, seed: u32) -> Clouds {
        let cell = (pw / 400.0).max(2.0);
        let (w, h) = (((pw / cell).ceil() as usize).max(8), ((ph / cell).ceil() as usize).max(8));
        Clouds {
            grid: Grid { w, h, cell, off: [0.0; 2] },
            ink,
            from,
            seed: [(seed % 7919) as f32 * 0.37, (seed / 7919 % 7919) as f32 * 0.41],
            unit: 210.0 * scale,
            far: [(0.0, 0.0), (pw, 0.0), (0.0, ph), (pw, ph)].map(|(x, y)| (x - from[0]).hypot(y - from[1])).into_iter().fold(1.0, f32::max),
            bend: vec![[0.0; 2]; (w / COARSE + 2) * (h / COARSE + 2)],
            body: vec![0.0; w * h],
            t: 0.0,
            fall: None,
        }
    }

    /// Точка клетки относительно источника и место на рисунке: он растягивается вокруг
    /// источника и плывёт вверх.
    fn at(&self) -> impl Fn(f32, f32) -> [f32; 4] {
        let Clouds { grid: Grid { cell, .. }, from, seed, unit, t, .. } = *self;
        let grow = 1.0 / (1.0 + 0.55 * t);
        move |x, y| {
            let (dx, dy) = ((x + 0.5) * cell - from[0], (y + 0.5) * cell - from[1]);
            [dx, dy, dx * grow / unit + seed[0], dy * grow / unit + t * 0.35 + seed[1]]
        }
    }
}

impl Act for Clouds {
    fn grid(&self) -> Grid {
        self.grid
    }

    fn arrive(&mut self, _new: &crate::veil::Pixels) {
        self.fall = Some(0.0);
    }

    fn step(&mut self, dt: f32) -> Phase {
        self.t += dt;
        match &mut self.fall {
            Some(s) => *s += dt,
            None if self.t < RISE => return Phase::Go,
            None => {}
        }
        let (at, t, w) = (self.at(), self.t, self.grid.w);
        let bw = w / COARSE + 2;
        let mut bend = std::mem::take(&mut self.bend);
        paint::rows(&mut bend, bw, |j, row| {
            for (i, b) in row.iter_mut().enumerate() {
                let [.., x, y] = at((i * COARSE) as f32, (j * COARSE) as f32);
                let (a1, a2) = (fbm(x + t * 0.25, y, 2) - 0.5, fbm(x + 5.2, y + 1.3 - t * 0.2, 2) - 0.5);
                let (x, y) = (x + 2.6 * a1, y + 2.6 * a2);
                *b = [3.0 * (fbm(x + 1.7, y + 9.2 + t * 0.3, 3) - 0.5), 3.0 * (fbm(x + 8.3 - t * 0.2, y + 2.8, 3) - 0.5)];
            }
        });
        paint::rows(&mut self.body, w, |j, row| {
            let (fy, ty) = (j / COARSE, (j % COARSE) as f32 / COARSE as f32);
            for (i, o) in row.iter_mut().enumerate() {
                let (fx, tx) = (i / COARSE, (i % COARSE) as f32 / COARSE as f32);
                let b = |k: usize| {
                    let g = |x: usize, y: usize| bend[y * bw + x][k];
                    let (a, b) = (g(fx, fy) + (g(fx + 1, fy) - g(fx, fy)) * tx, g(fx, fy + 1) + (g(fx + 1, fy + 1) - g(fx, fy + 1)) * tx);
                    a + (b - a) * ty
                };
                let [.., x, y] = at(i as f32, j as f32);
                *o = smooth(0.18, 0.82, fbm(x * 1.5 + b(0), y * 1.5 + b(1), 4));
            }
        });
        self.bend = bend;
        match self.fall {
            None => Phase::Wait,
            Some(s) if s < FALL => Phase::Go,
            _ => Phase::Over,
        }
    }

    fn cells(&self, out: &mut [Cell]) {
        let Clouds { grid: Grid { w, h, .. }, far, ink: [back, deep, lit], .. } = *self;
        let (at, body) = (self.at(), &self.body);
        // Насколько закрыто: сначала растёт, потом убывает.
        let (rise, c) = match self.fall {
            None => {
                let k = (self.t / RISE).min(1.0);
                (true, k * (2.0 - k))
            }
            Some(s) => (false, 1.0 - smooth(0.0, FALL, s)),
        };
        paint::rows(out, w, |j, row| {
            for (i, o) in row.iter_mut().enumerate() {
                let n = body[j * w + i];
                let [dx, dy, ..] = at(i as f32, j as f32);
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
                let (new, old) = if rise { (0.0, 1.0 - a) } else { (1.0 - a, 0.0) };
                *o = [c(0), c(1), c(2), new, old, 0.0, 0.0, a];
            }
        });
    }
}
