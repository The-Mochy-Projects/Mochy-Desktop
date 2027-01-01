#!/usr/bin/env bash
# builds the rust app as an arm64 android apk named Mochy Native (com.mochy.native), which installs beside the kotlin Mochy Music and never over it
# usage: scripts/build-android.sh [--release]; without --release it's the quicker optimised dev build, stripped

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

PROFILE_FLAG=()
PROFILE_DIR=debug
if [ "${1:-}" = "--release" ]; then
  PROFILE_FLAG=(--release)
  PROFILE_DIR=release
fi

SDK="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
NDK="${ANDROID_NDK_HOME:-$(ls -d "$SDK"/ndk/* | sort -V | tail -1)}"
TOOLS="$(ls -d "$NDK"/toolchains/llvm/prebuilt/*/bin | head -1)"
BUILD_TOOLS="$SDK/build-tools/$(ls "$SDK/build-tools" | sort -V | tail -1)"
PLATFORM="$SDK/platforms/android-34/android.jar"
# aaudio, which the sound output uses, arrived in android 8 (api 26)
API=26
TARGET=aarch64-linux-android

# the release workflow passes the tag's version, otherwise it's the one in native/Cargo.toml
VERSION="${MOCHY_VERSION:-$(grep -m1 '^version' native/Cargo.toml | cut -d'"' -f2)}"
IFS=. read -r MAJOR MINOR PATCH <<<"${VERSION%%-*}"
VERSION_CODE=$((MAJOR * 10000 + MINOR * 100 + PATCH))

# a key of its own kept outside the repo, and the release workflow hands over the same one so each apk installs over the last
KEYSTORE="${MOCHY_ANDROID_KEYSTORE:-$HOME/.android/mochy-native.keystore}"
KEY_PASS="${MOCHY_ANDROID_KEY_PASS:-mochy-native}"
if [ ! -f "$KEYSTORE" ]; then
  mkdir -p "$(dirname "$KEYSTORE")"
  keytool -genkeypair -keystore "$KEYSTORE" -alias mochy-native -keyalg RSA -keysize 2048 -validity 10000 \
    -storepass "$KEY_PASS" -keypass "$KEY_PASS" -dname "CN=Mochy Native" >/dev/null
fi

# the ndk's clang links the library and builds the bits of c some crates carry (ring, for https)
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$TOOLS/$TARGET$API-clang"
export CC_aarch64_linux_android="$TOOLS/$TARGET$API-clang"
export CXX_aarch64_linux_android="$TOOLS/$TARGET$API-clang++"
export AR_aarch64_linux_android="$TOOLS/llvm-ar"

# same keys as the desktop builds when they're around; never printed
if [ -f "$HOME/.mochy-keys.env" ]; then
  set -a
  # shellcheck disable=SC1091
  . "$HOME/.mochy-keys.env"
  set +a
fi

echo "Building the library for $TARGET ($PROFILE_DIR)..."
(cd native && cargo rustc --lib --crate-type cdylib --target "$TARGET" ${PROFILE_FLAG[@]+"${PROFILE_FLAG[@]}"})
LIB="native/target/$TARGET/$PROFILE_DIR/libmochy_native.so"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$STAGE/res/mipmap-xxxhdpi" "$STAGE/lib/arm64-v8a"
# sips on a mac, and imagemagick on the linux machine the release workflow builds on
ICON="$STAGE/res/mipmap-xxxhdpi/ic_launcher.png"
if command -v sips >/dev/null; then
  sips -z 192 192 native/assets/app-icons/icon.png --out "$ICON" >/dev/null
else
  convert native/assets/app-icons/icon.png -resize 192x192 "$ICON"
fi
"$TOOLS/llvm-strip" --strip-unneeded -o "$STAGE/lib/arm64-v8a/libmochy_native.so" "$LIB"

# the icons on the media notification, white vector shapes drawn here so they need no files of their own
mkdir -p "$STAGE/res/drawable"
vector_icon() {
  cat > "$STAGE/res/drawable/$1.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24">
    <path android:fillColor="#FFFFFFFF" android:pathData="$2" />
</vector>
XML
}
vector_icon ic_play "M8,5v14l11,-7z"
vector_icon ic_pause "M6,19h4V5H6v14zM14,5v14h4V5h-4z"
vector_icon ic_next "M6,18l8.5,-6L6,6v12zM16,6v12h2V6h-2z"
vector_icon ic_previous "M6,6h2v12H6zM9.5,12l8.5,6V6z"
vector_icon ic_like_off "M16.5,3c-1.74,0 -3.41,0.81 -4.5,2.09C10.91,3.81 9.24,3 7.5,3 4.42,3 2,5.42 2,8.5c0,3.78 3.4,6.86 8.55,11.54L12,21.35l1.45,-1.32C18.6,15.36 22,12.28 22,8.5 22,5.42 19.58,3 16.5,3zM12.1,18.55l-0.1,0.1 -0.1,-0.1C7.14,14.24 4,11.39 4,8.5 4,6.5 5.5,5 7.5,5c1.54,0 3.04,0.99 3.57,2.36h1.87C13.46,5.99 14.96,5 16.5,5c2,0 3.5,1.5 3.5,3.5 0,2.89 -3.14,5.74 -7.9,10.05z"
vector_icon ic_like_on "M12,21.35l-1.45,-1.32C5.4,15.36 2,12.28 2,8.5 2,5.42 4.42,3 7.5,3c1.74,0 3.41,0.81 4.5,2.09C13.09,3.81 14.76,3 16.5,3 19.58,3 22,5.42 22,8.5c0,3.78 -3.4,6.86 -8.55,11.54L12,21.35z"
vector_icon ic_stat_note "M12,3v10.55c-0.59,-0.34 -1.27,-0.55 -2,-0.55 -2.21,0 -4,1.79 -4,4s1.79,4 4,4 4,-1.79 4,-4V7h4V3h-6z"

# the media notification's java: the activity that asks for permissions and the service behind the notification, compiled to a dex the apk carries
echo "Compiling the media notification..."
mkdir -p "$STAGE/classes" "$STAGE/dex"
javac --release 8 -classpath "$PLATFORM" -d "$STAGE/classes" $(find native/android/java -name '*.java')
"$BUILD_TOOLS/d8" --release --min-api "$API" --lib "$PLATFORM" --output "$STAGE/dex" $(find "$STAGE/classes" -name '*.class')

echo "Packaging the apk..."
"$BUILD_TOOLS/aapt2" compile --dir "$STAGE/res" -o "$STAGE/res.zip"
"$BUILD_TOOLS/aapt2" link -o "$STAGE/base.apk" -I "$PLATFORM" --manifest native/android/AndroidManifest.xml \
  -R "$STAGE/res.zip" --version-code "$VERSION_CODE" --version-name "$VERSION"
(cd "$STAGE" && zip -q base.apk lib/arm64-v8a/libmochy_native.so)
(cd "$STAGE/dex" && zip -q ../base.apk classes.dex)
"$BUILD_TOOLS/zipalign" -p -f 4 "$STAGE/base.apk" "$STAGE/aligned.apk"

mkdir -p dist
OUT="dist/Mochy-Native-$VERSION-arm64.apk"
"$BUILD_TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-pass "pass:$KEY_PASS" --key-pass "pass:$KEY_PASS" --out "$OUT" "$STAGE/aligned.apk"
rm -f "$OUT.idsig"
echo "Created $OUT"
echo "Install it on a phone with USB debugging on: $SDK/platform-tools/adb install -r $OUT"
