# Changelog

All notable changes to this project will be documented in this file.

## [1.0.7] - 2026-12-29

### Added
- Show live remote connection status with one-click Disconnect in the sidebar and system tray submenu when an `mstsc.exe` session is active
- Add opt-in "Sync Guest Tray Icons" setting (disabled by default) to refresh guest tray icons within 60s after connecting via Task Scheduler `InteractiveToken` and in-memory Win32 P/Invoke

### Changed
- Unify VM start/resume labels across the sidebar, context menus, tray menu, and logs
- Scope `mstsc.exe` session checks to managed running VM endpoints instead of inspecting unrelated host processes

### Fixed
- Fix potential `Instant` subtraction underflow crash on early boot autostart and download progress reporting
- Fix potential UTF-8 boundary panic when parsing non-ASCII lines in `vmrun list` or `preferences.ini`
- Harden RDP session disconnect against DHCP IP drift and sync externally updated guest IPs in the tray menu

## [1.0.6] - 2026-12-29

### Changed
- Replace per-launch PowerShell shortcut scan with one-time Rust `.lnk` pre-check and move cold-start `vmrun` detection off the UI thread
- Embed a Per-Monitor V2 DPI manifest, enable Release MSVC `/OPT:ICF=5` + compile-time `log` stripping, and consolidate PNG/ICO resizing (`~2.59 MB`)
- Upgrade generated self-signed `.rdp` certificates to RSA-3072 (`CA=false`) and test-sign before UAC elevation

### Fixed
- Harden guest alias validation, `.rdp` CRLF sanitization, certificate uninstall thumbprint validation, and quick-launch ARP/MAC verification
- Fix `store.json` cross-process write clobbering of external shortcut launch metadata and atomic VM badge saving
- Fix `tray_menu` Win32 re-entrancy borrow safety, `Enter` submenu expansion, and list/grid keyboard scroll-to-selection
- Fix CLI wake stage progression, non-English/Traditional Chinese guest Home edition detection (`EditionID`), and silent `.rdp` signing errors

## [1.0.5] - 2026-12-28

### Fixed
- Suppress system `vix.dll` error popups for `vmrun.exe`, resolve alternate VIX runtime paths, and report missing VIX runtimes in Settings
- Capture GUI/OpenGL startup failures and panics with native diagnostic dialogs and startup logs instead of silent exits
- Validate SFNT/TTC font tables before mapping, add Traditional Chinese fallbacks, and exclude symbol-only fonts
- Auto-recover missing system tray icons, allow UIPI tray messages when elevated, and clamp tray menus with per-monitor DPI scaling
- Fix `vmrun.exe` driver detection (`ws`/`player`) for standalone VIX with VMware Player, `|HH` config path decoding, and portable VMware discovery
- Fix elevated `.rdp` signing under spaced user profile paths, pre-check `rdpsign.exe`, and escape Unicode curly quotes in PowerShell scripts
- Add cross-process mutex and retry for `store.json` writes, tighten single-instance window matching, and skip `vmrun list` polling when all VMs are off

## [1.0.4] - 2026-12-27

### Added
- In-app update check and hot-replace updater via WinHTTP with `SHA256SUMS.txt` verification
- Windows PE `VS_VERSION_INFO` version metadata embedded at build time

### Changed
- Style scrollbars in dark slate to match the dark theme
- Remove default `Administrator` username prefill when adding VMs
- Simplify action labels (`Add`, `Select All`) and update the About subtitle

## [1.0.3] - 2026-12-26

### Changed
- Rename built-in RDP presets (`Standard`, `HiDPI (2K/4K)`, `Shared Drives & Devices`, `Lightweight (Win7)`) with legacy config migration
- Simplify tray menu labels, clarify the `vmrun.exe` path setting, and unify UI terminology

### Fixed
- Fix main UI thread CPU spin when hidden to tray or minimized
- Consume background task completion events while hidden to tray
- Localize sidebar health check tooltips in English mode

## [1.0.2] - 2026-12-25

### Added
- Per-VM idle auto-suspend / shutdown timer with RDP session and VMware console guards
- Running-state tray badge, per-app tray menu icons, and background `vmware-vmx.exe` state watcher

### Fixed
- Disconnect active `mstsc.exe` sessions before VM suspend or shutdown

## [1.0.1] - 2026-12-25

### Added
- Dual desktop launch menu (`VMware` / `RDP`)
- Stable launcher mirror under `%APPDATA%\VMware-RemoteApp-Studio\bin` with automatic shortcut migration
- Live English / Simplified Chinese localization for built-in Windows tools and health checks

### Changed
- Reorganize Settings layout, add About section, and limit tray quick-launch to pinned apps

## [1.0.0] - 2026-12-25

### Added
- Single-file Windows RemoteApp studio and launcher for VMware Workstation / Player
- Local VM discovery, guest app scanning, and auto-wake desktop shortcuts
- 7-point RemoteApp health check and one-click auto-fix
- Built-in RDP presets, DPAPI credential storage, and optional `.rdp` self-signing
- Dark Win32 system tray, Windows startup integration, and English / Simplified Chinese UI

[1.0.7]: https://github.com/xxblog/vmware-remoteapp/compare/v1.0.6...v1.0.7
[1.0.6]: https://github.com/xxblog/vmware-remoteapp/compare/v1.0.5...v1.0.6
[1.0.5]: https://github.com/xxblog/vmware-remoteapp/compare/v1.0.4...v1.0.5
[1.0.4]: https://github.com/xxblog/vmware-remoteapp/compare/v1.0.3...v1.0.4
[1.0.3]: https://github.com/xxblog/vmware-remoteapp/compare/v1.0.2...v1.0.3
[1.0.2]: https://github.com/xxblog/vmware-remoteapp/compare/v1.0.1...v1.0.2
[1.0.1]: https://github.com/xxblog/vmware-remoteapp/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/xxblog/vmware-remoteapp/releases/tag/v1.0.0
