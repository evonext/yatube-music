'use strict';
// Обновления. На Android TV их ставит оболочка, как обычное приложение. На Samsung приходит только
// начинка, и включает её `boot.js` при следующем запуске.
const Update = {
    FEED: 'https://raw.githubusercontent.com/evonext/yatube-music/main/version.json',

    /** `asked` — спросил сам человек: ответить надо в любом случае, а новое включить сразу. */
    async check(asked) {
        if (window.Host) { if (asked) Host.update(); return; }
        try {
            const feed = JSON.parse(await http(`${this.FEED}?${Date.now()}`)), file = feed.files.tv, have = Store.get('bundle');
            // У каждой платформы свой номер: не всем в новой версии есть что ставить.
            const version = file && file.version || feed.version;
            if (!file || version <= VERSION) { if (asked) toast(`Стоит версия ${VERSION}, новее нет`); return; }
            if (!have || have.version !== version) {
                if (!asked && version === Store.get('bundleBad')) return;
                const text = await http(file.url, { timeout: 60000 });
                if (Hash.sha256(text) !== file.sha256) throw new Error('файл скачался с ошибкой');
                Store.set('bundleBad', null);
                Store.set('bundle', JSON.parse(text));
            }
            if (asked) location.reload();
            else toast(`Версия ${version} скачана, включится при следующем запуске`);
        } catch (e) {
            console.warn('обновление ' + e);
            if (asked) toast('Не получилось обновиться: ' + e.message);
        }
    },
};
