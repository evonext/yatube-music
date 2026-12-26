#!/usr/bin/env bash
# Версия для Samsung TV: tv/ → target/tv/yatube-tv.wgt. Собирать нечего, это веб-приложение; подпись
# ставит установщик (Apps2Samsung или Tizen Studio): ей нужен сертификат под конкретный телевизор.
set -euo pipefail
cd "$(dirname "$0")/.."
python3 - <<'PY'
import json
d = json.load(open('src/assets/uncensor_db.json', encoding='utf-8'))
with open('tv/js/db.js', 'w', encoding='utf-8') as f:
    f.write('window.ORIGINALS_DB = ' + json.dumps({k: d[k] for k in ('urls', 'titles', 'names') if k in d}, ensure_ascii=False, separators=(',', ':')) + ';\n')
PY
V=$(sed -n 's/^version = "\([0-9]*\).*/\1/p' Cargo.toml | head -1)
echo "window.VERSION = $V;" > tv/js/version.js
sed -i "s/version=\"[0-9]*\.0\.0\" viewmodes/version=\"$V.0.0\" viewmodes/" tv/config.xml
for f in tv/js/*.js; do node --check "$f"; done
mkdir -p target/tv
# Та же начинка одним файлом: её скачивают уже стоящие телевизоры, см. tv/js/boot.js.
V=$V python3 - <<'PY'
import json, os, re
read = lambda p: open('tv/' + p, encoding='utf-8').read()
html = re.search(r'<body>\n(.*?)\n<script', read('index.html'), re.S)[1]
js = [read(f'js/{n}.js') for n in re.search(r"parts = \[(.*?)\]", read('js/boot.js'))[1].replace("'", '').split(', ')]
js[0] = read('js/version.js') + js[0]
json.dump({'version': int(os.environ['V']), 'css': read('app.css'), 'html': html, 'js': js}, open('target/tv/tv.json', 'w', encoding='utf-8'), ensure_ascii=False, separators=(',', ':'))
PY
rm -f target/tv/yatube-tv.wgt
(cd tv && zip -q -r -9 -X ../target/tv/yatube-tv.wgt config.xml index.html app.css icon.png qr.svg js)
ls -l target/tv/yatube-tv.wgt
