'use strict';
// Дым в своём потоке. Снаружи то же, что `Smoke`: `view`, `flow.tune`, `off`, `frame()`. Настоящий
// `Smoke` живёт в потоке со своим холстом, и что бы ни делало приложение, он рисует дальше.
// Нет такого холста или поток не ожил за восемь секунд — дым рисуется по-старому, в общем потоке.
class Veil {
    /** `make` — как получить чистый холст: отданный потоку назад не вернуть. */
    constructor(make, slow, alone) {
        // Когда поток последний раз рассказал, что рисует.
        this.beat = 0;
        Object.assign(this, { view: { cover: [960, 420, 210], tint: [265, 0.5], kind: 0, playing: false }, flow: { tune: { density: 1, kick: 1, speed: 1 } }, off: false, slow, works: true, stats: null, here: null, last: 0 });
        /** Качество подобралось новое; поток не ожил. Запомнить на следующий запуск. */
        this.settle = this.stuck = () => {};
        const canvas = make();
        let first = 0;
        this.canvas = canvas;
        const home = this.home = why => {
            if (this.here) return;
            if (why) { console.warn('дым в общем потоке: ' + why); if (this.away) this.away.terminate(); this.away = null; clearTimeout(first); this.canvas = make(); this.stuck(); }
            const s = this.here = new Smoke(this.canvas, this.slow);
            Object.assign(s, { view: this.view, off: this.off, settle: n => this.settle(n) });
            s.flow.tune = this.flow.tune;
            this.works = s.works;
        };
        if (alone || !canvas.transferControlToOffscreen || !window.Worker) return void home('');
        const code = () => `const SmokeGrid=${JSON.stringify(SmokeGrid)};${smokeNoise};${SmokeFlow};${Smoke};({${String(Veil.inside).replace(/^static /, '')}}).inside()`;
        try {
            const w = this.away = new Worker(window.WEB ? 'js/smoke-worker.js' : URL.createObjectURL(new Blob([code()], { type: 'text/javascript' }))), off = canvas.transferControlToOffscreen();
            w.onerror = e => home(e.message || 'поток не запустился');
            w.onmessage = ({ data }) => {
                if (data.settle !== undefined) { this.slow = data.settle; this.settle(data.settle); }
                this.beat = performance.now();
                if (data.stats) this.stats = data.stats;
                // Видеочип не умеет и в общем потоке не сумеет, но там это скажет сам `Smoke`.
                if (data.works === false) return home('холст не открылся');
                if (data.alive) { this.alive = true; clearTimeout(first); }
            };
            w.postMessage({ canvas: off, slow }, [off]);
            // Спрятанному окну кадров не дают: пока не видно, не судим.
            const wait = () => { first = setTimeout(() => document.hidden ? wait() : home('кадры не идут'), 8000); };
            wait();
        } catch (e) { home('' + e); }
    }

    /** Кадр приложения: поток узнаёт, что сейчас на экране и насколько громко. */
    frame(now, bass) {
        const { here } = this;
        if (here) {
            here.off = this.off; here.flow.tune = this.flow.tune;
            here.frame(now, bass);
            this.stats = here.stats; this.works = here.works; this.slow = here.slow;
            return;
        }
        if (this.canvas.hidden !== this.off) this.canvas.hidden = this.off;
        if (now - this.last < 30) return;
        // Экран погас или приложение спало — отсчёт сначала. А если рисовать должен и молчит, дым возвращается в общий поток.
        if (document.hidden || this.off || now - this.last > 1000) this.beat = now;
        this.last = now;
        if (this.alive && now - this.beat > 4000) return this.home('кадры встали');
        this.away.postMessage({ bass, view: this.view, tune: this.flow.tune, off: this.off });
    }

    /** Это выполняется уже в потоке. */
    static inside() {
        let smoke = null, bass = 0, heard = 0, told = null, beat = 0;
        const draw = now => {
            requestAnimationFrame(draw);
            // Приложение задумалось — громкость не застывает, а стихает.
            smoke.frame(now, bass * Math.exp(-Math.max(performance.now() - heard - 100, 0) / 150));
            if (smoke.stats !== told || now - beat > 1000) { beat = now; told = smoke.stats; postMessage({ stats: told }); }
        };
        onmessage = ({ data }) => {
            if (data.canvas) {
                smoke = new Smoke(data.canvas, data.slow);
                if (!smoke.works) return postMessage({ works: false });
                smoke.settle = n => postMessage({ settle: n });
                // Настоящий кадр прошёл — поток живой.
                requestAnimationFrame(() => requestAnimationFrame(now => { postMessage({ alive: true }); draw(now); }));
                return;
            }
            bass = data.bass; heard = performance.now();
            smoke.view = data.view; smoke.flow.tune = data.tune; smoke.off = data.off;
        };
    }
}
