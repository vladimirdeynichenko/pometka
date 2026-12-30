#!/usr/bin/env bash
# Собирает Pometka.app (universal: Apple Silicon + Intel) и dist/Pometka-<версия>-macos.dmg.
# Запуск на Mac из корня репозитория: bash scripts/macos/bundle.sh
# Нужны Xcode Command Line Tools (xcode-select --install) и Rust (rustup).
set -euo pipefail

cd "$(dirname "$0")/../.."
VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1 | tr -d '\r')
TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)

for t in "${TARGETS[@]}"; do
    rustup target add "$t" >/dev/null
    MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --release --target "$t"
done

APP=dist/Pometka.app
rm -rf "$APP" && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/pometka" \
    target/aarch64-apple-darwin/release/pometka target/x86_64-apple-darwin/release/pometka
"$APP/Contents/MacOS/pometka" --write-icon "$APP/Contents/Resources/AppIcon.icns"
cp LICENSE THIRD-PARTY-LICENSES.txt "$APP/Contents/Resources/"

sed -e "s/@VERSION@/$VERSION/g" scripts/macos/Info.plist > "$APP/Contents/Info.plist"
mkdir -p "$APP/Contents/Resources/en.lproj" "$APP/Contents/Resources/ru.lproj"
echo '"NSMicrophoneUsageDescription" = "Pometka records your voice with the video if you turn the microphone on.";' > "$APP/Contents/Resources/en.lproj/InfoPlist.strings"
echo '"NSMicrophoneUsageDescription" = "Pometka записывает голос вместе с видео, если вы включили микрофон.";' > "$APP/Contents/Resources/ru.lproj/InfoPlist.strings"
plutil -lint "$APP/Contents/Resources/"*.lproj/InfoPlist.strings
printf 'APPL????' > "$APP/Contents/PkgInfo"

# Подпись «ad hoc»: без неё Apple Silicon не запустит программу вовсе.
# Для распространения без предупреждений нужна подпись Developer ID и нотаризация.
codesign --force --deep --sign - "$APP"

DMG=dist/Pometka-$VERSION-macos.dmg
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -volname "Pometka $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
rm -rf "$STAGE"
echo "Готово: $APP и $DMG"
