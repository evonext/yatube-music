#!/bin/bash
# Выложить версию: исходники, релиз с файлами и version.json, из которого приложения узнают о новом.
# Всё уже собрано. FILES — папка с готовыми файлами, REPO — клон evonext/yatube-music, $1 — что нового.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${FILES:?}" "${REPO:?}"
NOTES="$1"
NAME=evonext/yatube-music
V=$(sed -n 's/^version = "\([0-9]*\).*/\1/p' Cargo.toml | head -1)
[ "$(python3 -c "import json;print(json.load(open('target/tv/tv.json'))['version'])")" = "$V" ]

# Папка сборки сама служит рабочей копией клона. Ключ подписи и собранное отсекает .gitignore.
G() { git --git-dir="$REPO/.git" --work-tree=. "$@"; }
mkdir -p dist
cp target/tv/tv.json dist/tv.json
G add -A
! G ls-files | grep -iE 'keystore|\.jks$|\.p12$|^target/' || { echo "лишнее в репозитории" >&2; exit 1; }
G commit -q -m "Версия $V" -m "$NOTES"
G tag "v$V"
G push -q origin HEAD:main "v$V"

# Сначала файлы, и только потом version.json: иначе приложения пойдут за тем, чего ещё нет.
ID=$(gh api "repos/$NAME/releases" -f tag_name="v$V" -f name="YaTube Music $V" -f body="$NOTES" --jq .id)
for f in "$FILES"/*; do
  gh api --method POST -H 'Content-Type: application/octet-stream' "https://uploads.github.com/repos/$NAME/releases/$ID/assets?name=$(basename "$f")" --input "$f" --jq '"\(.name) \(.size)"'
done
V=$V NOTES="$NOTES" FILES="$FILES" python3 - <<'PY'
import hashlib, json, os
v, d = int(os.environ['V']), os.environ['FILES']
def about(path, url):
    b = open(path, 'rb').read()
    return {'url': url, 'size': len(b), 'sha256': hashlib.sha256(b).hexdigest()}
asset = lambda n: about(f'{d}/{n}', f'https://github.com/evonext/yatube-music/releases/download/v{v}/{n}')
files = {
    'windows': asset('YaTube-Music.exe'), 'android': asset('YaTube-Music-Android.apk'), 'lite': asset('YaTube-Music-Lite.apk'),
    'androidtv': asset('YaTube-Music-AndroidTV.apk'), 'tv': about('dist/tv.json', f'https://raw.githubusercontent.com/evonext/yatube-music/v{v}/dist/tv.json'),
}
json.dump({'version': v, 'notes': os.environ['NOTES'], 'files': files}, open('version.json', 'w', encoding='utf-8'), ensure_ascii=False, indent=2)
PY
G add version.json
G commit -q -m "Объявить версию $V"
G push -q origin HEAD:main
echo "v$V выложена"
