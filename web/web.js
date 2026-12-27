'use strict';
// Мышь, клавиатура, громкость и всё остальное, чего нет у телевизора. Загружается после `app.js`.

/** Окно изменилось: вёрстка и место, откуда идёт дым. */
addEventListener('resize', () => { WEB.fit(); showWords(); });
showWords();

// ---------- мышь ----------

const mouse = on => document.body.classList.toggle('mouse', on);
mouse(true);
addEventListener('mousemove', () => mouse(true));
addEventListener('keydown', () => mouse(false), true);

/** Полоса трека: куда нажали, туда и перемотали; с зажатой кнопкой тянется. */
let pulling = false;
const pull = e => { const b = $('bar').getBoundingClientRect(); return Math.min(Math.max((e.clientX - b.left) / b.width, 0), 1); };
$('seek').addEventListener('pointerdown', e => { if (!player.track) return; pulling = true; $('seek').setPointerCapture(e.pointerId); $('done').style.transform = `scaleX(${pull(e)})`; });
$('seek').addEventListener('pointermove', e => { if (pulling) $('done').style.transform = `scaleX(${pull(e)})`; });
$('seek').addEventListener('pointerup', e => { if (pulling) { pulling = false; player.seek(pull(e) * player.duration); } });
$('seek').addEventListener('pointercancel', () => { pulling = false; });

// Общий обработчик понимает нажатие как «ОК» на пульте: сюда ему нельзя, а в настройках — только после этого.
for (const id of ['seek', 'code', 'ya']) $(id).addEventListener('click', e => e.stopPropagation());
document.addEventListener('click', e => {
    // В настройках левая половина значения убавляет, правая прибавляет.
    const set = e.target.closest('.set'), em = set && set.turn && set.querySelector('em');
    if (!em) return;
    e.stopImmediatePropagation();
    const b = em.getBoundingClientRect();
    focus(set);
    set.turn(e.clientX < b.left + b.width / 2 && e.clientX > b.left - 60 ? -1 : 1);
}, true);

// Списки листаются колесом: дошли до конца загруженного — просим ещё.
$('page').addEventListener('scroll', () => {
    const end = $('page').getBoundingClientRect().bottom + 400;
    for (const r of $('page').querySelectorAll('.row')) if (r.more && r.getBoundingClientRect().top < end) { const f = r.more; r.more = null; f(); }
}, { passive: true });

// Нажали мимо меню — закрыть его.
$('menu').addEventListener('click', e => { if (e.target === $('menu')) menu(false); });

// ---------- клавиатура ----------

document.addEventListener('keydown', e => {
    if (e.target.id === 'query' || e.ctrlKey || e.metaKey || e.altKey) return;
    const act = { Space: 'toggle', KeyN: 'next', KeyP: 'prev', KeyL: 'like', KeyT: 'lyrics' }[e.code];
    if (act && layer() !== $('login')) { actions[act](); wake(); e.preventDefault(); e.stopImmediatePropagation(); }
}, true);

// ---------- громкость ----------

const loud = el('input', { id: 'loud', type: 'range', min: 0, max: 100, value: Store.get('loud', 100), title: 'Громкость' });
const setLoud = () => { player.loud((loud.value / 100) ** 2); Store.set('loud', +loud.value); loud.style.setProperty('--v', loud.value + '%'); mute.style.opacity = +loud.value ? '' : .35; };
loud.addEventListener('input', setLoud);
loud.addEventListener('keydown', e => e.stopPropagation());
loud.addEventListener('click', e => e.stopPropagation());
// Динамик рядом с ручкой выключает звук и возвращает прежний.
const mute = el('button', { id: 'mute', title: 'Без звука' });
mute.innerHTML = '<svg viewBox="0 0 24 24"><path d="M3 9v6h4l5 5V4L7 9H3zm13.500 3c0-1.800-1-3.300-2.500-4v8c1.500-.7 2.500-2.200 2.500-4zM14 3.200v2.100c2.900.9 5 3.500 5 6.700s-2.100 5.800-5 6.700v2.100c4-.9 7-4.500 7-8.800s-3-7.900-7-8.800z"/></svg>';
let before = 100;
mute.addEventListener('click', e => { e.stopPropagation(); if (+loud.value) { before = loud.value; loud.value = 0; } else loud.value = before; setLoud(); });
$('deck').append(mute, loud);
for (const [act, title] of Object.entries({ menu: 'Меню (Esc)', dislike: 'Не нравится', prev: 'Назад (P)', toggle: 'Играть или пауза (пробел)', next: 'Дальше (N)', like: 'Нравится (L)', lyrics: 'Текст песни (T)' })) document.querySelector(`#keys [data-do=${act}]`).title = title;
addEventListener('wheel', e => { if (layer() === $('player')) { loud.value = +loud.value - Math.sign(e.deltaY) * 4; setLoud(); wake(); } }, { passive: true });
setLoud();

// ---------- вкладка ----------

/** Название трека видно на вкладке, а у системы — и обложка. */
const shown = player.onchange;
player.onchange = () => {
    shown();
    const t = player.track;
    document.title = t ? `${player.playing ? '▶ ' : ''}${t.title} · ${t.artists}` : 'YaTube Music';
    if (navigator.mediaSession && t) {
        navigator.mediaSession.metadata = new MediaMetadata({ title: t.title, artist: t.artists, artwork: t.cover ? [{ src: Api.cover(t, 400), sizes: '400x400' }] : [] });
        navigator.mediaSession.playbackState = player.playing ? 'playing' : 'paused';
    }
};
// Кадров у спрятанной вкладки нет, а следующий трек искать надо.
setInterval(() => { if (document.hidden) player.tick(); }, 1000);

api.runtime.onMessage.addListener((m, from, answer) => {
    if (m.show) api.tabs.getCurrent().then(t => { api.tabs.update(t.id, { active: true }); if (api.windows) api.windows.update(t.windowId, { focused: true }); });
    if (m.command) actions[{ MediaPlayPause: 'toggle', MediaNextTrack: 'next', MediaPrevTrack: 'prev' }[m.command]]();
    answer(true);
});

// ---------- обновления ----------

/** Папку Chrome сам не обновляет: сказать, что вышло, и показать, где взять. Firefox подписанное обновит без нас. */
const PAGE = 'https://evonext.github.io/yatube-music/#browser';
Update.check = async asked => {
    try {
        const { files } = JSON.parse(await http(`${Update.FEED}?${Date.now()}`)), v = files.chrome ? files.chrome.version : 0;
        if (v <= VERSION) { if (asked) toast(`Стоит версия ${VERSION}, новее нет`); return; }
        if (asked) return api.tabs.create({ url: PAGE });
        toast(`Вышла версия ${v}. Скачать: Настройки → «Проверить обновления»`);
    } catch (e) { if (asked) toast('Не получилось узнать: ' + e.message); }
};

// ---------- вход ----------

$('ya').addEventListener('click', () => api.tabs.create({ url: 'https://ya.ru/device' }));
$('code').addEventListener('click', () => { if ($('code').textContent) navigator.clipboard.writeText($('code').textContent).then(() => toast('Код скопирован')); });
