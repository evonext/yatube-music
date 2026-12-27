'use strict';
// Очередь и звук. Рисует не он: о переменах сообщает `onchange`, о бедах — `say`.
// Играет `Mixer` (он сводит треки), а где он не может или сведение выключено — обычный `<audio>`.
class Player {
    constructor(tag) {
        Object.assign(this, { tag, audio: tag, mixer: new Mixer(), list: [], pos: -1, session: null, events: [], liked: new Set(), bass: new Bass(), gen: 0, fails: 0, format: '', loading: false, on: false });
        this.onchange = this.say = () => {};
        this.noFlac = false;
        const tell = e => {
            if (e === 'ended') return this.next(true);
            this.loading = e === 'waiting';
            this.onchange();
        };
        for (const e of ['ended', 'playing', 'pause', 'waiting', 'durationchange']) tag.addEventListener(e, () => this.audio === tag && tell(e));
        tag.addEventListener('error', () => this.on && this.audio === tag && this.broken('звук не открылся'));
        this.mixer.on = (e, why, net, at) => e === 'turn' ? this.turned() : e !== 'error' ? tell(e) : net ? this.broken(why, at) : this.simpler(why, at);
        // Поток завис и сам не оживёт: 12 секунд на месте — открыть заново с той же секунды.
        let was = 0, stuck = 0;
        setInterval(() => {
            // Пока трек качается, он не завис, а ждёт сеть.
            // Удачей считаются только сыгранные секунды: иначе без колонок приложение перебирало бы треки без конца.
            if (this.playing && this.time > 5) this.fails = 0;
            const t = this.time, tape = this.audio === this.mixer && this.mixer.last, mark = t + (tape ? tape.came : 0);
            stuck = this.on && !this.audio.paused && mark === was && this.sources ? stuck + 1 : 0;
            was = mark;
            // Слабому процессору на разбор куска нужно время.
            if (stuck >= (tape && this.mixer.busy ? 40 : 12)) { stuck = 0; this.broken('поток завис', t); }
        }, 1000);
    }

    get track() { return this.list[this.pos]; }
    get playing() { return this.on && !this.audio.paused; }
    get time() { return this.audio.currentTime; }
    get duration() { const d = this.audio.duration; return isFinite(d) && d > 0 ? d : this.track ? this.track.seconds : 0; }

    /** Всё забыть: сменился аккаунт. */
    reset() {
        this.gen++;
        this.on = false;
        this.hush();
        this.mixer.rest();
        this.tag.removeAttribute('src'); this.tag.load();
        this.bass.drop();
        Object.assign(this, { list: [], pos: -1, session: null, events: [], liked: new Set(), format: '', sources: null, ahead: null });
        this.onchange();
    }

    /** Моя волна с начала. */
    async wave() {
        const gen = ++this.gen;
        this.loading = true; this.onchange();
        try {
            const w = await Api.wave(null, [], []);
            if (gen !== this.gen) return;
            if (!w.tracks.length) throw new Error('волна пустая');
            Object.assign(this, { session: w.session, list: w.tracks, events: [] });
            w.liked.forEach(id => this.liked.add(id));
            this.feedback(Api.event('radioStarted'));
            this.start(0);
        } catch (e) {
            if (gen !== this.gen) return;
            this.loading = false; this.onchange(); this.say('Волна не открылась: ' + e.message);
        }
    }

    /** Играть список с трека `i`. */
    play(list, i) {
        this.left();
        Object.assign(this, { list: list.slice(), session: null });
        this.start(i);
    }

    feedback(e) { if (this.session) Api.feedback(this.session, e).catch(() => this.events.push(e)); }

    /** Слушатель уходит с трека: волна учится на том, сколько он слушал. */
    left(ended) {
        const t = this.track;
        if (t && this.session) this.feedback(Api.event(ended ? 'trackFinished' : 'skip', t, Math.round(ended ? this.duration : this.time)));
    }

    next(ended) {
        this.left(ended);
        if (this.pos + 1 < this.list.length) this.start(this.pos + 1);
        else if (!this.session && this.list.length) this.start(0);
    }

    prev() {
        if (this.time > 5 || this.pos <= 0) { this.seek(0); return; }
        this.left();
        this.start(this.pos - 1);
    }

    toggle() {
        if (!this.track) return this.wave();
        // Прошлая попытка сорвалась — начать трек заново.
        if (!this.on) return this.start(this.pos);
        if (this.audio.paused) this.audio.play().catch(e => console.warn('звук ' + e)); else this.audio.pause();
    }

    seek(t) {
        if (!this.track) return;
        this.audio.currentTime = Math.max(0, Math.min(t, this.duration - 1));
        this.onchange();
    }

    /** Где взять звук: сперва оригинал, потом Яндекс. */
    async find(t, plain) {
        const out = plain ? [] : Originals.of(t.id).map(url => ({ url, format: 'MP3, оригинал', original: true }));
        if (out.length) return out;
        const q = Store.get('quality', 0);
        return [await Api.stream(t, q === 2 ? 192 : 320, q === 0 && !this.noFlac)];
    }

    async start(i) {
        const gen = ++this.gen, t = this.list[i], ready = this.ahead && this.ahead.id === t.id ? this.ahead.sources : null;
        this.hush();
        Object.assign(this, { pos: i, on: true, loading: true, format: '', sources: null, ahead: null, again: 0 });
        this.onchange();
        this.more();
        try {
            const s = await (ready || this.find(t));
            if (gen !== this.gen) return;
            this.sources = s;
            this.open(0);
            if (this.session) this.feedback(Api.event('trackStarted', t));
        } catch (e) { if (gen === this.gen) this.broken(e.message); }
    }

    /** Оба проигрывателя молчат. */
    hush() {
        this.tag.pause();
        this.mixer.halt();
        this.bass.drop();
    }

    /** Сводятся только песни: книги, подкасты и часовые миксы целиком в память не помещаются. */
    mixes(t) { return Store.get('mixOff', 0) === 0 && !this.mixer.broken && !t.talk && t.seconds < 900 && t.id !== this.plain && !!(window.AudioContext || window.webkitAudioContext); }

    open(at) {
        const s = this.sources[0], t = this.track;
        this.format = s.format;
        this.hush();
        if (this.mixes(t)) {
            this.audio = this.mixer;
            this.mixer.open(s.url, at);
        } else {
            this.mixer.rest();
            this.audio = this.tag;
            this.tag.src = s.url;
            if (at) this.tag.currentTime = at;
            this.bass.load(async () => s.original ? s.url : Api.light(t));
        }
        this.audio.play().catch(e => { if (e.name === 'NotAllowedError') { this.loading = false; this.onchange(); } });
        this.onchange();
    }

    /** Открыть тот же трек с того же места: сведение включили или выключили. */
    reopen() {
        const at = this.time, paused = this.audio.paused;
        this.ahead = null;
        if (!this.on || !this.sources || !this.sources.length) return;
        this.open(at);
        if (paused) this.audio.pause();
    }

    /** Этот трек сводильный проигрыватель не осилил — доиграет обычный. Дважды подряд — значит, телевизору он не по зубам. */
    simpler(why, at) {
        console.warn('сведение выключено: ' + why);
        this.plain = this.track && this.track.id;
        if (++this.mixer.strikes > 1) this.mixer.broken = why;
        if (this.on && this.sources) this.open(at);
    }

    /** Следующий трек уже звучит: старый сведён в него. */
    turned() {
        const { ahead } = this, t = this.list[this.pos + 1];
        this.left(true);
        Object.assign(this, { pos: this.pos + 1, sources: ahead.got, format: ahead.got[0].format, ahead: null, fails: 0, again: 0 });
        this.onchange();
        this.more();
        if (this.session) this.feedback(Api.event('trackStarted', t));
    }

    /** Громкость 0…1. У телевизоров она своя, ручка есть только в расширении. */
    loud(v) { this.tag.volume = v; this.mixer.loud(v); }

    /** Уровень звука для дыма. */
    level() { return this.audio === this.mixer ? this.mixer.level() : this.bass.level(this.time); }

    /** На что откликается дым. */
    listen(react) { this.bass.listen(react); this.mixer.listen(react); }

    /** Источник не играет: следующий, потом сам Яндекс, потом следующий трек. */
    async broken(why, at) {
        const gen = this.gen, s = this.sources && this.sources[0], t = this.track;
        console.warn(`не играет ${t && t.id} ${s && s.format} ${why}`);
        if (!t) return;
        if (s) {
            if (s.format === 'FLAC') this.noFlac = true;
            this.sources.shift();
            if (!this.sources.length && (s.original || s.format === 'FLAC' || at && this.again++ < 2)) {
                try { this.sources = await this.find(t, true); } catch (e) { why = e.message; }
                if (gen !== this.gen) return;
            }
            if (this.sources.length) return this.open(at);
        }
        if (++this.fails > 3 || this.pos + 1 >= this.list.length) {
            Object.assign(this, { on: false, loading: false });
            this.hush(); this.onchange();
            return this.say('Не играет: ' + why);
        }
        this.say(`Пропускаю «${t.title}»: ${why}`);
        this.start(this.pos + 1);
    }

    /** У волны осталось мало треков — попросить ещё. */
    async more() {
        const { session, gen } = this, t = this.track, before = this.list[this.pos - 1];
        if (!session || this.list.length - this.pos > 2 || this.asking) return;
        this.asking = true;
        const events = this.events.splice(0);
        try {
            const w = await Api.wave(session, [before, t].filter(Boolean).map(t => t.full), events);
            if (this.session !== session) return;
            this.session = w.session;
            const have = new Set(this.list.slice(-20).map(t => t.id));
            this.list.push(...w.tracks.filter(t => !have.has(t.id)));
            w.liked.forEach(id => this.liked.add(id));
        } catch (e) { console.warn(`волна ${gen} ${e}`); this.events.unshift(...events); } finally { this.asking = false; }
    }

    /** Раз в кадр: заранее найти следующий трек. Для сведения его надо ещё скачать и разобрать. */
    tick() {
        const n = this.list[this.pos + 1], mixed = this.audio === this.mixer;
        if (!n || this.ahead || !this.playing || this.duration - this.time > (mixed ? 100 : 25)) return;
        const ahead = this.ahead = { id: n.id, sources: this.find(n) };
        ahead.sources.then(got => {
            ahead.got = got;
            if (this.ahead === ahead && this.audio === this.mixer && this.mixes(this.track) && this.mixes(n)) this.mixer.follow(got[0].url);
        }).catch(() => {});
    }

    /** Качество сменили: следующий трек искать заново. Начатое сведение не трогаем. */
    rethink() {
        this.noFlac = false;
        if (this.audio === this.mixer && this.mixer.last !== this.mixer.tape) return;
        this.ahead = null;
        this.mixer.follow(null);
    }

    async like() {
        const t = this.track;
        if (!t) return;
        const on = !this.liked.has(t.id), set = v => { this.liked[v ? 'add' : 'delete'](t.id); this.onchange(); };
        set(on);
        try { await Api.like(t, on); this.feedback(Api.event(on ? 'like' : 'unlike', t)); } catch (e) { set(!on); this.say('Лайк не сохранился: ' + e.message); }
    }

    async dislike() {
        const t = this.track;
        if (!t) return;
        if (this.session) this.feedback(Api.event('dislike', t));
        Api.dislike(t).catch(e => this.say('Дизлайк не сохранился: ' + e.message));
        this.liked.delete(t.id);
        this.next();
    }
}
