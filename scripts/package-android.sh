#!/usr/bin/env bash
# Genera el APK de Monitex para Android (arm64) sin Gradle: aapt2 + d8 +
# zipalign + apksigner del SDK, con el .so compilado por cargo-ndk.
#
#   scripts/package-android.sh
#
# Variables: ANDROID_HOME (por defecto ~/Android/Sdk),
#            JAVA_HOME (por defecto ~/Android/jdk21), ABI (arm64-v8a).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
JAVA_HOME="${JAVA_HOME:-$HOME/Android/jdk21}"
ABI="${ABI:-arm64-v8a}"
case "$ABI" in
    arm64-v8a) TARGET="aarch64-linux-android" ;;
    x86_64) TARGET="x86_64-linux-android" ;;
    armeabi-v7a) TARGET="armv7-linux-androideabi" ;;
    *)
        echo "ABI no soportada: $ABI (usa arm64-v8a, x86_64 o armeabi-v7a)" >&2
        exit 1
        ;;
esac
if [[ "$ABI" == "arm64-v8a" ]]; then
    OUT_NAME="monitex-android-arm64.apk"
else
    OUT_NAME="monitex-android-$ABI.apk"
fi
export PATH="$JAVA_HOME/bin:$PATH"

BUILD_TOOLS="$(ls -d "$ANDROID_HOME"/build-tools/* 2>/dev/null | sort -V | tail -1)"
PLATFORM="$(ls -d "$ANDROID_HOME"/platforms/android-* 2>/dev/null | sort -V | tail -1)"
if [[ -z "$BUILD_TOOLS" || -z "$PLATFORM" ]]; then
    echo "faltan build-tools/platform en $ANDROID_HOME (sdkmanager)" >&2
    exit 1
fi
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$(ls -d "$ANDROID_HOME"/ndk/* | sort -V | tail -1)}"

echo "== compilando Rust para $TARGET =="
FEATURES=()
if [[ "${MONITEX_ANDROID_DEMO:-0}" == "1" ]]; then
    FEATURES=(--features android-demo)
fi
cargo ndk -t "$ABI" build --release -p monitex-mobile "${FEATURES[@]}"
SO="target/$TARGET/release/libmonitex_mobile.so"
[[ -f "$SO" ]] || { echo "no se generó $SO" >&2; exit 1; }

BUILD="$ROOT/packaging/android/build"
rm -rf "$BUILD"
mkdir -p "$BUILD/classes" "$BUILD/dex" "$BUILD/lib/$ABI"

echo "== compilando Java (IME de CPUI) =="
javac --release 8 -cp "$PLATFORM/android.jar" -d "$BUILD/classes" \
    $(find packaging/android/java -name '*.java')
"$BUILD_TOOLS/d8" --release --lib "$PLATFORM/android.jar" \
    --output "$BUILD/dex" $(find "$BUILD/classes" -name '*.class')

echo "== recursos y manifiesto =="
"$BUILD_TOOLS/aapt2" compile --dir packaging/android/res -o "$BUILD/res.zip"
"$BUILD_TOOLS/aapt2" link -o "$BUILD/base.apk" \
    -I "$PLATFORM/android.jar" \
    --manifest packaging/android/AndroidManifest.xml \
    --min-sdk-version 26 --target-sdk-version 34 \
    "$BUILD/res.zip"

cp "$BUILD/dex/classes.dex" "$BUILD/classes.dex"
cp "$SO" "$BUILD/lib/$ABI/libmonitex_mobile.so"
python3 - "$BUILD/base.apk" "$BUILD/classes.dex" "$BUILD/lib/$ABI/libmonitex_mobile.so" <<'PYEOF'
import sys
import zipfile

apk, dex, library = sys.argv[1], sys.argv[2], sys.argv[3]
with zipfile.ZipFile(apk, "a", zipfile.ZIP_DEFLATED) as archive:
    archive.write(dex, "classes.dex")
    archive.write(library, f"lib/{library.rsplit('/', 2)[-2]}/{library.rsplit('/', 1)[-1]}")
PYEOF

echo "== firmando =="
"$BUILD_TOOLS/zipalign" -f 4 "$BUILD/base.apk" "$BUILD/aligned.apk"
KEYSTORE="${MONITEX_ANDROID_KEYSTORE:-$HOME/.android/monitex-debug.keystore}"
KEY_ALIAS="${MONITEX_ANDROID_KEY_ALIAS:-monitex}"
STORE_PASS="${MONITEX_ANDROID_KEYSTORE_PASSWORD:-monitex}"
KEY_PASS="${MONITEX_ANDROID_KEY_PASSWORD:-$STORE_PASS}"
mkdir -p "$(dirname "$KEYSTORE")"
if [[ ! -f "$KEYSTORE" ]]; then
    keytool -genkeypair -keystore "$KEYSTORE" -alias "$KEY_ALIAS" \
        -storepass "$STORE_PASS" -keypass "$KEY_PASS" -keyalg RSA -keysize 2048 \
        -validity 10000 -dname "CN=Monitex Debug,O=Monitex,C=VE"
fi
mkdir -p "$ROOT/dist"
"$BUILD_TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-key-alias "$KEY_ALIAS" \
    --ks-pass "pass:$STORE_PASS" --key-pass "pass:$KEY_PASS" \
    --out "$ROOT/dist/$OUT_NAME" "$BUILD/aligned.apk"
"$BUILD_TOOLS/apksigner" verify "$ROOT/dist/$OUT_NAME"
echo "APK: $ROOT/dist/$OUT_NAME"
