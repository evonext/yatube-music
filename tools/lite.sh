#!/bin/bash
# YaTube Lite: приложение для Android 4 на чистом Java, без Rust и Slint.
# Нужны ANDROID_HOME и JAVA_HOME. TEST_CA=файл.pem добавит корневой сертификат в пробную сборку.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_HOME:?ANDROID_HOME не задан}"
: "${JAVA_HOME:?JAVA_HOME не задан}"
BT=$(ls -d "$ANDROID_HOME"/build-tools/*/ | sort -V | tail -1)
JAR=$(ls "$ANDROID_HOME"/platforms/android-*/android.jar | sort -V | tail -1)
OUT="target/lite${TEST_CA:+-test}"
rm -rf "$OUT"
mkdir -p "$OUT/stage/lib" "$OUT/classes" "$OUT/aar" "$OUT/assets"

AAR=lite/libs/conscrypt.aar
[ -f "$AAR" ] || curl -sSfo "$AAR" --create-dirs https://repo1.maven.org/maven2/org/conscrypt/conscrypt-android/2.5.2/conscrypt-android-2.5.2.aar
unzip -q "$AAR" -d "$OUT/aar"
for abi in armeabi-v7a x86; do
  mkdir -p "$OUT/stage/lib/$abi"
  cp "$OUT/aar/jni/$abi/"*.so "$OUT/stage/lib/$abi/"
done
cp -r lite/assets/. "$OUT/assets/"
[ -z "${TEST_CA:-}" ] || cp "$TEST_CA" "$OUT/assets/roots/test.pem"

"$BT/aapt2" compile --dir lite/res -o "$OUT/res.zip"
"$BT/aapt2" link -o "$OUT/unsigned.apk" --manifest lite/AndroidManifest.xml -A "$OUT/assets" -I "$JAR" --java "$OUT/gen" "$OUT/res.zip"
"$JAVA_HOME/bin/javac" --release 8 -nowarn -Xlint:-options -encoding UTF-8 -classpath "$JAR:$OUT/aar/classes.jar" -d "$OUT/classes" $(find lite/java updater "$OUT/gen" -name '*.java')
"$BT/d8" --release --min-api 14 --lib "$JAR" --output "$OUT/stage" $(find "$OUT/classes" -name '*.class') "$OUT/aar/classes.jar"
(cd "$OUT/stage" && zip -q -r ../unsigned.apk .)
"$BT/zipalign" -f 4 "$OUT/unsigned.apk" "$OUT/aligned.apk"
APK="$OUT/yatube-lite.apk"
# Android 4 понимает только подпись первой версии.
"$BT/apksigner" sign --min-sdk-version 14 --v1-signing-enabled true --v2-signing-enabled true --ks tools/test.keystore --ks-pass pass:android --out "$APK" "$OUT/aligned.apk"
"$BT/apksigner" verify --min-sdk-version 14 "$APK"
ls -l "$APK"
