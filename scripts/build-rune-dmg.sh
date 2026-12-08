#!/bin/bash
set -euo pipefail

repo_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$repo_root"

case "${1:---universal}" in
  --universal) targets=(aarch64-apple-darwin x86_64-apple-darwin); suffix=universal ;;
  --native)
    host=$(rustc -vV | sed -n 's/^host: //p')
    case "$host" in
      aarch64-apple-darwin) suffix=aarch64 ;;
      x86_64-apple-darwin) suffix=x64 ;;
      *) echo "Unsupported build host: $host" >&2; exit 1 ;;
    esac
    targets=("$host")
    ;;
  *) echo "Usage: $0 [--universal|--native]" >&2; exit 1 ;;
esac

version=$(cargo pkgid --locked -p statpulse-rune)
version=${version##*#}
version=${version##*@}
if [[ ${GITHUB_REF_TYPE:-} == tag && ${GITHUB_REF_NAME:-} != "v$version" ]]; then
  echo "Release tag and version differ" >&2
  exit 1
fi

assets="$repo_root/packaging/macos"
export MACOSX_DEPLOYMENT_TARGET
MACOSX_DEPLOYMENT_TARGET=$(plutil -extract LSMinimumSystemVersion raw "$assets/Info.plist")
target_dir=${CARGO_TARGET_DIR:-"$repo_root/target"}
bundle="$target_dir/release/bundle-rune"
app="$bundle/macos/StatPulse.app"
dmg="$bundle/dmg/StatPulse_${version}_${suffix}.dmg"
archive="$bundle/macos/StatPulse-macOS-Universal.app.tar.gz"

for target in "${targets[@]}"; do
  cargo build --locked --release --target "$target" \
    -p statpulse-rune --bin statpulse-rune \
    -p statpulse-core --bin fan-actuation-daemon
done

install_binary() {
  local bin=$1 destination=$2 target
  local inputs=()
  for target in "${targets[@]}"; do
    inputs+=("$target_dir/$target/release/$bin")
  done
  if [[ "$suffix" == universal ]]; then
    lipo -create "${inputs[@]}" -output "$destination"
    lipo -verify_arch arm64 x86_64 "$destination"
    chmod 755 "$destination"
  else
    install -m 755 "${inputs[0]}" "$destination"
  fi
}

rm -rf "$app"
resources="$app/Contents/Resources"
helper="$resources/fan-actuation/fan-actuation-daemon"
mkdir -p "$app/Contents/MacOS" "$resources/fan-actuation" "$bundle/dmg"
install_binary statpulse-rune "$app/Contents/MacOS/statpulse"
install_binary fan-actuation-daemon "$helper"
install -m 644 "$assets/icon.icns" "$resources/icon.icns"
install -m 644 "$assets/Info.plist" "$app/Contents/Info.plist"
plutil -insert CFBundleVersion -string "$version" "$app/Contents/Info.plist"
plutil -insert CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
install -m 755 "$assets/fan-actuation/install-fan-actuation.sh" "$resources/fan-actuation/"
install -m 644 "$assets/fan-actuation/"{com.statpulse.fan-actuation.plist,authorize-install.applescript} \
  "$resources/fan-actuation/"

identity=${APPLE_SIGNING_IDENTITY:-${CODESIGN_IDENTITY:--}}
codesign --force --sign "$identity" --identifier fan_actuation_daemon "$helper"
codesign --force --sign "$identity" --options runtime "$app"
"$repo_root/scripts/verify-fan-actuation-bundle.sh" "$app"

staging_dir=$(mktemp -d "${TMPDIR:-/tmp}/statpulse-rune-dmg.XXXXXX")
trap 'rm -rf "$staging_dir"' EXIT
ditto "$app" "$staging_dir/StatPulse.app"
ln -s /Applications "$staging_dir/Applications"
hdiutil create -volname StatPulse -srcfolder "$staging_dir" -ov -format UDZO "$dmg"
[[ -f "$dmg" && ! -L "$dmg" && -s "$dmg" ]]
if [[ "$suffix" == universal ]]; then
  tar -czf "$archive" -C "$bundle/macos" StatPulse.app
  if [[ -n ${GITHUB_OUTPUT:-} ]]; then
    printf 'dmg=%s\narchive=%s\n' "$dmg" "$archive" >> "$GITHUB_OUTPUT"
  fi
  printf 'Archive: %s\n' "$archive"
fi
printf 'App: %s\nDMG: %s\n' "$app" "$dmg"
