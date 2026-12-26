//! Что за музыка на краю трека: темп, где доли и такты, где она играет в полную силу и где
//! кончается звук. По этому [`crate::mix`] сводит два трека, как диджей.

use rodio::Source;
use std::time::Duration;

/// Сколько секунд у края трека слушать.
pub const WINDOW: f64 = 45.0;
/// Кадров огибающей в секунду (примерно: в кадре целое число сэмплов).
const FPS: u32 = 200;
/// Во сколько раз доли должны быть слышнее остального, чтобы сводить по ним.
const SURE: f32 = 2.8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    /// Секунд между долями.
    pub period: f64,
    /// Начало какого-нибудь такта (четыре доли), в секундах трека.
    pub bar: f64,
}

/// Край трека. Все времена — в секундах от начала трека.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    /// Первый и последний слышный звук в окне.
    pub from: f64,
    pub to: f64,
    /// Где музыка звучит в полную силу: без тихого вступления и затухания.
    pub strong_from: f64,
    pub strong_to: f64,
    /// Обычная громкость, дБ.
    pub level: f32,
    /// None — ровного бита нет.
    pub beat: Option<Beat>,
}

impl Shape {
    /// Такты конца по началу трека `head`: оно почти всегда на первой доле, а лишних долей в
    /// треках не бывает. По одной концовке такт угадывается в двух случаях из трёх.
    pub fn count_from(&mut self, head: &Shape) {
        let (Some(b), Some(h)) = (&mut self.beat, head.beat) else { return };
        let beats = (b.bar - h.bar) / b.period;
        if (h.period / b.period - 1.0).abs() < 1e-3 && (beats - beats.round()).abs() < 0.2 {
            b.bar -= beats.round().rem_euclid(4.0) * b.period;
        }
    }
}

/// Начало трека.
pub fn start(source: impl Source<Item = f32>) -> Option<Shape> {
    shape(source, 0.0, (WINDOW * f64::from(FPS)) as usize)
}

/// Конец трека. `duration` — длина из каталога, она бывает и короче настоящей, и нулевой, поэтому
/// трек читается, пока не кончится.
pub fn end(source: impl Source<Item = f32>, duration: f64) -> Option<Shape> {
    shape(source, (duration - WINDOW).max(0.0), usize::MAX)
}

/// Разобрать `source` с секунды `at`, не больше `limit` кадров. Остаётся последнее окно.
fn shape(mut source: impl Source<Item = f32>, mut at: f64, limit: usize) -> Option<Shape> {
    let head = at == 0.0 && limit != usize::MAX;
    if at > 0.0 {
        source.try_seek(Duration::from_secs_f64(at)).ok()?;
    }
    let (rate, channels) = (source.sample_rate(), usize::from(source.channels().max(1)));
    let hop = (rate / FPS).max(1) as usize;
    let frame = hop as f64 / f64::from(rate);
    let mut bands = envelope(&mut source, rate, channels, hop, limit);
    let extra = bands.len().saturating_sub((WINDOW / frame) as usize);
    bands.drain(..extra);
    at += extra as f64 * frame;
    let n = bands.len();
    // Меньше шести секунд: сводить нечего.
    if (n as f64) * frame < 6.0 {
        return None;
    }
    let time = |i: usize| at + i as f64 * frame;

    // Громкость по десятым долям секунды.
    let step = (0.1 / frame).round() as usize;
    let power: Vec<f32> = bands.chunks(step).map(|c| c.iter().map(|b| b.iter().sum::<f32>()).sum::<f32>() / c.len() as f32).collect();
    let db = |p: f32| 10.0 * p.max(1e-10).log10();
    let mut sorted: Vec<f32> = power.iter().map(|p| db(*p)).collect();
    sorted.sort_by(f32::total_cmp);
    let level = sorted[sorted.len() * 3 / 4];
    let heard = |p: &f32| db(*p) > (level - 32.0).max(-65.0);
    let first = power.iter().position(heard)?;
    // Первый звук с точностью до кадра.
    let onset = first * step + bands[first * step..].iter().position(|b| heard(&b.iter().sum()))?;
    // Трек сразу начинается с удара: это первая доля. Плавное вступление о долях не говорит.
    let hit = (head && power[first..].iter().take(2).any(|p| db(*p) > level - 15.0)).then_some(onset);
    let last = power.iter().rposition(heard)?;
    // Полная сила: секунда подряд почти на обычной громкости.
    let smooth: Vec<f32> = power.windows(10).map(|w| db(w.iter().sum::<f32>() / 10.0)).collect();
    let strong = |p: &f32| *p > level - 7.0;
    let strong_from = smooth.iter().position(strong).unwrap_or(first).max(first);
    let strong_to = smooth.iter().rposition(strong).map_or(last, |i| i + 9).min(last);
    Some(Shape {
        from: time(onset),
        to: time(((last + 1) * step).min(n)),
        strong_from: time(strong_from * step),
        strong_to: time(((strong_to + 1) * step).min(n)),
        level,
        beat: beat(&bands, frame, hit).map(|b| Beat { bar: b.bar + at, ..b }),
    })
}

/// Энергия низа, середины и верха в каждом кадре.
fn envelope(source: &mut impl Source<Item = f32>, rate: u32, channels: usize, hop: usize, limit: usize) -> Vec<[f32; 3]> {
    let mut out = Vec::new();
    let (mut low, mut mid) = (Svf::default(), Svf::default());
    low.tune(150.0, 0.7, rate as f32);
    mid.tune(2000.0, 0.7, rate as f32);
    'all: while out.len() < limit {
        let mut e = [0.0f32; 3];
        for _ in 0..hop {
            let mut x = 0.0;
            for _ in 0..channels {
                let Some(s) = source.next() else { break 'all };
                x += s;
            }
            x /= channels as f32;
            let (l, m) = (low.run(x).0, mid.run(x).0);
            for (e, v) in e.iter_mut().zip([l, m - l, x - m]) {
                *e += v * v;
            }
        }
        out.push(e.map(|v| v / hop as f32));
    }
    out
}

/// Темп и такты по всплескам энергии. `hit` — кадр, с которого трек начался ударом.
fn beat(bands: &[[f32; 3]], frame: f64, hit: Option<usize>) -> Option<Beat> {
    let n = bands.len();
    let mean: [f32; 3] = std::array::from_fn(|b| bands.iter().map(|x| x[b]).sum::<f32>() / n as f32 + 1e-12);
    let log: Vec<[f32; 3]> = bands.iter().map(|x| std::array::from_fn(|b| (1.0 + 10.0 * x[b] / mean[b]).ln())).collect();
    // Всплеск — насколько громче стало за 10 мс, отдельно по полосам. Нулевой ряд — все полосы.
    let rise = |i: usize, b: usize| if i < 2 { 0.0 } else { (log[i][b] - log[i - 2][b]).max(0.0) };
    let raw: Vec<f32> = (0..n).map(|i| rise(i, 0) * 1.3 + rise(i, 1) + rise(i, 2)).collect();
    // Без местного среднего: важны удары, а не общая плотность.
    let half = (0.2 / frame) as usize;
    let mut sum: Vec<f32> = vec![0.0; n + 1];
    for i in 0..n {
        sum[i + 1] = sum[i] + raw[i];
    }
    let hits: Vec<f32> = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half + 1).min(n));
            (raw[i] - (sum[b] - sum[a]) / (b - a) as f32).max(0.0)
        })
        .collect();
    let average = hits.iter().sum::<f32>() / n as f32;
    if average <= 0.0 {
        return None;
    }

    // Грубо: на каком сдвиге рисунок ударов повторяет сам себя, 70–180 ударов в минуту.
    let at = |lag: usize| (0..n.saturating_sub(lag)).map(|i| hits[i] * hits[i + lag]).sum::<f32>() / (n - lag) as f32;
    let (lo, hi) = ((60.0 / 180.0 / frame) as usize, (60.0 / 70.0 / frame) as usize);
    if n < hi * 9 {
        return None;
    }
    let own: Vec<f32> = (0..=hi * 8 + 1).map(at).collect();
    let near = |lag: usize| own[lag - 1].max(own[lag]).max(own[lag + 1]);
    let score = |lag: usize| {
        let bpm = 60.0 / (lag as f64 * frame);
        let usual = (-0.5 * ((bpm / 122.0).log2() / 0.6).powi(2)).exp() as f32;
        // Повторы через 2, 3 доли, такт, два такта и на половине отличают саму долю от синкопы в ¾.
        (near(lag) + 0.7 * near(lag * 2) + 0.7 * near(lag * 3) + near(lag * 4) + near(lag * 8) + 0.5 * near(lag / 2)) * usual
    };
    let rough = (lo..=hi).max_by(|a, b| score(*a).total_cmp(&score(*b)))?;

    // Точно: сетка с шагом `p` и сдвигом, под которую попадает больше всего ударов.
    let grid = |p: f64| {
        let bins = p.round() as usize;
        let mut h = vec![0.0f32; bins];
        for (i, x) in hits.iter().enumerate() {
            h[((i as f64 / p).fract() * bins as f64) as usize % bins] += x;
        }
        let peak = |i: usize| 0.5 * h[(i + bins - 1) % bins] + h[i] + 0.5 * h[(i + 1) % bins];
        let best = (0..bins).max_by(|a, b| peak(*a).total_cmp(&peak(*b))).unwrap_or(0);
        // Середина пика, а не край ячейки.
        let (l, c, r) = (h[(best + bins - 1) % bins], h[best], h[(best + 1) % bins]);
        let shift = f64::from((r - l) / (l + c + r).max(1e-9));
        (peak(best) / 2.0 * bins as f32, (best as f64 + 0.5 + shift) / bins as f64)
    };
    let fine = |lag: usize| {
        let all = (-60..=60).map(|k| lag as f64 * (1.0 + f64::from(k) * 0.0004)).map(|p| (grid(p), p));
        all.max_by(|a, b| a.0 .0.total_cmp(&b.0 .0)).map(|((top, phase), period)| (lag, top, period, phase))
    };
    // Свинг и триоли сбивают грубый темп в 4/3 или 3/2 раза: соседей рассудит точная сетка.
    let (_, top, period, phase) = [2.0 / 3.0, 0.75, 1.0, 4.0 / 3.0, 1.5]
        .into_iter()
        .map(|m| (rough as f64 * m).round() as usize)
        .filter(|lag| (lo..=hi).contains(lag))
        .filter_map(fine)
        .max_by(|a, b| (score(a.0).powi(2) * a.1).total_cmp(&(score(b.0).powi(2) * b.1)))?;
    let sure = top / hits.iter().sum::<f32>();
    if sure < SURE {
        return None;
    }

    // Какая из четырёх долей первая: та, с которой трек начался, а если неясно — самая басовая.
    let first = phase * period;
    let beats = ((n as f64 - first) / period) as usize / 4 * 4;
    let quarter = (period / 4.0) as usize;
    let weight = |k: usize| {
        let at = |i: usize| (first + i as f64 * period).round() as usize;
        (k..beats).step_by(4).map(|i| bands[at(i).min(n)..(at(i) + quarter).min(n)].iter().map(|b| b[0]).sum::<f32>()).sum::<f32>()
    };
    let one = hit
        .map(|h| (h as f64 - first) / period)
        .filter(|k| (k - k.round()).abs() < 0.15)
        .map(|k| k.round().rem_euclid(4.0) as usize)
        .or_else(|| (0..4).max_by(|a, b| weight(*a).total_cmp(&weight(*b))))?;
    Some(Beat { period: period * frame, bar: (first + one as f64 * period) * frame })
}

/// Фильтр второго порядка, которому частоту можно менять на ходу без щелчков.
#[derive(Clone, Copy, Default)]
pub struct Svf {
    a: [f32; 3],
    k: f32,
    s: [f32; 2],
}

impl Svf {
    pub fn tune(&mut self, hz: f32, q: f32, rate: f32) {
        let g = (std::f32::consts::PI * (hz / rate).min(0.49)).tan();
        self.k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + self.k));
        self.a = [a1, g * a1, g * g * a1];
    }

    /// Забыть прошлый звук.
    pub fn clear(&mut self) {
        self.s = [0.0; 2];
    }

    /// Низ и верх сигнала по обе стороны частоты.
    pub fn run(&mut self, x: f32) -> (f32, f32) {
        let v3 = x - self.s[1];
        let v1 = self.a[0] * self.s[0] + self.a[1] * v3;
        let v2 = self.s[1] + self.a[1] * self.s[0] + self.a[2] * v3;
        self.s = [2.0 * v1 - self.s[0], 2.0 * v2 - self.s[1]];
        (v2, x - self.k * v1 - v2)
    }
}
