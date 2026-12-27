'use strict';
// Трек в памяти: качается кусками, разбирается на кадры (MP3, FLAC, FLAC в MP4) и отдаёт любой
// отрезок готовым звуком с точностью до отсчёта. Нужен для сведения: `<audio>` так не умеет.
class Tape {
    /** `news` — позвать, когда появился новый звук или беда. */
    constructor(url, news) {
        Object.assign(this, { url, news, data: new Uint8Array(0), size: 0, came: 0, total: 0, done: false, dead: '', at: [], len: [], per: 0, rate: 0, kind: '', head: null, seek: 0, shapes: {} });
        this.load();
    }

    drop() {
        this.dead = this.dead || 'не нужен';
        if (this.request) this.request.abort();
        this.data = new Uint8Array(0);
        this.at = []; this.len = [];
    }

    /** Кусок файла с байта `from`; `to` — по какой включительно. */
    async piece(from, to) {
        let x;
        const buf = await http(this.url, { type: 'arraybuffer', timeout: 40000, headers: { Range: `bytes=${from}-${to || ''}` }, live: r => { x = this.request = r; r.onprogress = e => { this.came = from + e.loaded; }; } });
        // Длина файла известна сразу — место под него берётся один раз.
        const all = /\/(\d+)$/.exec(x.getResponseHeader('Content-Range') || '');
        return { bytes: new Uint8Array(buf), whole: x.status === 200, total: all ? +all[1] : 0 };
    }

    async load() {
        let step = 1 << 18, tries = 0;
        while (!this.done && !this.dead) {
            try {
                const began = Date.now();
                const { bytes, whole, total } = await this.piece(this.size, this.size + step - 1);
                if (this.dead) return;
                this.total = total;
                this.add(whole ? bytes.subarray(this.size) : bytes);
                this.done = whole || !total && bytes.length < step || this.total > 0 && this.size >= this.total;
                // Кусок — столько, сколько связь отдаёт за секунду-другую: по целым кускам и играем.
                const took = Date.now() - began;
                tries = 0; step = took < 1500 ? Math.min(step * 4, 1 << 20) : took > 4000 ? Math.max(step >> 1, 1 << 16) : step;
            } catch (e) {
                if (this.dead) return;
                // Файл кончился ровно на границе куска.
                if (e.status === 416 && this.size) this.done = true;
                else if (++tries > 4 || e.status >= 400 && e.status < 500) return this.fail('связь: ' + e.message, true);
                else { await new Promise(ok => setTimeout(ok, tries * 1000)); continue; }
            }
            try { await this.parse(); } catch (e) { return this.fail('' + (e.message || e)); }
            this.news();
        }
    }

    /** `net` — виновата связь, а не сам файл. */
    fail(why, net) { this.dead = why; this.net = !!net; this.news(); }

    add(bytes) {
        if (this.size + bytes.length > this.data.length) {
            const more = new Uint8Array(Math.max(this.total || Math.ceil((this.size + bytes.length) * 1.5), this.size + bytes.length));
            more.set(this.data.subarray(0, this.size));
            this.data = more;
        }
        this.data.set(bytes, this.size);
        this.size += bytes.length;
    }

    // ---------- кадры ----------

    async parse() {
        const d = this.data;
        if (!this.kind) {
            if (this.size < 16) { if (this.done) throw new Error('пустой файл'); return; }
            const word = i => String.fromCharCode(d[i], d[i + 1], d[i + 2], d[i + 3]);
            const skip = word(0).startsWith('ID3') ? 10 + (d[6] << 21 | d[7] << 14 | d[8] << 7 | d[9]) : 0;
            if (skip + 4 > this.size && !this.done) return;
            this.seek = skip;
            this.kind = word(skip) === 'fLaC' ? 'flac' : word(4) === 'ftyp' ? 'mp4' : 'mp3';
        }
        await this[this.kind]();
        if (this.done && !this.at.length) throw new Error('в файле нет звука');
    }

    push(at, len) { this.at.push(at); this.len.push(len); }

    mp3() {
        const d = this.data, RATE = [44100, 48000, 32000];
        const V1 = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320], V2 = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
        /** Длина кадра с байта `i`; 0 — это не заголовок. */
        const frame = i => {
            const v = d[i + 1] >> 3 & 3, kbps = d[i + 2] >> 4, r = d[i + 2] >> 2 & 3;
            if (d[i] !== 0xff || (d[i + 1] & 0xe6) !== 0xe2 || v === 1 || !kbps || kbps === 15 || r === 3) return 0;
            const rate = RATE[r] >> (v === 3 ? 0 : v === 2 ? 1 : 2);
            if (this.rate && rate !== this.rate) return 0;
            this.found = { rate, per: v === 3 ? 1152 : 576 };
            return Math.floor((v === 3 ? 144 : 72) * (v === 3 ? V1 : V2)[kbps] * 1000 / rate) + (d[i + 2] >> 1 & 1);
        };
        let i = this.seek;
        while (i + 4 <= this.size) {
            const n = frame(i);
            if (!n) { i++; continue; }
            if (i + n + 4 > this.size) { if (this.done && i + n <= this.size && this.rate) { this.push(i, n); i += n; } break; }
            // Первому заголовку верим, только если за ним сразу идёт второй.
            if (!this.rate) {
                if (!frame(i + n)) { i++; continue; }
                Object.assign(this, this.found);
                // Первый кадр часто не звук, а сведения о файле.
                if (/Xing|Info|VBRI/.test(String.fromCharCode(...d.subarray(i, i + 60)))) { i += n; continue; }
            }
            this.push(i, n);
            i += n;
        }
        this.seek = i;
    }

    /** Общие сведения о звуке: 34 байта с места `i`. Число отсчётов и подпись стираем: играть будем кусками. */
    info(i) {
        const d = this.data, two = k => d[i + k] << 8 | d[i + k + 1];
        if (two(0) !== two(2)) throw new Error('FLAC с кадрами разной длины');
        this.per = two(0);
        this.least = Math.max(two(4) << 8 | d[i + 6], 14);
        this.rate = d[i + 10] << 12 | d[i + 11] << 4 | d[i + 12] >> 4;
        this.count = (d[i + 13] & 15) * 2 ** 32 + two(14) * 65536 + two(16);
        const head = this.head = new Uint8Array(42);
        head.set([0x66, 0x4c, 0x61, 0x43, 0x80, 0, 0, 34]);
        head.set(d.subarray(i, i + 14), 8);
        head[21] &= 0xf0;
    }

    flac() {
        const d = this.data;
        while (!this.open) {
            const i = this.head || this.met ? this.seek : this.seek + 4;
            if (i + 38 > this.size) return;
            const type = d[i] & 127, n = d[i + 1] << 16 | d[i + 2] << 8 | d[i + 3];
            if (type === 0) this.info(i + 4);
            this.met = true;
            this.seek = i + 4 + n;
            if (d[i] & 128) this.open = true;
        }
        if (!this.head) throw new Error('FLAC без сведений о звуке');
        let i = this.seek;
        // Кадр кончается там, где начинается следующий: ищем заголовок с очередным номером и верной подписью.
        for (;;) {
            i = d.indexOf(0xff, i);
            if (i < 0 || i + 16 > this.size) { i = i < 0 ? this.size : i; break; }
            if ((d[i + 1] & 0xfe) !== 0xf8 || Tape.number(d, i) !== this.at.length + (this.edge === undefined ? 0 : 1)) { i++; continue; }
            if (this.edge !== undefined) this.push(this.edge, i - this.edge);
            this.edge = i;
            i += this.least;
        }
        this.seek = Math.min(i, this.size);
        if (this.done && this.edge !== undefined) { this.push(this.edge, this.size - this.edge); this.edge = undefined; }
    }

    /** Номер кадра FLAC с байта `i` или −1, если это не заголовок. */
    static number(d, i) {
        let k = i + 4, first = d[k++], more = 0;
        while (first & 0x80 >> more) more++;
        if (more === 1 || more > 6) return -1;
        let n = more ? first & 0x7f >> more : first;
        for (let j = 1; j < more; j++) { if ((d[k] & 0xc0) !== 0x80) return -1; n = n * 64 + (d[k++] & 63); }
        const size = d[i + 2] >> 4, rate = d[i + 2] & 15;
        k += (size === 6 ? 1 : size === 7 ? 2 : 0) + (rate === 12 ? 1 : rate === 13 || rate === 14 ? 2 : 0);
        let crc = 0;
        for (let j = i; j < k; j++) { crc ^= d[j]; for (let b = 0; b < 8; b++) crc = crc & 128 ? (crc << 1 ^ 7) & 255 : crc << 1; }
        return crc === d[k] ? n : -1;
    }

    /** FLAC в MP4: где какой кадр, написано в оглавлении. Оно бывает в начале, в конце и по частям. */
    async mp4() {
        for (;;) {
            const b = Tape.box(this.data, this.seek, this.size);
            if (!b) return;
            if (b.type === 'mdat' && !this.head && !this.tail) {
                // Оглавление после звука: сходить за ним сразу, не дожидаясь всего файла.
                this.tail = true;
                const { bytes, whole } = await this.piece(b.end).catch(() => ({}));
                if (bytes && !whole) for (let i = 0, c; (c = Tape.box(bytes, i, bytes.length)); i = c.end) if (c.type === 'moov' && c.end <= bytes.length) this.moov(bytes, c);
            }
            if (b.end > this.size) return;
            if (b.type === 'moov' && !this.head) this.moov(this.data, b);
            if (b.type === 'moof') this.moof(b);
            this.seek = b.end;
        }
    }

    /** Коробка MP4 с байта `i`: вид, начало содержимого и конец. */
    static box(d, i, end) {
        if (i + 16 > end) return null;
        const four = k => (d[k] << 24 | d[k + 1] << 16 | d[k + 2] << 8 | d[k + 3]) >>> 0, n = four(i);
        return { type: String.fromCharCode(...d.subarray(i + 4, i + 8)), at: i + (n === 1 ? 16 : 8), start: i, end: n === 1 ? i + four(i + 8) * 2 ** 32 + four(i + 12) : n === 0 ? Infinity : i + Math.max(n, 8) };
    }

    /** Все коробки по пути `moov/trak/…` внутри `b`. */
    static find(d, b, path) {
        const [type, ...rest] = path, out = [];
        for (let i = b.at, c; i < b.end && (c = Tape.box(d, i, b.end + 16)); i = c.end) if (c.type === type) out.push(...rest.length ? Tape.find(d, c, rest) : [c]);
        return out;
    }

    moov(d, b) {
        const four = k => (d[k] << 24 | d[k + 1] << 16 | d[k + 2] << 8 | d[k + 3]) >>> 0;
        for (const stbl of Tape.find(d, b, ['trak', 'mdia', 'minf', 'stbl'])) {
            const get = type => Tape.find(d, stbl, [type])[0], stsd = get('stsd');
            const entry = stsd && Tape.box(d, stsd.at + 8, stsd.end + 16);
            if (!entry || entry.type !== 'fLaC') continue;
            const dfla = Tape.find(d, { at: entry.at + 28, end: entry.end }, ['dfLa'])[0];
            if (!dfla) continue;
            const keep = this.data;
            this.data = d; this.info(dfla.at + 8); this.data = keep;
            const [stsz, stsc, stco, co64] = ['stsz', 'stsc', 'stco', 'co64'].map(get), n = stsz ? four(stsz.at + 8) : 0;
            const table = stco || co64, chunks = table ? four(table.at + 4) : 0, groups = stsc ? four(stsc.at + 4) : 0;
            for (let c = 0, k = 0, g = 0; c < chunks && k < n; c++) {
                while (g + 1 < groups && four(stsc.at + 8 + (g + 1) * 12) <= c + 1) g++;
                let at = stco ? four(stco.at + 8 + c * 4) : four(co64.at + 8 + c * 8) * 2 ** 32 + four(co64.at + 12 + c * 8);
                for (let j = four(stsc.at + 12 + g * 12); j > 0 && k < n; j--, k++) { const len = four(stsz.at + 4) || four(stsz.at + 12 + k * 4); this.push(at, len); at += len; }
            }
            return;
        }
        throw new Error('в MP4 не FLAC');
    }

    /** Часть звука со своим оглавлением. */
    moof(b) {
        const d = this.data, four = k => (d[k] << 24 | d[k + 1] << 16 | d[k + 2] << 8 | d[k + 3]) >>> 0;
        for (const traf of Tape.find(d, b, ['traf'])) {
            const tfhd = Tape.find(d, traf, ['tfhd'])[0], f = four(tfhd.at) & 0xffffff;
            let k = tfhd.at + 8, base = b.start;
            if (f & 1) { base = four(k) * 2 ** 32 + four(k + 4); k += 8; }
            k += (f & 2 ? 4 : 0) + (f & 8 ? 4 : 0);
            const same = f & 16 ? four(k) : 0;
            let at = base;
            for (const trun of Tape.find(d, traf, ['trun'])) {
                const g = four(trun.at) & 0xffffff, n = four(trun.at + 4);
                k = trun.at + 8;
                if (g & 1) { at = base + (four(k) | 0); k += 4; }
                if (g & 4) k += 4;
                for (let j = 0; j < n; j++) {
                    if (g & 0x100) k += 4;
                    const len = g & 0x200 ? four(k) : same;
                    k += (g & 0x200 ? 4 : 0) + (g & 0x400 ? 4 : 0) + (g & 0x800 ? 4 : 0);
                    this.push(at, len); at += len;
                }
            }
        }
    }

    // ---------- звук ----------

    /** Сколько первых кадров уже скачано целиком. */
    get here() {
        let n = this.ready || 0;
        while (n < this.at.length && this.at[n] + this.len[n] <= this.size) n++;
        return this.ready = n;
    }

    /** Все кадры на месте: длиннее трек уже не станет. */
    get whole() { return this.done && !this.dead && this.at.length > 0; }

    /** Длина в секундах; 0 — ещё неизвестна. */
    get seconds() {
        if (this.count) return this.count / this.rate;
        return this.whole || this.kind === 'mp4' && this.head ? this.at.length * this.per / this.rate : 0;
    }

    /** До какой секунды звук уже можно достать. */
    get upto() { return this.rate ? (this.whole ? this.seconds : Math.max(this.here - 2, 0) * this.per / this.rate) : 0; }

    /**
     * Звук с отсчёта `from` до `to` при частоте `rate`: готовый буфер, с какого места в нём начинать и
     * сколько там есть. Соседние куски стыкуются точно.
     */
    async sound(from, to, rate) {
        const step = this.per * rate / this.rate, all = this.here;
        // Когда частота меняется, начинать можно только с кадра, который и в новой частоте падает на целый отсчёт.
        let even = 1;
        while (even < 200 && (even * this.per * rate) % this.rate) even++;
        // Кадры разгона: первые после разреза звучат с обрывком чужих данных.
        const a = Math.max(Math.floor((Math.floor(from / step) - (this.kind === 'mp3' ? 5 : 1)) / even) * even, 0), b = Math.min(Math.ceil(to / step) + 2, all);
        if (a >= b) return null;
        const head = this.head ? this.head.length : 0;
        let n = head;
        for (let i = a; i < b; i++) n += this.len[i];
        const bytes = new Uint8Array(n);
        if (head) bytes.set(this.head);
        n = head;
        for (let i = a; i < b; i++) { bytes.set(this.data.subarray(this.at[i], this.at[i] + this.len[i]), n); n += this.len[i]; }
        const buffer = await Tape.decoder(rate).decodeAudioData(bytes.buffer);
        // Декодер мог выбросить первые кадры целиком: тогда всё, что есть, прижато к концу.
        const lost = b < this.at.length || !this.whole ? Math.max(Math.round(((b - a) * step - buffer.length) / step), 0) : 0;
        const skip = Math.round(from - (a + lost) * step);
        if (skip < 0) throw new Error('кусок разобрался не весь');
        return { buffer, skip, length: Math.max(Math.min(to - from, buffer.length - skip), 0) };
    }

    static decoder(rate) {
        const all = Tape.decoders = Tape.decoders || {};
        return all[rate] = all[rate] || new OfflineAudioContext(2, 1, rate);
    }
}
