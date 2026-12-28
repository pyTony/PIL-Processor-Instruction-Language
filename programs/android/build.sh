#!/bin/sh
# Linux, JDK 17+, Android platform 35 and Build Tools 35.0.0.
set -eu
cd "$(dirname "$0")/../.."
sdk=${ANDROID_HOME:?Set ANDROID_HOME to the SDK root}
tools="$sdk/build-tools/35.0.0"
platform="$sdk/platforms/android-35/android.jar"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
mkdir -p target/android "$out/classes"
javac --release 8 -classpath "$platform" -d "$out/classes" programs/android/Viewer.java
"$tools/d8" --min-api 26 --lib "$platform" --output "$out" "$out"/classes/org/pil/dineviewer/*.class
"$tools/aapt2" link -I "$platform" --manifest programs/android/AndroidManifest.xml -o "$out/app.apk"
(cd "$out" && zip -q app.apk classes.dex)
"$tools/zipalign" -f 4 "$out/app.apk" "$out/aligned.apk"
key=target/android/debug.p12
if [ ! -f "$key" ]; then
    keytool -genkeypair -keystore "$key" -storepass android -alias viewer -keyalg RSA \
        -keysize 2048 -validity 3650 -dname "CN=Dine Display Debug"
fi
apk=target/android/DineDisplay.apk
"$tools/apksigner" sign --ks "$key" --ks-pass pass:android --out "$apk" "$out/aligned.apk"
"$tools/apksigner" verify --verbose "$apk"
echo "$apk"
