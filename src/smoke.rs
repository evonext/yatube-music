//! Дым под бас за обложкой полноэкранного плеера: маленькая симуляция жидкости на процессоре.
//! Скорости живут на сетке `VW`×`VH`, сам дым — на более частой, в точки окна его переводит `paint`.

use crate::paint::{self, Scene};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Во сколько раз дым на ПК подробнее, чем на телефоне. Сетка скоростей одна и та же, поэтому
/// и движется он одинаково.
const FINE: usize = if cfg!(target_os = "android") { 1 } else { 2 };
// Телефон держат и стоя, и лёжа: квадрат годится в обе стороны и считается быстрее.
pub const W: usize = if cfg!(target_os = "android") { 240 } else { 384 * FINE };
pub const H: usize = if cfg!(target_os = "android") { 240 } else { 216 * FINE };
/// Поле по краям, где дым обрывается: в кадр оно не попадает.
const M: usize = 4 * FINE;
pub const FW: usize = W - 2 * M;
pub const FH: usize = H - 2 * M;
const K: usize = 3 * FINE;
pub const VW: usize = W / K;
pub const VH: usize = H / K;
/// Сколько струй выбивает удар.
const JETS: usize = 16;

/// Ручки из настроек, 1 — как задумано: густота, сила удара и скорость.
#[derive(Clone, Copy)]
pub struct Tune {
    pub density: f32,
    pub kick: f32,
    pub speed: f32,
}

/// Что с дымом на паузе: рассеяться, тихо тлеть или дымить под метроном.
#[derive(Clone, Copy, PartialEq)]
pub enum Rest {
    Clear,
    Idle,
    Beat,
}

/// Что сейчас на экране: середина обложки и половина её стороны в клетках [`W`]×[`H`],
/// цвета тёмного и освещённого дыма, играет ли музыка, что под дымом. `place` — номер экрана:
/// он возвращается вместе с кадром.
#[derive(Clone, Copy)]
pub struct View {
    pub place: i32,
    pub scene: Scene,
    pub cover: [f32; 3],
    pub color: [[f32; 3]; 2],
    pub playing: bool,
    pub rest: Rest,
    pub tune: Tune,
}

/// Тёмный и освещённый дым: `kind` 0 — в тон обложки (оттенок и насыщенность `h`, `s`), 1 — белый,
/// 2 — переливающийся. За белым названием на «Моей волне» дым сочнее и темнее.
pub fn colors(kind: i32, (h, s): (f32, f32), wave: bool) -> [[f32; 3]; 2] {
    let (h, s) = match kind {
        1 => (0.0, 0.0),
        2 => {
            let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
            ((ms / 50 % 360) as f32, 1.0)
        }
        _ => (h, s / 100.0),
    };
    let shades = if wave { [(s * 0.9, 0.36), (s * 0.9, 0.74)] } else { [(s * 0.7, 0.4), (s * 0.6, 0.84)] };
    shades.map(|(s, l): (f32, f32)| {
        let a = s * l.min(1.0 - l);
        [0.0, 8.0, 4.0].map(|n| {
            let k = (n + h / 30.0) % 12.0;
            (l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0
        })
    })
}

/// Обложка из точек окна `w`×`h` в клетки: кадр растянут по окну с обрезкой краёв.
pub fn cover([w, h]: [f32; 2], [x, y, half]: [f32; 3]) -> [f32; 3] {
    let scale = (w / FW as f32).max(h / FH as f32).max(0.1);
    [(x - w / 2.0) / scale + W as f32 / 2.0, (y - h / 2.0) / scale + H as f32 / 2.0, half / scale]
}

/// Порыв, который ждёт дым: откуда (доли окна) и вбок ли, −1 или 1.
static PUSH: Mutex<Option<([f32; 2], f32)>> = Mutex::new(None);

/// Идёт переход: ему нужнее процессор, дым на фоне считается вдвое реже.
#[allow(dead_code)]
pub static CALM: AtomicBool = AtomicBool::new(false);

/// Кадры собирает переход: дым под ним стоит, чтобы не отнимать процессор.
#[allow(dead_code)]
pub static HOLD: AtomicBool = AtomicBool::new(false);

/// Толкнуть дым на фоне вместе с переходом.
#[allow(dead_code)]
pub fn push(from: ([f32; 2], f32)) {
    *PUSH.lock().unwrap_or_else(|e| e.into_inner()) = Some(from);
}

/// Считает дым в своём потоке, пока `view` держит кто-то ещё. На слабом процессоре кадров
/// становится меньше: поток отдыхает не меньше, чем считает.
pub fn spawn(view: Arc<Mutex<View>>, bass: fn() -> f32, show: impl Fn(SharedPixelBuffer<Rgba8Pixel>, i32) + Send + 'static) {
    std::thread::spawn(move || {
        let mut smoke = Smoke::new();
        let mut px = vec![[0.0; 4]; FW * FH];
        let mut last = Instant::now();
        let mut shown = None;
        while Arc::strong_count(&view) > 1 {
            if HOLD.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(8));
                last = Instant::now();
                continue;
            }
            let now = Instant::now();
            let v = *view.lock().unwrap_or_else(|e| e.into_inner());
            (smoke.tune, smoke.round) = (v.tune, v.rest == Rest::Idle);
            let level = match v.rest {
                _ if v.playing => Some(bass()),
                Rest::Clear => None,
                Rest::Idle => Some(0.0),
                Rest::Beat => Some(0.4 * (-(smoke.clock % 0.6) / 0.1).exp()),
            };
            // Без дыма кадр нужен, только если поменялся сам фон.
            if level.is_some() || smoke.alive() || shown != Some(v.scene) {
                shown = Some(v.scene);
                if let Some((at, side)) = PUSH.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let [w, h] = v.scene.size.map(|n| n as f32);
                    let [x, y, _] = cover([w, h], [at[0] * w, at[1] * h, 1.0]);
                    smoke.gust([x / K as f32, y / K as f32], side);
                }
                smoke.step((now - last).as_secs_f32(), level, v.cover);
                smoke.draw(&mut px, v.color, v.cover);
                show(paint::compose(&px, FW, place(v.scene.size), &v.scene), v.place);
            }
            last = now;
            let spent = now.elapsed();
            let rest = if CALM.load(Ordering::Relaxed) { 66 } else { 33 };
            // Сменился экран — его дым нужен сразу, переход ждёт.
            let until = Instant::now() + Duration::from_millis(rest).saturating_sub(spent).max(spent);
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                std::thread::sleep(left.min(Duration::from_millis(4)));
                if view.lock().unwrap_or_else(|e| e.into_inner()).place != v.place {
                    break;
                }
            }
        }
    });
}

/// Дым накрывает кадр целиком, лишнее по краям обрезано.
pub fn place(size: [usize; 2]) -> [f32; 4] {
    let [w, h] = size.map(|n| n as f32);
    let k = (w / FW as f32).max(h / FH as f32);
    let (sw, sh) = (FW as f32 * k, FH as f32 * k);
    [(w - sw) / 2.0, (h - sh) / 2.0, sw, sh]
}

/// Струя из-под края обложки: место и направление в клетках скоростей, живёт доли секунды.
struct Jet {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    size: f32,
    power: f32,
}

pub struct Smoke {
    u: Vec<f32>,
    v: Vec<f32>,
    p: Vec<f32>,
    dye: Vec<f32>,
    next: Vec<f32>,
    /// Размытый дым: мягкое тело облака под прядями.
    haze: Vec<f32>,
    /// Черновики размером с сетку скоростей.
    tmp: [Vec<f32>; 4],
    jets: Vec<Jet>,
    pub tune: Tune,
    /// На «Моей волне» обложки нет: дым идёт не от краёв квадрата, а из круга.
    pub round: bool,
    /// Настоящее время; `time` идёт с выбранной скоростью.
    clock: f32,
    time: f32,
    seed: u32,
    /// Самый громкий бас последних секунд и средний уровень: от них считается удар.
    peak: f32,
    mean: f32,
    level: f32,
    since_kick: f32,
    push: f32,
    thickest: f32,
    /// Сколько дыма на экране в среднем: чем больше, тем меньше добавляется нового.
    amount: f32,
}

impl Smoke {
    pub fn new() -> Smoke {
        let (small, big) = (vec![0.0; VW * VH], vec![0.0; W * H]);
        Smoke {
            u: small.clone(),
            v: small.clone(),
            p: small.clone(),
            dye: big.clone(),
            next: big,
            tmp: std::array::from_fn(|_| small.clone()),
            haze: small,
            jets: Vec::new(),
            tune: Tune { density: 1.0, kick: 1.0, speed: 1.0 },
            round: false,
            clock: 0.0,
            time: 0.0,
            seed: 0x9E37_79B9,
            peak: 0.0,
            mean: 0.0,
            level: 0.0,
            since_kick: 1.0,
            push: 0.0,
            thickest: 0.0,
            amount: 0.0,
        }
    }

    /// Порыв ветра от точки во все стороны или вбок.
    fn gust(&mut self, [x, y]: [f32; 2], side: f32) {
        for j in 1..VH - 1 {
            for i in 1..VW - 1 {
                let (dx, dy) = (i as f32 - x, j as f32 - y);
                let r = dx.hypot(dy) + 4.0;
                let (nx, ny) = if side != 0.0 { (side, 0.0) } else { (dx / r, dy / r) };
                let k = 130.0 * (0.5 + noise(i as f32 * 0.11 + self.time, j as f32 * 0.11));
                self.u[j * VW + i] += nx * k;
                self.v[j * VW + i] += ny * k;
            }
        }
    }

    /// Остался ли на экране видимый дым.
    pub fn alive(&self) -> bool {
        self.thickest > 0.02
    }

    fn rand(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }

    /// Шаг на `dt` секунд. `bass` — уровень баса в любых единицах, `None` на паузе.
    /// `cover` — середина обложки и половина её стороны в клетках кадра.
    pub fn step(&mut self, dt: f32, bass: Option<f32>, cover: [f32; 3]) {
        let dt = dt.clamp(0.0, 0.05);
        let cover = cover.map(|c| c / K as f32);
        self.clock += dt;
        self.listen(dt, bass, cover);
        let dt = dt * self.tune.speed.clamp(0.1, 2.0);
        self.time += dt;
        self.emit(dt, bass.is_some(), cover);
        self.forces(dt);
        let [div, next, ..] = &mut self.tmp;
        project(&mut self.u, &mut self.v, &mut self.p, div, next);
        self.advect(dt, cover);
    }

    /// Громкость у треков разная, поэтому бас меряется от своего же недавнего максимума,
    /// а удар — это подъём над недавним средним.
    fn listen(&mut self, dt: f32, bass: Option<f32>, cover: [f32; 3]) {
        let bass = bass.unwrap_or(0.0).max(0.0);
        self.peak = (self.peak * (-dt / 5.0).exp()).max(bass).max(1e-3);
        self.level = bass / self.peak;
        let rise = self.level - self.mean;
        self.mean += rise * (1.0 - (-dt / 0.3).exp());
        self.since_kick += dt;
        self.push *= (-dt / 0.12).exp();
        if rise < 0.2 || self.since_kick < 0.2 {
            return;
        }
        self.since_kick = 0.0;
        let power = (0.4 + rise).min(1.0) * self.tune.kick;
        self.push += power;
        for i in 0..JETS {
            let jet = self.jet(i, power, cover);
            self.puff(&jet, 1.7);
            self.jets.push(jet);
        }
    }

    /// Струя `i` со своего отрезка края обложки. Снизу подпись, туда дыма идёт меньше.
    fn jet(&mut self, i: usize, power: f32, [cx, cy, half]: [f32; 3]) -> Jet {
        let way = (i as f32 + self.rand()) * 4.0 / JETS as f32;
        let (along, tilt, size) = (way.fract() * 2.0 - 1.0, self.rand() * 1.4 - 0.7, 2.5 + 4.0 * self.rand());
        let (nx, ny, along, edge) = if self.round {
            let (s, c) = (way * std::f32::consts::FRAC_PI_2).sin_cos();
            (c, s, 0.0, half * (0.4 + 0.6 * self.rand()))
        } else {
            let (nx, ny) = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)][way as usize % 4];
            (nx, ny, along, half - 0.6 * size)
        };
        Jet {
            x: cx + nx * edge + ny * along * half,
            y: cy + ny * edge + nx * along * half,
            dx: nx - ny * tilt,
            dy: ny + nx * tilt - 0.1,
            size,
            power: power * (0.3 + 0.7 * self.rand()) * if ny > 0.7 { 0.2 } else { 1.0 },
        }
    }

    fn emit(&mut self, dt: f32, playing: bool, cover: [f32; 3]) {
        let mut jets = std::mem::take(&mut self.jets);
        for j in &mut jets {
            self.blow(j, 1000.0 * dt);
            j.power *= (-dt / 0.1).exp();
        }
        jets.retain(|j| j.power > 0.02);
        self.jets = jets;
        if playing {
            // Между ударами у краёв тлеет: тонкие пряди там, где медленно бродят источники.
            for i in 0..6 {
                let a = self.time * (0.21 + 0.05 * i as f32) + i as f32 * 1.7;
                let (s, c) = a.sin_cos();
                let m = if self.round { cover[2] * (0.7 + 0.3 * (a * 2.3).sin()) } else { (cover[2] - 1.0) / s.abs().max(c.abs()) };
                let j = Jet { x: cover[0] + c * m, y: cover[1] + s * m, dx: c, dy: s, size: 3.0, power: (0.2 + 0.8 * self.level) * (1.0 - 0.7 * s.max(0.0)) };
                self.blow(&j, 60.0 * dt);
                self.puff(&j, 5.0 * dt);
            }
        }
    }

    /// Клетки вокруг струи, не заходя на край сетки, и её сила в каждой из них.
    fn spot(j: &Jet, k: usize, mut f: impl FnMut(usize, usize, f32)) {
        let (r, k1) = (j.size * 2.0, k as f32);
        let side = |c: f32, n: usize| (((c - r).max(1.0) * k1) as usize, ((c + r).clamp(1.0, n as f32 - 1.0) * k1) as usize);
        let ((x0, x1), (y0, y1)) = (side(j.x, VW), side(j.y, VH));
        for y in y0..y1 {
            for x in x0..x1 {
                let (dx, dy) = (x as f32 / k1 - j.x, y as f32 / k1 - j.y);
                f(x, y, j.power * (-(dx * dx + dy * dy) / (j.size * j.size)).exp());
            }
        }
    }

    fn blow(&mut self, j: &Jet, speed: f32) {
        Self::spot(j, 1, |x, y, k| {
            self.u[y * VW + x] += j.dx * k * speed;
            self.v[y * VW + x] += j.dy * k * speed;
        });
    }

    /// Дым рождается неровным, поэтому сразу тянется прядями.
    fn puff(&mut self, j: &Jet, smoke: f32) {
        let density = self.tune.density;
        let (t, smoke) = (self.time * 3.0, smoke * density / (1.0 + (self.amount * 3.2 / density.max(0.1)).powi(2)));
        Self::spot(j, K, |x, y, k| {
            let (x1, y1) = (x as f32 / FINE as f32, y as f32 / FINE as f32);
            let n = noise(x1 * 0.05 + t, y1 * 0.05) * noise(x1 * 0.13, y1 * 0.13 - t) * (0.4 + 0.6 * noise(x1 * 0.31, y1 * 0.31 + t));
            self.dye[y * W + x] += k * smoke * n * 7.0;
        });
    }

    /// Тёплый дым тянет вверх, слабый сквозняк водит его из стороны в сторону, а потерянные
    /// на грубой сетке завитки подкручиваются обратно (vorticity confinement).
    fn forces(&mut self, dt: f32) {
        let drag = (-dt * 2.0).exp();
        let t = self.time;
        let (u, v, curl) = (&mut self.u, &mut self.v, &mut self.tmp[0]);
        for (len, amp, sx, sy) in [(58.0, 34.0, 0.21, -0.13), (31.0, 38.0, -0.33, 0.27), (17.0, 26.0, 0.47, 0.39), (9.0, 16.0, -0.61, 0.53)] {
            let k = std::f32::consts::TAU / len;
            let wave = |n: usize, shift: f32| -> Vec<(f32, f32)> { (0..n).map(|i| (i as f32 * k + shift).sin_cos()).collect() };
            let (wx, wy) = (wave(VW, t * sx + len), wave(VH, t * sy + 2.0 * len));
            for (y, (s, c)) in wy.iter().enumerate() {
                for (x, (sx, cx)) in wx.iter().enumerate() {
                    u[y * VW + x] += amp * dt * sx * c;
                    v[y * VW + x] -= amp * dt * cx * s;
                }
            }
        }
        for y in 1..VH - 1 {
            for x in 1..VW - 1 {
                let i = y * VW + x;
                curl[i] = 0.5 * (v[i + 1] - v[i - 1] - u[i + VW] + u[i - VW]);
            }
        }
        for y in 1..VH - 1 {
            for x in 1..VW - 1 {
                let i = y * VW + x;
                let (gx, gy) = (curl[i + 1].abs() - curl[i - 1].abs(), curl[i + VW].abs() - curl[i - VW].abs());
                let k = 10.0 * dt * curl[i] / (gx * gx + gy * gy + 1e-4).sqrt();
                let warm = self.dye[(y * K + 1) * W + x * K + 1].min(1.5);
                u[i] += gy * k;
                v[i] -= gx * k + warm * 46.0 * dt;
            }
        }
        // Трение нужно и крайним клеткам: без него сквозняк копился там без конца, и через
        // минуту весь дым сдувало вбок. Общий снос по той же причине не нужен вовсе.
        let mean = u.iter().sum::<f32>() / u.len() as f32;
        u.iter_mut().for_each(|u| *u = (*u - mean) * drag);
        v.iter_mut().for_each(|v| *v *= drag);
    }

    fn advect(&mut self, dt: f32, [cx, cy, half]: [f32; 3]) {
        // Удар ещё и раздвигает весь дым от обложки, как хлопок динамика.
        let push = (self.push * 110.0 + 11.0) * half;
        let [au, av, u, v] = &mut self.tmp;
        for i in 0..VW * VH {
            let (dx, dy) = ((i % VW) as f32 - cx, (i / VW) as f32 - cy);
            let k = push / (dx * dx + dy * dy + half * half);
            (au[i], av[i]) = (self.u[i] + dx * k, self.v[i] + dy * k);
        }
        for i in 0..VW * VH {
            let (x, y) = ((i % VW) as f32 - au[i] * dt, (i / VW) as f32 - av[i] * dt);
            (u[i], v[i]) = (linear(&self.u, x, y), linear(&self.v, x, y));
        }
        std::mem::swap(&mut self.u, u);
        std::mem::swap(&mut self.v, v);

        let fade = (-dt / 2.0).exp();
        let step = dt * K as f32;
        let (au, av, dye) = (&*au, &*av, &self.dye);
        paint::rows(&mut self.next, W, |y, row| {
            if !(M / 2..H - M / 2).contains(&y) {
                return;
            }
            let (mut du, mut dv) = ([0.0; W], [0.0; W]);
            stretch(au, y, &mut du);
            stretch(av, y, &mut dv);
            // Счёт отдельными проходами по строке: так компилятор берёт по четыре клетки сразу.
            let (mut at, mut wx, mut wy) = ([0i32; W], [[0.0; W]; 4], [[0.0; W]; 4]);
            for x in 0..W {
                let sx = (x as f32 - du[x] * step).clamp(1.0, W as f32 - 2.5);
                let sy = (y as f32 - dv[x] * step).clamp(1.0, H as f32 - 2.5);
                let (ix, iy) = (sx as i32, sy as i32);
                at[x] = (iy - 1) * W as i32 + ix - 1;
                (du[x], dv[x]) = (sx - ix as f32, sy - iy as f32);
            }
            weights(&du, &mut wx);
            weights(&dv, &mut wy);
            for x in M / 2..W - M / 2 {
                let src = &dye[at[x] as usize..][..3 * W + 4];
                let sum = |i: usize| src[i] * wx[0][x] + src[i + 1] * wx[1][x] + src[i + 2] * wx[2][x] + src[i + 3] * wx[3][x];
                row[x] = (sum(0) * wy[0][x] + sum(W) * wy[1][x] + sum(2 * W) * wy[2][x] + sum(3 * W) * wy[3][x]).max(0.0) * fade;
            }
        });
        std::mem::swap(&mut self.dye, &mut self.next);
        self.blur();
    }

    fn blur(&mut self) {
        let h = &mut self.haze;
        for (i, h) in h.iter_mut().enumerate() {
            let at = (i / VW * K) * W + i % VW * K;
            *h = (0..K).map(|y| self.dye[at + y * W..at + y * W + K].iter().sum::<f32>()).sum::<f32>() / (K * K) as f32;
        }
        self.thickest = h.iter().copied().fold(0.0, f32::max);
        // Сглаживание туда и обратно по строкам и столбцам: ширина не влияет на цену.
        const S: f32 = 0.72;
        for y in 0..VH {
            let row = &mut h[y * VW..(y + 1) * VW];
            for x in 1..VW { row[x] += (row[x - 1] - row[x]) * S; }
            for x in (0..VW - 1).rev() { row[x] += (row[x + 1] - row[x]) * S; }
        }
        self.amount = h.iter().sum::<f32>() / h.len() as f32;
        for i in VW..VW * VH { h[i] += (h[i - VW] - h[i]) * S; }
        for i in (0..VW * (VH - 1)).rev() { h[i] += (h[i + VW] - h[i]) * S; }
    }

    /// Дым `FW`×`FH` для `paint::compose`. Цвета тёмного и освещённого — 0…255.
    pub fn draw(&self, out: &mut [[f32; 4]], [deep, lit]: [[f32; 3]; 2], cover: [f32; 3]) {
        const D: usize = 2 * FINE;
        let glow = 0.4 + 1.2 * self.push.min(1.0);
        paint::rows(out, FW, |n, line| {
            let y = n + M;
            let mut haze = [0.0; W];
            stretch(&self.haze, y, &mut haze);
            let row = |y: usize| -> &[f32; W] { self.dye[y * W..(y + 1) * W].try_into().unwrap() };
            let (up, mid, down) = (row(y - D), row(y), row(y + D));
            let dy = cover[1] - y as f32;
            for (px, x) in line.iter_mut().zip(M..W - M) {
                let dx = cover[0] - x as f32;
                let r2 = dx * dx + dy * dy + 1.0;
                // Свет идёт из-за обложки: склоны клубов, обращённые к ней, светлее.
                let slope = ((mid[x - D] - mid[x + D]) * dx + (up[x] - down[x]) * dy) / r2.sqrt();
                let body = (mid[x] * 0.9 + haze[x] * 0.5) / (1.0 + haze[x] * 0.6);
                let near = 0.55 + glow / (0.6 + r2 * 0.4 / (cover[2] * cover[2]));
                let l = ((0.5 - 0.14 * slope / (0.3 + body)) * near).clamp(0.0, 1.0);
                let thick = body + 0.6 * body * body;
                let a = 0.8 * thick / (1.0 + thick);
                let c = |i: usize| (deep[i] + (lit[i] - deep[i]) * l) * a;
                *px = [c(0), c(1), c(2), a * 255.0];
            }
        });
    }
}

/// Убрать расхождение скоростей: дым не сжимается, а закручивается.
pub fn project(u: &mut [f32], v: &mut [f32], p: &mut Vec<f32>, div: &mut [f32], next: &mut Vec<f32>) {
    for y in 1..VH - 1 {
        for x in 1..VW - 1 {
            let i = y * VW + x;
            div[i] = 0.5 * (u[i + 1] - u[i - 1] + v[i + VW] - v[i - VW]);
        }
    }
    next.fill(0.0);
    // Давление остаётся с прошлого кадра, поэтому хватает немногих проходов.
    for _ in 0..16 {
        for y in 1..VH - 1 {
            let row = y * VW;
            let (up, mid, down) = (&p[row - VW..row], &p[row..row + VW], &p[row + VW..row + 2 * VW]);
            let (out, div) = (&mut next[row..row + VW], &div[row..row + VW]);
            for x in 1..VW - 1 {
                out[x] = 0.25 * (mid[x - 1] + mid[x + 1] + up[x] + down[x] - div[x]);
            }
        }
        std::mem::swap(p, next);
    }
    for y in 1..VH - 1 {
        for x in 1..VW - 1 {
            let i = y * VW + x;
            u[i] -= 0.5 * (p[i + 1] - p[i - 1]);
            v[i] -= 0.5 * (p[i + VW] - p[i - VW]);
        }
    }
}

/// Строка `y` частой сетки из редкой, линейно.
pub fn stretch<const N: usize>(src: &[f32], y: usize, out: &mut [f32; N]) {
    let at = |c: usize, n: usize| {
        let c = ((c as f32 + 0.5) / (N / VW) as f32 - 0.5).clamp(0.0, n as f32 - 1.001);
        (c as usize, c - c as usize as f32)
    };
    let (iy, ty) = at(y, VH);
    let (a, b) = (&src[iy * VW..(iy + 1) * VW], &src[(iy + 1) * VW..(iy + 2) * VW]);
    let line: [f32; VW] = std::array::from_fn(|x| a[x] + (b[x] - a[x]) * ty);
    for (x, o) in out.iter_mut().enumerate() {
        let (ix, tx) = at(x, VW);
        *o = line[ix] + (line[ix + 1] - line[ix]) * tx;
    }
}

/// Веса четырёх соседей для кубической выборки: Катмулл — Ром с каплей B-сплайна, чтобы пряди
/// со временем смягчались. Обычная линейная выборка за секунду размывает дым в туман.
pub fn weights<const N: usize>(t: &[f32; N], out: &mut [[f32; N]; 4]) {
    const B: f32 = 0.1;
    const C: f32 = 1.0 - B;
    // Многочлены от дробной части, младшая степень первой.
    const P: [[f32; 4]; 4] = [
        [B / 6.0, -0.5 * C - 0.5 * B, C + 0.5 * B, -0.5 * C - B / 6.0],
        [C + B * 4.0 / 6.0, 0.0, -2.5 * C - B, 1.5 * C + 0.5 * B],
        [B / 6.0, 0.5 * C + 0.5 * B, 2.0 * C + 0.5 * B, -1.5 * C - 0.5 * B],
        [0.0, 0.0, -0.5 * C, 0.5 * C + B / 6.0],
    ];
    for (p, out) in P.iter().zip(out) {
        for (o, t) in out.iter_mut().zip(t) {
            *o = p[0] + t * (p[1] + t * (p[2] + t * p[3]));
        }
    }
}

pub fn linear(src: &[f32], x: f32, y: f32) -> f32 {
    let (x, y) = (x.clamp(0.0, VW as f32 - 1.001), y.clamp(0.0, VH as f32 - 1.001));
    let (ix, iy) = (x as usize, y as usize);
    let (i, tx, ty) = (iy * VW + ix, x - ix as f32, y - iy as f32);
    let (a, b) = (src[i] + (src[i + 1] - src[i]) * tx, src[i + VW] + (src[i + VW + 1] - src[i + VW]) * tx);
    a + (b - a) * ty
}

/// Плавный шум 0…1.
pub fn noise(x: f32, y: f32) -> f32 {
    let hash = |x: i32, y: i32| {
        let n = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263);
        let n = (n ^ (n as u32 >> 13) as i32).wrapping_mul(1_274_126_177);
        (n as u32 >> 16 & 0xFFFF) as f32 / 65_535.0
    };
    let (ix, iy) = (x.floor(), y.floor());
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty, ix, iy) = (s(x - ix), s(y - iy), ix as i32, iy as i32);
    let (a, b) = (hash(ix, iy), hash(ix, iy + 1));
    let (a, b) = (a + (hash(ix + 1, iy) - a) * tx, b + (hash(ix + 1, iy + 1) - b) * tx);
    a + (b - a) * ty
}

#[cfg(test)]
#[test]
fn a_long_track_does_not_raise_a_wind() {
    let mut s = Smoke::new();
    for i in 0..1500 {
        let bass = if i % 10 < 2 { 0.5 } else { 0.05 };
        s.step(0.05, Some(bass), cover([1280.0, 800.0], [640.0, 344.0, 200.0]));
        let n = s.u.len() as f32;
        let side = s.u.iter().sum::<f32>() / n;
        let speed = (s.u.iter().chain(&s.v).map(|x| x * x).sum::<f32>() / n).sqrt();
        assert!(side.abs() < 3.0 && speed < 45.0, "{:.0} с: ветер {side}, скорость {speed}", i as f32 * 0.05);
    }
    assert!((0.05..0.5).contains(&s.amount), "дыма {}", s.amount);
}
