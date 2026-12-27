'use strict';
// Сведение треков, как у диджея: темп и такты, план перехода и сам переход. Это перенос `src/beat.rs`
// и `src/mix.rs`, числа те же. Разница одна: там звук считается на лету, здесь — заранее и целиком,
// в отдельном потоке (см. `js/mixer.js`), поэтому всё живёт внутри одной функции без внешних связей.
function MixCore() {
    /** Сколько секунд у края трека слушать и сколько кадров огибающей в секунде. */
    const WINDOW = 45, FPS = 200;
    /** Во сколько раз доли должны быть слышнее остального, чтобы сводить по ним. */
    const SURE = 2.8;
    /** За сколько секунд уходящий трек подстраивает темп. */
    const GLIDE = 10;

    const mod = (a, b) => ((a % b) + b) % b;
    /** Доля пути от `a` до `b`, от 0 до 1. */
    const way = (x, a, b) => b <= a ? +(x >= b) : Math.min(Math.max((x - a) / (b - a), 0), 1);
    /** Номер наибольшего значения `f(i)` для `i` от `a` до `b` включительно. */
    const top = (a, b, f) => { let best = a, most = -Infinity; for (let i = a; i <= b; i++) { const v = f(i); if (v >= most) { most = v; best = i; } } return best; };

    /** Фильтр второго порядка, которому частоту можно менять на ходу без щелчков. */
    class Svf {
        constructor(hz, q, rate) { this.s0 = 0.0; this.s1 = 0.0; this.low = 0.0; this.tune(hz, q, rate); }

        tune(hz, q, rate) {
            const g = Math.tan(Math.PI * Math.min(hz / rate, 0.49));
            this.k = 1 / q;
            this.a = 1 / (1 + g * (g + this.k)); this.b = g * this.a; this.c = g * this.b;
        }

        /** Верх сигнала; низ остаётся в `low`. На частоте 0 звук проходит нетронутым. */
        run(x) {
            const v3 = x - this.s1, v1 = this.a * this.s0 + this.b * v3, v2 = this.s1 + this.b * this.s0 + this.c * v3;
            this.s0 = 2 * v1 - this.s0; this.s1 = 2 * v2 - this.s1;
            this.low = v2;
            return x - this.k * v1 - v2;
        }
    }

    // ---------- что за музыка на краю трека ----------

    /**
     * Край трека: где слышен первый и последний звук, где музыка в полную силу, громкость (дБ) и доли.
     * `at` — с какой секунды трека звук, `head` — это начало трека. null — слишком коротко.
     */
    function shape(l, r, rate, at, head) {
        const hop = Math.floor(rate / FPS), frame = hop / rate, n = Math.floor(l.length / hop);
        if (n * frame < 6) return null;
        // Энергия низа, середины и верха в каждом кадре.
        const bands = [0, 1, 2].map(() => new Float32Array(n)), low = new Svf(150, 0.7, rate), mid = new Svf(2000, 0.7, rate);
        for (let i = 0, k = 0; i < n; i++) {
            let a = 0, b = 0, c = 0;
            for (const end = k + hop; k < end; k++) {
                const x = (l[k] + r[k]) / 2;
                low.run(x); mid.run(x);
                const m = mid.low - low.low, h = x - mid.low;
                a += low.low * low.low; b += m * m; c += h * h;
            }
            bands[0][i] = a / hop; bands[1][i] = b / hop; bands[2][i] = c / hop;
        }
        const all = i => bands[0][i] + bands[1][i] + bands[2][i], db = p => 10 * Math.log10(Math.max(p, 1e-10)), time = i => at + i * frame;
        // Громкость по десятым долям секунды.
        const step = Math.round(0.1 / frame), power = [];
        for (let i = 0; i < n; i += step) { let s = 0, k = i; for (; k < Math.min(i + step, n); k++) s += all(k); power.push(s / (k - i)); }
        const sorted = power.map(db).sort((a, b) => a - b), level = sorted[Math.floor(sorted.length * 3 / 4)];
        const heard = p => db(p) > Math.max(level - 32, -65);
        const first = power.findIndex(heard);
        if (first < 0) return null;
        // Первый звук с точностью до кадра.
        let onset = first * step;
        while (onset < n && !heard(all(onset))) onset++;
        if (onset === n) return null;
        // Трек сразу начинается с удара: это первая доля. Плавное вступление о долях не говорит.
        const hit = head && power.slice(first, first + 2).some(p => db(p) > level - 15) ? onset : -1;
        let last = power.length - 1;
        while (!heard(power[last])) last--;
        // Полная сила: секунда подряд почти на обычной громкости.
        const strong = [];
        for (let i = 0; i + 10 <= power.length; i++) strong.push(db(power.slice(i, i + 10).reduce((a, b) => a + b) / 10) > level - 7);
        const a = strong.indexOf(true), b = strong.lastIndexOf(true);
        const from = Math.max(a < 0 ? first : a, first), to = Math.min(b < 0 ? last : b + 9, last);
        const beats = beat(bands, n, frame, hit);
        return {
            from: time(onset), to: time(Math.min((last + 1) * step, n)), strongFrom: time(from * step), strongTo: time(Math.min((to + 1) * step, n)), level,
            beat: beats && { period: beats.period, bar: beats.bar + at },
        };
    }

    /** Темп и такты по всплескам энергии. `hit` — кадр, с которого трек начался ударом, или −1. */
    function beat(bands, n, frame, hit) {
        // Всплеск — насколько громче стало за 10 мс, отдельно по полосам.
        const raw = new Float32Array(n);
        bands.forEach((band, b) => {
            const mean = band.reduce((a, x) => a + x, 0) / n + 1e-12, log = band.map(x => Math.log(1 + 10 * x / mean));
            for (let i = 2; i < n; i++) raw[i] += Math.max(log[i] - log[i - 2], 0) * (b ? 1 : 1.3);
        });
        // Без местного среднего: важны удары, а не общая плотность.
        const half = Math.floor(0.2 / frame), sum = new Float64Array(n + 1), hits = new Float32Array(n);
        for (let i = 0; i < n; i++) sum[i + 1] = sum[i] + raw[i];
        let total = 0;
        for (let i = 0; i < n; i++) {
            const a = Math.max(i - half, 0), b = Math.min(i + half + 1, n);
            total += hits[i] = Math.max(raw[i] - (sum[b] - sum[a]) / (b - a), 0);
        }
        // Грубо: на каком сдвиге рисунок ударов повторяет сам себя, 70–180 ударов в минуту.
        const lo = Math.floor(60 / 180 / frame), hi = Math.floor(60 / 70 / frame);
        if (total <= 0 || n < hi * 9) return null;
        const own = new Float64Array(hi * 8 + 2);
        for (let lag = 0; lag < own.length; lag++) { let s = 0; for (let i = 0; i + lag < n; i++) s += hits[i] * hits[i + lag]; own[lag] = s / (n - lag); }
        const near = lag => Math.max(own[lag - 1], own[lag], own[lag + 1]);
        const score = lag => {
            const usual = Math.exp(-0.5 * (Math.log2(60 / (lag * frame) / 122) / 0.6) ** 2);
            // Повторы через 2, 3 доли, такт, два такта и на половине отличают саму долю от синкопы в ¾.
            return (near(lag) + 0.7 * near(lag * 2) + 0.7 * near(lag * 3) + near(lag * 4) + near(lag * 8) + 0.5 * near(lag >> 1)) * usual;
        };
        const rough = top(lo, hi, score);

        // Точно: сетка с шагом `p` и сдвигом, под которую попадает больше всего ударов.
        const grid = p => {
            const bins = Math.round(p), h = new Float64Array(bins);
            for (let i = 0; i < n; i++) { const t = i / p; h[Math.floor((t - Math.floor(t)) * bins) % bins] += hits[i]; }
            const L = i => h[(i + bins - 1) % bins], R = i => h[(i + 1) % bins], peak = i => 0.5 * L(i) + h[i] + 0.5 * R(i), best = top(0, bins - 1, peak);
            // Середина пика, а не край ячейки.
            return { top: peak(best) / 2 * bins, phase: (best + 0.5 + (R(best) - L(best)) / Math.max(L(best) + h[best] + R(best), 1e-9)) / bins };
        };
        // Свинг и триоли сбивают грубый темп в 4/3 или 3/2 раза: соседей рассудит точная сетка.
        let won = null, most = -Infinity;
        for (const m of [2 / 3, 0.75, 1, 4 / 3, 1.5]) {
            const lag = Math.round(rough * m);
            if (lag < lo || lag > hi) continue;
            let fine = null;
            for (let k = -60; k <= 60; k++) { const period = lag * (1 + k * 0.0004), g = grid(period); if (!fine || g.top >= fine.top) fine = { ...g, period }; }
            const v = score(lag) ** 2 * fine.top;
            if (v >= most) { most = v; won = fine; }
        }
        if (!won || won.top / total < SURE) return null;

        // Какая из четырёх долей первая: та, с которой трек начался, а если неясно — самая басовая.
        const { period } = won, first = won.phase * period, beats = Math.floor(Math.floor((n - first) / period) / 4) * 4, quarter = Math.floor(period / 4);
        const weight = k => { let s = 0; for (let i = k; i < beats; i += 4) { const at = Math.round(first + i * period); for (let j = at; j < Math.min(at + quarter, n); j++) s += bands[0][j]; } return s; };
        const by = (hit - first) / period, one = hit >= 0 && Math.abs(by - Math.round(by)) < 0.15 ? mod(Math.round(by), 4) : top(0, 3, weight);
        return { period: period * frame, bar: (first + one * period) * frame };
    }

    /** Такты конца по началу того же трека: оно почти всегда на первой доле, а лишних долей не бывает. */
    function countFrom(tail, head) {
        const b = tail.beat, h = head && head.beat;
        if (!b || !h) return tail;
        const beats = (b.bar - h.bar) / b.period;
        if (Math.abs(h.period / b.period - 1) >= 1e-3 || Math.abs(beats - Math.round(beats)) >= 0.2) return tail;
        return { ...tail, beat: { ...b, bar: b.bar - mod(Math.round(beats), 4) * b.period } };
    }

    // ---------- план ----------

    /**
     * Как перейти от `out` к `inn`, если менять уходящий можно с секунды `now`. Виды перехода:
     * blend — темпы близкие: треки играют вместе доля в долю, посередине бас переходит к новому;
     * drop — темпы разные, а новый сразу играет в полную силу: дробь, пауза, удар;
     * wash — ровного бита нет или вступление тихое: старый уплывает в фильтр и эхо.
     */
    function plan(out, inn, now) {
        const by = out.strongTo > now + 3 ? out.strongTo : out.to;
        const base = {
            style: 'wash', start: 0, cut: by, from: inn.from, outSpeed: 1, inSpeed: 1, beat: 0.5, swap: 0,
            // Резкий скачок громкости вверх бьёт по ушам.
            trim: Math.min(Math.max(10 ** ((out.level - inn.level) / 20), 0.6), 1), loud: 10 ** (out.level / 20),
        };
        const a = out.beat, b = inn.beat, barBefore = t => a.bar + Math.floor((t - a.bar) / (4 * a.period)) * 4 * a.period;
        if (a && b) {
            // 70 и 140 ударов — один темп.
            const off = x => Math.abs(Math.log(a.period / b.period / x)), fold = [0.5, 1, 2].reduce((x, y) => off(y) < off(x) ? y : x), near = b.period * fold;
            if (Math.abs(Math.log(a.period / near)) < 0.09) {
                const beat = Math.sqrt(a.period * near), outSpeed = a.period / beat, inSpeed = near / beat, cut = barBefore(by);
                for (const n of [32, 16, 8]) {
                    const bar = cut - n * a.period;
                    // Короткий новый трек не должен уйти на сведение целиком.
                    if (n * beat > Math.min(0.5 * (inn.to - inn.from), 17.5) || bar < now) continue;
                    // Такты совпадают, а затакт нового трека звучит до них, если на него есть время.
                    const first = inn.from + mod(b.bar - inn.from, 4 * b.period);
                    let lead = first - inn.from;
                    if (bar - lead / inSpeed * outSpeed < now) lead = 0;
                    // Тихое вступление: бас отдаём там, где новый трек раскрывается.
                    const opens = Math.round((inn.strongFrom - first) / near / 4) * 4, swap = opens > n / 2 ? Math.min(opens, n - 4) : n / 2;
                    return { ...base, style: 'blend', start: bar - lead / inSpeed * outSpeed, cut, from: first - lead, outSpeed, inSpeed, beat, swap: lead / inSpeed + swap * beat };
                }
            }
        }
        if (a && inn.strongFrom - inn.from < 2) {
            const cut = barBefore(by);
            if (cut - 4 * a.period >= now) return { ...base, style: 'drop', start: cut, cut, from: b ? inn.from + mod(b.bar - inn.from, b.period) : inn.from, beat: a.period };
        }
        const cut = Math.min(by + 2, out.to), len = Math.min(cut - now, 10, 0.5 * (inn.to - inn.from));
        return len >= 1.5 ? { ...base, start: cut - len, cut, beat: a ? a.period : 0.5, swap: len * 0.55 } : null;
    }

    /** С какой секунды уходящего трека план начинает его менять. */
    const touches = p => p.style === 'blend' ? p.start - GLIDE : p.style === 'drop' ? p.cut - 8 * p.beat : p.start;
    /** Сколько секунд треки звучат вместе и сколько ещё после этого звук отличается от обычного. */
    const together = p => (p.cut - p.start) / p.outSpeed;
    const settles = p => together(p) + (p.trim < 1 ? 20 : p.inSpeed !== 1 ? 14.1 : 4.1);

    const { sin, cos, PI } = Math, half = PI / 2;

    /** Ручки уходящего трека на его секунде `pos`: громкость, бас, срез низа (Гц), доля в эхо. */
    function leaving(p, pos) {
        const swap = p.start + p.swap * p.outSpeed;
        if (p.style === 'blend') {
            const y = way(pos, swap, p.cut);
            return [
                (1 - 0.18 * way(pos, p.start, swap)) * Math.max(cos(y * half), 0) ** 0.7,
                // За долю до смены бас пропадает совсем: тем сильнее удар нового.
                1 - way(pos, swap - p.beat, swap - 0.9 * p.beat),
                y > 0 ? 120 * 18 ** y : 16,
                // Доля перед сменой и последние две уходят в эхо и звучат ещё немного после.
                y > 0 ? 0.7 * way(pos, p.cut - 2.5 * p.beat, p.cut - 2 * p.beat) : 0.5 * way(pos, swap - p.beat, swap - 0.9 * p.beat),
            ];
        }
        if (p.style === 'drop') {
            const k = way(pos, p.cut - 8 * p.beat, p.cut);
            return [1, 1 - way(pos, p.cut - 4 * p.beat, p.cut - 2 * p.beat), 16 * 45 ** (k * k), 0.55 * way(pos, p.cut - 2 * p.beat, p.cut - p.beat)];
        }
        const x = way(pos, p.start, p.cut);
        return [cos(x * half), 1 - way(pos, swap - p.beat, swap), 16 * 60 ** (x * x), 0.55 * way(pos, p.start + (p.cut - p.start) * 0.5, p.cut - p.beat)];
    }

    /** Ручки нового трека через `t` секунд после вступления. */
    function arriving(p, t) {
        // Громкость, срезанная ради ровного перехода, возвращается за 20 секунд.
        const len = together(p), trim = p.trim + (1 - p.trim) * way(t, len, len + 20);
        if (p.style === 'blend') return [trim * sin(way(t, 0, p.swap * 0.7) * half) * (0.82 + 0.18 * way(t, p.swap, len)), way(t, p.swap - 0.02, p.swap + 0.02), t < p.swap ? 420 - 260 * way(t, 0, p.swap) : 16];
        if (p.style === 'drop') return [trim * way(t, 0, 0.004), 1, 16];
        return [trim * sin(way(t, 0, len * 0.8) * half), way(t, p.swap - p.beat, p.swap), 300 * 0.054 ** way(t, 0, p.swap)];
    }

    // ---------- переход ----------

    /** Через сколько кадров пересчитывать ручки и записывать, где сейчас треки. */
    const TICK = 32, MARK = 1024;

    /**
     * Весь переход готовым звуком. `out` и `inn` — куски треков `{l, r, at}`, `at` — номер первого
     * отсчёта куска в треке; уходящий меняется с отсчёта `begin`; `spare` — сколько отсчётов добавить
     * в конец на стык. Обратно: звук `l`, `r`; `turn` — отсчёт, где вступил новый; где были треки
     * каждые MARK отсчётов (`outAt`, `innAt`, в отсчётах трека); `length` — без запаса; `next` — с
     * какого отсчёта новый трек играет дальше сам.
     */
    function render(p, out, inn, begin, rate, spare) {
        const size = Math.ceil(((p.cut - begin / rate) / Math.min(p.outSpeed, 1) + settles(p) - together(p) + 5) * rate) + spare;
        const L = new Float32Array(size), R = new Float32Array(size), outAt = [], innAt = [];
        const turn = leave(p, out, begin, rate, L, R, outAt);
        const { length, next } = enter(p, inn, turn, rate, spare, L, R, innAt);
        const l = L.subarray(0, length + spare), r = R.subarray(0, length + spare);
        soften(l, r, rate);
        return { l: l.slice(), r: r.slice(), turn, length, next, outAt: Float64Array.from(outAt), innAt: Float64Array.from(innAt) };
    }

    /** Звук между отсчётами: кривая по четырём соседним. */
    function between(d, i, t) {
        const a = d[i - 1], b = d[i], c = d[i + 1], e = d[i + 2];
        return (((0.5 * (e - a) + 1.5 * (b - c)) * t + a - 2.5 * b + 2 * c - 0.5 * e) * t + 0.5 * (c - a)) * t + b;
    }

    /** Уходящий трек с эхом, дробью, шумом и ударом. Ответ — отсчёт, где он дошёл до вступления нового. */
    function leave(p, src, begin, rate, L, R, at) {
        const drop = p.style === 'drop', start = p.start * rate, cut = p.cut * rate, last = src.l.length - 3;
        const echo = Math.floor(p.beat * (drop ? 0.5 : 0.75) * rate) + 1, eL = new Float32Array(echo), eR = new Float32Array(echo);
        const make = (hz, q) => [new Svf(hz, q, rate), new Svf(hz, q, rate)], [bL, bR] = make(170, 0.7), [hL, hR] = make(0, 0.8), [tL, tR] = make(350, 0.7), [dL, dR] = make(4500, 0.7), hiss = new Svf(600, 1.2, rate);
        const rollL = new Float32Array(Math.floor(p.beat * rate) + 1), rollR = rollL.slice();
        // Темп подстраиваем так, чтобы успеть к вступлению.
        const slew = Math.abs(p.outSpeed - 1) / Math.min(Math.max(p.start - begin / rate, 1), GLIDE) * TICK / rate;
        let pos = begin, speed = 1, turn = -1, after = 0, e = 0, noise = 0x9E3779B9 | 0, filled = 0;
        let [gain, bass, hz, send] = [1, 1, 16, 0], dg = 0, db = 0, ds = 0;
        for (let n = 0; n < L.length; n++) {
            if (n % TICK === 0) {
                const left = p.outSpeed - speed;
                speed += Math.sign(left) * Math.min(slew, Math.abs(left));
                const to = leaving(p, pos / rate);
                dg = (to[0] - gain) / TICK; db = (to[1] - bass) / TICK; ds = (to[3] - send) / TICK;
                if (to[2] !== hz) { hz = to[2]; hL.tune(hz, 0.8, rate); hR.tune(hz, 0.8, rate); }
            }
            if (n % MARK === 0) at.push(pos);
            if (turn < 0 && pos >= start) turn = n;
            gain += dg; bass += db; send += ds;
            const gone = pos >= cut;
            let l = 0, r = 0;
            if (!gone) {
                const x = pos - src.at, i = Math.floor(x), t = x - i;
                if (i > 0 && i < last) { if (t === 0) { l = src.l[i]; r = src.r[i]; } else { l = between(src.l, i, t); r = between(src.r, i, t); } }
                if (drop && pos >= cut - 4 * p.beat * rate) {
                    // Дробь перед обрывом: доля повторяется всё короче, потом короткая тишина. Стык петли без щелчка: 2 мс на вход и выход.
                    const b = (pos - cut) / rate / p.beat, edge = beats => Math.min(beats * p.beat / 0.002, 1);
                    if (b < -3) {
                        if (filled < rollL.length) { rollL[filled] = l; rollR[filled++] = r; }
                        const k = edge(-3 - b);
                        l *= k; r *= k;
                    } else {
                        const [from, len] = b < -2 ? [-3, 1] : b < -1 ? [-2, 0.5] : b < -0.5 ? [-1, 0.25] : [-0.5, 0.125], q = (b - from) / len, part = (q - Math.floor(q)) * len;
                        const k = b < -0.125 ? edge(Math.min(part, len - part)) : 0, j = Math.floor(part * p.beat * rate);
                        l = j < filled ? rollL[j] * k : 0; r = j < filled ? rollR[j] * k : 0;
                    }
                }
                let h = bL.run(l);
                l = hL.run(h + (l - h) * bass) * gain;
                h = bR.run(r);
                r = hR.run(h + (r - h) * bass) * gain;
            } else after++;
            const past = after / rate;
            if (past >= 4) break;
            // Хвост эха тает и сам, и громкостью: новый трек он не заслоняет.
            const fade = 0.8 * Math.max(1 - past / 4, 0);
            dL.run(tL.run(eL[e])); dR.run(tR.run(eR[e]));
            eL[e] = l * send + dL.low * 0.62; eR[e] = r * send + dR.low * 0.62;
            if (++e === echo) e = 0;
            l += dL.low * fade; r += dR.low * fade;
            if (drop) {
                const b = (pos - cut) / rate / p.beat;
                if (b >= -6 && b < 0) {
                    // Шум поднимается вместе с фильтром и обрывается перед ударом.
                    noise ^= noise << 13; noise ^= noise >>> 17; noise ^= noise << 5;
                    const up = (b + 6) / 6;
                    if (n % 64 === 0) hiss.tune(600 + 7000 * up * up, 1.2, rate);
                    const x = hiss.run((noise >>> 0) / 0xffffffff * 2 - 1) * (b < -0.125 ? up * up * up * p.loud * 0.35 : 0);
                    l += x; r += x;
                } else if (gone && past < 1.2) {
                    // Удар: низ падает с 95 до 36 Гц.
                    const x = sin(2 * PI * (36 * past + 59 * 0.09 * (1 - Math.exp(-past / 0.09)))) * Math.min(past / 0.003, 1) * Math.exp(-past / 0.28) * p.loud * 1.3;
                    l += x; r += x;
                }
            }
            L[n] += l; R[n] += r;
            pos += speed;
        }
        return turn;
    }

    /** Новый трек с отсчёта `turn`, пока его звук не станет обычным. */
    function enter(p, src, turn, rate, spare, L, R, at) {
        const len = together(p), done = settles(p), last = src.l.length - 3 - spare;
        const [bL, bR] = [0, 0].map(() => new Svf(170, 0.7, rate)), [hL, hR] = [0, 0].map(() => new Svf(0, 0.8, rate));
        const slew = Math.abs(p.inSpeed - 1) / 14 * TICK / rate;
        let pos = Math.round(p.from * rate), speed = p.inSpeed, gain = 0, bass = 1, hz = 16, dg = 0, db = 0, length = 0, next = 0;
        for (let i = 0; turn + i < L.length; i++) {
            const n = turn + i;
            if (i % TICK === 0) {
                const t = i / rate, to = arriving(p, t);
                // Старый кончился — возвращаемся к своей скорости.
                if (t >= len) { const left = 1 - speed; speed = Math.abs(left) <= slew ? 1 : speed + Math.sign(left) * slew; }
                dg = (to[0] - gain) / TICK; db = (to[1] - bass) / TICK;
                if (to[2] !== hz) { hz = to[2]; hL.tune(hz, 0.8, rate); hR.tune(hz, 0.8, rate); }
                if (!length && (t >= done && speed === 1 || pos - src.at >= last)) { length = n; next = Math.round(pos); }
            }
            if (i % MARK === 0) at.push(pos);
            if (length && n >= length + spare) break;
            gain += dg; bass += db;
            const x = pos - src.at, k = Math.floor(x), t = x - k;
            let l = 0, r = 0;
            if (k > 0 && k < src.l.length - 2) { if (t === 0) { l = src.l[k]; r = src.r[k]; } else { l = between(src.l, k, t); r = between(src.r, k, t); } }
            let h = bL.run(l);
            L[n] += hL.run(h + (l - h) * bass) * gain;
            h = bR.run(r);
            R[n] += hR.run(h + (r - h) * bass) * gain;
            pos += speed;
        }
        return length ? { length, next } : { length: L.length - spare, next: Math.round(pos - spare) };
    }

    /** Два громких трека вместе не должны хрипеть: где сумма выше предела, громкость плавно приседает. */
    function soften(l, r, rate) {
        const B = 64, n = Math.ceil(l.length / B), need = new Float32Array(n + 1).fill(1), CEIL = 0.985;
        for (let b = 0; b < n; b++) {
            let m = 0;
            for (let i = b * B; i < Math.min((b + 1) * B, l.length); i++) m = Math.max(m, Math.abs(l[i]), Math.abs(r[i]));
            if (m > CEIL) need[b] = CEIL / m;
        }
        // Заранее вниз (до 4 мс), назад — за десятую секунды.
        const back = 1 - Math.exp(-B / rate / 0.1), g = need.slice();
        for (let b = 0; b <= n; b++) for (let k = Math.max(b - 2, 0); k <= Math.min(b + 2, n); k++) g[b] = Math.min(g[b], need[k]);
        for (let b = 1; b <= n; b++) g[b] = Math.min(g[b], g[b - 1] + (1 - g[b - 1]) * back);
        for (let b = 0; b < n; b++) {
            if (g[b] === 1 && g[b + 1] === 1) continue;
            for (let i = b * B; i < Math.min((b + 1) * B, l.length); i++) { const k = g[b] + (g[b + 1] - g[b]) * (i - b * B) / B; l[i] *= k; r[i] *= k; }
        }
    }

    return { WINDOW, MARK, shape, countFrom, plan, touches, together, settles, render };
}
