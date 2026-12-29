#!/bin/bash
# Выложить версию: файлы веткой files-N, исходники и version.json, из которого приложения узнают
# о новом. Всё уже собрано. FILES — папка с готовыми файлами, REPO — клон evonext/yatube-music,
# $1 — что нового. ONLY="android tv" — новое только у них, у остальных файл и номер
# остаются прошлыми.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${FILES:?}" "${REPO:?}"
V=$(sed -n 's/^version = "\([0-9]*\).*/\1/p' Cargo.toml | head -1)
cp target/tv/tv.json "$FILES/"
[ "$(python3 -c "import json;print(json.load(open('target/tv/tv.json'))['version'])")" = "$V" ]
export GIT_DIR="$REPO/.git"

# Файлы — своей веткой без истории: исходники от них не пухнут, а адрес у каждой версии свой.
export GIT_INDEX_FILE="$REPO/.git/files-index-$V"
git --work-tree="$FILES" add -A
C=$(git commit-tree "$(git write-tree)" -m "Файлы версии $V")
git push -q origin "$C:refs/heads/files-$V"
unset GIT_INDEX_FILE

V=$V NOTES="$1" ONLY="${ONLY:-}" python3 - <<'PY'
import hashlib, json, os, re, subprocess
v, d = int(os.environ['V']), os.environ['FILES']
def about(name):
    b = open(f'{d}/{name}', 'rb').read()
    out = {'url': f'https://raw.githubusercontent.com/evonext/yatube-music/files-{v}/{name}', 'size': len(b), 'sha256': hashlib.sha256(b).hexdigest()}
    # Чем подписан APK: старую подпись система поверх не пустит, и обновление должно сказать об этом заранее.
    if name.endswith('.apk'):
        certs = subprocess.run([f"{os.environ['ANDROID_HOME']}/build-tools/35.0.0/apksigner", 'verify', '--print-certs', f'{d}/{name}'], capture_output=True, text=True, check=True).stdout
        out['signer'] = re.search(r'SHA-256 digest: (\w+)', certs).group(1)
    return out
names = {'windows': 'YaTube-Music.exe', 'android': 'YaTube-Music-Android.apk', 'lite': 'YaTube-Music-Lite.apk', 'androidtv': 'YaTube-Music-AndroidTV.apk', 'tv': 'tv.json', 'chrome': 'YaTube-Music-Chrome.zip', 'firefox': 'YaTube-Music-Firefox.xpi'}
only = os.environ.get('ONLY', '').split()
before = json.load(open('version.json', encoding='utf-8'))['files']
files = {k: {'version': v, **about(n)} for k, n in names.items() if not only or k in only}
files.update({k: f for k, f in before.items() if k not in files and 'version' in f})
json.dump({'version': v, 'notes': os.environ['NOTES'], 'files': files}, open('version.json', 'w', encoding='utf-8'), ensure_ascii=False, indent=2)
for p in ('docs/index.html', 'README.md'):
    s = open(p, encoding='utf-8').read()
    open(p, 'w', encoding='utf-8').write(re.sub(r'files-\d+', f'files-{v}', s))
PY
cp tv/js/smoke.js docs/smoke.js

# Папка сборки сама служит рабочей копией клона. Ключ подписи и собранное отсекает .gitignore.
git --work-tree=. add -A
! git ls-files | grep -iE 'keystore|\.jks$|\.p12$|^target/' || { echo "лишнее в репозитории" >&2; exit 1; }
git --work-tree=. commit -q -m "Версия $V" -m "$1"
git push -q origin HEAD:main
echo "версия $V выложена"
