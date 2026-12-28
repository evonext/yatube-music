#!/usr/bin/env bash
# Расширение для Chrome и Firefox: страница телевизоров (`tv/`) плюс то, что нужно браузеру (`web/`).
# Готовое — target/web/chrome (папка для «Загрузить распакованное»), chrome.zip и firefox.xpi без подписи.
set -euo pipefail
cd "$(dirname "$0")/.."
V=$(sed -n 's/^version = "\([0-9]*\).*/\1/p' Cargo.toml | head -1)
rm -rf target/web
mkdir -p target/web/chrome/js
V=$V python3 - <<'PY'
import json, os, re, shutil
V, OUT = os.environ['V'], 'target/web/chrome/'
# Открытый ключ закрепляет номер расширения: без него вход терялся бы, стоит переложить папку.
KEY = 'MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA5lIMuN2G9vwwGbM1JvQ/VL2dpTS6XUeuNmxCnKxj9+NvL1XOJwz5/bHIfYm53vClo1u7bDUZkNxFbc3aAamIf/78WC5QDLU1PXJZV10aAyM0O0430a1Wbxs5CPNV3dXNTNHIpB+FCU7zADuHkzr9ZojRmks4ZWn89w7oDgLOIMR0AP6nPyjTBaHNdzeiKNuJXblbz9jvnnsy6qLKHUNtUcCnbHZlTRMtN+ZncybGJyG44rXMVyQBtcnv/EngRT9XlsPPiDxYCQih/T6s9vjNsHRh6t/zbmDYEiqmBUnJbSdKnCoqajn8kHaRYvPbtrHOf5qqgkv3a0GZozvreNVGbQIDAQAB'
read = lambda p: open(p, encoding='utf-8').read()
def write(p, s): open(OUT + p, 'w', encoding='utf-8').write(s)
d = json.loads(read('src/assets/uncensor_db.json'))
write('js/db.js', 'window.ORIGINALS_DB = ' + json.dumps({k: d[k] for k in ('urls', 'titles', 'names') if k in d}, ensure_ascii=False, separators=(',', ':')) + ';\n')
write('js/version.js', f'window.VERSION = {V};\n')
for n in ('hash', 'api', 'originals', 'bass', 'tape', 'mix', 'mixer', 'player', 'smoke', 'veil', 'update', 'app'): shutil.copy(f'tv/js/{n}.js', OUT + 'js/')
for n in ('boot', 'web'): shutil.copy(f'web/{n}.js', OUT + 'js/')
shutil.copy('web/background.js', OUT)
shutil.copy('web/icon.png', OUT)
# Собрать поток из текста расширению нельзя, только из своего файла.
write('js/mix-worker.js', "importScripts('mix.js', 'mixer.js');\nMixer.inside();\n")
write('js/smoke-worker.js', "importScripts('smoke.js', 'veil.js');\nVeil.inside();\n")
write('app.css', read('tv/app.css') + '\n' + read('web/web.css'))
html = read('tv/index.html')
def put(a, b):
    global html
    assert html.count(a) == 1, a
    html = html.replace(a, b)
put('<meta name="viewport" content="width=1920, user-scalable=no">\n', '<link rel="icon" href="icon.png">\n')
put('<p>Наведи камеру телефона на код или открой <b>ya.ru/device</b><br>и введи там:</p>', '<p>Открой страницу Яндекса и введи там код:</p>')
put('<button class="f" data-do="cancel">', '<p class="hint">Нажми на код, чтобы скопировать</p>\n        <button id="ya">Открыть ya.ru/device</button><button class="f" data-do="cancel">')
put('    <img src="qr.svg" alt="ya.ru/device">\n', '')
put('<script src="$WEBAPIS/webapis/webapis.js"></script>\n<script src="js/version.js"></script>\n', '')
write('player.html', html)
m = json.loads(read('web/manifest.json'))
m['version'] = V + '.0'
write('manifest.json', json.dumps({**m, 'key': KEY, 'minimum_chrome_version': '116', 'background': {'service_worker': 'background.js'}}, ensure_ascii=False, indent=2))
shutil.copytree(OUT, 'target/web/firefox')
# FIX=1 даёт 22.1: Mozilla не принимает один и тот же номер дважды.
# Своих серверов нет, но вход и поиск уходят в Яндекс: Mozilla просит сказать об этом при установке.
gecko = {'id': 'yatube-music@evonext.github.io', 'update_url': 'https://raw.githubusercontent.com/evonext/yatube-music/main/firefox-updates.json', 'strict_min_version': '140.0', 'data_collection_permissions': {'required': ['authenticationInfo', 'searchTerms']}}
open('target/web/firefox/manifest.json', 'w', encoding='utf-8').write(json.dumps({**m, 'version': f"{V}.{os.environ.get('FIX', '0')}", 'background': {'scripts': ['background.js']}, 'browser_specific_settings': {'gecko': gecko}}, ensure_ascii=False, indent=2))
PY
for f in target/web/chrome/js/*.js target/web/chrome/background.js; do node --check "$f"; done
(cd target/web/chrome && zip -q -r -9 -X ../chrome.zip .)
(cd target/web/firefox && zip -q -r -9 -X ../firefox.xpi .)
ls -l target/web/*.zip target/web/*.xpi
