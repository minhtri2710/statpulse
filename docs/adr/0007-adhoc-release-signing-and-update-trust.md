---
status: accepted
---

# Ship ad-hoc signed releases and anchor updater trust on GitHub release digests

StatPulse release builds (`build-macos.yml` / `scripts/build-rune-dmg.sh`) currently sign `StatPulse.app` and the bundled `fan-actuation-daemon` with an ad-hoc identity (`APPLE_SIGNING_IDENTITY: "-"`) and do not run Apple notarization (`notarytool` / `stapler`).

## Rationale

- Keeping CI free of paid Apple Developer ID certificates and App Store Connect secrets allows reproducible open-source builds directly from GitHub Actions while matching ADR-0005's helper installation model (which already avoids Apple signing-identity coupling via administrator-authorized root installation).
- `scripts/build-rune-dmg.sh` already reads `APPLE_SIGNING_IDENTITY` / `CODESIGN_IDENTITY`, so the signing identity can change without an architectural rewrite. Notarization still needs changes to the build script and the release workflow, not only CI configuration (see below).

## Security model and trade-offs

1. **First-launch Gatekeeper UX**: Because releases are not notarized, macOS Gatekeeper blocks quarantined downloads until the user explicitly allows the app. On macOS 15 and later the user tries to open the app once, then clicks **Open Anyway** in System Settings → Privacy & Security; [Control-click → Open no longer overrides Gatekeeper there](https://developer.apple.com/news/?id=saqachfa) and works only on earlier versions. Installing through Homebrew does not avoid this: Homebrew sets the quarantine attribute on the casks it downloads, so the same approval is needed.
2. **In-app updater trust anchor**: `app_update.rs` runs `codesign --verify --deep --strict` on the staged replacement bundle. Under ad-hoc signing, this proves only internal bundle integrity since build time — **not** developer identity. The real trust anchor for updates is HTTPS transport to GitHub's Releases API (`api.github.com/repos/minhtri2710/statpulse/releases/latest`), exact canonical tag/asset/URL validation, and size-bounded streaming SHA-256 verification against the GitHub release asset digest.
3. **Homebrew cask integrity**: `Casks/statpulse.rb` pins the SHA-256 of the exact Universal DMG bytes served by GitHub Releases.

## Path to Developer ID & notarization

When a Developer ID Application certificate is available for release CI:
- In `.github/workflows/build-macos.yml`, import the certificate into a keychain, set `APPLE_SIGNING_IDENTITY` from repository secrets, and provide the `notarytool` credentials.
- In `scripts/build-rune-dmg.sh`, sign `fan-actuation-daemon` with `--options runtime`. Only the app is signed with it today, and notarization requires the hardened runtime on every executable. Pass `--timestamp` for both signatures, because notarization also requires a secure timestamp.
- Notarize and staple `StatPulse.app` after signing and before packaging. The script builds both the DMG and `StatPulse-macOS-Universal.app.tar.gz` from that app, and both are published. A ticket cannot be stapled to the `.tar.gz` itself, so the archive must be created from the stapled app.
- Submit the Universal DMG to `xcrun notarytool submit --wait` and staple it with `xcrun stapler staple` before its SHA-256 is published or pinned in the cask.
- Tighten `app_update.rs` signature verification with a designated-requirement check (`codesign --verify -R ...`) pinned to the release Team ID.
