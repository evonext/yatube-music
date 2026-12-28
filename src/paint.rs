//! Сборка кадра живых фонов — дыма и пятна «Моей волны». Эффект считается на своей сетке, а в
//! точки окна переводится здесь: кубической выборкой, сразу поверх фона и в числах с запятой.
//! Интерфейсу остаётся готовая картинка один к одному: сам он растянул бы кадр линейно (видны
//! ромбы), сложил в 8 битах (на тёмных переходах видны полосы) и потратил бы впятеро больше.

use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::sync::{Condvar, Mutex, OnceLock};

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

/// Хватает ли процессора на подробный счёт.
#[allow(dead_code)]
pub fn strong() -> bool {
    std::thread::available_parallelism().is_ok_and(|n| n.get() > 4)
}

/// Рабочие потоки живут всё время: заводить их заново на каждый кадр дороже самой работы.
struct Crew {
    job: Mutex<Job>,
    wake: Condvar,
    done: Condvar,
}

struct Job {
    work: Option<&'static (dyn Fn(usize) + Sync)>,
    next: usize,
    count: usize,
    left: usize,
}

impl Crew {
    /// Взять следующий кусок и сделать его. Ложь — разобрали всё.
    fn help(&self) -> bool {
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        let Some(work) = job.work.filter(|_| job.next < job.count) else { return false };
        let i = job.next;
        job.next += 1;
        drop(job);
        work(i);
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        job.left -= 1;
        if job.left == 0 {
            self.done.notify_all();
        }
        true
    }

    /// Сделать `count` кусков всеми потоками и вернуться, когда готовы все.
    fn run(&self, count: usize, work: &(dyn Fn(usize) + Sync)) {
        static TURN: Mutex<()> = Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        // Ссылка живёт дольше работы: ниже ждём, пока её отпустят все.
        let work = unsafe { std::mem::transmute::<&(dyn Fn(usize) + Sync), &'static (dyn Fn(usize) + Sync)>(work) };
        *self.job.lock().unwrap_or_else(|e| e.into_inner()) = Job { work: Some(work), next: 0, count, left: count };
        self.wake.notify_all();
        while self.help() {}
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        while job.left > 0 {
            job = self.done.wait(job).unwrap_or_else(|e| e.into_inner());
        }
        job.work = None;
    }
}

/// Раздать картинку потокам полосами: `f` получает номер первой строки и саму полосу.
pub fn bands<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    static CREW: OnceLock<(Crew, usize)> = OnceLock::new();
    static BORN: std::sync::Once = std::sync::Once::new();
    let (crew, n) = CREW.get_or_init(|| {
        // Одно ядро остаётся окну и звуку. Если их всего два, работают оба.
        let n = std::thread::available_parallelism().map_or(1, |n| (n.get() - 1).clamp(n.get().min(2), 8));
        let job = Job { work: None, next: 0, count: 0, left: 0 };
        (Crew { job: Mutex::new(job), wake: Condvar::new(), done: Condvar::new() }, n)
    });
    let rows = out.len().div_ceil(width);
    // Мелочь быстрее посчитать самому, чем раздавать.
    if *n == 1 || out.len() < 60_000 || rows < 2 {
        return f(0, out);
    }
    BORN.call_once(|| {
        for _ in 1..*n {
            std::thread::spawn(move || loop {
                while crew.help() {}
                let job = crew.job.lock().unwrap_or_else(|e| e.into_inner());
                drop(crew.wake.wait_while(job, |j| j.work.is_none() || j.next >= j.count));
            });
        }
    });
    // Полос втрое больше, чем потоков: ядра бывают разной скорости, быстрые доделают за медленные.
    let part = rows.div_ceil(n * 3).max(1);
    struct At<T>(*mut T);
    unsafe impl<T: Send> Sync for At<T> {}
    let (at, len) = (At(out.as_mut_ptr()), out.len());
    let at = &at;
    crew.run(rows.div_ceil(part), &|i| {
        let (from, to) = (i * part * width, ((i + 1) * part * width).min(len));
        // Куски не пересекаются, каждый достаётся одному потоку.
        f(i * part, unsafe { std::slice::from_raw_parts_mut(at.0.add(from), to - from) })
    });
}

/// То же по строкам.
pub fn rows<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    bands(out, width, |y, band| band.chunks_mut(width).enumerate().for_each(|(i, line)| f(y + i, line)));
}

/// Откуда брать точку `i` из `n`, если `m` клеток лежат на отрезке `start`, `len`: первая из
/// четырёх клеток и их веса (кубическая выборка Митчелла — Нетравали).
pub fn taps(n: usize, start: f32, len: f32, m: usize) -> Vec<(usize, [f32; 4])> {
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
    fn every_line_is_done_once() {
        for (w, h) in [(700, 1), (300, 401), (1000, 997)] {
            let mut out = vec![0u32; w * h - 3];
            for _ in 0..50 {
                bands(&mut out, w, |y, part| part.iter_mut().enumerate().for_each(|(i, o)| *o += (y * w + i) as u32));
            }
            assert!(out.iter().enumerate().all(|(i, o)| *o == 50 * i as u32), "{w}x{h}");
        }
    }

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
