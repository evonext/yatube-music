//! Переходы из живого дыма. «Дым»: он вырывается из середины экрана, раздувается с завихрениями
//! и так же из середины расходится. «Из дыма»: новый экран собирается из прядей, а остаток дыма
//! ещё пару секунд висит над ним.
//! Это та же жидкость, что у дыма за обложкой (`smoke`): струи толкают воздух, он не сжимается,
//! а обтекает и закручивается, и несёт дым за собой. Рисунка заранее нет, случайны только струи.

use crate::paint;
use crate::smoke::{linear, project, stretch, weights, VH, VW};
use crate::veil::{Act, Cell, Grid, Phase, Pixels};

/// Во сколько раз клетки дыма мельче клеток воздуха.
const K: usize = 4;
const W: usize = VW * K;
const H: usize = VH * K;
/// Середина и половина диагонали экрана в клетках воздуха.
const MID: [f32; 2] = [VW as f32 / 2.0, VH as f32 / 2.0];
const FAR: f32 = 73.5;
/// За сколько секунд дым закрывает экран и за сколько его выдувает.
const FILL: f32 = 0.36;
const OPEN: f32 = 0.5;
/// Шаг расчёта на слабом процессоре и на обычном: чем он мельче, тем ровнее завитки.
const STEP: [f32; 2] = [0.018, 0.0095];

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

struct Air {
    u: Vec<f32>,
    v: Vec<f32>,
    p: Vec<f32>,
    tmp: [Vec<f32>; 4],
    rnd: u32,
}

/// Струя: место и направление в клетках воздуха, размер и сила.
struct Jet {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    size: f32,
    power: f32,
    /// Закрутка вокруг себя.
    spin: f32,
}

/// Клетки сетки вокруг точки: `k` клеток на клетку воздуха, `f` получает номер, сдвиг и вес.
fn spot(x: f32, y: f32, size: f32, k: usize, mut f: impl FnMut(usize, f32, f32, f32)) {
    let (r, k1) = (size * 2.2, k as f32);
    let side = |c: f32, n: usize| (((c - r).max(1.0) * k1) as usize, ((c + r).clamp(1.0, n as f32 - 1.0) * k1) as usize);
    let ((x0, x1), (y0, y1)) = (side(x, VW), side(y, VH));
    for j in y0..y1 {
        for i in x0..x1 {
            let (dx, dy) = (i as f32 / k1 - x, j as f32 / k1 - y);
            f(j * VW * k + i, dx, dy, (-(dx * dx + dy * dy) / (size * size)).exp());
        }
    }
}

impl Air {
    fn new(seed: u32) -> Air {
        let zero = vec![0.0; VW * VH];
        Air { u: zero.clone(), v: zero.clone(), p: zero.clone(), tmp: std::array::from_fn(|_| zero.clone()), rnd: seed | 1 }
    }

    fn rand(&mut self) -> f32 {
        self.rnd ^= self.rnd << 13;
        self.rnd ^= self.rnd >> 17;
        self.rnd ^= self.rnd << 5;
        self.rnd as f32 / u32::MAX as f32
    }

    fn push(&mut self, j: &Jet, k: f32) {
        spot(j.x, j.y, j.size, 1, |i, dx, dy, g| {
            self.u[i] += (j.dx * j.power - dy * j.spin) * g * k;
            self.v[i] += (j.dy * j.power + dx * j.spin) * g * k;
        });
    }

    /// Шаг воздуха. `flood` — сколько клеток воздуха в секунду прибывает в середине,
    /// `twist` — с какой силой всё закручивает вокруг неё.
    fn step(&mut self, dt: f32, flood: f32, twist: f32, curl_k: f32) {
        let (u, v, curl) = (&mut self.u, &mut self.v, &mut self.tmp[0]);
        for y in 1..VH - 1 {
            for x in 1..VW - 1 {
                let i = y * VW + x;
                curl[i] = 0.5 * (v[i + 1] - v[i - 1] - u[i + VW] + u[i - VW]);
            }
        }
        // Завитки, потерянные на грубой сетке, подкручиваются обратно.
        let drag = (-dt * 1.6).exp();
        for y in 1..VH - 1 {
            for x in 1..VW - 1 {
                let i = y * VW + x;
                let (gx, gy) = (curl[i + 1].abs() - curl[i - 1].abs(), curl[i + VW].abs() - curl[i - VW].abs());
                let k = curl_k * dt * curl[i] / (gx * gx + gy * gy + 1e-3).sqrt();
                u[i] = (u[i] + gy * k) * drag;
                v[i] = (v[i] - gx * k) * drag;
            }
        }
        // Общего сноса нет, иначе весь дым уезжает вбок.
        for f in [&mut self.u, &mut self.v] {
            let mean = f.iter().sum::<f32>() / f.len() as f32;
            f.iter_mut().for_each(|v| *v -= mean);
        }
        let [div, next, ..] = &mut self.tmp;
        project(&mut self.u, &mut self.v, &mut self.p, div, next);
        // Прибывающий воздух расталкивает остальной: чем дальше, тем слабее.
        let [au, av, nu, nv] = &mut self.tmp;
        for i in 0..VW * VH {
            let (dx, dy) = ((i % VW) as f32 - MID[0], (i / VW) as f32 - MID[1]);
            let k = 1.0 / (std::f32::consts::TAU * (dx * dx + dy * dy + 30.0));
            (au[i], av[i]) = (self.u[i] + (dx * flood - dy * twist) * k, self.v[i] + (dy * flood + dx * twist) * k);
        }
        for i in 0..VW * VH {
            let (x, y) = ((i % VW) as f32 - au[i] * dt, (i / VW) as f32 - av[i] * dt);
            (nu[i], nv[i]) = (linear(&self.u, x, y), linear(&self.v, x, y));
        }
        std::mem::swap(&mut self.u, nu);
        std::mem::swap(&mut self.v, nv);
    }

    /// Унести дым тем же воздухом.
    fn carry(&self, dye: &mut Vec<f32>, next: &mut Vec<f32>, dt: f32) {
        let ([au, av, ..], step) = (&self.tmp, dt * K as f32);
        let src = &*dye;
        paint::rows(next, W, |y, row| {
            let (mut du, mut dv) = ([0.0; W], [0.0; W]);
            stretch(au, y, &mut du);
            stretch(av, y, &mut dv);
            let (mut at, mut wx, mut wy) = ([0usize; W], [[0.0; W]; 4], [[0.0; W]; 4]);
            for x in 0..W {
                // Из-за края втягивает отражение того, что рядом: повтор крайней строки тянулся бы полосами.
                let back = |c: f32, n: usize| {
                    let far = n as f32 - 2.5;
                    let c = if c < 1.0 { 2.0 - c } else if c > far { 2.0 * far - c } else { c };
                    c.clamp(1.0, far)
                };
                let (sx, sy) = (back(x as f32 - du[x] * step, W), back(y as f32 - dv[x] * step, H));
                let (ix, iy) = (sx as usize, sy as usize);
                at[x] = (iy - 1) * W + ix - 1;
                (du[x], dv[x]) = (sx - ix as f32, sy - iy as f32);
            }
            weights(&du, &mut wx);
            weights(&dv, &mut wy);
            for x in 0..W {
                let s = &src[at[x]..][..3 * W + 4];
                let sum = |i: usize| s[i] * wx[0][x] + s[i + 1] * wx[1][x] + s[i + 2] * wx[2][x] + s[i + 3] * wx[3][x];
                let v = sum(0) * wy[0][x] + sum(W) * wy[1][x] + sum(2 * W) * wy[2][x] + sum(3 * W) * wy[3][x];
                // Не светлее и не темнее соседей: иначе ошибка копится и у края растут пятна.
                let near = [s[W + 1], s[W + 2], s[2 * W + 1], s[2 * W + 2]];
                row[x] = v.max(near[0].min(near[1]).min(near[2].min(near[3]))).min(near[0].max(near[1]).max(near[2].max(near[3])));
            }
        });
        std::mem::swap(dye, next);
    }
}

/// Новый экран, рассыпанный в дым: кадры от целого до развеянного. Показывают их задом наперёд,
/// и экран собирается из дыма, причём точка в точку.
struct Scatter {
    /// Сдвиг картинки в клетках (x, y), сколько её рассыпалось и дым её цвета с густотой, см. [`UNIT`].
    frames: Vec<Vec<[i16; 8]>>,
    /// Новый экран, размытый до пятен: фон, на котором всё собирается, 0…255.
    plate: Vec<[f32; 3]>,
}

/// Сколько единиц хранения в одной: сдвиг, доля и дым.
const UNIT: [f32; 8] = [128.0, 128.0, 16_000.0, 8_000.0, 8_000.0, 8_000.0, 8_000.0, 0.0];
/// Клетки рассыпанной картинки втрое мельче клеток воздуха.
const SK: usize = 3;
const SW: usize = VW * SK;
const SH: usize = VH * SK;
/// За сколько секунд экран собирается и сколько над ним висит остаток дыма.
const FORM: f32 = 0.62;
const TAIL: f32 = 2.0;

impl Scatter {
    /// `grid` — сетка дыма: рассыпанная картинка лежит на ней же, только клетки крупнее.
    fn new(pic: &Pixels, grid: Grid, seed: u32) -> Scatter {
        let k = K as f32 / SK as f32;
        let (cell, off) = (grid.cell * k, grid.off);
        let (pw, ph, src) = (pic.width() as i32, pic.height() as i32, pic.as_slice());
        let mut tone = vec![[0.0f32; 3]; SW * SH];
        paint::rows(&mut tone, SW, |j, row| {
            for (i, o) in row.iter_mut().enumerate() {
                let at = |i: usize, off: f32, n: i32| ((i as f32 * cell - off) as i32).clamp(0, n - 1);
                let (x0, x1, y0, y1) = (at(i, off[0], pw), at(i + 1, off[0], pw), at(j, off[1], ph), at(j + 1, off[1], ph));
                let (mut s, mut n) = ([0u32; 3], 0u32);
                for y in (y0..=y1).step_by(2) {
                    for p in &src[(y * pw + x0) as usize..=(y * pw + x1) as usize] {
                        s = [s[0] + p.r as u32, s[1] + p.g as u32, s[2] + p.b as u32];
                        n += 1;
                    }
                }
                *o = s.map(|v| v as f32 / n as f32);
            }
        });
        let mut plate = tone.clone();
        const S: f32 = 0.9;
        for row in plate.chunks_mut(SW) {
            for x in 1..SW { for k in 0..3 { row[x][k] += (row[x - 1][k] - row[x][k]) * S; } }
            for x in (0..SW - 1).rev() { for k in 0..3 { row[x][k] += (row[x + 1][k] - row[x][k]) * S; } }
        }
        for i in SW..SW * SH { for k in 0..3 { plate[i][k] += (plate[i - SW][k] - plate[i][k]) * S; } }
        for i in (0..SW * (SH - 1)).rev() { for k in 0..3 { plate[i][k] += (plate[i + SW][k] - plate[i][k]) * S; } }
        // Дымит то, что выделяется на фоне: обложка, буквы, кнопки.
        let stuff: Vec<f32> = tone.iter().zip(&plate).map(|(t, p)| {
            let d = (0..3).map(|k| (t[k] - p[k]).abs()).fold(0.0, f32::max);
            smooth(4.0, 70.0, d)
        }).collect();

        let mut air = Air::new(seed ^ 0x5bd1_e995);
        const DT: f32 = 1.0 / 40.0;
        let count = (FORM / DT) as usize;
        let mut now = vec![[0.0f32; 8]; SW * SH];
        let mut next = now.clone();
        let mut frames = Vec::with_capacity(count + 1);
        let pack = |now: &[[f32; 8]]| -> Vec<[i16; 8]> { now.iter().map(|c| std::array::from_fn(|i| (c[i] * UNIT[i]) as i16)).collect() };
        frames.push(pack(&now));
        for n in 0..count {
            let t = n as f32 / count as f32;
            // Сначала еле шевелится, потом расходится всё сильнее: собираться будет наоборот, с
            // мягкой посадкой.
            let rise = 0.15 + 2.2 * t * t;
            for _ in 0..21 {
                let size = 2.0 + 6.0 * air.rand();
                let jet = Jet { x: air.rand() * VW as f32, y: air.rand() * VH as f32, dx: air.rand() - 0.5, dy: air.rand() * 0.6 - 0.7, size, power: 90.0 * rise, spin: (air.rand() - 0.5) * 420.0 * rise / size };
                air.push(&jet, 1.0);
            }
            air.step(DT, 0.0, 0.0, 10.0 * rise);
            let [au, av, ..] = &air.tmp;
            let (src, fade) = (&now, (-DT * 1.1).exp());
            paint::rows(&mut next, SW, |y, row| {
                let (mut du, mut dv) = ([0.0; SW], [0.0; SW]);
                stretch(au, y, &mut du);
                stretch(av, y, &mut dv);
                for (x, o) in row.iter_mut().enumerate() {
                    let (dx, dy) = (du[x] * DT * SK as f32, dv[x] * DT * SK as f32);
                    let (sx, sy) = ((x as f32 - dx).clamp(0.0, SW as f32 - 1.001), (y as f32 - dy).clamp(0.0, SH as f32 - 1.001));
                    let (ix, iy) = (sx as usize, sy as usize);
                    let (i, tx, ty) = (iy * SW + ix, sx - ix as f32, sy - iy as f32);
                    let (a, b, c, d) = (&src[i], &src[i + 1], &src[i + SW], &src[i + SW + 1]);
                    let (ka, kb, kc, kd) = ((1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty);
                    let mut c: [f32; 8] = std::array::from_fn(|n| a[n] * ka + b[n] * kb + c[n] * kc + d[n] * kd);
                    (c[0], c[1]) = (c[0] + dx, c[1] + dy);
                    c[3..].iter_mut().for_each(|s| *s *= fade);
                    // Крошится там, где сильнее тянет.
                    let pull = dx.hypot(dy);
                    let lost = (DT * (0.8 + 12.0 * t + 4.5 * pull) * (0.3 + 2.6 * t)).min(1.0 - c[2]);
                    c[2] += lost;
                    let (px, py) = ((x as f32 - c[0]).clamp(0.0, SW as f32 - 1.0) as usize, (y as f32 - c[1]).clamp(0.0, SH as f32 - 1.0) as usize);
                    let i = py * SW + px;
                    let much = lost * stuff[i] * 2.2;
                    for k in 0..3 {
                        c[3 + k] += much * tone[i][k] / 255.0;
                    }
                    c[6] += much;
                    *o = c;
                }
            });
            std::mem::swap(&mut now, &mut next);
            frames.push(pack(&now));
        }
        Scatter { frames, plate }
    }

    /// Клетка сетки дыма в кадре `at` (дробном): сдвиг, доля потерянного, дым.
    fn sample(&self, at: f32, y: usize, out: &mut [[f32; 8]; W]) {
        let at = at.clamp(0.0, self.frames.len() as f32 - 1.001);
        let (n, t) = (at as usize, at.fract());
        let (one, two) = (&self.frames[n], &self.frames[n + 1]);
        let to = |c: usize, n: usize| {
            let c = ((c as f32 + 0.5) * SK as f32 / K as f32 - 0.5).clamp(0.0, n as f32 - 1.001);
            (c as usize, c.fract())
        };
        let (iy, ty) = to(y, SH);
        let mut line = [[0.0f32; 8]; SW];
        for (x, o) in line.iter_mut().enumerate() {
            let i = iy * SW + x;
            let (a, b, c, d) = (&one[i], &one[i + SW], &two[i], &two[i + SW]);
            *o = std::array::from_fn(|k| {
                let (p, q) = (a[k] as f32 + (b[k] as f32 - a[k] as f32) * ty, c[k] as f32 + (d[k] as f32 - c[k] as f32) * ty);
                p + (q - p) * t
            });
        }
        for (x, o) in out.iter_mut().enumerate() {
            let (ix, tx) = to(x, SW);
            *o = std::array::from_fn(|k| (line[ix][k] + (line[ix + 1][k] - line[ix][k]) * tx) * if k < 7 { 1.0 / UNIT[k] } else { 0.0 });
        }
    }

    fn plate(&self, x: usize, y: usize) -> [f32; 3] {
        self.plate[(y * SK / K).min(SH - 1) * SW + (x * SK / K).min(SW - 1)]
    }
}

pub struct Burst {
    /// «Из дыма»: новый экран собирается, а не открывается. Рассыпает его другой поток.
    form: bool,
    scatter: Option<Scatter>,
    making: Option<std::sync::mpsc::Receiver<Scatter>>,
    seed: u32,
    grid: Grid,
    air: Air,
    dye: Vec<f32>,
    next: Vec<f32>,
    /// Размытый дым: мягкое тело облака под прядями.
    haze: Vec<f32>,
    /// Насколько задымлено и там, куда струи не дошли, 0…1.
    fume: f32,
    jets: Vec<Jet>,
    /// Сколько струй должно было вырваться к этому времени.
    due: f32,
    eddies: f32,
    way: f32,
    twist: f32,
    t: f32,
    open: Option<f32>,
    /// Тёмный и освещённый дым, 0…255.
    ink: [[f32; 3]; 2],
}

impl Burst {
    pub fn new([pw, ph]: [f32; 2], ink: [[f32; 3]; 2], form: bool, seed: u32) -> Burst {
        // Сетка накрывает экран целиком, лишнее по краям обрезано.
        let cell = (pw / (W - 8) as f32).max(ph / (H - 8) as f32);
        let mut air = Air::new(seed);
        let twist = if air.rand() < 0.5 { -1.0 } else { 1.0 } * (0.1 + 0.1 * air.rand());
        Burst {
            form,
            scatter: None,
            making: None,
            seed,
            grid: Grid { w: W, h: H, cell, off: [(W as f32 * cell - pw) / 2.0, (H as f32 * cell - ph) / 2.0] },
            air,
            dye: vec![0.0; W * H],
            next: vec![0.0; W * H],
            haze: vec![0.0; VW * VH],
            fume: 0.0,
            jets: Vec::new(),
            due: 0.0,
            eddies: 0.0,
            way: seed as f32 % 6.283,
            twist,
            t: 0.0,
            open: None,
            ink,
        }
    }

    /// Новые струи из середины: `dye` — сколько в них дыма, вперемешку с чистым воздухом.
    fn spout(&mut self, n: f32, power: f32, dye: f32) {
        self.due += n;
        while self.due >= 1.0 {
            self.due -= 1.0;
            let a = &mut self.air;
            // Веером, через золотой угол: иначе они случайно складываются в одну большую.
            self.way += 2.4 + 0.5 * (a.rand() - 0.5);
            let (s, c) = self.way.sin_cos();
            let (r, tilt, size) = (1.0 + 7.0 * a.rand(), a.rand() * 1.6 - 0.8, 2.0 + 3.6 * a.rand());
            let (x, y) = (MID[0] + c * r * 1.4, MID[1] + s * r);
            // Дым рождается мелкими комками, дальше их тянет в пряди.
            for _ in 0..9 {
                let (at, up, k) = (a.rand() * 2.0 - 1.0, a.rand() * 2.0 - 1.0, a.rand());
                let (grain, thick) = (0.6 + 2.0 * a.rand(), dye * (0.12 + 0.88 * k * k));
                spot(x + at * size * 1.3, y + up * size * 1.3, grain, K, |i, _, _, g| self.dye[i] += (thick - self.dye[i]) * (g * 1.1).min(0.8));
            }
            let power = power * (0.35 + 0.65 * a.rand());
            self.jets.push(Jet { x, y, dx: c - s * tilt, dy: s + c * tilt, size, power, spin: (a.rand() - 0.5) * power * 0.55 / size });
        }
    }

    /// Мелкие вихри в случайных местах не дальше `far` от середины.
    fn churn(&mut self, n: f32, far: f32, spin: f32) {
        self.eddies += n;
        while self.eddies >= 1.0 {
            self.eddies -= 1.0;
            let a = &mut self.air;
            let (s, c) = (a.rand() * std::f32::consts::TAU).sin_cos();
            let (r, size) = (far * a.rand().sqrt(), 1.4 + 3.6 * a.rand() * a.rand());
            let spin = (a.rand() - 0.5) * spin / size;
            a.push(&Jet { x: MID[0] + c * r, y: MID[1] + s * r, dx: 0.0, dy: 0.0, size, power: 0.0, spin }, 1.0);
        }
    }

    fn fly(&mut self, dt: f32) {
        self.t += dt;
        let area = std::f32::consts::PI * FAR * FAR;
        let (flood, twist) = match self.open {
            None => {
                let k = (1.0 - self.t / FILL).max(0.0);
                if k > 0.0 {
                    self.spout(110.0 * dt / FILL, 400.0 * (0.4 + 0.6 * k), 1.9);
                }
                // Вихри по всему облаку: крупный клуб распадается на мелкие.
                self.churn(520.0 * dt, FAR * (0.15 + self.t / FILL).min(1.0).sqrt(), 560.0 * (0.25 + k));
                (area / FILL * (0.08 + 1.3 * k * smooth(-0.02, 0.1, self.t)), area / FILL * self.twist * (0.1 + 1.2 * k))
            }
            // Дым успокаивается и висит, пока из него всё собирается, а остаток тает уже над экраном.
            Some(s) if self.form => {
                self.churn(90.0 * dt, FAR, if s < FORM { 150.0 } else { 60.0 });
                (0.0, 0.0)
            }
            Some(s) => {
                if s < 0.6 * OPEN {
                    self.spout(60.0 * dt / OPEN, 460.0, 0.35);
                }
                self.churn(400.0 * dt, FAR, 520.0);
                let k = smooth(0.0, 0.12, s) * (1.0 - 0.5 * smooth(0.5, 1.0, s / OPEN));
                (area / OPEN * 1.7 * k, area / OPEN * self.twist * 1.4 * k)
            }
        };
        let mut jets = std::mem::take(&mut self.jets);
        for j in &mut jets {
            self.air.push(j, dt / 0.03);
            j.power *= (-dt / 0.05).exp();
            j.spin *= (-dt / 0.08).exp();
        }
        jets.retain(|j| j.power > 6.0);
        self.jets = jets;
        self.air.step(dt, flood, twist, 26.0);
        self.air.carry(&mut self.dye, &mut self.next, dt);
        match self.open {
            // Задымление: к концу дым есть и там, куда струи не дошли.
            None => self.fume = smooth(0.3, 1.0, self.t / FILL),
            Some(s) if self.form => {
                let k = smooth(-0.3, 0.3, s / FORM);
                let fade = (-dt * if s < FORM { 4.6 * k } else { 0.4 + 2.6 * smooth(0.2, 1.0, (s - FORM) / TAIL) }).exp();
                let thin = dt * 0.02;
                self.dye.iter_mut().for_each(|d| *d = (*d * fade - thin).max(0.0));
                self.fume = 1.0 - smooth(0.0, 0.4, s / FORM);
            }
            // Потом он тает, тонкое раньше.
            Some(s) => {
                let k = smooth(0.0, 1.0, s / OPEN);
                let (fade, thin) = ((-dt * 8.0 * k).exp(), dt * 0.9 * k);
                self.dye.iter_mut().for_each(|d| *d = (*d * fade - thin).max(0.0));
                self.fume = 1.0 - smooth(0.0, 0.4, s / OPEN);
            }
        }
    }

    fn blur(&mut self) {
        let h = &mut self.haze;
        for (i, h) in h.iter_mut().enumerate() {
            let at = (i / VW * K) * W + i % VW * K;
            *h = (0..K).map(|y| self.dye[at + y * W..at + y * W + K].iter().sum::<f32>()).sum::<f32>() / (K * K) as f32;
        }
        // Сглаживание туда и обратно по строкам и столбцам: ширина не влияет на цену.
        const S: f32 = 0.55;
        for row in h.chunks_mut(VW) {
            for x in 1..VW { row[x] += (row[x - 1] - row[x]) * S; }
            for x in (0..VW - 1).rev() { row[x] += (row[x + 1] - row[x]) * S; }
        }
        for i in VW..VW * VH { h[i] += (h[i - VW] - h[i]) * S; }
        for i in (0..VW * (VH - 1)).rev() { h[i] += (h[i + VW] - h[i]) * S; }
    }
}

impl Act for Burst {
    fn grid(&self) -> Grid {
        self.grid
    }

    fn arrive(&mut self, new: &Pixels) {
        if self.form {
            let (tx, rx) = std::sync::mpsc::channel();
            let (new, grid, seed) = (new.clone(), self.grid, self.seed);
            std::thread::spawn(move || tx.send(Scatter::new(&new, grid, seed)));
            self.making = Some(rx);
            return;
        }
        (self.open, self.due) = (Some(0.0), 0.0);
        // Первый удар чистого воздуха — сразу.
        self.spout(6.0, 300.0, 0.2);
    }

    fn step(&mut self, dt: f32) -> Phase {
        let n = (dt / STEP[paint::strong() as usize]).ceil().clamp(1.0, 5.0);
        (0..n as usize).for_each(|_| self.fly(dt / n));
        self.blur();
        if let Some(s) = self.making.as_ref().and_then(|m| m.try_recv().ok()) {
            (self.scatter, self.making, self.open) = (Some(s), None, Some(0.0));
        }
        match &mut self.open {
            None if self.t < FILL => Phase::Go,
            None => Phase::Wait,
            Some(s) if self.form => {
                *s += dt;
                if *s < FORM { Phase::Go } else if *s < FORM + TAIL { Phase::Tail } else { Phase::Over }
            }
            Some(s) => {
                *s += dt;
                if *s < OPEN * 0.6 || (*s < OPEN * 1.3 && self.dye.iter().step_by(5).any(|d| *d > 0.02)) { Phase::Go } else { Phase::Over }
            }
        }
    }

    fn cells(&self, out: &mut [Cell]) {
        const D: usize = 2;
        let Burst { dye, haze, fume, ink: [deep, lit], .. } = self;
        // Под плотным дымом старый экран незаметно сменяется новым.
        let seen = self.open.map_or(0.0, |s| smooth(0.0, 0.07, s));
        // Тело облака темнее прядей.
        let rest = if self.form { self.open.map_or(0.0, |s| smooth(0.55, 1.0, s / FORM)) } else { 0.0 };
        let dark = deep.map(|c| c * 0.8);
        let (scatter, open, wide) = (&self.scatter, self.open, self.grid.cell * K as f32 / SK as f32);
        paint::rows(out, W, |y, row| {
            let line = |y: usize| -> &[f32; W] { dye[y * W..(y + 1) * W].try_into().unwrap() };
            let (up, mid, down) = (line(y.saturating_sub(D)), line(y), line((y + D).min(H - 1)));
            let mut soft = [0.0; W];
            stretch(haze, y, &mut soft);
            // Собирается к концу мягко: последние кадры самые медленные.
            let mut bits = [[0.0; 8]; W];
            let making = scatter.as_ref().zip(open).filter(|(_, s)| *s < FORM);
            if let Some((sc, s)) = making {
                sc.sample((1.0 - s / FORM) * (sc.frames.len() - 1) as f32, y, &mut bits);
            }
            let dy = H as f32 / 2.0 - y as f32;
            for (x, o) in row.iter_mut().enumerate() {
                let (d, h, dx) = (mid[x], soft[x], W as f32 / 2.0 - x as f32);
                let r2 = dx * dx + dy * dy + 1.0;
                // Свет идёт из середины: склоны клубов, обращённые к ней, светлее.
                let slope = ((mid[x.saturating_sub(D)] - mid[(x + D).min(W - 1)]) * dx + (up[x] - down[x]) * dy) / r2.sqrt();
                let strand = d * d / (0.5 + d * d);
                let l = ((0.56 * strand + 0.42 * h / (0.5 + h) - 0.1 * slope / (0.6 + h)) * (0.8 + 0.4 / (1.0 + r2 / 12000.0))).clamp(0.0, 1.0);
                // Остаток держится прядями, а не ровной пеленой.
                let body = 0.4 * d + 1.6 * h * h.sqrt();
                let body = body + (2.0 * (d - 0.45 * h).max(0.0) - body) * rest;
                let a = 1.0 - (1.0 - 0.97 * fume) * (-3.0 * body).exp();
                let c = |i: usize| (dark[i] + (lit[i] - dark[i]) * l) * a;
                *o = [c(0), c(1), c(2), (1.0 - a) * seen, (1.0 - a) * (1.0 - seen), 0.0, 0.0, a];
                if let Some((sc, s)) = making {
                    let [dx, dy, lost, r, g, b, thick, _] = bits[x];
                    let whole = 1.0 - smooth(0.0, 0.9, lost);
                    // Дым цвета самих вещей: густеет, пока они собираются.
                    let own = 1.0 - (-2.4 * thick).exp();
                    let own = own * smooth(0.0, 0.25, s / FORM);
                    let plate = sc.plate(x, y);
                    let under = (1.0 - a) * seen;
                    for (k, c) in [r, g, b].into_iter().enumerate() {
                        o[k] += under * (own * c / thick.max(1e-3) * 255.0 + (1.0 - own) * (1.0 - whole) * plate[k]);
                    }
                    
                    (o[3], o[5], o[6]) = (under * (1.0 - own) * whole, dx * wide, dy * wide);
                }
            }
        });
    }
}
