#!/bin/sh
# Lokale Tests aller Apple-Geräteziele ohne Login, Signatur oder Netzwerk.
set -eu
cd "$(dirname "$0")/.."
project=apple/Kerzen.xcodeproj
derived="$PWD/target/apple-release"

swift test --package-path apple --scratch-path "$PWD/target/apple-swift/build"

build_apple_device() {
    echo "Baue $1 für $2"
    xcodebuild -quiet -project "$project" -scheme "$1" -configuration Release \
        -destination "generic/platform=$2" -derivedDataPath "$derived" \
        CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO build
}

build_apple_device Kerzen iOS
build_apple_device KerzenWatch watchOS
build_apple_device KerzenTV tvOS

products="$derived/Build/Products"
app="$products/Release-iphoneos/Kerzen.app"
widget="$app/PlugIns/KursWidget.appex"
watch="$app/Watch/KerzenWatch.app"
tv="$products/Release-appletvos/KerzenTV.app"
for bundle in "$app" "$watch" "$tv" "$widget"; do
    plutil -lint "$bundle/Info.plist"
    if [ "$bundle" != "$widget" ]; then test -s "$bundle/Assets.car"; fi
    name=$(plutil -extract CFBundleExecutable raw "$bundle/Info.plist")
    test -x "$bundle/$name"
done
test "$(plutil -extract WKCompanionAppBundleIdentifier raw "$watch/Info.plist")" = \
     "$(plutil -extract CFBundleIdentifier raw "$app/Info.plist")"
# Alle Fenster teilten sich Titel und Abruf, siehe project.yml.
test "$(plutil -extract UIApplicationSceneManifest.UIApplicationSupportsMultipleScenes raw "$app/Info.plist")" = false
plutil -extract TVTopShelfImage.TVTopShelfPrimaryImageWide raw "$tv/Info.plist" >/dev/null
phone_id=$(plutil -extract CFBundleIdentifier raw "$app/Info.plist")
test "$(plutil -extract KerzenHostID raw "$widget/Info.plist")" = "$phone_id"
test "$(plutil -extract CFBundleIdentifier raw "$widget/Info.plist")" = "$phone_id.widget"
test "$(plutil -extract NSExtension.NSExtensionPointIdentifier raw "$widget/Info.plist")" = com.apple.widgetkit-extension
test "$(plutil -extract CFBundleVersion raw "$widget/Info.plist")" = "$(plutil -extract CFBundleVersion raw "$app/Info.plist")"
for action in ReadCourses ReadCourse ReadMovers ReadHoldings; do
    plutil -extract "actions.$action" json -o - "$app/Metadata.appintents/extract.actionsdata" >/dev/null
done
echo "iPhone, iPad, Siri, Kurswidget, eingebettete Watch-App und Apple TV erfolgreich gebaut."
