'use strict';
// Кнопка расширения и кнопки плеера на клавиатуре. Сам плеер живёт в своей вкладке, см. `web.js`.
const api = globalThis.browser || chrome;

/** Сказать вкладке с плеером; false — такой вкладки нет. */
const tell = what => api.runtime.sendMessage(what).then(() => true, () => false);

api.action.onClicked.addListener(async () => { if (!await tell({ show: true })) api.tabs.create({ url: 'player.html' }); });
api.commands.onCommand.addListener(command => tell({ command }));
