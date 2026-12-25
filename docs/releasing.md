# Releasing AirBridge

One version for every system, built, tested and published by GitHub ([release.yml](../.github/workflows/release.yml)).

1. `tools/release/set_version.sh 3.6.0` puts the version into every app.
2. Write `.github/release-notes.md`. Its first line is the title of the release. Write the version as `AirBridge v3.6`: that is what people search for.
   The Android setup video ([.github/android-setup.md](../.github/android-setup.md)) is added under the download table by itself.
3. Commit, push to `main`.
4. On GitHub: Actions, **Release**, Run workflow. Give the version and a sentence for the update card. It is a dry run unless
   you take the tick away. **Offer to** says which systems get the update card: `all`, or for a release that only changes
   some of them, those (`android`, or `windows,linux` …). The others still get the new downloads, but their apps don't ask.

The workflow runs every test, builds the seven downloads, **starts the Windows, Mac and Linux apps on real machines** (the
pictures are among the run's artifacts), signs, and only then publishes everything at once. If any step fails, nothing goes out.

Pushing to the branch `release-test` is a dry run of whatever is on it.

## How the apps update

The branch `updates` holds two files and nothing else: `updates.json` (version, what's new, and for every system the link, size and
SHA-256) and `updates.json.sig`. The workflow writes them once the release is out. (3.5 still looked beside the downloads, so 3.6
carries the two files there as well, and later releases don't.) An app reads both once when it starts and, on a computer, once a day. The request says nothing but
"AirBridge", and "Tell me about new versions" in Settings turns it off. "Check for updates" under it looks at once, also with the switch off.

- The list must be signed (ECDSA P-256, SHA-256) with the release key. The apps know only its public half, so a list or a download
  that was changed on the way, or put there by somebody else, is ignored.
- Only a higher version is offered. "Not now" lasts until the next start.
- Android hands the APK to the system's installer. Windows starts the new exe, which installs itself. The Mac and Linux put the new
  app in place of the old one and open it.
- A build from Google Play has no updater in it (the `play` flavour). Builds from Xcode, from source and the iPhone app don't look.

## Secrets

`tools/release/secrets.sh` sets them, once, on the Mac that has the keys.

The Android key can stay with its owner instead: `secrets.sh --without-android`, and before each release sign the APK
(Android Studio › Generate Signed APK › `sideloadRelease`) and run `tools/release/signed_apk.sh <file.apk>`. It checks the key and the
version and leaves the APK in a draft release, where the workflow takes it from.

| Secret | |
|---|---|
| `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD` | the key every AirBridge APK is signed with |
| `UPDATE_KEY` | signs `updates.json` |
| `MAC_CERT_P12_BASE64`, `MAC_CERT_PASSWORD` | a self-made certificate, always the same one, so that macOS keeps AirBridge's permissions over an update. Without it the app is signed ad hoc |
