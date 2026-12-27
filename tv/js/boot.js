'use strict';
// Запуск. Телевизор Samsung сам ставить программы не даёт, поэтому обновляется начинка: новая
// страница приходит с GitHub одним файлом (`js/update.js`) и лежит в хранилище. Здесь решается,
// чем запускаться: ей или тем, что приехало в пакете. Сама эта часть не обновляется.
(() => {
    const read = k => { try { return JSON.parse(localStorage.getItem('yt.' + k)); } catch (e) { return null; } };
    const write = (k, v) => { try { v === null ? localStorage.removeItem('yt.' + k) : localStorage.setItem('yt.' + k, JSON.stringify(v)); } catch (e) { /* нет хранилища */ } };
    const script = props => { document.body.append(Object.assign(document.createElement('script'), { async: false }, props)); };

    let fresh = window.Host ? null : read('bundle');
    if (fresh && (fresh.version <= VERSION || fresh.version === read('bundleBad'))) { write('bundle', null); fresh = null; }
    const parts = ['hash', 'api', 'originals', 'bass', 'tape', 'mix', 'mixer', 'player', 'smoke', 'veil', 'update', 'app'];
    if (!fresh) return ['db', ...parts].forEach(n => script({ src: `js/${n}.js` }));

    document.querySelector('link').remove();
    document.head.append(Object.assign(document.createElement('style'), { textContent: fresh.css }));
    document.body.innerHTML = fresh.html;
    script({ src: 'js/db.js', onload: () => fresh.js.forEach(text => script({ textContent: text })) });
    // Не ожила — забыть её и вернуться к той, что в пакете.
    setTimeout(() => { if (!window.alive) { write('bundleBad', fresh.version); write('bundle', null); location.reload(); } }, 6000);
})();
