# ServiceScope

Viewer and manager of Windows services (and systemd units on Linux).

Downloads (Windows installer, Linux binary): **Releases**, on the right.

## Build

Windows, in PowerShell (builds the app, then its installer with the app's SHA-256 inside):

```powershell
powershell -ExecutionPolicy Bypass -File dist.ps1
```

Result: `target\dist\ServiceScope Installer\` (setup.exe, ServiceScope.exe, Установка.txt).

Linux:

```sh
cargo build --release -p servicescope
```

## Layout

```
crates/servicescope/    the app
crates/setup/       its installer (setup.exe)
crates/common/      shared code (palette, Windows helpers)
crates/ui/          shared Slint widgets
crates/buildkit/    build-time helpers (icons, Windows resources)
assets/             logo, icon fonts
```
