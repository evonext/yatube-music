'use strict';
// Уровень звука для дыма: бас, голос, верха или всё сразу. Слушать сам проигрыватель на телевизоре ненадёжно: звук идёт мимо страницы, и
// анализатор часто слышит тишину. Поэтому рядом качается самый лёгкий MP3 трека, разбирается
// кусками по 10 секунд, и дым берёт уровень баса по времени проигрывателя.
class Bass {
    constructor() {
        /** На что откликается дым: 0 — бас, 1 — голос и мелодия, 2 — тарелки, 3 — всё, 4 — ни на что. */
        this.react = 0;
        this.drop();
    }

    /** Разобранные куски под другую полосу не годятся, а сам файл — да. */
    listen(react) {
        if (react === this.react) return;
        this.react = react;
        this.parts = [];
    }

    drop() {
        if (this.request) this.request.abort();
        Object.assign(this, { request: null, data: null, at: null, parts: [], busy: false, turn: null });
    }

    /** `find` — откуда взять MP3 (обещание ссылки). Не вышло — дым просто тлеет без ударов. */
    async load(find) {
        this.drop();
        const turn = this.turn = {};
        try {
            const url = await find();
            if (!url || this.turn !== turn) return;
            const buf = await http(url, { type: 'arraybuffer', timeout: 180000, live: x => { this.request = x; } });
            if (this.turn !== turn) return;
            this.data = new Uint8Array(buf);
            this.at = Bass.frames(this.data);
            this.request = null;
        } catch (e) { if (this.turn === turn) console.warn('бас ' + e); }
    }

    /** Где в файле начинается каждый кадр MP3; `at.sec` — длина кадра в секундах. */
    static frames(d) {
        const RATE = [44100, 48000, 32000];
        const V1 = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320], V2 = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
        const out = [];
        let i = 0;
        if (d[0] === 0x49 && d[1] === 0x44 && d[2] === 0x33) i = 10 + (d[6] << 21 | d[7] << 14 | d[8] << 7 | d[9]);
        while (i + 4 < d.length) {
            const v = d[i + 1] >> 3 & 3, kbps = d[i + 2] >> 4, r = d[i + 2] >> 2 & 3;
            // Не заголовок третьего слоя — ищем дальше.
            if (d[i] !== 0xff || (d[i + 1] & 0xe6) !== 0xe2 || v === 1 || !kbps || kbps === 15 || r === 3) { i++; continue; }
            const rate = RATE[r] >> (v === 3 ? 0 : v === 2 ? 1 : 2);
            const size = Math.floor((v === 3 ? 144 : 72) * (v === 3 ? V1 : V2)[kbps] * 1000 / rate) + (d[i + 2] >> 1 & 1);
            if (!out.length) out.sec = (v === 3 ? 1152 : 576) / rate;
            out.push(i);
            i += size;
        }
        out.push(Math.min(i, d.length));
        return out;
    }

    /** Уровень на секунде `t`. */
    level(t) {
        if (this.react === 4 || !this.at || this.at.length < 40) return 0;
        const n = Math.floor(t / 10);
        for (const k of [n, n + 1]) if (!this.busy && !this.parts[k]) this.decode(k);
        const p = this.parts[n];
        return p ? p[Math.min(Math.floor((t - n * 10) * 50), p.length - 1)] || 0 : 0;
    }

    async decode(k) {
        const { at, data, parts } = this, per = 10 / at.sec, last = at.length - 1;
        // Три кадра разгона: первые после разреза звучат с обрывком чужих данных.
        const from = Math.floor(k * per), a = Math.max(from - 3, 0), b = Math.min(Math.ceil((k + 1) * per) + 1, last);
        parts[k] = new Float32Array(0);
        if (a >= last) return;
        this.busy = true;
        try {
            // Чем ниже звук, тем реже хватает отсчётов: на басу телевизор почти не занят.
            const RATE = this.react === 2 ? 22050 : 8000, ctx = new OfflineAudioContext(1, 1, RATE);
            const s = await new Promise((ok, fail) => ctx.decodeAudioData(data.slice(at[a], at[b]).buffer, ok, fail));
            parts[k] = Bass.envelope(s, RATE, Math.round((k * 10 - a * at.sec) * RATE), this.react);
        } catch (e) { console.warn(`бас ${k} ${e}`); }
        this.busy = false;
    }

    /** Огибающая 50 раз в секунду, спад за 100 мс. Бас — ниже 120 Гц, голос — от 300 до 3000, тарелки — верха. */
    static envelope(s, rate, skip, react) {
        const l = s.getChannelData(0), r = s.getChannelData(s.numberOfChannels - 1), out = new Float32Array(500);
        const cut = hz => 1 - Math.exp(-2 * Math.PI * hz / rate), k = cut(react === 0 ? 120 : 300), h = cut(react === 1 ? 3000 : 4000), fall = Math.exp(-10 / rate), every = rate / 50;
        let a = 0, b = 0, c = 0, d = 0, level = 0;
        for (let i = 0; i < l.length; i++) {
            let x = (l[i] + r[i]) / 2;
            if (react === 0) { a += k * (x - a); b += k * (a - b); x = b; }
            else if (react === 1) { c += h * (x - c); d += h * (c - d); x = d; a += k * (x - a); x -= a; b += k * (x - b); x -= b; }
            else if (react === 2) { a += h * (x - a); x -= a; b += h * (x - b); x -= b; }
            level = Math.max(Math.abs(x), level * fall);
            const n = Math.floor((i - skip) / every);
            if (n >= 0 && n < 500) out[n] = level;
        }
        return out;
    }
}
