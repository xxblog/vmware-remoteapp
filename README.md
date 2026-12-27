<div align="center">

<img src="docs/assets/logo.png" width="76" height="76" alt="VMware RemoteApp Studio" />

# VMware RemoteApp Studio

Run Windows applications from VMware Workstation / Player VMs as standalone windows on your Windows desktop — a lightweight VMware Unity mode alternative with zero guest agent.

[![Release](https://img.shields.io/github/v/release/xxblog/vmware-remoteapp?style=flat-square&color=555&label=Release)](https://github.com/xxblog/vmware-remoteapp/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/xxblog/vmware-remoteapp/ci.yml?style=flat-square&label=CI)](https://github.com/xxblog/vmware-remoteapp/actions)
[![License](https://img.shields.io/github/license/xxblog/vmware-remoteapp?style=flat-square&color=555)](LICENSE)

[Download Latest](https://github.com/xxblog/vmware-remoteapp/releases/latest) · [Quick Start](#quick-start) · [Changelog](CHANGELOG.md) · [FAQ](#faq) · [简体中文](README_ZH.md)

<br />

<img src="docs/assets/preview-all-apps-en.png" alt="VMware RemoteApp Studio" width="920" />

</div>

---

## Overview

VMware RemoteApp Studio lets you run software installed inside local VMware Windows virtual machines directly on your Windows 10/11 host desktop. Instead of switching into a full VM console window, each published app opens as a native-looking window on your host taskbar with clipboard sharing, HiDPI scaling, and multi-monitor support.

It is distributed as a single portable ~2.7 MB Rust executable and communicates exclusively over VMware's built-in VMware Tools (`vmrun`) channel — nothing is installed inside the guest VM.

> 简体中文用户请阅读 [README_ZH.md](README_ZH.md)（支持 Windows 宿主机 + VMware 虚拟机软件无缝独立窗口、融合模式替代、桌面快捷方式自动后台开机与空闲自动挂起）。

## Requirements

| Component | Requirement | Notes |
| --- | --- | --- |
| **Host OS** | Windows 10 / 11 (x64) | Home or Pro, with VMware Workstation Pro or Player installed |
| **Guest OS** | Windows 7 / 8 / 10 / 11 Pro, Enterprise, Ultimate, or Server | Windows Home edition guests are not supported by Windows RemoteApp (check `Settings → System → About` inside the VM) |
| **Guest Account** | Local Administrator with a non-empty password | Required by both VMware Tools and Windows RDP |
| **Guest Tools** | Standard VMware Tools | No third-party agent or daemon required |

## Features

- **Seamless application windows** — Launch guest apps (legacy tools, ERP clients, Office, messengers) as standalone windows on your host taskbar, serving as a practical VMware Unity mode replacement on Windows hosts.
- **Zero guest agent** — Single portable binary with no runtime dependencies. App discovery, RemoteApp registration, and icon extraction all run through `vmrun` and clean up after themselves.
- **Auto-wake desktop shortcuts** — Pin guest apps to your Windows desktop with their original icons. Shortcuts use a stable local launcher path and dynamically wake stopped or suspended VMs headlessly in the background, resolving the latest DHCP IP automatically.
- **Dark system tray (0% idle CPU)** — Instant-open Win32 tray menu with native app icons for quick launch and VM power control. Closing to tray or minimizing puts the UI thread into 0% CPU deep sleep. A subtle green play badge indicates when a managed VM is running, and active RDP sessions are cleanly disconnected before suspend or shutdown to prevent stale `0x204` dialogs.
- **Per-VM idle auto-suspend / shutdown** — Optional per-VM idle timer (1–240 min, off by default) that suspends or shuts down idle VMs automatically once all RemoteApp windows, synced guest tray apps, and foreground VMware console tabs are closed. Includes a live countdown and one-click Snooze in the sidebar.
- **7-point health check & auto-fix** — Verifies guest edition, UAC elevation, RDP status, listening port, `TermService`, `TSAppAllowList`, and inbound firewall rules, with one-click remediation.
- **Tunable RDP presets & live i18n** — Includes 4 built-in presets (Standard, HiDPI (2K/4K), Shared Drives & Devices, Lightweight (Win7)) and instant English / Simplified Chinese switching without restarting.
- **In-app verified updates** — Optional 24-hour startup update check and manual check in Settings → About, downloading directly from GitHub Releases with mandatory `SHA256SUMS.txt` verification and hot-replace restart.

## Comparison

| Capability | Standard VMware Window | WinApps / Cassowary | RemoteApp Tool | VMware RemoteApp Studio |
| --- | --- | --- | --- | --- |
| Host platform | Windows / Linux | Linux only | Windows | Windows + VMware |
| Standalone seamless windows | No (Unity removed) | Yes | Yes | Yes |
| No software installed in guest | Yes | Manual setup | No (runs in guest) | Yes |
| Headless auto-wake & dynamic IP | No | Manual / Docker | No | Yes |
| Idle auto-suspend / shutdown | No | No | No | Yes |
| Desktop shortcuts & system tray | No | Linux `.desktop` | Breaks on IP change | Yes |

## Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-vm-grid-en.png" alt="Per-VM Workspace" />
      <br />
      <sub>Per-VM workspace: Apps, Discover, Health Check, and Settings</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-settings-en.png" alt="Settings and Presets" />
      <br />
      <sub>Global settings, RDP presets, system tray, and live language switch</sub>
    </td>
  </tr>
</table>

## Quick Start

1. **Download** — Get the latest standalone `vmware-remoteapp.exe` from [Releases](https://github.com/xxblog/vmware-remoteapp/releases/latest) and run it directly. Local VMware VMs are detected automatically.
2. **Configure & Auto-Fix** — Select a VM in the left sidebar, save its Windows Administrator credentials under **Settings**, then open **Health** and run **One-Click Auto-Fix**.
3. **Add & Launch** — Open **Discover** to scan installed software (or enter any `.exe` path manually), add the apps you need, and launch them from **All Apps**, the system tray, or desktop shortcuts.

## Security & Uninstall

- **Reproducible CI builds** — Release binaries are compiled directly from this repository by [GitHub Actions](https://github.com/xxblog/vmware-remoteapp/actions) with `SHA256SUMS.txt`. No telemetry; the only external network access is optional GitHub Releases update checks (toggleable in Settings), and in-app updates verify `SHA256SUMS.txt` before replacing the binary.
- **Encrypted local credentials** — Passwords are encrypted per Windows user via DPAPI (`CryptProtectData`) on disk and passed to `mstsc.exe` via Win32 `CredWriteW`, never through command-line arguments.
- **Minimal guest changes** — Auto-Fix only configures three built-in Windows settings: enabling RDP (`fDenyTSConnections=0`), initializing `TSAppAllowList`, and adding a firewall rule for your RDP port.
- **Clean removal** — Disable Windows startup in Settings (if enabled), exit the app, and delete `vmware-remoteapp.exe` along with `%APPDATA%\VMware-RemoteApp-Studio`.

## FAQ

**Can I run a Windows 10/11 Home edition VM?**  
No. Microsoft restricts RemoteApp hosting to Windows Pro, Enterprise, Ultimate, and Server editions. Your host PC can be any Windows 10/11 edition.

**Will idle auto-reclaim suspend my VM while WeChat / QQ is minimized to the tray?**  
No. RemoteApp mirrors guest tray icons to your host notification area and keeps the RDP session active until the tray app is actually exited. Idle countdown only starts after all remote sessions disconnect.

**What if I move the downloaded `.exe` or the VM changes its DHCP IP?**  
Desktop shortcuts target a stable launcher mirror (`%APPDATA%\VMware-RemoteApp-Studio\bin\vmware-remoteapp.exe`) and resolve the VM's current IP dynamically on launch.

**Why does Windows SmartScreen warn on first launch?**  
Release binaries are not signed with a commercial EV certificate. Click **More info → Run anyway**, verify the [GitHub Actions](https://github.com/xxblog/vmware-remoteapp/actions) build, or compile locally with `.\build.ps1`.

**Apps look blurry or small on a 4K display.**  
Assign the built-in **HiDPI (2K/4K)** preset to the VM in Settings, or enable DPI scaling in a custom preset.

**Where can I check error details if a connection fails?**  
Run **Health → One-Click Auto-Fix** first, then click **Logs** in the bottom-right corner of the window to inspect or copy diagnostic output.

---

<details>
<summary><strong>Keyboard Shortcuts</strong></summary>

| Shortcut | Action |
| --- | --- |
| `Ctrl+F` | Focus the search bar |
| `Ctrl+B` | Toggle the left VM rail |
| `Ctrl+I` | Toggle the right sidebar |
| `Tab` | Cycle sub-views inside a VM workspace |
| `F5` | Refresh the active view (Apps / Discover / Health) |
| `Ctrl+Shift+R` | Rescan local VMware VMs and live states |
| `↑` / `↓` | Move selection (`↓` from search bar enters results) |
| `Enter` | Launch selected app |
| `Ctrl+D` | Create an auto-wake desktop shortcut |
| `Ctrl+E` | Edit selected app name, path, or arguments |
| `Delete` | Remove selected app(s) |
| `Esc` | Dismiss modal, log drawer, multi-select, or search |

</details>

<details>
<summary><strong>Command-Line Interface</strong></summary>

```powershell
# Launch a published app (headlessly wakes the VM if stopped or suspended)
.\vmware-remoteapp.exe --launch "<vm_id>" "<app_alias>"

# Open the full remote desktop of a VM
.\vmware-remoteapp.exe --desktop "<vm_id>"

# Start silently in the system tray
.\vmware-remoteapp.exe --autostart
```

</details>

<details>
<summary><strong>Data Directory Layout</strong></summary>

```text
%APPDATA%\VMware-RemoteApp-Studio\
├── bin\vmware-remoteapp.exe  # Stable launcher mirror for shortcuts & autostart
├── store.json                # VMs, presets, language & UI prefs (atomic writes)
└── vms\<vm_id>\
    ├── icons\                # Extracted .png / .ico app icons & custom VM badges
    └── rdp\                  # Dynamically generated UTF-16 LE BOM .rdp files
```

</details>

<details>
<summary><strong>Building from Source</strong></summary>

Requires [Rust](https://rustup.rs/) (`stable-x86_64-pc-windows-msvc`) and the Windows SDK (`build.rs` auto-locates `rc.exe`).

```powershell
# Build optimized standalone binary -> dist\vmware-remoteapp.exe
.\build.ps1

# Run checks and unit tests
cargo check --all-targets --locked
cargo test --all-targets --locked
```

</details>

## License

[MIT](LICENSE)
