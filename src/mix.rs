//! Сведение треков, как у диджея. План составляется заранее по [`crate::beat`], а исполняют его
//! две деки прямо в звуковом потоке, с точностью до сэмпла: микшер забирает их кадр за кадром по
//! очереди, поэтому новая дека видит, где сейчас старая, и вступает ровно в долю.

use crate::beat::{Beat, Shape, Svf};
use rodio::source::SeekError;
use rodio::Source;
use std::f32::consts::FRAC_PI_2;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    /// Темпы близкие: треки играют вместе доля в долю, посередине бас переходит от старого к новому.
    Blend,
    /// Темпы разные, а новый трек сразу играет в полную силу: дробь, пауза, удар.
    Drop,
    /// Ровного бита нет или вступление тихое: старый уплывает в фильтр и эхо.
    Wash,
}

#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub style: Style,
    /// На какой секунде уходящего трека вступает новый и на какой уходящий обрывается.
    pub start: f64,
    pub cut: f64,
    /// С какой своей секунды играет новый.
    pub from: f64,
    /// Скорость обоих, пока играют вместе, и доля в этом темпе.
    out_speed: f64,
    in_speed: f64,
    beat: f64,
    /// Через сколько секунд после вступления бас переходит к новому.
    swap: f64,
    /// Громкость нового относительно старого: резкий скачок вверх бьёт по ушам.
    trim: f32,
    /// Обычная громкость старого: по ней ставятся шум и удар.
    loud: f32,
}

/// За сколько секунд уходящий трек подстраивает темп.
const GLIDE: f64 = 10.0;
/// Сколько нужно на подготовку новой деки.
pub const LEAD: f64 = 0.7;

impl Plan {
    /// Как перейти от `out` к `inn`, если уходящий сейчас на секунде `now`.
    pub fn new(out: &Shape, inn: &Shape, now: f64) -> Option<Plan> {
        let now = now + LEAD + 0.3;
        let by = if out.strong_to > now + 3.0 { out.strong_to } else { out.to };
        let trim = 10f32.powf((out.level - inn.level) / 20.0).clamp(0.6, 1.0);
        let loud = 10f32.powf(out.level / 20.0);
        let base = Plan { style: Style::Wash, start: 0.0, cut: by, from: inn.from, out_speed: 1.0, in_speed: 1.0, beat: 0.5, swap: 0.0, trim, loud };
        let bar_before = |b: &Beat, t: f64| b.bar + ((t - b.bar) / (4.0 * b.period)).floor() * 4.0 * b.period;

        if let (Some(a), Some(b)) = (&out.beat, &inn.beat) {
            // 70 и 140 ударов — один темп.
            let fold = [0.5, 1.0, 2.0].into_iter().min_by(|x, y| (a.period / b.period / x).ln().abs().total_cmp(&(a.period / b.period / y).ln().abs())).unwrap_or(1.0);
            let near = b.period * fold;
            if (a.period / near).ln().abs() < 0.09 {
                let beat = (a.period * near).sqrt();
                let (out_speed, in_speed) = (a.period / beat, near / beat);
                let cut = bar_before(a, by);
                for n in [32.0, 16.0, 8.0] {
                    let bar = cut - n * a.period;
                    // Короткий новый трек не должен уйти на сведение целиком.
                    if n * beat > (0.5 * (inn.to - inn.from)).min(17.5) || bar < now {
                        continue;
                    }
                    // Такты совпадают, а затакт нового трека звучит до них, если на него есть время.
                    let first = inn.from + (b.bar - inn.from).rem_euclid(4.0 * b.period);
                    let mut lead = first - inn.from;
                    if bar - lead / in_speed * out_speed < now {
                        lead = 0.0;
                    }
                    // Тихое вступление: бас отдаём там, где новый трек раскрывается.
                    let opens = ((inn.strong_from - first) / near / 4.0).round() * 4.0;
                    let swap = if opens > n / 2.0 { opens.min(n - 4.0) } else { n / 2.0 };
                    return Some(Plan {
                        style: Style::Blend,
                        start: bar - lead / in_speed * out_speed,
                        cut,
                        from: first - lead,
                        out_speed,
                        in_speed,
                        beat,
                        swap: lead / in_speed + swap * beat,
                        ..base
                    });
                }
            }
        }
        if let Some(a) = out.beat.as_ref().filter(|_| inn.strong_from - inn.from < 2.0) {
            let cut = bar_before(a, by);
            if cut - 4.0 * a.period >= now {
                let from = inn.beat.map_or(inn.from, |b| inn.from + (b.bar - inn.from).rem_euclid(b.period));
                return Some(Plan { style: Style::Drop, start: cut, cut, from, beat: a.period, ..base });
            }
        }
        let cut = (by + 2.0).min(out.to);
        let len = (cut - now).min(10.0).min(0.5 * (inn.to - inn.from));
        (len >= 1.5).then(|| Plan { start: cut - len, cut, beat: out.beat.map_or(0.5, |b| b.period), swap: len * 0.55, ..base })
    }

    /// С какой секунды уходящего трека план начинает его менять.
    pub fn touches(&self) -> f64 {
        match self.style {
            Style::Blend => self.start - GLIDE,
            Style::Drop => self.cut - 8.0 * self.beat,
            Style::Wash => self.start,
        }
    }
}

/// Связь деки с плеером и с декой, которая придёт ей на смену.
#[derive(Default)]
pub struct Link {
    /// Секунда трека, которая сейчас звучит (биты f64).
    pos: AtomicU64,
    /// Дека доиграла или её убрали.
    gone: AtomicBool,
    news: AtomicBool,
    order: Mutex<Option<Order>>,
}

enum Order {
    Leave(Box<Exit>),
    Stay,
}

struct Exit {
    plan: Plan,
    /// Память эха и доля для дроби. Место выделяет плеер: в звуковом потоке этого делать нельзя.
    echo: Vec<[f32; 2]>,
    at: usize,
    roll: Vec<[f32; 2]>,
    /// Сколько кадров прошло после обрыва.
    after: u64,
    noise: u32,
    hiss: Svf,
    tone: [Svf; 4],
}

impl Link {
    fn pos(&self) -> f64 {
        f64::from_bits(self.pos.load(Relaxed))
    }

    fn send(&self, order: Order) {
        *self.order.lock().unwrap() = Some(order);
        self.news.store(true, Relaxed);
    }

    /// Уходить по плану.
    pub fn leave(&self, plan: Plan, rate: u32) {
        let rate = f64::from(rate);
        let echo = plan.beat * if plan.style == Style::Drop { 0.5 } else { 0.75 };
        let mut tone = [Svf::default(); 4];
        tone[..2].iter_mut().for_each(|f| f.tune(350.0, 0.7, rate as f32));
        tone[2..].iter_mut().for_each(|f| f.tune(4500.0, 0.7, rate as f32));
        self.send(Order::Leave(Box::new(Exit {
            plan,
            echo: vec![[0.0; 2]; (echo * rate) as usize + 1],
            at: 0,
            roll: Vec::with_capacity((plan.beat * rate) as usize + 1),
            after: 0,
            noise: 0x9E37_79B9,
            hiss: Svf::default(),
            tone,
        })));
    }

    /// План отменился: играть как обычно.
    pub fn stay(&self) {
        self.send(Order::Stay);
    }
}

/// Источник одного трека в звуковом потоке: скорость, фильтры, громкость и эхо по плану.
pub struct Deck<S: Source<Item = f32>> {
    inner: S,
    link: Arc<Link>,
    /// На сколько сэмплов звучание обгоняет трек: тишина прибавляет, ускорение убавляет.
    silent: Arc<AtomicI64>,
    base: f64,
    rate: f64,
    channels: usize,
    /// Сколько кадров отдано.
    given: u64,
    frame: [f32; MAX],
    next: usize,
    ended: bool,

    speed: f64,
    /// К какой скорости и как быстро (в секунду) идём.
    aim: (f64, f64),
    frac: f64,
    /// Четыре соседних кадра трека, между средними берётся звук.
    near: [[f32; MAX]; 4],

    exit: Option<Box<Exit>>,
    entry: Option<Entry>,
    now: Knobs,
    step: Knobs,
    /// Куда ручки доедут к следующему разу.
    to: Knobs,
    /// Звук идёт через фильтры.
    busy: bool,
    /// Скачок звука там, где обработка выключается, тает за сотую секунды, а не щёлкает.
    jump: [f32; MAX],
    /// Фильтр верха и отделение баса на каждый из двух каналов.
    high: [Svf; 2],
    bass: [Svf; 2],
}

struct Entry {
    plan: Plan,
    old: Arc<Link>,
    /// Сколько кадров прошло после вступления. None — ещё ждём.
    since: Option<u64>,
}

const MAX: usize = 8;
/// Через сколько кадров пересчитывать ручки.
const TICK: u64 = 32;

/// Ручки пульта.
#[derive(Clone, Copy, Debug)]
struct Knobs {
    gain: f32,
    bass: f32,
    /// Срез низа, Гц.
    cut: f32,
    /// Сколько звука уходит в эхо.
    send: f32,
}

const OPEN: Knobs = Knobs { gain: 1.0, bass: 1.0, cut: 16.0, send: 0.0 };

impl<S: Source<Item = f32>> Deck<S> {
    /// `at` — с какой секунды играет `inner`; `entry` — план и дека, которую сменяем.
    pub fn new(inner: S, at: f64, silent: Arc<AtomicI64>, link: Arc<Link>, entry: Option<(Plan, Arc<Link>)>) -> Self {
        let (rate, channels) = (f64::from(inner.sample_rate()), usize::from(inner.channels().max(1)).min(MAX));
        link.pos.store(at.to_bits(), Relaxed);
        let speed = entry.as_ref().map_or(1.0, |(p, _)| p.in_speed);
        let now = if entry.is_some() { Knobs { gain: 0.0, ..OPEN } } else { OPEN };
        let mut deck = Deck {
            inner,
            link,
            silent,
            base: at,
            rate,
            channels,
            given: 0,
            frame: [0.0; MAX],
            next: channels,
            ended: false,
            speed,
            aim: (speed, 0.0),
            frac: 0.0,
            near: [[0.0; MAX]; 4],
            exit: None,
            now,
            to: now,
            busy: false,
            jump: [0.0; MAX],
            entry: entry.map(|(plan, old)| Entry { plan, old, since: None }),
            step: Knobs { gain: 0.0, bass: 0.0, cut: 0.0, send: 0.0 },
            high: Default::default(),
            bass: Default::default(),
        };
        deck.bass.iter_mut().for_each(|f| f.tune(170.0, 0.7, deck.rate as f32));
        deck
    }

    fn pull(&mut self) -> Option<[f32; MAX]> {
        let mut f = [0.0; MAX];
        for x in &mut f[..self.channels] {
            *x = self.inner.next()?;
        }
        Some(f)
    }

    /// Следующий кадр трека на текущей скорости. Второе — сколько кадров трека он занял.
    fn track(&mut self) -> Option<([f32; MAX], i64)> {
        let mut used = 0;
        self.frac += self.speed;
        while self.frac >= 1.0 {
            self.frac -= 1.0;
            let f = self.pull()?;
            self.near = [self.near[1], self.near[2], self.near[3], f];
            used += 1;
        }
        if self.aim.0 == 1.0 && (self.speed - 1.0).abs() < 2e-4 && self.frac < 4e-4 {
            // Вернулись к своей скорости и попали почти точно в кадр: дальше без пересчёта.
            (self.speed, self.frac) = (1.0, 0.0);
        }
        if self.frac == 0.0 {
            // Звук как есть, но на те же два кадра позже прочитанного: смена скорости не щёлкает.
            return Some((self.near[1], used));
        }
        let t = self.frac as f32;
        let [a, b, c, d] = &self.near;
        let mut out = [0.0; MAX];
        for i in 0..self.channels {
            let (c1, c2, c3) = (0.5 * (c[i] - a[i]), a[i] - 2.5 * b[i] + 2.0 * c[i] - 0.5 * d[i], 0.5 * (d[i] - a[i]) + 1.5 * (b[i] - c[i]));
            out[i] = ((c3 * t + c2) * t + c1) * t + b[i];
        }
        Some((out, used))
    }

    /// Раз в `TICK` кадров: куда крутить ручки.
    fn tick(&mut self, pos: f64) {
        let dt = TICK as f64 / self.rate;
        self.now = self.to;
        if self.link.news.load(Relaxed) {
            if let Ok(mut o) = self.link.order.try_lock() {
                self.link.news.store(false, Relaxed);
                match o.take() {
                    Some(Order::Leave(e)) => {
                        // Темп подстраиваем так, чтобы успеть к вступлению.
                        let time = (e.plan.start - pos).clamp(1.0, GLIDE);
                        self.aim = (e.plan.out_speed, (e.plan.out_speed - 1.0).abs() / time);
                        self.exit = Some(e);
                    }
                    Some(Order::Stay) => {
                        self.exit = None;
                        self.aim = (1.0, 0.01);
                    }
                    None => {}
                }
            }
        }
        let (aim, slew) = self.aim;
        if self.speed != 1.0 || aim != 1.0 {
            let left = aim - self.speed;
            // Скорость 1.0 ставит `track`, когда попадёт в кадр; до тех пор держимся рядом.
            let close = if aim == 1.0 { 1e-4 } else { 0.0 };
            if left.abs() > close {
                self.speed += left.signum() * (slew * dt).min(left.abs() - close);
            }
        }
        let mut to = OPEN;
        if let Some(e) = &self.entry {
            let (plan, t) = (e.plan, e.since.unwrap_or(0) as f64 / self.rate);
            // Старый убрали посреди сведения (пауза): новый открывается сразу, а не играет без баса.
            let alone = t >= plan.together() || e.old.gone.load(Relaxed);
            if alone && t < plan.together() || t > plan.settles() {
                self.entry = None;
            } else {
                to = plan.arriving(t);
            }
            // Свой уход важнее: темп уже подстраивается под следующий трек.
            if alone && self.aim.0 != 1.0 && self.exit.is_none() {
                self.aim = (1.0, (plan.in_speed - 1.0).abs() / 14.0);
            }
        }
        if let Some(e) = &self.exit {
            let k = e.plan.leaving(pos);
            to = Knobs { gain: to.gain * k.gain, bass: to.bass * k.bass, cut: to.cut.max(k.cut), send: k.send };
        }
        // Ручки доезжают до нового места к следующему разу.
        let part = |a: f32, b: f32| (b - a) / TICK as f32;
        self.step = Knobs { gain: part(self.now.gain, to.gain), bass: part(self.now.bass, to.bass), cut: 0.0, send: part(self.now.send, to.send) };
        self.to = to;
        if to.cut != self.now.cut {
            self.high.iter_mut().for_each(|f| f.tune(to.cut, 0.8, self.rate as f32));
        }
    }

    /// Собрать следующий кадр.
    fn advance(&mut self) -> bool {
        if let Some(e) = self.entry.as_mut().filter(|e| e.since.is_none()) {
            let gone = e.old.gone.load(Relaxed);
            let late = e.old.pos() - e.plan.start;
            if !gone && late < 0.0 {
                self.silent.fetch_add(self.channels as i64, Relaxed);
                self.given += 1;
                self.frame = [0.0; MAX];
                return true;
            }
            e.since = Some(0);
            // Опоздали с подготовкой: догнать, иначе доли разъедутся.
            let skip = if gone { 0 } else { (late.min(0.5) / e.plan.out_speed * e.plan.in_speed * self.rate) as i64 };
            if gone {
                // Сменять уже некого: трек просто играет.
                self.entry = None;
                self.aim = (1.0, 0.01);
            }
            for _ in 0..skip {
                if self.pull().is_none() {
                    return false;
                }
            }
            self.silent.fetch_sub(skip * self.channels as i64, Relaxed);
            // Кадры вокруг места чтения.
            for i in 1..4 {
                self.near[i] = self.pull().unwrap_or_default();
            }
            self.silent.fetch_sub(3 * self.channels as i64, Relaxed);
        }
        let played = self.given as i64 - self.silent.load(Relaxed) / self.channels as i64;
        let pos = self.base + played as f64 / self.rate;
        self.link.pos.store(pos.to_bits(), Relaxed);
        if self.given % TICK == 0 {
            self.tick(pos);
        }
        self.given += 1;

        let track = self.track();
        if self.exit.is_none() && track.is_none() {
            return false;
        }
        let (mut f, used) = track.unwrap_or(([0.0; MAX], 1));
        self.silent.fetch_add((1 - used) * self.channels as i64, Relaxed);
        if let Some(n) = self.entry.as_mut().and_then(|e| e.since.as_mut()) {
            *n += 1;
        }
        let busy = self.exit.is_some() || self.entry.is_some();
        if busy {
            if !self.busy {
                self.high.iter_mut().chain(&mut self.bass).for_each(Svf::clear);
            }
            let k = &mut self.now;
            k.gain += self.step.gain;
            k.bass += self.step.bass;
            k.send += self.step.send;
            let k = *k;
            let mut dry = [0.0; 2];
            for c in 0..self.channels {
                if c < 2 {
                    let mut x = f[c];
                    if let Some(e) = &mut self.exit {
                        x = e.roll(x, c, pos, self.rate);
                    }
                    let high = self.bass[c].run(x).1;
                    x = high + (x - high) * k.bass;
                    // Фильтр крутится всегда: включать его посреди звука — щелчок.
                    x = self.high[c].run(x).1;
                    dry[c] = x * k.gain;
                    f[c] = dry[c];
                } else {
                    f[c] *= k.gain;
                }
            }
            if let Some(e) = &mut self.exit {
                let over = !e.finish(&mut f, dry, k.send, pos, self.rate, self.channels.min(2));
                if over {
                    return false;
                }
            }
        }
        for c in 0..self.channels {
            if self.busy && !busy {
                // Прошлый звук, продлённый наклоном трека: иначе остаётся излом в один сэмпл.
                self.jump[c] = self.frame[c] + self.near[1][c] - self.near[0][c] - f[c];
            }
            if self.jump[c].abs() > 1e-6 {
                f[c] += self.jump[c];
                self.jump[c] *= 0.998;
            }
        }
        self.busy = busy;
        self.frame = f;
        true
    }
}

impl Exit {
    /// Дробь перед обрывом: доля повторяется всё короче, потом короткая тишина.
    fn roll(&mut self, x: f32, c: usize, pos: f64, rate: f64) -> f32 {
        let p = &self.plan;
        let b = (pos - p.cut) / p.beat;
        if p.style != Style::Drop || !(-4.0..0.0).contains(&b) {
            return x;
        }
        // Стык петли без щелчка: 2 мс на вход и выход.
        let edge = |beats: f64| (beats * p.beat / 0.002).min(1.0) as f32;
        if b < -3.0 {
            if c == 0 && self.roll.len() < self.roll.capacity() {
                self.roll.push([x, x]);
            } else if let Some(f) = self.roll.last_mut().filter(|_| c == 1) {
                f[1] = x;
            }
            return x * edge(-3.0 - b);
        }
        let (from, len) = match b {
            b if b < -2.0 => (-3.0, 1.0),
            b if b < -1.0 => (-2.0, 0.5),
            b if b < -0.5 => (-1.0, 0.25),
            b if b < -0.125 => (-0.5, 0.125),
            _ => return 0.0,
        };
        let part = ((b - from) / len).fract() * len;
        let i = (part * p.beat * rate) as usize;
        self.roll.get(i).map_or(0.0, |f| f[c]) * edge(part.min(len - part))
    }

    /// Эхо, шум нарастания и удар. Ложь — хвост отзвучал.
    fn finish(&mut self, f: &mut [f32; MAX], dry: [f32; 2], send: f32, pos: f64, rate: f64, channels: usize) -> bool {
        let p = self.plan;
        let r = rate as f32;
        let gone = pos >= p.cut;
        if gone {
            self.after += 1;
            *f = [0.0; MAX];
        }
        let after = self.after as f32 / r;
        let back = self.echo[self.at];
        // Хвост тает и сам, и громкостью: новый трек он не заслоняет.
        let fade = (1.0 - after / 4.0).max(0.0);
        for c in 0..channels {
            let thin = self.tone[c].run(back[c]).1;
            let wet = self.tone[2 + c].run(thin).0;
            self.echo[self.at][c] = dry[c] * send + wet * 0.62;
            f[c] += wet * 0.8 * fade;
        }
        self.at = (self.at + 1) % self.echo.len();

        if p.style == Style::Drop {
            let b = ((pos - p.cut) / p.beat) as f32;
            if (-6.0..0.0).contains(&b) {
                // Шум поднимается вместе с фильтром и обрывается перед ударом.
                self.noise ^= self.noise << 13;
                self.noise ^= self.noise >> 17;
                self.noise ^= self.noise << 5;
                let up = (b + 6.0) / 6.0;
                if self.at % 64 == 0 {
                    self.hiss.tune(600.0 + 7000.0 * up * up, 1.2, r);
                }
                let n = self.hiss.run(self.noise as f32 / u32::MAX as f32 * 2.0 - 1.0).1;
                let v = if b < -0.125 { up * up * up * p.loud * 0.35 } else { 0.0 };
                f[..channels].iter_mut().for_each(|x| *x += n * v);
            } else if gone && after < 1.2 {
                // Удар: низ падает с 95 до 36 Гц.
                let turns = 36.0 * after + 59.0 * 0.09 * (1.0 - (-after / 0.09).exp());
                let v = (after / 0.003).min(1.0) * (-after / 0.28).exp() * p.loud * 1.3;
                let s = (std::f32::consts::TAU * turns).sin() * v;
                f[..channels].iter_mut().for_each(|x| *x += s);
            }
        }
        after < 4.0
    }
}

/// Доля пути от `a` до `b`, от 0 до 1.
fn way(x: f64, a: f64, b: f64) -> f32 {
    if b <= a { f32::from(u8::from(x >= b)) } else { ((x - a) / (b - a)).clamp(0.0, 1.0) as f32 }
}

impl Plan {
    /// Сколько секунд треки звучат вместе.
    fn together(&self) -> f64 {
        (self.cut - self.start) / self.out_speed
    }

    /// Когда новый трек играет уже сам по себе.
    fn settles(&self) -> f64 {
        self.together() + 20.0
    }

    /// Ручки уходящего трека на его секунде `pos`.
    fn leaving(&self, pos: f64) -> Knobs {
        let swap = self.start + self.swap * self.out_speed;
        match self.style {
            Style::Blend => {
                let y = way(pos, swap, self.cut);
                Knobs {
                    gain: (1.0 - 0.18 * way(pos, self.start, swap)) * (y * FRAC_PI_2).cos().max(0.0).powf(0.7),
                    // За долю до смены бас пропадает совсем: тем сильнее удар нового.
                    bass: 1.0 - way(pos, swap - self.beat, swap - 0.9 * self.beat),
                    cut: if y > 0.0 { 120.0 * 18f32.powf(y) } else { OPEN.cut },
                    // Доля перед сменой и последние две уходят в эхо и звучат ещё немного после.
                    send: if y > 0.0 { 0.7 * way(pos, self.cut - 2.5 * self.beat, self.cut - 2.0 * self.beat) } else { 0.5 * way(pos, swap - self.beat, swap - 0.9 * self.beat) },
                }
            }
            Style::Drop => {
                let k = way(pos, self.cut - 8.0 * self.beat, self.cut);
                Knobs { gain: 1.0, bass: 1.0 - way(pos, self.cut - 4.0 * self.beat, self.cut - 2.0 * self.beat), cut: 16.0 * 45f32.powf(k * k), send: 0.55 * way(pos, self.cut - 2.0 * self.beat, self.cut - self.beat) }
            }
            Style::Wash => {
                let x = way(pos, self.start, self.cut);
                Knobs {
                    gain: (x * FRAC_PI_2).cos(),
                    bass: 1.0 - way(pos, swap - self.beat, swap),
                    cut: 16.0 * 60f32.powf(x * x),
                    send: 0.55 * way(pos, self.start + (self.cut - self.start) * 0.5, self.cut - self.beat),
                }
            }
        }
    }

    /// Ручки нового трека через `t` секунд после вступления.
    fn arriving(&self, t: f64) -> Knobs {
        let len = self.together();
        // Громкость, срезанная ради ровного перехода, возвращается за 20 секунд.
        let trim = self.trim + (1.0 - self.trim) * way(t, len, self.settles());
        match self.style {
            Style::Blend => Knobs {
                gain: trim * (way(t, 0.0, self.swap * 0.7) * FRAC_PI_2).sin() * (0.82 + 0.18 * way(t, self.swap, len)),
                bass: way(t, self.swap - 0.02, self.swap + 0.02),
                cut: if t < self.swap { 420.0 - 260.0 * way(t, 0.0, self.swap) } else { OPEN.cut },
                send: 0.0,
            },
            Style::Drop => Knobs { gain: trim * way(t, 0.0, 0.004), ..OPEN },
            Style::Wash => Knobs {
                gain: trim * (way(t, 0.0, len * 0.8) * FRAC_PI_2).sin(),
                bass: way(t, self.swap - self.beat, self.swap),
                cut: 300.0 * 0.054f32.powf(way(t, 0.0, self.swap)),
                send: 0.0,
            },
        }
    }
}

impl<S: Source<Item = f32>> Iterator for Deck<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.next >= self.channels {
            if self.ended || !self.advance() {
                self.ended = true;
                self.link.gone.store(true, Relaxed);
                return None;
            }
            self.next = 0;
        }
        self.next += 1;
        Some(self.frame[self.next - 1])
    }
}

impl<S: Source<Item = f32>> Drop for Deck<S> {
    fn drop(&mut self) {
        self.link.gone.store(true, Relaxed);
    }
}

impl<S: Source<Item = f32>> Source for Deck<S> {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        self.inner.channels()
    }

    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.inner.try_seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beat;

    const RATE: u32 = 44_100;

    /// Бочка на каждую долю, на первой доле такта громче, между ними тихий тон.
    struct Drums {
        bpm: f64,
        at: u64,
        end: u64,
        left: Option<f32>,
    }

    fn drums(bpm: f64, seconds: f64) -> Drums {
        Drums { bpm, at: 0, end: (seconds * f64::from(RATE)) as u64, left: None }
    }

    impl Iterator for Drums {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            if let Some(x) = self.left.take() {
                return Some(x);
            }
            if self.at >= self.end {
                return None;
            }
            let t = self.at as f64 / f64::from(RATE);
            self.at += 1;
            let beats = t * self.bpm / 60.0;
            let since = beats.fract() * 60.0 / self.bpm;
            let loud = if beats as u64 % 4 == 0 { 0.9 } else { 0.5 };
            let x = ((since * 60.0 * std::f64::consts::TAU).sin() * (-since * 18.0).exp() * loud + (t * 440.0 * std::f64::consts::TAU).sin() * 0.03) as f32;
            self.left = Some(x);
            Some(x)
        }
    }

    impl Source for Drums {
        fn current_frame_len(&self) -> Option<usize> { None }
        fn channels(&self) -> u16 { 2 }
        fn sample_rate(&self) -> u32 { RATE }
        fn total_duration(&self) -> Option<Duration> { None }
        fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
            self.at = (pos.as_secs_f64() * f64::from(RATE)) as u64;
            Ok(())
        }
    }

    #[test]
    fn tempo_and_bars_are_heard() {
        for bpm in [92.0, 124.0, 140.0] {
            let b = beat::end(drums(bpm, 100.0), 100.0).unwrap().beat.expect("бит не найден");
            assert!((60.0 / b.period - bpm).abs() < 0.2, "{bpm}: {}", 60.0 / b.period);
            let bars = b.bar / (240.0 / bpm);
            assert!((bars - bars.round()).abs() < 0.03, "{bpm}: такт мимо, {bars}");
        }
    }

    /// Прогнать переход целиком: доли совпадают, звук цел, позиция честная.
    #[test]
    fn a_blend_keeps_beats_and_position() {
        let (a, b) = (124.0, 128.0);
        let (out, inn) = (beat::end(drums(a, 100.0), 100.0).unwrap(), beat::start(drums(b, 60.0)).unwrap());
        let p = Plan::new(&out, &inn, 60.0).unwrap();
        assert_eq!(p.style, Style::Blend);
        let from = |bpm: f64, s: f64, t: f64| {
            let mut d = drums(bpm, s);
            d.try_seek(Duration::from_secs_f64(t)).unwrap();
            d
        };
        let (l1, l2) = (Arc::new(Link::default()), Arc::new(Link::default()));
        let mut d1 = Deck::new(from(a, 100.0, 60.0), 60.0, Arc::default(), l1.clone(), None);
        l1.leave(p, RATE);
        let mut d2 = Deck::new(from(b, 60.0, p.from), p.from, Arc::default(), l2.clone(), Some((p, l1.clone())));
        let mut worst = 0.0f64;
        let mut met = 0;
        for i in 0..RATE as usize * 2 * 60 {
            let (x, y) = (d1.next(), d2.next().expect("новый трек оборвался"));
            assert!(x.unwrap_or(0.0).is_finite() && y.is_finite());
            let (now, new) = (l1.pos(), l2.pos());
            if i % 5000 == 0 && now > p.start + 0.5 && now < p.cut {
                // Номер доли у обоих в один и тот же миг, с точностью до целого.
                let d = (now * a / 60.0 - new * b / 60.0).rem_euclid(1.0);
                worst = worst.max(d.min(1.0 - d) * 60.0 / a);
                met += 1;
            }
        }
        assert!(met > 100 && worst < 0.008, "доли разошлись на {:.1} мс", worst * 1000.0);
        // Старый доиграл, новый вернулся к своей скорости.
        assert!(d1.next().is_none());
        assert_eq!(d2.speed, 1.0);
    }

    #[test]
    fn plans_stay_inside_the_tracks() {
        let shapes = |bpm: f64, s: f64| (beat::start(drums(bpm, s)).unwrap(), beat::end(drums(bpm, s), s).unwrap());
        let all: Vec<_> = [(80.0, 30.0), (124.0, 90.0), (128.0, 200.0), (171.0, 12.0)].map(|(b, s)| (s, shapes(b, s))).into();
        for (len, (_, out)) in &all {
            for (_, (inn, _)) in &all {
                for left in [100.0, 40.0, 12.0, 5.0, 2.0, 0.5] {
                    let now = (len - left).max(0.0);
                    let Some(p) = Plan::new(out, inn, now) else { continue };
                    assert!(p.start >= now && p.cut >= p.start && p.cut <= len + 0.1 && p.from >= 0.0, "{p:?}");
                    assert!((0.9..1.1).contains(&p.out_speed) && (0.9..1.1).contains(&p.in_speed), "{p:?}");
                }
            }
        }
    }
}
