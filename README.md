<p align="center"><img src="assets/logo-256.png" width="128" alt="AnyCenter logo"></p>

# AnyCenter

AnyCenter installs, updates and launches the Any Suite on Windows:

| App | What it is |
| --- | --- |
| [AnyVector](https://github.com/toim22/AnyVector) | Professional vector graphics |
| [AnyFont](https://github.com/toim22/AnyFont) | Font manager |
| [AnyCapture](https://github.com/toim22/AnyCapture) | Screen capture, recording and image editor |

It is a single native Rust executable (egui), with no runtime to install.

## Features

- **Finds what's already installed.** Reads each app's Inno Setup uninstall entry (per-user and
  for-everyone), falls back to the display name and to AnyCenter's own ledger, and reads the
  installed version, folder and format.
- **Updates in place.** Updates keep the format and scope an app was installed with (installer
  for me / for everyone, or portable ZIP). Installers run silently; for-everyone updates ask
  for permission once. Running apps are detected and can be closed from AnyCenter.
- **Safe downloads.** Resumable downloads (`.part` + HTTP Range), size and SHA-256 checks
  against GitHub's asset digests or the release's `SHA256SUMS.txt`, staged ZIP installs with
  rollback, and one install at a time.
- **Release channels per app.** Stable, Preview (pre-releases) or stay on a version; any older
  version can be installed from the app's page.
- **Library.** Installed apps first, the rest below in grays (in colour on hover). Cards or
  table view, filters, sorting, and a details page for each app. Search (Ctrl+F) also finds
  apps by similar products and generic words: "Corel" finds AnyVector, "Snagit" finds
  AnyCapture. The ⋯ menu offers choose version, release notes, open, show in Explorer, desktop
  shortcut, reinstall, uninstall, and the app's GitHub repository and releases.
- **Background updates.** Checks every 1 h / 4 h / day or on demand, notification toasts,
  optional automatic updates, tray icon with "Update all apps", start at login (`--hidden`),
  close to tray.
- **Updates itself.** Installer copies re-run the new installer through a staged helper; portable
  copies swap the executable with rollback. Publisher signatures are compared when present.
- **Gentle with GitHub.** ETag cache, back-off when GitHub's hourly limit is reached, saved
  information when offline, and a github.com fallback. `ANYCENTER_GITHUB_TOKEN` (or
  `GITHUB_TOKEN`) raises the limit.
- **Remote catalog.** [`catalog.json`](catalog.json) on the `main` branch can add apps, rename
  them and show announcements without a new AnyCenter release.
- **The Any Suite's 15 languages** (English, 中文(简体), 中文 (繁體), Čeština, Nederlands, Français,
  Deutsch, Italiano, 日本語, Polski, Português (Brasil), Русский, Español, Svenska, Türkçe),
  following Windows or chosen from the header or Settings.
- **Portable mode.** With `portable.txt` next to `anycenter.exe`, settings and downloads stay in
  `AnyCenterData` next to it.
- Single instance (a second launch brings the window forward), proxies (`HTTPS_PROXY` or the
  Windows proxy), light/dark/system theme, and a log file.

## Install

Download from [Releases](https://github.com/toim22/AnyCenter/releases):

- `AnyCenter-<version>-windows-x64-setup.exe`: installer, for your account by default (no
  admin prompt); choose "for all users" in its first dialog to install for everyone.
- `AnyCenter-<version>-windows-x64.zip`: portable copy. Unzip anywhere and run `anycenter.exe`.

Windows 10 1809 or later, x64.

## Build

Needs Rust (stable, MSVC) and [Inno Setup 6](https://jrsoftware.org/isinfo.php).

```bat
cargo test --workspace
cargo run -p anycenter
build.bat
```

`build.bat` writes the installer, the portable ZIP and `SHA256SUMS.txt` to `dist\`.

## Release

1. Set the new version in `Cargo.toml` (`[workspace.package] version`).
2. Commit, then push a tag `v<version>` (for example `v0.2.0`; `v0.2.0-beta.1` becomes a
   pre-release).
3. The **Build** workflow tests, builds, packages and publishes the GitHub release. Running copies
   of AnyCenter offer the update on their next check.

## Adding an app

An app needs a public GitHub repository whose releases carry a Windows asset:
`<Name>-<version>-...-setup.exe` (Inno Setup), `.msi`, or a `win-x64.zip` with a single top
folder. Add it to `builtin_catalog()` in `crates/catalog/src/apps.rs` (shipped with the next
release) or straight to `catalog.json` (picked up by every copy on its next check). The Inno
Setup `AppId` lets AnyCenter find copies installed without it. To regenerate `catalog.json` from
the built-in list:

```bat
cargo run -p anycenter_catalog --example export_catalog > catalog.json
```

`notices` in `catalog.json` shows banners (`alert: true` for warnings); `below_version` limits a
notice to older AnyCenter versions.

## Layout

```
apps/anycenter      the executable: startup, single instance, tray, logging, settings file
crates/catalog      models, built-in app catalog, version rules, file locations
crates/native       HTTP, GitHub source, detection, install/uninstall, processes, backend jobs
crates/update       self-update (installer or portable swap) and signature checks
crates/ui-egui      the interface, theme and translations (i18n/catalogs/*.tsv)
installer           Inno Setup script
```

The interface never does I/O: it sends commands to the backend thread and draws the model the
backend publishes.

Files (installed copy):

| | |
| --- | --- |
| Settings | `%APPDATA%\io.github.toim22.anycenter\data\app.ron` |
| Downloads, caches, log | `%LOCALAPPDATA%\AnyCenter\` |

Command line: `anycenter.exe [--hidden] [--open <app>]`.

Environment: `ANYCENTER_GITHUB_TOKEN`, `ANYCENTER_LOCALE` (`en`, `pt-BR`, `es`),
`ANYCENTER_CATALOG_URL`, `RUST_LOG`.

## License

MIT OR Apache-2.0. See [LICENSE](LICENSE).
