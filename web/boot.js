'use strict';
// Запуск во вкладке расширения. Та же страница, что у телевизоров (`tv/`), плюс `web.js`.
const api = globalThis.browser || chrome;

/** Чем браузер отличается от телевизора: окно бывает любой формы. */
const WEB = window.WEB = {
    /** Подогнать вёрстку 1920×1080 под окно: по высоте, а в узком — по ширине. */
    fit() {
        const k = Math.min(innerHeight / 1080, innerWidth / 1560);
        this.wide = innerWidth / k; this.tall = innerHeight / k;
        const s = document.documentElement.style;
        s.setProperty('--k', k); s.setProperty('--w', this.wide + 'px'); s.setProperty('--t', this.tall + 'px');
        s.setProperty('--x', (this.wide - 1920) / 2 + 'px'); s.setProperty('--y', (this.tall - 1080) / 2 + 'px');
    },
    /** Где обложка на холсте дыма: он растянут на всё окно, а считает, что оно 1920×1080. */
    cover([x, y, half]) { return [(x + (this.wide - 1920) / 2) * 1920 / this.wide, (y + (this.tall - 1080) / 2) * 1080 / this.tall, half * 1920 / this.wide]; },
};
WEB.fit();

/** Firefox может поставить расширение без доступа к сайтам: тогда попросить, это можно только по нажатию. */
async function access() {
    const need = { origins: api.runtime.getManifest().host_permissions };
    if (await api.permissions.contains(need)) return;
    const b = Object.assign(document.createElement('button'), { id: 'access', textContent: 'Разрешить доступ к Яндекс Музыке' });
    document.body.append(b);
    await new Promise(ok => b.addEventListener('click', async () => { if (await api.permissions.request(need)) ok(); }));
    b.remove();
}

(async () => {
    await access();
    // Яндекс не отвечает страницам с чужим Origin. Программы его не шлют, расширение тоже не будет: правило только для наших запросов к Яндексу.
    try {
        await api.declarativeNetRequest.updateSessionRules({ removeRuleIds: [1], addRules: [{
            id: 1, action: { type: 'modifyHeaders', requestHeaders: [{ header: 'origin', operation: 'remove' }] },
            condition: { requestDomains: ['yandex.net', 'yandex.ru'], initiatorDomains: [location.hostname], resourceTypes: ['xmlhttprequest'] },
        }] });
    } catch (e) { console.warn('правило ' + e); }
    for (const name of ['version', 'db', 'hash', 'api', 'originals', 'bass', 'tape', 'mix', 'mixer', 'player', 'smoke', 'veil', 'update', 'app', 'web']) {
        document.body.append(Object.assign(document.createElement('script'), { async: false, src: `js/${name}.js` }));
    }
})();
