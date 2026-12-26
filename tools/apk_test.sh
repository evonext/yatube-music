#!/bin/bash
# Тестовая сборка APK (профиль fast, без LTO — быстрее) с автоподписью временным ключом.
# То же, что tools/apk.sh, но для быстрой проверки в эмуляторе/на телефоне.
set -euo pipefail
cd "$(dirname "$0")/.."

: "${ANDROID_HOME:?ANDROID_HOME не задан}"
: "${JAVA_HOME:?JAVA_HOME не задан}"
latest() { ls -d "$1"/*/ | sort -V | tail -1 | sed 's:/$::'; }
NDK_VERSION=30.0.16248370
NDK="$ANDROID_HOME/ndk/$NDK_VERSION"
[ -d "$NDK" ] || { echo "Нет NDK $NDK_VERSION" >&2; exit 1; }
BT=$(latest "$ANDROID_HOME/build-tools")
PLATFORM="$ANDROID_HOME/platforms/android-35"
[ -d "$PLATFORM" ] || PLATFORM=$(ls -d "$ANDROID_HOME"/platforms/android-*/ | sed 's:/$::' | sort -t- -k2 -n | tail -1)

# ABI=x86_64 — сборка для эмулятора, рядом с обычной.
ABI="${ABI:-arm64-v8a}"
OUT=target/apk
TRIPLE=aarch64-linux-android
[ "$ABI" = arm64-v8a ] || { TRIPLE="$ABI-linux-android"; OUT="target/apk-$ABI"; }
T=${TRIPLE//-/_}
API=26
PROFILE="${PROFILE:-perf}"
LLVM="$NDK/toolchains/llvm/prebuilt/linux-x86_64"
CLANG="$LLVM/bin/$TRIPLE$API-clang"
export "CC_$T=$CLANG" "CXX_$T=$CLANG++" "AR_$T=$LLVM/bin/llvm-ar" "CARGO_TARGET_${T^^}_LINKER=$CLANG"
export ANDROID_NDK_ROOT="$NDK" ANDROID_NDK="$NDK" ANDROID_NDK_HOME="$NDK"

TARGET="${CARGO_TARGET_DIR:-android/target}"
cargo build --profile "$PROFILE" --target "$TRIPLE" --manifest-path android/Cargo.toml --target-dir "$TARGET"

STAGE="$OUT/stage"
rm -rf "$OUT"
mkdir -p "$STAGE/lib/$ABI"
cp "$TARGET/$TRIPLE/$PROFILE/libyamusic.so" "$STAGE/lib/$ABI/"
cp "$LLVM/sysroot/usr/lib/$TRIPLE/libc++_shared.so" "$STAGE/lib/$ABI/"

UNSIGNED="$OUT/unsigned.apk"
"$BT/aapt2" compile --dir android/res -o "$OUT/res.zip"
"$BT/aapt2" link -o "$UNSIGNED" --manifest android/AndroidManifest.xml -I "$PLATFORM/android.jar" --java "$OUT/gen" "$OUT/res.zip"

find android/java updater "$OUT/gen" -name '*.java' > "$OUT/sources.txt"
"$JAVA_HOME/bin/javac" --release 11 -nowarn -encoding UTF-8 -classpath "$PLATFORM/android.jar" -d "$OUT/classes" @"$OUT/sources.txt"
"$BT/d8" --release --min-api "$API" --lib "$PLATFORM/android.jar" --output "$STAGE" $(find "$OUT/classes" -name '*.class')

(cd "$STAGE" && zip -q -r ../unsigned.apk .)
"$BT/zipalign" -p -f 4 "$UNSIGNED" "$OUT/aligned.apk"

APK="$OUT/yamusic-rs-uncensor-$ABI.apk"
# Один и тот же тестовый ключ для всех сборок: новые версии ставятся поверх без удаления.
KS="tools/test.keystore"
[ -f "$KS" ] || "$JAVA_HOME/bin/keytool" -genkeypair -keystore "$KS" -storepass android -alias debug -keypass android \
  -dname 'CN=Debug' -keyalg RSA -keysize 2048 -validity 3650 >/dev/null 2>&1
"$BT/apksigner" sign --v1-signing-enabled true --ks "$KS" --ks-pass pass:android --out "$APK" "$OUT/aligned.apk"
"$BT/apksigner" verify "$APK"
ls -l "$APK"
echo "APK_READY: $APK"
