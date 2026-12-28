---
status: accepted
---

# Ship ad-hoc signed releases and anchor updater trust on GitHub release digests

StatPulse release builds (`build-macos.yml` / `scripts/build-rune-dmg.sh`) currently sign `StatPulse.app` and the bundled `fan-actuation-daemon` with an ad-hoc identity (`APPLE_SIGNING_IDENTITY: "-"`) and do not run Apple notarization (`notarytool` / `stapler`).

## Rationale

- Keeping CI free of paid Apple Developer ID certificates and App Store Connect secrets allows reproducible open-source builds directly from GitHub Actions while matching ADR-0005's helper installation model (which already avoids Apple signing-identity coupling via administrator-authorized root installation).
- `scripts/build-rune-dmg.sh` already reads `APPLE_SIGNING_IDENTITY` / `CODESIGN_IDENTITY`, so upgrading to Developer ID signing and notarization later is an additive CI configuration change rather than an architectural rewrite.

## Security model and trade-offs

1. **First-launch Gatekeeper UX**: Because releases are not notarized, macOS Gatekeeper blocks quarantined downloads until the user explicitly allows the app (e.g., right-click → Open or Homebrew installation).
2. **In-app updater trust anchor**: `app_update.rs` runs `codesign --verify --deep --strict` on the staged replacement bundle. Under ad-hoc signing, this proves only internal bundle integrity since build time — **not** developer identity. The real trust anchor for updates is HTTPS transport to GitHub's Releases API (`api.github.com/repos/minhtri2710/statpulse/releases/latest`), exact canonical tag/asset/URL validation, and size-bounded streaming SHA-256 verification against the GitHub release asset digest.
3. **Homebrew cask integrity**: `Casks/statpulse.rb` pins the SHA-256 of the exact Universal DMG bytes served by GitHub Releases.

## Path to Developer ID & notarization

When a Developer ID Application certificate is available for release CI:
- Set `APPLE_SIGNING_IDENTITY` in `.github/workflows/build-macos.yml` from repository secrets.
- Submit the Universal DMG to `xcrun notarytool submit --wait` and staple with `xcrun stapler staple`.
- Tighten `app_update.rs` signature verification with a designated-requirement check (`codesign --verify -R ...`) pinned to the release Team ID.
