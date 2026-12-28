//! Сборка кадра живых фонов — дыма и пятна «Моей волны». Эффект считается на своей сетке, а в
//! точки окна переводится здесь: кубической выборкой, сразу поверх фона и в числах с запятой.
//! Интерфейсу остаётся готовая картинка один к одному: сам он растянул бы кадр линейно (видны
//! ромбы), сложил в 8 битах (на тёмных переходах видны полосы) и потратил бы впятеро больше.

use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::sync::OnceLock;

/// Что под эффектом: размер кадра в точках экрана и фон.
#[derive(Clone, Copy, PartialEq)]
pub struct Scene {
    pub size: [usize; 2],
    /// Фон слева направо: цвет 0…255 и место 0…1 по возрастанию. `None` — кадр прозрачный.
    pub back: Option<[[f32; 4]; 16]>,
    /// Слева кадр темнеет, чтобы подписи читались: где в долях ширины затемнение сильнее всего
    /// и где кончается.
    pub dark: [f32; 2],
}

impl Scene {
    pub fn flat(size: [usize; 2], [r, g, b]: [f32; 3]) -> Scene {
        Scene { size, back: Some([[r, g, b, 0.0]; 16]), dark: [0.0; 2] }
    }

    /// Фон столбца `x` из `w` и доля света, которая в нём остаётся.
    fn column(&self, x: usize, w: usize) -> ([f32; 4], f32) {
        let x = (x as f32 + 0.5) / w as f32;
        let [from, to] = self.dark;
        let light = if x < to { 1.0 - 0.8 * ((to - x) / (to - from)).min(1.0) } else { 1.0 };
        let Some(back) = &self.back else { return ([0.0; 4], light) };
        let i = back.iter().position(|s| s[3] > x).unwrap_or(16);
        let (a, b) = (back[i.max(1) - 1], back[i.min(15)]);
        let t = if b[3] > a[3] { ((x - a[3]) / (b[3] - a[3])).clamp(0.0, 1.0) } else { 0.0 };
        let c = |i: usize| (a[i] + (b[i] - a[i]) * t) * light;
        // Непрозрачность с запасом, чтобы дрожание не сделало из 255 прозрачные 254.
        ([c(0), c(1), c(2), 260.0], light)
    }
}

/// Раздать картинку потокам полосами: `f` получает номер первой строки и саму полосу.
pub fn bands<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    static CORES: OnceLock<usize> = OnceLock::new();
    // Одно ядро остаётся окну и звуку. Мелочь быстрее посчитать самому, чем раздавать.
    let n = *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| (n.get() - 1).clamp(1, 8)));
    let n = if out.len() < 60_000 { 1 } else { n };
    let part = (out.len() / width).div_ceil(n).max(1);
    std::thread::scope(|s| {
        for (i, band) in out.chunks_mut(part * width).enumerate() {
            let f = &f;
            let mut work = move || f(i * part, band);
            if i + 1 == n { work() } else { drop(s.spawn(work)) }
        }
    });
}

/// То же по строкам.
pub fn rows<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    bands(out, width, |y, band| band.chunks_mut(width).enumerate().for_each(|(i, line)| f(y + i, line)));
}

/// Откуда брать точку `i` из `n`, если `m` клеток лежат на отрезке `start`, `len`: первая из
/// четырёх клеток и их веса (кубическая выборка Митчелла — Нетравали).
fn taps(n: usize, start: f32, len: f32, m: usize) -> Vec<(usize, [f32; 4])> {
    let far = |t: f32| (((-7.0 * t + 36.0) * t - 60.0) * t + 32.0) / 18.0;
    let near = |t: f32| ((21.0 * t - 36.0) * t * t + 16.0) / 18.0;
    (0..n)
        .map(|i| {
            let c = (i as f32 + 0.5 - start) / len * m as f32 - 0.5;
            if c < -1.0 || c > m as f32 {
                return (0, [0.0; 4]);
            }
            let (first, t) = (c.floor() as i32 - 1, c - c.floor());
            let at = first.clamp(0, m as i32 - 4);
            let mut w = [0.0; 4];
            for (k, v) in [far(1.0 + t), near(t), near(1.0 - t), far(2.0 - t)].into_iter().enumerate() {
                w[((first + k as i32).clamp(0, m as i32 - 1) - at) as usize] += v;
            }
            (at as usize, w)
        })
        .collect()
}

/// Сторона плитки [`grain`].
pub const GRAIN: usize = 64;

/// Дрожание последнего бита вместо ступеней яркости: плитка [`GRAIN`]×[`GRAIN`], по четыре числа
/// на точку.
pub fn grain() -> &'static [f32] {
    static TILE: OnceLock<Vec<f32>> = OnceLock::new();
    TILE.get_or_init(|| {
        const N: usize = GRAIN;
        let f = |v: f64| v - v.floor();
        let at = |i: usize| f(52.982_918_9 * f(0.067_110_56 * (i % N) as f64 + 0.005_837_15 * (i / N) as f64)) as f32 - 0.5;
        (0..N * N * 4).map(|i| at(i / 4)).collect()
    })
}

/// Собрать кадр. `src` — эффект построчно, по `sw` клеток: цвет с умноженной
/// прозрачностью и сама прозрачность, 0…255. `place` — где он в кадре: x, y, ширина и высота.
pub fn compose(src: &[[f32; 4]], sw: usize, place: [f32; 4], scene: &Scene) -> SharedPixelBuffer<Rgba8Pixel> {
    const N: usize = GRAIN;
    let grain = grain();
    let [w, h] = scene.size.map(|n| n.max(1));
    let [px, py, pw, ph] = place;
    let (cols, lines) = (taps(w, px, pw, sw), taps(h, py, ph, src.len() / sw));
    let (back, light): (Vec<_>, Vec<_>) = (0..w).map(|x| scene.column(x, w)).map(|(c, l)| (c, [l, l, l, 1.0])).unzip();
    let (back, light) = (back.as_flattened(), light.as_flattened());
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(w as u32, h as u32);
    let w = 4 * w;
    bands(out.make_mut_bytes(), w, |first, band| {
        // Последние четыре строки эффекта, уже растянутые в ширину: следующей строке кадра
        // обычно нужны они же.
        let mut wide: [_; 4] = std::array::from_fn(|_| (usize::MAX, vec![[0f32; 4]; w / 4]));
        let mut color = vec![0f32; w];
        for (y, out) in (first..).zip(band.chunks_mut(w)) {
            let (at, k) = lines[y];
            for row in at..at + 4 {
                let (is, line) = &mut wide[row % 4];
                if std::mem::replace(is, row) != row {
                    let src = &src[row * sw..][..sw];
                    for (o, (at, k)) in line.iter_mut().zip(&cols) {
                        let s: &[[f32; 4]; 4] = src[*at..*at + 4].try_into().unwrap();
                        *o = std::array::from_fn(|c| s[0][c] * k[0] + s[1][c] * k[1] + s[2][c] * k[2] + s[3][c] * k[3]);
                    }
                }
            }
            // Дальше отдельными проходами по плоским строкам: так компилятор считает по четыре.
            let [a, b, c, d] = std::array::from_fn(|i| &wide[(at + i) % 4].1.as_flattened()[..w]);
            for i in 0..w {
                color[i] = (a[i] * k[0] + b[i] * k[1] + c[i] * k[2] + d[i] * k[3]) * light[i];
            }
            for (c, b) in color.chunks_exact_mut(4).zip(back.chunks_exact(4)) {
                let keep = 1.0 - c[3] * (1.0 / 255.0);
                for i in 0..4 {
                    c[i] += b[i] * keep;
                }
            }
            let grain = &grain[y % N * N * 4..][..N * 4];
            for (out, color) in out.chunks_mut(N * 4).zip(color.chunks(N * 4)) {
                for ((o, c), g) in out.iter_mut().zip(color).zip(grain) {
                    // Прибавка 2²³ округляет до целого прямо в младших битах: быстрее, чем `as u8`.
                    *o = ((c + g).max(0.0).min(255.0) + 8_388_608.0).to_bits() as u8;
                }
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_effect_stays_flat() {
        let scene = Scene::flat([501, 77], [10.0, 20.0, 30.0]);
        // Прозрачность половина: белый поверх фона, без кромок по краям.
        let src = vec![[127.5; 4]; 40 * 20];
        let out = compose(&src, 40, [0.0, 0.0, 501.0, 77.0], &scene);
        assert_eq!((out.width(), out.height()), (501, 77));
        for p in out.as_slice() {
            assert!(p.r.abs_diff(132) <= 1 && p.g.abs_diff(137) <= 1 && p.b.abs_diff(142) <= 1 && p.a == 255, "{p:?}");
        }
        // За краем эффекта — чистый фон, с затемнением слева.
        let scene = Scene { dark: [0.0, 1.0], ..scene };
        let out = compose(&src, 40, [600.0, 0.0, 50.0, 77.0], &scene);
        assert!(out.as_slice()[0].b <= 7 && out.as_slice()[500].b >= 29);
    }

    #[test]
    fn background_goes_through_its_stops() {
        let mut back = [[200.0, 0.0, 0.0, 1.0]; 16];
        back[0] = [0.0, 0.0, 0.0, 0.5];
        let s = Scene { size: [100, 1], back: Some(back), dark: [0.0; 2] };
        assert_eq!(s.column(10, 100).0[0], 0.0);
        assert!((s.column(75, 100).0[0] - 102.0).abs() < 1.0);
        assert!(s.column(99, 100).0[0] > 195.0);
    }
}
