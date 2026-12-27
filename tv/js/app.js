'use strict';
// Экран и пульт.
const $ = id => document.getElementById(id);
const COLORS = ['В тон обложки', 'Белый', 'Переливается'], QUALITY = ['FLAC, если есть', 'MP3 320', 'MP3 192'];
const REACT = ['Бас', 'Голос и мелодия', 'Тарелки', 'Вся музыка', 'Ни на что'];
// Подобранную ступень качества дыма помним до следующей версии.
const fit = Store.get('smokeFit', {}), fresh = () => { const c = el('canvas', { id: 'smoke' }); $('smoke').replaceWith(c); return c; };
// Внутри приложений Android браузер такой холст не тянет: дым замирает, а то и страница падает.
const smoke = new Veil(fresh, fit.v === VERSION ? fit.slow : 0, !!window.Host || Store.get('smokeHome') === VERSION), player = new Player($('audio'));
const clock = s => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;

/** Элемент: `el('b', {textContent}, ...дети)`. Чужие названия попадают в страницу только текстом. */
function el(tag, props = {}, ...kids) {
    const e = Object.assign(document.createElement(tag), props);
    e.append(...kids);
    return e;
}

let toastTimer;
function toast(text) {
    $('toast').textContent = text;
    $('toast').classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => $('toast').classList.remove('show'), 4000);
}
player.say = toast;

// ---------- выделение ----------

let focused = null;
const layer = () => !$('login').hidden ? $('login') : !$('menu').hidden ? $('menu') : $('player');

function focus(e) {
    document.body.classList.toggle('under', layer() !== $('player'));
    document.body.classList.toggle('entry', layer() === $('login'));
    if (focused) focused.classList.remove('on');
    if (document.activeElement && document.activeElement !== e) document.activeElement.blur();
    focused = e;
    if (!e) return;
    e.classList.add('on');
    if ($('page').contains(e)) e.scrollIntoView({ block: 'center', behavior: 'smooth' });
    if (e.more) { const f = e.more; e.more = null; f(); }
}

/** Ближайший элемент в сторону стрелки: вбок от него отходим неохотно. */
function step(key) {
    const all = [...layer().querySelectorAll('.f')].filter(e => e.offsetParent), a = focused && focused.getBoundingClientRect();
    if (!a || !all.includes(focused)) return focus(all[0]);
    // Из страницы влево — сразу к открытому разделу меню, а в столбце строк геометрия не нужна.
    if (key === 'left' && $('page').contains(focused)) return focus(document.querySelector('nav .here') || all[0]);
    let best = null, least = Infinity;
    for (const e of all) {
        if (e === focused) continue;
        const b = e.getBoundingClientRect();
        const [ahead, aside] = {
            up: [a.top - b.bottom, Math.max(b.left - a.right, a.left - b.right, 0)], down: [b.top - a.bottom, Math.max(b.left - a.right, a.left - b.right, 0)],
            left: [a.left - b.right, Math.max(b.top - a.bottom, a.top - b.bottom, 0)], right: [b.left - a.right, Math.max(b.top - a.bottom, a.top - b.bottom, 0)],
        }[key];
        const side = key === 'up' || key === 'down' ? Math.abs(b.left + b.width / 2 - a.left - a.width / 2) : Math.abs(b.top + b.height / 2 - a.top - a.height / 2);
        if (ahead < -8) continue;
        const cost = ahead + aside * 4 + side * 0.3;
        if (cost < least) { least = cost; best = e; }
    }
    if (best) focus(best);
}

// ---------- плеер ----------

let idleTimer, words = Store.get('words', false), lines = [], places = [], lineAt = -1, coverOf = null;

/** Кнопки гаснут через шесть секунд без пульта, остаются обложка, текст и дым. */
function wake() {
    if (document.body.classList.contains('idle')) second = -1;
    document.body.classList.remove('idle');
    clearTimeout(idleTimer);
    idleTimer = setTimeout(() => { if (layer() === $('player') && player.playing) { document.body.classList.add('idle'); focus(document.querySelector('.big')); } }, 6000);
}

/** Обложка сменилась: картинка, цвет дыма и фона, текст песни. */
async function newTrack(t) {
    coverOf = t && t.id;
    layLines([]);
    showWords();
    $('cover').className = 'none';
    if (!t) return;
    Api.lyrics(t).then(l => { if (coverOf === t.id) { layLines(l); showWords(); } }).catch(() => {});
    if (!t.cover) return;
    try {
        const blob = await http(Api.cover(t, 400), { type: 'blob' }), url = URL.createObjectURL(blob);
        const bits = await createImageBitmap(blob);
        if (coverOf !== t.id) return URL.revokeObjectURL(url);
        URL.revokeObjectURL($('cover').src);
        $('cover').src = url;
        $('cover').className = '';
        const [h, s] = smoke.view.tint = tintOf(bits);
        document.documentElement.style.setProperty('--h', Math.round(h));
        document.documentElement.style.setProperty('--s', Math.round(s * 100) + '%');
    } catch (e) { console.warn('обложка ' + e); }
}

/** Главный цвет обложки: оттенок 0…360 и насыщенность 0…1. Сочные точки весят больше серых. */
function tintOf(bits) {
    const c = el('canvas', { width: 32, height: 32 }).getContext('2d');
    c.drawImage(bits, 0, 0, 32, 32);
    const d = c.getImageData(0, 0, 32, 32).data, bins = Array.from({ length: 24 }, () => [0, 0, 0, 0]);
    let grey = 0;
    for (let i = 0; i < d.length; i += 4) {
        const [r, g, b] = [d[i], d[i + 1], d[i + 2]].map(v => v / 255), hi = Math.max(r, g, b), lo = Math.min(r, g, b), k = hi - lo;
        if (k < 0.08) { grey++; continue; }
        const h = hi === r ? ((g - b) / k + 6) % 6 : hi === g ? (b - r) / k + 2 : (r - g) / k + 4, w = k * k;
        const bin = bins[Math.floor(h * 4) % 24];
        bin[0] += w; bin[1] += w * h * 60; bin[2] += w * k / (1 - Math.abs(hi + lo - 1) + 0.001); bin[3]++;
    }
    const best = bins.reduce((a, b) => b[0] > a[0] ? b : a);
    if (!best[0] || best[3] < (1024 - grey) * 0.02 || grey > 1000) return [265, 0.08];
    return [best[1] / best[0], Math.min(best[2] / best[0], 0.85)];
}

function showWords() {
    const on = words && lines.length > 0;
    document.body.classList.toggle('words', on);
    const cover = [on ? 530 : 960, 390, 220];
    smoke.view.cover = window.WEB ? WEB.cover(cover) : cover;
    document.querySelector('[data-do=lyrics]').classList.toggle('off', !lines.length);
}

/** Строки песни на свои места. Высота каждой меряется один раз, дальше их двигает видеочип, а не разметка. */
function layLines(l) {
    lines = l; lineAt = null;
    $('lines').textContent = '';
    $('lines').append(...l.map(x => el('p', { textContent: x.text || '♪' })));
    let y = 0;
    places = [...$('lines').children].map(p => { const h = p.offsetHeight, top = y; y += h; return { p, top, h }; });
}

/**
 * Строка, которую поют сейчас, стоит на трети высоты. Соседние строки — готовые картинки, при смене
 * они только переезжают и меняют яркость: рисовать текст заново телевизору дорого, на этом спотыкался дым.
 */
function sing(t) {
    let i = lines.length - 1;
    while (i >= 0 && lines[i].at > t + 0.15) i--;
    if (i === lineAt) return;
    // Перемотка или новая песня: встать на место сразу.
    const jump = lineAt === null || Math.abs(i - lineAt) > 3, c = Math.max(i, 0), up = 250 - places[c].top - places[c].h / 2;
    lineAt = i;
    places.forEach((q, k) => {
        const near = k > c - 5 && k < c + 8;
        if (near) {
            const y = q.top + up;
            q.p.style.transform = `translateY(${Math.round(y)}px)`;
            // К краям строки гаснут.
            q.p.style.opacity = (k === i ? 1 : 0.4) * Math.min(Math.max(Math.min((y + 20) / 90, (650 - y - q.h) / 70), 0), 1);
        }
        // Плавно едет только та, что уже была рядом. Новая встаёт за краем сразу, иначе летит туда через весь экран.
        const as = !near ? '' : q.near && !jump ? 'near glide' : 'near';
        if (q.p.className !== as) q.p.className = as;
        q.near = near;
    });
}

let awake = null;
function show() {
    const t = player.track, body = document.body.classList;
    $('title').textContent = t ? t.title : 'Моя волна';
    $('artists').textContent = t ? t.artists : 'Нажми «Играть»';
    $('format').textContent = player.format;
    $('playicon').setAttribute('d', player.playing || player.loading ? 'M6 4h4.500v16H6zm7.500 0H18v16h-4.500z' : 'M7 4v16l13-8z');
    body.toggle('busy', player.loading);
    body.toggle('original', !!(player.sources && player.sources[0] && player.sources[0].original));
    document.querySelector('[data-do=like]').classList.toggle('lit', !!t && player.liked.has(t.id));
    smoke.view.playing = player.playing;
    if ((t && t.id) !== coverOf) newTrack(t);
    document.querySelectorAll('.row[data-id]').forEach(r => r.classList.toggle('now', !!t && r.dataset.id === t.id));
    // Пока играет, заставка телевизора не нужна.
    if (awake !== player.playing) {
        awake = player.playing;
        if (window.Host) Host.awake(awake);
        else try { webapis.appcommon.setScreenSaver(webapis.appcommon.AppCommonScreenSaverState[awake ? 'SCREEN_SAVER_OFF' : 'SCREEN_SAVER_ON']); } catch (e) { /* не телевизор */ }
        wake();
    }
}
player.onchange = show;

const write = (id, text) => { if ($(id).textContent !== text) $(id).textContent = text; };
let second = -1;
function frame(now) {
    // Дым рисует свой поток: приложению хватает таймера, а лишний кадр страницы отнимал бы у дыма видеочип.
    if (smoke.here) requestAnimationFrame(frame); else setTimeout(() => frame(performance.now()), 33);
    const t = player.time;
    if (Math.floor(t * 4) !== second) {
        second = Math.floor(t * 4);
        const d = player.duration;
        // Спрятанную полосу не трогаем: каждая правка заставляет телевизор рисовать её заново.
        if (!document.body.classList.contains('idle')) {
            $('done').style.transform = `scaleX(${d ? Math.min(t / d, 1) : 0})`;
            write('now', clock(t));
            write('all', clock(d));
        }
        if (lines.length) sing(t);
        player.tick();
    }
    smoke.frame(now, player.playing ? player.level() : 0);
}

// ---------- страницы ----------

let tab = '', visit = 0;

function menu(on) {
    $('menu').hidden = !on;
    if (on) { open(tab || 'likes'); focus(document.querySelector('nav .here')); } else { focus(document.querySelector('.big')); wake(); }
}

const row = (cls, ...kids) => el('button', { className: 'row f ' + cls }, ...kids);
const note = text => el('div', { className: 'note', textContent: text });

/** Строки треков. `more` — догрузить следующие, когда выделение подойдёт к концу. */
function trackRows(tracks, all, more) {
    const rows = tracks.map(t => {
        const r = row(player.track && player.track.id === t.id ? 'now' : '', el('img', { src: Api.cover(t, 100) || '', loading: 'lazy' }),
            el('div', {}, el('b', { textContent: t.title }), el('i', { textContent: t.artists })), el('s', { textContent: (t.original ? 'оригинал   ' : '') + clock(t.seconds) }));
        r.dataset.id = t.id;
        r.act = () => { player.play(all, all.indexOf(t)); menu(false); };
        return r;
    });
    if (more && rows.length) rows[Math.max(rows.length - 8, 0)].more = more;
    return rows;
}

/** Показать раздел. Пока грузился, могли уйти: `visit` отличает свежий от старого. */
async function open(name, arg) {
    const id = ++visit, page = $('page'), put = (...kids) => { if (id === visit) page.append(...kids); return id === visit; };
    tab = name;
    document.querySelectorAll('nav button').forEach(b => b.classList.toggle('here', b.dataset.tab === name));
    page.textContent = '';
    page.scrollTop = 0;
    const wait = note('Загружаю…');
    try {
        if (name === 'wave') {
            put(el('h1', { textContent: 'Моя волна' }), note('Бесконечный поток под тебя. Лайки, дизлайки и пропуски его настраивают.'));
            const r = row('set', el('b', { textContent: 'Включить с начала' }));
            r.act = () => { player.wave(); menu(false); };
            put(r);
        } else if (name === 'likes') {
            put(el('h1', { textContent: 'Мне нравится' }), wait);
            const ids = await Api.likedIds(), all = [];
            ids.forEach(i => player.liked.add(i));
            const part = async () => {
                const n = part.at = (part.at || 0) + 60, got = await Api.tracks(ids.slice(n - 60, n));
                wait.remove();
                all.push(...got);
                put(...trackRows(got, all, n < ids.length && (() => part().catch(e => toast(e.message)))));
            };
            if (ids.length) await part(); else wait.textContent = 'Пока пусто.';
        } else if (name === 'lists') {
            put(el('h1', { textContent: arg ? arg.title : 'Плейлисты' }), wait);
            if (arg) {
                const all = await Api.playlist(arg.kind);
                put(...trackRows(all, all));
                if (all.length && id === visit) focus(page.querySelector('.f'));
            } else {
                put(...(await Api.playlists()).map(p => {
                    const r = row('set', el('b', { textContent: p.title }), el('s', { textContent: p.count + ' тр.' }));
                    r.act = () => open('lists', p);
                    return r;
                }));
            }
            wait.remove();
            if (!page.querySelector('.f') && id === visit) put(note('Пока пусто.'));
        } else if (name === 'search') {
            const q = el('input', { id: 'query', className: 'f', placeholder: 'Трек или исполнитель', value: arg || '' });
            put(el('h1', { textContent: 'Поиск' }), q);
            q.act = () => { q.focus(); if (window.Host) Host.keyboard(); };
            q.find = () => { q.blur(); if (q.value.trim()) open('search', q.value.trim()); };
            if (arg) {
                put(wait);
                const all = await Api.search(arg);
                wait.remove();
                put(...(all.length ? trackRows(all, all) : [note('Ничего не нашлось.')]));
                if (id === visit) focus(page.querySelector('.row') || q);
            }
        } else if (name === 'accounts') accounts(put);
        else if (name === 'settings') settings(put);
    } catch (e) {
        wait.remove();
        put(note('Не загрузилось: ' + e.message));
        console.warn(name + ' ' + e);
    }
}

function accounts(put) {
    put(el('h1', { textContent: 'Аккаунты Яндекса' }));
    const now = Api.account();
    for (const a of Api.accounts()) {
        const r = row(a === now ? 'now' : '', el('span', { className: 'dot', textContent: a.name[0].toUpperCase() }), el('div', {}, el('b', { textContent: a.name }), el('i', { textContent: a === now ? 'Сейчас играет он' : 'Нажми, чтобы переключиться' })));
        r.act = () => { if (a !== now) { Api.use(a.uid); player.reset(); menu(false); toast('Аккаунт: ' + a.name); player.wave(); } };
        put(r);
    }
    const add = row('set', el('b', { textContent: 'Добавить аккаунт' })), out = row('set', el('b', { textContent: `Выйти из «${now.name}»` }));
    add.act = () => login();
    out.act = () => { Api.signOut(); player.reset(); if (Api.signedIn()) { menu(false); player.wave(); } else { $('menu').hidden = true; login(); } };
    put(add, out, note('Лайки, плейлисты и волна у каждого свои. Вход хранится только ' + (window.WEB ? 'в этом браузере.' : 'на этом телевизоре.')));
}

function settings(put) {
    put(el('h1', { textContent: 'Настройки' }));
    /** Строка с выбором: влево и вправо меняют значение. */
    const pick = (label, get, turn) => {
        const em = el('em', { textContent: get() }), r = row('set turn', el('b', { textContent: label }), em);
        r.turn = d => { turn(d); em.textContent = get(); };
        r.act = () => r.turn(1);
        put(r);
    };
    const choice = (label, key, names, then) => pick(label, () => names[Store.get(key, 0)], d => { Store.set(key, (Store.get(key, 0) + d + names.length) % names.length); then && then(); });
    const level = (label, key) => pick(label, () => Math.round(Store.get(key, 1) * 100) + '%', d => { Store.set(key, Math.min(2, Math.max(0.2, Math.round(Store.get(key, 1) * 10 + d) / 10))); tune(); });
    choice('Качество звука', 'quality', QUALITY, () => player.rethink());
    choice('Сведение треков', 'mixOff', ['Как у диджея', 'Выключено'], () => player.reopen());
    choice('Дым', 'smokeOff', ['Включён', 'Выключен'], tune);
    choice('Цвет дыма', 'color', COLORS, tune);
    level('Густота дыма', 'density');
    choice('На что реагирует дым', 'react', REACT, tune);
    level('Сила удара', 'kick');
    level('Скорость дыма', 'speed');
    const fresh = row('set', el('b', { textContent: 'Проверить обновления' }), el('em', { textContent: 'версия ' + VERSION }));
    fresh.act = () => { toast('Смотрю, что вышло…'); Update.check(true); };
    put(fresh);
    const s = smoke.stats, { broken, took } = player.mixer;
    put(note((broken ? `Сведение не пошло: ${broken}. Играю по-простому. ` : took ? `Последний переход посчитан за ${took.toFixed(1)} с. ` : '') + (!smoke.works ? 'Видеочип дым не тянет. ' : s ? `Дым: ${s.fps} кадров в секунду, рывков ${s.late}%, худшая пауза ${s.worst} мс, чёткость ${4 - smoke.slow} из 4. ` : '') + (window.WEB ? '' : 'YouTube на телевизоре нет, играет Яндекс. ') + 'Неофициальная, на основе yamusic-rs (SpolzerMod), лицензия GPL-3.0.'));
}

function tune() {
    smoke.flow.tune = { density: Store.get('density', 1), kick: Store.get('kick', 1), speed: Store.get('speed', 1) };
    smoke.view.kind = Store.get('color', 0);
    smoke.off = Store.get('smokeOff', 0) === 1;
    player.listen(Store.get('react', 0));
}

// ---------- вход ----------

let entry = 0;
async function login() {
    const id = ++entry, wait = text => { $('wait').textContent = text; };
    $('login').hidden = false;
    document.querySelector('[data-do=cancel]').hidden = !Api.signedIn();
    focus(Api.signedIn() ? document.querySelector('[data-do=cancel]') : null);
    while (id === entry) {
        $('code').textContent = '';
        wait('Прошу код у Яндекса…');
        try {
            const v = await Api.deviceCode(), until = Date.now() + v.expires_in * 1000;
            if (id !== entry) return;
            $('code').textContent = v.user_code;
            wait('Жду, пока введёшь код');
            while (id === entry && Date.now() < until) {
                await new Promise(ok => setTimeout(ok, (v.interval || 5) * 1000));
                if (id !== entry) return;
                try {
                    if (!await Api.poll(v.device_code)) continue;
                    $('login').hidden = true;
                    $('menu').hidden = true;
                    focus(document.querySelector('.big'));
                    player.reset();
                    toast('Вошли: ' + Api.account().name);
                    return player.wave();
                } catch (e) { if (e.final) throw e; wait('Нет связи, пробую ещё'); }
            }
        } catch (e) {
            wait(e.message + '. Пробую снова');
            await new Promise(ok => setTimeout(ok, 5000));
        }
    }
}

// ---------- пульт ----------

const actions = {
    menu: () => menu(true), toggle: () => player.toggle(), next: () => player.next(), prev: () => player.prev(), like: () => player.like(), dislike: () => player.dislike(),
    lyrics: () => { if (!lines.length) return toast('У этого трека нет текста с таймингом'); words = !words; Store.set('words', words); showWords(); },
    cancel: () => { entry++; $('login').hidden = true; focus(document.querySelector($('menu').hidden ? '.big' : 'nav .here')); },
};

function back() {
    if (layer() === $('login')) { if (Api.signedIn()) actions.cancel(); else exit(); return; }
    if (layer() === $('player')) return menu(true);
    if (tab === 'lists' && !document.querySelector('nav .on')) return open('lists').then(() => focus($('page').querySelector('.f') || document.querySelector('nav .here')));
    menu(false);
}
function exit() { if (window.Host) return Host.exit(); try { tizen.application.getCurrentApplication().exit(); } catch (e) { toast('Выход работает только на телевизоре'); } }

function press() {
    const e = focused;
    if (!e) return;
    if (e.act) return e.act();
    if (e.dataset.do) return actions[e.dataset.do]();
    if (e.id === 'seek') return player.toggle();
    if (e.dataset.tab === 'exit') return exit();
    const first = $('page').querySelector('.f');
    if (e.dataset.tab === tab && first) {
        focus(first);
        // Пустой поиск — сразу к клавиатуре.
        return first.id === 'query' && !first.value ? first.act() : undefined;
    }
    if (e.dataset.tab) return open(e.dataset.tab);
}

// Коды пульта Samsung; клавиши клавиатуры — для проверки на компьютере.
const KEYS = { 37: 'left', 38: 'up', 39: 'right', 40: 'down', 13: 'ok', 10009: 'back', 27: 'back', 415: 'play', 19: 'pause', 10252: 'toggle', 413: 'pause', 10233: 'next', 10232: 'prev', 417: 'ff', 412: 'rw' };
// 65376 и 65385 — «Готово» и «Отмена» экранной клавиатуры Samsung.
document.addEventListener('keydown', e => {
    const k = KEYS[e.keyCode] || { 65376: 'ok', 65385: 'back' }[e.keyCode];
    if (k && remote(k) !== false) e.preventDefault();
});

/** Кнопка пульта. На Android сюда зовёт приложение (`androidtv/`). false — клавиша нужна полю ввода. */
function remote(k) {
    if (document.activeElement === $('query')) {
        if (k === 'ok') $('query').find(); else if (k === 'back') $('query').blur(); else if (k === 'down' || k === 'up') { $('query').blur(); step(k); } else return false;
        return;
    }
    const hidden = document.body.classList.contains('idle');
    wake();
    if (k === 'play' || k === 'pause') { if ((k === 'play') !== player.playing) player.toggle(); return; }
    if (k === 'toggle' || k === 'next' || k === 'prev') { if (layer() !== $('login')) actions[k](); return; }
    if (k === 'ff' || k === 'rw') return player.seek(player.time + (k === 'ff' ? 10 : -10));
    if (k === 'back') return back();
    // Первое нажатие только зажигает погасшие кнопки, но «ОК» сразу ставит на паузу.
    if (hidden && k !== 'ok') return;
    if (k === 'ok') return press();
    if (k === 'left' || k === 'right') {
        const d = k === 'left' ? -1 : 1;
        if (focused && focused.id === 'seek') return player.seek(player.time + d * 10);
        if (focused && focused.turn) return focused.turn(d);
        if (k === 'right' && focused && focused.dataset.tab) return focus($('page').querySelector('.f') || focused);
    }
    step(k);
}
// Аэромышь и указатель.
document.addEventListener('click', e => { const f = e.target.closest('.f'); wake(); if (f) { focus(f); press(); } });
document.addEventListener('mousemove', wake);

// Свернули — приложение засыпает вместе со звуком; вернулись — продолжаем.
let resume = false;
document.addEventListener('visibilitychange', () => {
    // В браузере музыка играет и из соседней вкладки.
    if (window.WEB) return;
    if (document.hidden) { resume = player.playing; if (resume) player.toggle(); } else if (resume) player.toggle();
});

for (const k of ['MediaPlayPause', 'MediaPlay', 'MediaPause', 'MediaStop', 'MediaTrackNext', 'MediaTrackPrevious', 'MediaFastForward', 'MediaRewind']) {
    try { tizen.tvinputdevice.registerKey(k); } catch (e) { /* такой кнопки на пульте нет */ }
}

smoke.settle = slow => Store.set('smokeFit', { v: VERSION, slow });
smoke.stuck = () => Store.set('smokeHome', VERSION);
tune();
show();
showWords();
focus(document.querySelector('.big'));
wake();
requestAnimationFrame(frame);
Originals.update();
if (Api.signedIn()) Api.refresh().then(() => player.wave()); else login();
// Для `boot.js`: страница собралась. Обновления — не под руку запуску, потом раз в шесть часов.
window.alive = true;
setTimeout(() => { Update.check(); setInterval(() => Update.check(), 6 * 3600e3); }, 20000);
