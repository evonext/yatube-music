'use strict';
// Проигрыватель на Web Audio. Снаружи как `<audio>` (`currentTime`, `paused`, `play()`), но знает
// звук до отсчёта и поэтому умеет сводить треки, см. `js/mix.js`. Разбирает трек кусками по пять
// секунд и раскладывает их впритык по часам звуковой карты.
const Mix = MixCore();

class Mixer {
    constructor() {
        Object.assign(this, { ctx: null, tapes: new Map(), paused: true, cost: 6, took: 0, volume: 1, strikes: 0, broken: '', turn: {}, env: 0 });
        /** О переменах: playing, waiting, pause, ended, turn (зазвучал следующий трек), error. */
        this.on = () => {};
        this.clear();
        setInterval(() => this.tick(), 200);
    }

    clear() {
        Object.assign(this, {
            /** Трек, который слышно; трек, которым кончается разложенное; трек, с которым сводить. */
            tape: null, last: null, next: null,
            /** Разложенные куски и где в каком треке мы находимся: `{from, to, tape, base | table}`. */
            laid: [], flow: [],
            /** До какого отсчёта карты разложено и с какого отсчёта трека продолжать. */
            head: 0, cursor: 0,
            closed: false, sounding: null, busy: null, mixing: null, ready: null, stop: Infinity, tries: 0,
        });
    }

    // ---------- розетка ----------

    /** Открыть трек `url` с секунды `at`. Уже скачанный начнёт сразу. */
    open(url, at) {
        this.halt();
        this.wire();
        this.tape = this.last = this.load(url);
        this.cursor = Math.round((at || 0) * this.rate);
        for (const [u, t] of this.tapes) if (t !== this.tape) { t.drop(); this.tapes.delete(u); }
    }

    /** С каким треком свести нынешний; null — ни с каким. Уже разложенное сведение не отменяется. */
    follow(url) {
        if (!this.last || this.last !== this.tape && !url) return;
        const t = url ? this.load(url) : null;
        if (t === this.next) return;
        this.unplan();
        this.next = t; this.tries = 0;
    }

    load(url) {
        let t = this.tapes.get(url);
        if (t && t.dead) { this.tapes.delete(url); t = null; }
        if (!t) this.tapes.set(url, t = new Tape(url, () => this.tick()));
        return t;
    }

    play() {
        this.paused = false;
        this.pulse = null;
        const done = this.ctx.resume();
        this.tick();
        return done;
    }

    pause() {
        if (this.paused) return;
        this.paused = true;
        this.ctx.suspend();
        this.on('pause');
    }

    /** Замолчать и забыть, что играло; скачанное остаётся до следующего `open`. */
    halt() {
        if (this.ctx) this.cut(this.clock);
        this.clear();
        this.paused = true;
    }

    /** Совсем уйти: играть будет `<audio>`. */
    rest() {
        this.halt();
        for (const t of this.tapes.values()) t.drop();
        this.tapes.clear();
        if (this.ctx) this.ctx.suspend();
    }

    get duration() { return this.tape ? this.tape.seconds : 0; }

    get currentTime() {
        if (!this.tape) return 0;
        const s = this.place;
        return (s ? Mixer.where(s, this.heard) : this.cursor) / this.rate;
    }

    set currentTime(t) {
        if (!this.tape) return;
        this.cut(this.clock);
        this.unplan();
        // Сведение разложено, но ещё не слышно: отменить его целиком.
        if (this.last !== this.tape) { this.next = this.last; this.last = this.tape; }
        Object.assign(this, { laid: [], flow: [], head: 0, closed: false, sounding: null, busy: null, tries: 0, cursor: Math.round(t * this.rate) });
        this.tick();
    }

    // ---------- звуковая карта ----------

    wire() {
        if (this.ctx) return;
        const Ctx = window.AudioContext || window.webkitAudioContext;
        // 44100 — частота почти всей музыки: тогда её никто не пересчитывает по дороге.
        try { this.ctx = new Ctx({ latencyHint: 'playback', sampleRate: 44100 }); } catch (e) { this.ctx = new Ctx(); }
        const c = this.ctx;
        this.rate = c.sampleRate;
        // Дым слушает звук до ручки громкости, а колонки — после.
        this.out = c.createGain(); this.knob = c.createGain();
        this.knob.gain.value = this.volume;
        this.out.connect(this.knob); this.knob.connect(c.destination);
        // Ухо дыма: полоса звука, задержанная на столько же, на сколько опаздывают колонки.
        this.late = c.createDelay(1); this.high = c.createBiquadFilter(); this.low = c.createBiquadFilter(); this.ear = c.createAnalyser();
        this.high.type = 'highpass'; this.low.type = 'lowpass'; this.ear.fftSize = 1024;
        this.out.connect(this.late); this.late.connect(this.high); this.high.connect(this.low); this.low.connect(this.ear);
        this.wave = new Float32Array(1024);
        this.listen(this.react || 0);
    }

    loud(v) { this.volume = v; if (this.ctx) this.knob.gain.setTargetAtTime(v, this.ctx.currentTime, 0.02); }

    /** На что откликается дым, см. `Bass.react`. */
    listen(react) {
        this.react = react;
        if (!this.ctx) return;
        const [from, to] = [[10, 120], [300, 3000], [4000, 20000], [10, 20000], [10, 120]][react];
        this.high.frequency.value = from; this.low.frequency.value = to;
    }

    level() {
        if (!this.ctx || this.react === 4) return 0;
        this.ear.getFloatTimeDomainData(this.wave);
        let m = 0;
        for (let i = 0; i < 1024; i++) { const x = Math.abs(this.wave[i]); if (x > m) m = x; }
        const now = performance.now();
        this.env = Math.max(m, this.env * Math.exp((this.envAt - now) / 100 || 0));
        this.envAt = now;
        return this.env;
    }

    /** Отсчёт, который карта берёт сейчас, и тот, что сейчас слышно. */
    get clock() { return this.ctx.currentTime * this.rate; }
    get heard() { return this.clock - Math.min(this.ctx.outputLatency || this.ctx.baseLatency || 0, 0.5) * this.rate; }

    /** Кусок потока, который сейчас слышно. */
    get place() {
        const f = this.heard;
        let s = this.flow[0];
        for (const x of this.flow) if (x.from <= f) s = x;
        return s;
    }

    /** Какой отсчёт трека звучит на отсчёте карты `f`. */
    static where(s, f) {
        const n = Math.max(Math.min(f, s.to) - s.from, 0);
        if (!s.table) return s.base + n;
        const i = Math.min(Math.floor(n / Mix.MARK), s.table.length - 1), a = s.table[i], b = i + 1 < s.table.length ? s.table[i + 1] : a + Mix.MARK;
        return a + (b - a) * (n / Mix.MARK - i);
    }

    // ---------- раскладка ----------

    /** Кусок `buffer` с места `skip` длиной `n` на отсчёт карты `at`; края перетекают в соседей. */
    piece(buffer, at, skip, n) {
        const c = this.ctx, R = this.rate, s = c.createBufferSource(), g = c.createGain(), a = at / R, b = (at + n) / R, f = Mixer.FADE / R;
        s.buffer = buffer;
        s.connect(g); g.connect(this.out);
        g.gain.setValueAtTime(0, a); g.gain.linearRampToValueAtTime(1, a + f);
        g.gain.setValueAtTime(1, b); g.gain.linearRampToValueAtTime(0, b + f);
        s.start(a, skip / R, (n + Mixer.FADE) / R);
        this.laid.push({ s, g, at, end: at + n + Mixer.FADE });
    }

    /** С отсчёта карты `at` разложенное молчит. */
    cut(at) {
        const t = at / this.rate, f = Mixer.FADE / this.rate;
        this.laid = this.laid.filter(p => {
            if (p.end - Mixer.FADE <= at) return true;
            if (p.at > at) { p.s.stop(); p.g.disconnect(); return false; }
            p.g.gain.cancelScheduledValues(t);
            p.g.gain.setValueAtTime(1, t); p.g.gain.linearRampToValueAtTime(0, t + f);
            p.s.stop(t + f);
            p.end = at + Mixer.FADE;
            return true;
        });
    }

    tick() {
        if (this.paused || !this.tape) return;
        const f = this.heard, now = Date.now(), t = this.ctx.currentTime;
        // Часы карты стоят — звука на этом телевизоре так не будет.
        if (!this.pulse || t - this.pulse.t > 0.3) this.pulse = { now, t }; else if (now - this.pulse.now > 4000) return this.fail('звуковая карта молчит');
        this.laid = this.laid.filter(p => p.end > this.clock - this.rate || (p.g.disconnect(), false));
        const s = this.place;
        while (this.flow.length > 1 && this.flow[1].from <= f) this.flow.shift();
        if (s && s.tape !== this.tape) { this.tape = s.tape; this.strikes = 0; this.on('turn'); }
        if (this.closed && f >= this.head) { this.halt(); this.strikes = 0; return this.on('ended'); }
        const sounding = this.flow.length > 0 && f < this.head;
        if (sounding !== this.sounding) { this.sounding = sounding; this.on(sounding ? 'playing' : 'waiting'); }
        this.join();
        this.fill();
        this.blend();
    }

    fail(why, net) { const at = this.currentTime; this.halt(); this.ctx.suspend(); this.on('error', why, net, at); }

    /** Держать разложенным на двенадцать секунд вперёд. */
    async fill() {
        const { last, rate: R } = this;
        if (this.busy || this.closed || this.head - this.clock > 12 * R || this.cursor >= this.stop) return;
        const have = Math.floor(last.upto * R), end = Math.min(have, this.stop), left = end - this.cursor;
        if (last.dead) { if (this.head < this.clock) this.fail(last.dead, last.net); return; }
        if (last.whole && left < Mixer.FADE && this.stop === Infinity) { this.closed = true; if (!this.flow.length) this.head = 0; return; }
        // Ждём сеть. Уже спотыкались — накопить побольше, чем спотыкаться каждые две секунды.
        if (left < (this.flow.length && this.head < this.clock ? 6 : 1) * R && !last.whole && end !== this.stop) return;
        const n = left < 6 * R ? left : 5 * R, turn = this.busy = {};
        try {
            const s = await last.sound(this.cursor, this.cursor + n + Mixer.FADE, R);
            if (this.busy !== turn) return;
            if (!s || !s.length) throw new Error('пусто');
            // Первый кусок или разложить не успели: место отсчитывается заново.
            if (!this.flow.length || this.head < this.clock + 0.02 * R) { this.head = Math.ceil(this.clock + 0.08 * R); this.flow.push({ from: this.head, to: this.head, base: this.cursor, tape: last }); }
            this.piece(s.buffer, this.head, s.skip, n);
            this.head += n; this.cursor += n;
            this.flow[this.flow.length - 1].to = this.head;
        } catch (e) { if (this.busy === turn) return this.fail('звук не разобрался: ' + (e.message || e)); }
        this.busy = null;
        this.tick();
    }

    // ---------- сведение ----------

    unplan() { this.mixing = this.ready = null; this.stop = Infinity; }

    /** Поручить счёт отдельному потоку, чтобы картинка не вставала. */
    ask(name, args, move) {
        if (!this.hand) {
            const code = () => `const Mix=(${MixCore})();({${String(Mixer.inside).replace(/^static /, '')}}).inside()`;
            const w = this.hand = new Worker(window.WEB ? 'js/mix-worker.js' : URL.createObjectURL(new Blob([code()], { type: 'text/javascript' })));
            w.wait = new Map(); w.id = 0;
            w.onmessage = e => { const [id, r, bad] = e.data, [ok, no] = w.wait.get(id); w.wait.delete(id); bad ? no(new Error(bad)) : ok(r); };
            w.onerror = e => { w.wait.forEach(([, no]) => no(new Error(e.message || 'поток не запустился'))); w.wait.clear(); };
        }
        return new Promise((ok, no) => { const w = this.hand, id = ++w.id; w.wait.set(id, [ok, no]); w.postMessage([id, name, args], move); });
    }

    /** Это выполняется уже в потоке. */
    static inside() {
        onmessage = e => {
            const [id, name, args] = e.data;
            let r, bad;
            try { r = Mix[name](...args); } catch (x) { bad = '' + x; }
            postMessage([id, r, bad], r && r.l ? [r.l.buffer, r.r.buffer] : []);
        };
    }

    /** Отрезок трека двумя массивами: `at` — с какого он отсчёта. */
    static async cutout(tape, from, to, rate) {
        from = Math.max(Math.floor(from), 0);
        const s = await tape.sound(from, Math.ceil(to), rate);
        if (!s) throw new Error('отрезка нет');
        const get = c => s.buffer.getChannelData(Math.min(c, s.buffer.numberOfChannels - 1)).slice(s.skip, s.skip + s.length);
        return { l: get(0), r: get(1), at: from };
    }

    /** Разобрать край трека: темп, такты, громкость. Второй раз тот же край не считается. */
    async shape(tape, head) {
        const key = head ? 'head' : 'tail', R = 22050;
        if (!(key in tape.shapes)) {
            const at = head ? 0 : Math.max(tape.seconds - Mix.WINDOW, 0), p = await Mixer.cutout(tape, at * R, (at + Mix.WINDOW) * R, R);
            tape.shapes[key] = await this.ask('shape', [p.l, p.r, R, p.at / R, head], [p.l.buffer, p.r.buffer]);
        }
        return tape.shapes[key];
    }

    /** Составить план со следующим треком и посчитать переход. Раскладывает его `join`. */
    async blend() {
        const { last: a, next: b, rate: R } = this;
        // Разбор краёв занимает тот же декодер, что и сама музыка: сперва запас, потом сведение.
        if (this.head - this.clock < 8 * R) return;
        if (this.mixing || !b || this.closed || !this.flow.length || !a.whole || b.dead || !(b.whole || b.upto > 80) || this.tries > 2) return;
        const turn = this.mixing = {}, began = performance.now(), stale = () => this.mixing !== turn;
        this.tries++;
        try {
            const head = await this.shape(a, true), tail = await this.shape(a, false), inn = await this.shape(b, true);
            if (stale() || !head || !tail || !inn) return;
            const s = this.flow[this.flow.length - 1], free = (Mixer.where(s, this.clock) + this.cost * R) / R;
            const p = Mix.plan(Mix.countFrom(tail, head), inn, free);
            if (!p) return;
            let begin = Math.round(Math.max(Mix.touches(p), free) * R);
            if (this.cursor <= begin) this.stop = begin;
            // Начинать на стыке кусков нельзя: они там и так перетекают.
            else for (const x of this.laid) { const d = s.base + x.at - s.from - begin; if (Math.abs(d) <= 2 * Mixer.FADE) begin += d + 2 * Mixer.FADE; }
            const from = p.from * R, len = Mix.settles(p) * Math.max(p.inSpeed, 1) * R;
            const out = await Mixer.cutout(a, begin - 4, p.cut * R + 8, R), into = await Mixer.cutout(b, from - 4, from + len + 4 * Mixer.FADE, R);
            if (stale()) return;
            const m = await this.ask('render', [p, out, into, begin, R, Mixer.FADE], [out.l.buffer, out.r.buffer, into.l.buffer, into.r.buffer]);
            const took = this.took = (performance.now() - began) / 1000;
            this.cost = Math.min(Math.max(this.cost, took * 1.5 + 1), 20);
            if (stale()) return;
            this.ready = { ...m, begin, plan: p };
            const bpm = x => x.beat ? Math.round(60 / x.beat.period) : 0;
            console.log(`сведение: ${p.style} на ${p.start.toFixed(1)} с, ${bpm(tail)} и ${bpm(inn)} уд/мин, готово за ${took.toFixed(1)} с`);
            this.join();
        } catch (e) {
            if (stale()) return;
            console.warn('сведение ' + e);
            this.unplan(); this.tries = 9;
        }
    }

    /** Переход готов: положить его на место, как только разложенное до него дошло. */
    join() {
        const m = this.ready, R = this.rate;
        // Счёт опаздывает: играть дальше как обычно и составить план заново.
        if (!m) { if (this.stop < Infinity && this.cursor >= this.stop && this.head - this.clock < 1.5 * R) this.unplan(); return; }
        if (this.cursor < m.begin) return;
        const s = this.flow[this.flow.length - 1], at = s.from + m.begin - s.base;
        if (!(m.begin >= s.base && at > this.clock + 0.05 * R)) return this.unplan();
        if (this.cursor > m.begin) this.cut(at);
        const buffer = this.ctx.createBuffer(2, m.l.length, R);
        buffer.copyToChannel(m.l, 0); buffer.copyToChannel(m.r, 1);
        this.piece(buffer, at, 0, m.length);
        s.to = at;
        const { last: a, next: b } = this, end = at + m.length;
        this.flow.push({ from: at, to: at + m.turn, tape: a, table: m.outAt }, { from: at + m.turn, to: end, tape: b, table: m.innAt }, { from: end, to: end, tape: b, base: m.next });
        Object.assign(this, { head: end, cursor: m.next, last: b, next: null, busy: null, tries: 0 });
        this.unplan();
    }
}
/** Сколько отсчётов соседние куски перетекают друг в друга. */
Mixer.FADE = 441;
