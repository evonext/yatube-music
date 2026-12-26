'use strict';
// Подмена зацензуренных треков на оригинал: те же две базы, что в остальных версиях (ym-liberty-db
// и FckCensorData). Снимок лежит в приложении (`db.js`), раз в сутки список перечитывается с GitHub.
const Originals = (() => {
    const LIBERTY = 'https://raw.githubusercontent.com/gagayhhad-tech/ym-liberty-db/main/list.json';
    const urls = new Map(), names = new Map(), index = new Map(), aliases = new Map();
    const { urls: U = {}, titles = {}, names: N = {} } = window.ORIGINALS_DB || {};

    function add(id, url) {
        const u = url.includes('://') ? url : 'https://' + url;
        // Аудио берём только по https: список приходит из сети.
        if (!u.startsWith('https://') || !/^\d+$/.test(id)) return;
        if (!urls.has(id)) urls.set(id, []);
        if (!urls.get(id).includes(u)) urls.get(id).push(u);
    }
    const flat = tracks => Object.entries(tracks || {}).forEach(([id, u]) => typeof u === 'string' && add(id, u));

    /** Название без регистра, знаков и «feat. …». */
    function norm(s) {
        s = s.toLowerCase().replace(/ё/g, 'е');
        const cut = s.search(/\(feat|\[feat| feat[. ]|\(ft| ft\./);
        return (cut < 0 ? s : s.slice(0, cut)).replace(/[^\p{L}\p{N}*]/gu, '');
    }
    const artists = s => new Set(s.toLowerCase().replace(/ feat\.? | ft\. | & /g, ',').split(/[,;/]/).map(norm).filter(Boolean));

    flat(Store.get('liberty'));
    Object.entries(U).forEach(([id, l]) => l.forEach(u => add(id, u)));
    Object.entries(N).forEach(([id, [title, by, seconds]]) => {
        if (!urls.has(id)) return;
        names.set(id, { title, by: artists(by), seconds });
        const k = norm(title);
        if (!index.has(k)) index.set(k, []);
        index.get(k).push(id);
    });

    const key = id => aliases.get(id) || id;
    const fits = (id, who, seconds) => {
        const n = names.get(id);
        return !!n && Math.abs(n.seconds - seconds) <= 3 && [...n.by].some(a => who.has(a));
    };
    // Звёздочка в названии стоит вместо одной закрытой буквы.
    const same = (shown, real) => shown.length === real.length && [...shown].every((c, i) => c === '*' || c === real[i]);

    /** Найти ту же песню в базе по названию, артисту и длине. Вернуть настоящее название. */
    function recognize(id, title, by, seconds) {
        if (urls.has(id)) return titles[id];
        const shown = norm(title);
        if (!shown || seconds <= 0) return;
        const who = artists(by), found = index.get(shown);
        if (found) {
            const x = found.find(x => fits(x, who, seconds));
            if (x) aliases.set(id, x);
        } else if (shown.includes('*') && /[^*]/.test(shown)) {
            for (const [k, ids] of index) {
                const x = same(shown, k) && ids.find(x => fits(x, who, seconds));
                if (x) { aliases.set(id, x); return names.get(x).title; }
            }
        }
    }

    /** Раз в сутки перечитать базу. */
    async function update() {
        if (Date.now() - Store.get('libertyAt', 0) < 864e5) return;
        try {
            const { tracks } = JSON.parse(await http(LIBERTY));
            if (Object.keys(tracks).length < 100) return;
            flat(tracks);
            Store.set('liberty', tracks);
            Store.set('libertyAt', Date.now());
        } catch (e) { console.warn('база ' + e); }
    }

    return { recognize, update, has: id => urls.has(key(id)), of: id => urls.get(key(id)) || [] };
})();
