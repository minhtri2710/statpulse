#!/bin/bash
# StatPulse (Rune UI) macOS .app & .dmg Release Packaging Script
#
# Assembles target/release/bundle-rune/macos/StatPulse.app with the native
# Rune executable and traditional LaunchDaemon fan-actuation resources, verifies
# it via scripts/verify-fan-actuation-bundle.sh, and builds a compressed DMG at
# target/release/bundle-rune/dmg/StatPulse_${version}_${arch}-rune.dmg.

set -euo pipefail

repo_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$repo_root"

version=$(plutil -extract version raw "$repo_root/package.json")
cli_name=$(plutil -extract name raw "$repo_root/package.json")
bundle_id=$(plutil -extract identifier raw "$repo_root/src-tauri/tauri.conf.json")
product="StatPulse"

host=$(rustc -vV | sed -n 's/^host: //p')
case "$host" in
  x86_64-apple-darwin) arch=x64 ;;
  aarch64-apple-darwin) arch=aarch64 ;;
  *) echo "Unsupported build host: $host" >&2; exit 1 ;;
esac

echo "🦀 Building StatPulse (Rune UI) release binary..."
cargo build --release --manifest-path "$repo_root/Cargo.toml" -p statpulse-rune

echo "🔧 Building fan-actuation-daemon release helper..."
cargo build --release --manifest-path "$repo_root/src-tauri/Cargo.toml" \
  --bin fan-actuation-daemon --features daemon-bin

rune_target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
tauri_target_dir="${CARGO_TARGET_DIR:-$repo_root/src-tauri/target}"
app_bin="$rune_target_dir/release/statpulse-rune"
daemon_bin="$tauri_target_dir/release/fan-actuation-daemon"

[ -x "$app_bin" ] || { echo "Missing statpulse-rune binary: $app_bin" >&2; exit 1; }
[ -x "$daemon_bin" ] || { echo "Missing fan-actuation-daemon binary: $daemon_bin" >&2; exit 1; }

bundle_root="$rune_target_dir/release/bundle-rune"
macos_dir="$bundle_root/macos"
dmg_dir="$bundle_root/dmg"
app="$macos_dir/$product.app"
dmg="$dmg_dir/${product}_${version}_${arch}-rune.dmg"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/fan-actuation" "$dmg_dir"

install -m 755 "$app_bin" "$app/Contents/MacOS/$cli_name"
cp "$repo_root/src-tauri/icons/icon.icns" "$app/Contents/Resources/icon.icns"

helper_src="$repo_root/src-tauri/bundle/macos/fan-actuation"
install -m 755 "$daemon_bin" "$app/Contents/Resources/fan-actuation/fan-actuation-daemon"
install -m 644 "$helper_src/com.statpulse.fan-actuation.plist" \
  "$app/Contents/Resources/fan-actuation/com.statpulse.fan-actuation.plist"
install -m 755 "$helper_src/install-fan-actuation.sh" \
  "$app/Contents/Resources/fan-actuation/install-fan-actuation.sh"
install -m 644 "$helper_src/authorize-install.applescript" \
  "$app/Contents/Resources/fan-actuation/authorize-install.applescript"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>${bundle_id}</string>
    <key>CFBundleExecutable</key>
    <string>${cli_name}</string>
    <key>CFBundleName</key>
    <string>${product}</string>
    <key>CFBundleDisplayName</key>
    <string>${product}</string>
    <key>CFBundleVersion</key>
    <string>${version}</string>
    <key>CFBundleShortVersionString</key>
    <string>${version}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleIconFile</key>
    <string>icon.icns</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSAudioCaptureUsageDescription</key>
    <string>StatPulse uses Core Audio Process Taps to adjust per-app volume levels and automatically duck music during calls.</string>
    <key>NSBluetoothAlwaysUsageDescription</key>
    <string>StatPulse reads connected Bluetooth device status and battery levels for the Devices panel and Dynamic Island alerts.</string>
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key>
            <string>com.statpulse.app.deeplink</string>
            <key>CFBundleURLSchemes</key>
            <array>
                <string>statpulse</string>
            </array>
        </dict>
    </array>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist" >/dev/null

echo "🔏 Signing $app (identity: ${CODESIGN_IDENTITY:--})..."
codesign --force --deep --sign "${CODESIGN_IDENTITY:--}" "$app"

echo "🔍 Verifying bundle layout and codesign..."
"$repo_root/scripts/verify-fan-actuation-bundle.sh" "$app"

echo "💿 Creating DMG: $dmg..."
staging_dir=$(mktemp -d "${TMPDIR:-/tmp}/statpulse-rune-dmg.XXXXXX")
trap 'rm -rf "$staging_dir"' EXIT
ditto "$app" "$staging_dir/$product.app"
ln -s /Applications "$staging_dir/Applications"
rm -f "$dmg"
hdiutil create -volname "$product" -srcfolder "$staging_dir" -ov -format UDZO "$dmg" >/dev/null

echo ""
echo "✅ StatPulse (Rune) package complete!"
echo "   App: $app"
echo "   DMG: $dmg"
