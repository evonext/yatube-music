#!/bin/bash
# Версия для Android TV: страница из tv/ внутри WebView, чистая Java, поэтому любой процессор.
# Нужны ANDROID_HOME и JAVA_HOME.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_HOME:?ANDROID_HOME не задан}"
: "${JAVA_HOME:?JAVA_HOME не задан}"
BT=$(ls -d "$ANDROID_HOME"/build-tools/*/ | sort -V | tail -1)
JAR=$(ls "$ANDROID_HOME"/platforms/android-*/android.jar | sort -V | tail -1)
bash tools/tv.sh > /dev/null
OUT="${OUT:-target/atv}" SRC="${SRC:-androidtv}"
rm -rf "$OUT"
mkdir -p "$OUT/classes" "$OUT/stage" "$OUT/assets"
cp -r tv/index.html tv/app.css tv/icon.png tv/qr.svg tv/js "$OUT/assets/"
# Библиотека телевизоров Samsung здесь ни к чему.
sed -i '/webapis.js/d' "$OUT/assets/index.html"
"$BT/aapt2" compile --dir "$SRC/res" -o "$OUT/res.zip"
"$BT/aapt2" link -o "$OUT/unsigned.apk" --manifest "$SRC/AndroidManifest.xml" -A "$OUT/assets" -I "$JAR" --java "$OUT/gen" "$OUT/res.zip"
"$JAVA_HOME/bin/javac" --release 8 -nowarn -Xlint:-options -encoding UTF-8 -classpath "$JAR" -d "$OUT/classes" $(find "$SRC/java" updater "$OUT/gen" -name '*.java')
"$BT/d8" --release --min-api 21 --lib "$JAR" --output "$OUT/stage" $(find "$OUT/classes" -name '*.class')
(cd "$OUT/stage" && zip -q -r ../unsigned.apk .)
"$BT/zipalign" -f 4 "$OUT/unsigned.apk" "$OUT/aligned.apk"
"$BT/apksigner" sign --min-sdk-version 21 --v1-signing-enabled true --v2-signing-enabled true --ks tools/test.keystore --ks-pass pass:android --out "$OUT/yatube-android-tv.apk" "$OUT/aligned.apk"
"$BT/apksigner" verify --min-sdk-version 21 "$OUT/yatube-android-tv.apk"
ls -l "$OUT/yatube-android-tv.apk"
