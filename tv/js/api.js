'use strict';
// Запросы к Яндекс Музыке: те же, что у версий для ПК и телефона, но только нужное.

/** Настройки и вход: localStorage приложения, другим приложениям телевизора он не виден. */
const Store = {
    get(k, d) { try { const v = localStorage.getItem('yt.' + k); return v === null ? d : JSON.parse(v); } catch (e) { return d; } },
    set(k, v) { try { localStorage.setItem('yt.' + k, JSON.stringify(v)); } catch (e) { console.warn('хранилище ' + e); } },
};

/** Запрос; ответ — текст или, с `type`, то, что попросили. `opt.live` получает сам запрос, чтобы его прервать. */
function http(url, opt = {}) {
    return new Promise((ok, fail) => {
        const x = new XMLHttpRequest();
        x.open(opt.body === undefined ? 'GET' : 'POST', url);
        x.responseType = opt.type || 'text';
        x.timeout = opt.timeout || 15000;
        Object.entries(opt.headers || {}).forEach(([k, v]) => x.setRequestHeader(k, v));
        x.onload = () => {
            if (x.status >= 200 && x.status < 300 || opt.any) return ok(x.response);
            const e = new Error('HTTP ' + x.status);
            e.status = x.status;
            fail(e);
        };
        x.onerror = () => fail(new Error('нет связи'));
        x.ontimeout = () => fail(new Error('сервер молчит'));
        x.onabort = () => fail(new Error('связь прервалась'));
        if (opt.live) opt.live(x);
        x.send(opt.body);
    });
}

const Api = (() => {
    const BASE = 'https://api.music.yandex.net', OAUTH = 'https://oauth.yandex.ru';
    const CLIENT = { client_id: '23cabbbdc6cd418abb4b39c32c41195d', client_secret: '53bc75238f0c4d08a118e51fe9203300' };
    const SALT = 'XGRlBW9FXlekgbPrRHuSiA', SIGN_KEY = 'p93jhgh689SBReK6ghtw62';
    const FROM = 'desktop-wave_landing_screen-my_wave-radio-default';

    let device = Store.get('device');
    if (!device) {
        device = Array.from(crypto.getRandomValues(new Uint8Array(16)), b => b.toString(16).padStart(2, '0')).join('');
        Store.set('device', device);
    }

    const form = o => Object.entries(o).map(([k, v]) => k + '=' + encodeURIComponent(v)).join('&');
    const FORM = { 'Content-Type': 'application/x-www-form-urlencoded' };
    const yandex = url => /^https:\/\/([\w-]+\.)*yandex\.(net|ru)\//.test(url);

    // ---------- аккаунты ----------

    /** Все вошедшие: `{uid, name, token, refresh, expires}`; `now` — uid того, под кем играем. */
    let all = Store.get('accounts', []), now = Store.get('account');
    const me = () => all.find(a => a.uid === now);
    const keep = () => { Store.set('accounts', all); Store.set('account', now); };

    function signOut() {
        all = all.filter(a => a.uid !== now);
        now = all[0] && all[0].uid;
        keep();
    }

    // ---------- вход ----------

    const oauth = async (path, body) => JSON.parse(await http(OAUTH + path, { body: form(body), headers: FORM, any: true }));

    const fields = v => ({ token: v.access_token, refresh: v.refresh_token || '', expires: Date.now() + (v.expires_in || 0) * 1000 });

    /** Код для ya.ru/device: user_code показать, device_code — для poll. */
    async function deviceCode() {
        const v = await oauth('/device/code', { client_id: CLIENT.client_id, device_id: device, device_name: `YaTube Music (${window.WEB ? 'браузер' : 'TV'})`, scope: 'music:content music:read music:write' });
        if (!v.user_code) throw new Error(v.error_description || 'Яндекс не выдал код входа');
        return v;
    }

    /** true — вошли, и новый аккаунт стал текущим; false — код ещё не ввели. */
    async function poll(code) {
        const v = await oauth('/token', { grant_type: 'device_code', code, ...CLIENT });
        if (v.access_token) {
            const a = (await call('/account/status', { token: v.access_token })).account || {};
            if (!a.uid) throw new Error('Яндекс не узнал вход, попробуй ещё раз');
            now = String(a.uid);
            const entry = { uid: now, name: a.displayName || a.login || a.fullName || now, ...fields(v) };
            all = me() ? all.map(x => x.uid === now ? entry : x) : [...all, entry];
            keep();
            return true;
        }
        if (v.error === 'authorization_pending' || v.error === 'slow_down') return false;
        const e = new Error(v.error_description || 'вход не удался');
        e.final = true;
        throw e;
    }

    /** Продлить входы, которым осталось меньше месяца. */
    async function refresh() {
        for (const a of all) {
            if (!a.refresh || a.expires - Date.now() > 30 * 864e5) continue;
            try {
                const v = await oauth('/token', { grant_type: 'refresh_token', refresh_token: a.refresh, ...CLIENT });
                if (v.access_token) { Object.assign(a, fields({ refresh_token: a.refresh, ...v })); keep(); }
            } catch (e) { console.warn('токен ' + e); }
        }
    }

    // ---------- запросы ----------

    async function call(path, opt = {}) {
        const url = path[0] === '/' ? BASE + path : path;
        const headers = { 'Accept-Language': 'ru', 'X-Yandex-Music-Client': opt.desktop ? 'YandexMusicDesktopAppWindows/5.126.1' : 'YandexMusicAndroid/24023621', ...opt.headers };
        if (opt.desktop) {
            const uuid = device.replace(/^(.{8})(.{4})(.{4})(.{4})/, '$1-$2-$3-$4-');
            headers['X-Yandex-Music-Device'] = `manufacturer=; model=; uuid=${uuid}; os=win32; os_version=; device_id=${Hash.sha256(device)}; clid=0`;
            headers['X-Yandex-Music-Without-Invocation-Info'] = '1';
        }
        // Токен уходит только на серверы Яндекса.
        const token = opt.token || (me() || {}).token;
        if (token && yandex(url)) headers.Authorization = 'OAuth ' + token;
        const text = await http(url, { body: opt.body, headers });
        if (opt.raw) return text;
        const v = JSON.parse(text);
        if (v.error) throw new Error(v.error.message || v.error.name || 'ошибка Яндекса');
        return v.result === undefined ? v : v.result;
    }
    const post = (path, o) => call(path, { body: form(o), headers: FORM });
    const json = (path, o) => call(path, { body: JSON.stringify(o), headers: { 'Content-Type': 'application/json' }, desktop: true });

    const mine = path => `/users/${now}/${path}`;

    // ---------- треки ----------

    /** null, если трек закрыт и оригинала для него нет. */
    function track(v) {
        if (!v || v.id === undefined || v.id === null) return null;
        const t = {
            id: String(v.id), title: v.title || '', artists: (v.artists || []).map(a => a.name).join(', '),
            seconds: Math.floor((v.durationMs || 0) / 1000), album: v.albums && v.albums[0] ? String(v.albums[0].id) : '',
            cover: (v.coverUri || '').replace(/^https?:\/\//, ''), batch: '', talk: !!v.type && v.type !== 'music',
        };
        const version = v.version || '';
        const real = Originals.recognize(t.id, (t.title + ' ' + version).trim(), t.artists, t.seconds);
        if (real) t.title = real; else if (version) t.title += ` (${version})`;
        t.full = t.album ? t.id + ':' + t.album : t.id;
        t.original = Originals.has(t.id);
        return t.title && (v.available !== false || t.original) ? t : null;
    }
    const cover = (t, size) => t.cover && 'https://' + t.cover.replace('%%', `${size}x${size}`);
    const list = (a, inner) => (a || []).map(v => track(inner ? v[inner] : v)).filter(Boolean);

    async function likedIds() {
        const lib = (await call(mine(`likes/tracks`))).library;
        return ((lib && lib.tracks) || []).map(t => String(t.id));
    }

    /** Треки по номерам, в том же порядке. */
    async function tracks(ids) {
        const got = new Map(list(await post('/tracks', { 'track-ids': ids.join(',') })).map(t => [t.id, t]));
        return ids.map(id => got.get(id)).filter(Boolean);
    }

    // ---------- волна ----------

    /** Новая волна, а с `session` — её продолжение; `queue` — прошлый и нынешний трек. */
    async function wave(session, queue, feedbacks) {
        let v = null;
        if (session) {
            try { v = await json(`/rotor/session/${session}/tracks`, feedbacks.length ? { queue, feedbacks } : { queue }); } catch (e) { console.warn('сессия ' + e); }
        }
        if (!v) {
            v = await json('/rotor/session/new', { seeds: ['user:onyourwave'], includeTracksInResponse: true, includeWaveModel: true, interactive: true });
            session = v.radioSessionId;
        }
        const out = [], liked = [];
        for (const it of v.sequence || []) {
            const t = track(it.track);
            if (!t) continue;
            t.batch = v.batchId || '';
            out.push(t);
            if (it.liked) liked.push(t.id);
        }
        return { session, tracks: out, liked };
    }

    /** Событие волны: radioStarted, trackStarted, trackFinished, skip, like, unlike, dislike. */
    function event(type, t, played) {
        const e = { type, timestamp: new Date().toISOString() };
        if (!t) return { event: { ...e, from: FROM }, from: FROM };
        e.trackId = t.full;
        if (played !== undefined) e.totalPlayedSeconds = played;
        if (type === 'trackFinished') e.trackLengthSeconds = t.seconds;
        return t.batch ? { event: e, from: FROM, batchId: t.batch } : { event: e, from: FROM };
    }

    // ---------- звук ----------

    const tag = (xml, name) => {
        const m = xml.match(new RegExp(`<${name}>([^<]*)</${name}>`));
        if (!m) throw new Error('нет ссылки на звук');
        return m[1];
    };

    const variants = async t => (await call(`/tracks/${t.id}/download-info`)).filter(x => x.codec === 'mp3');

    async function link(x) {
        if (!yandex(x.downloadInfoUrl)) throw new Error('адрес не на сервере Яндекса');
        const xml = await call(x.downloadInfoUrl, { raw: true });
        const path = tag(xml, 'path');
        return `https://${tag(xml, 'host')}/get-mp3/${Hash.md5(SALT + path.slice(1) + tag(xml, 's'))}/${tag(xml, 'ts')}${path}`;
    }

    /** Lossless без шифрования есть только как FLAC. null — у трека его нет. */
    async function flac(t) {
        const ts = Math.floor(Date.now() / 1000), quality = 'lossless', codecs = 'flac-mp4,flac', transports = 'raw';
        const sign = Hash.hmac(SIGN_KEY, `${ts}${t.id}${quality}${codecs}${transports}`.replace(',', '')).slice(0, -1);
        const d = (await call('/get-file-info?' + form({ ts, trackId: t.id, quality, codecs, transports, sign }))).downloadInfo;
        const url = d && (d.url || (d.urls || [])[0]);
        return url && /^flac/.test(d.codec) ? { url, format: 'FLAC' } : null;
    }

    /** Что играть: `limit` — наибольший битрейт, `lossless` — сперва попробовать FLAC. */
    async function stream(t, limit, lossless) {
        if (lossless) {
            try { const f = await flac(t); if (f) return f; } catch (e) { console.warn('FLAC ' + e); }
        }
        const all = await variants(t), full = all.filter(x => !x.preview), of = full.length ? full : all;
        const by = of.slice().sort((a, b) => a.bitrateInKbps - b.bitrateInKbps);
        const best = by.filter(x => x.bitrateInKbps <= limit).pop() || by[0];
        if (!best) throw new Error('у трека нет звука');
        return { url: await link(best), format: 'MP3 ' + best.bitrateInKbps };
    }

    /** Самый лёгкий MP3 трека: по нему считается бас для дыма. */
    async function light(t) {
        const all = (await variants(t)).filter(x => !x.preview).sort((a, b) => a.bitrateInKbps - b.bitrateInKbps);
        return all[0] ? link(all[0]) : null;
    }

    // ---------- текст ----------

    /** Строки со временем `[{at, text}]`: у Яндекса, а нет там — в LRCLIB. Пусто — текста нет. */
    async function lyrics(t) {
        const parse = s => s.split('\n').map(l => l.match(/^\[(\d+):(\d+(?:\.\d+)?)\]\s*(.*)$/)).filter(Boolean).map(m => ({ at: m[1] * 60 + +m[2], text: m[3].trim() }));
        try {
            const timeStamp = Math.floor(Date.now() / 1000);
            const v = await call(`/tracks/${t.id}/lyrics?` + form({ format: 'LRC', timeStamp, sign: Hash.hmac(SIGN_KEY, t.id + timeStamp) }));
            const l = parse(await http(v.downloadUrl));
            if (l.length) return l;
        } catch (e) { /* у многих треков синхронного текста нет */ }
        const v = JSON.parse(await http('https://lrclib.net/api/get?' + form({ track_name: t.title, artist_name: t.artists.split(',')[0], duration: t.seconds })));
        return parse(v.syncedLyrics || '');
    }

    return {
        deviceCode, poll, refresh, wave, event, tracks, likedIds, cover, stream, light, lyrics,
        signedIn: () => !!me(),
        signOut,
        account: me,
        accounts: () => all,
        use: uid => { now = uid; keep(); },
        feedback: (session, e) => json(`/rotor/session/${session}/feedback/`, e),
        search: async text => list(((await call('/search?' + form({ type: 'track', page: 0, nocorrect: false, text }))).tracks || {}).results),
        playlists: async () => (await call(mine(`playlists/list`))).map(p => ({ kind: p.kind, title: p.title, count: p.trackCount })),
        playlist: async kind => list((await call(mine(`playlists/${kind}`))).tracks, 'track'),
        like: async (t, on) => post(mine(`likes/tracks/${on ? 'add-multiple' : 'remove'}`), { 'track-ids': t.full }),
        dislike: async t => post(mine(`dislikes/tracks/add-multiple`), { 'track-ids': t.full }),
    };
})();
