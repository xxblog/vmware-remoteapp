<div align="center">

<img src="docs/assets/logo.png" width="112" height="112" alt="VMware RemoteApp Studio Logo" />

# VMware RemoteApp Studio

**Run any Windows app inside your VMware VMs directly on your host desktop like a native window — no full VM screen, no guest agent to install.**

<sub>A lightweight <b>VMware Unity alternative</b> — think <b>WinApps for Windows hosts</b>.</sub>

[![Latest Release](https://img.shields.io/github/v/release/xxblog/vmware-remoteapp?style=flat-square&color=6E7BF2&label=Release)](https://github.com/xxblog/vmware-remoteapp/releases)
[![CI Status](https://img.shields.io/github/actions/workflow/status/xxblog/vmware-remoteapp/ci.yml?style=flat-square&label=Build)](https://github.com/xxblog/vmware-remoteapp/actions)
[![Platform](https://img.shields.io/badge/Host-Windows%2010%2F11%20x64-0078D4?style=flat-square)](https://github.com/xxblog/vmware-remoteapp/releases)
[![Guests](https://img.shields.io/badge/Guests-Win7%20--%20Win11%20%2F%20Server-34D399?style=flat-square)](#requirements)
[![Size](https://img.shields.io/badge/Single%20EXE-~2.5%20MB%20Rust-F59E0B?style=flat-square)](https://github.com/xxblog/vmware-remoteapp/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue?style=flat-square)](LICENSE)

**English** | [简体中文](README_ZH.md)

[Screenshots](#-screenshots) · [Why Use It](#-why-vmware-remoteapp-studio) · [Features](#-key-features) · [Quick Start](#-quick-start-in-3-steps) · [FAQ](#-faq)

<br />

<img src="docs/assets/preview-all-apps-en.png" alt="VMware RemoteApp Studio — Unified All Apps Launcher" width="960" />

</div>

---

## 🤔 Why VMware RemoteApp Studio?

Need to run legacy ERP tools, isolated work software, Adobe/Office suites, or multi-account messengers inside VMware — without cluttering your main Windows PC or constantly switching into a heavy full-screen VM window?

**VMware RemoteApp Studio** turns apps installed inside your VMware Workstation / Player Windows VMs into **seamless, standalone windows** right on your host taskbar. Just click to launch — even if the VM is currently powered off.

| Everyday Scenario | Traditional VMware Window | With VMware RemoteApp Studio |
| --- | --- | --- |
| **Opening a VM app** | Boot VM → wait for login → navigate a second desktop | **One click** from launcher, system tray, or desktop shortcut |
| **Window experience** | Trapped inside a heavy nested desktop box | **Native floating window** on your host taskbar & multi-monitor setup |
| **Software inside VM** | Often requires third-party agents or manual scripts | **Zero guest agent** — only standard VMware Tools needed |
| **VM powered off / suspended** | Manually start VM first, check DHCP IP | **Auto-wakes headlessly in background**, resolves latest IP & connects |
| **After closing VM apps** | VM keeps idling in the background eating RAM | Optional **per-VM idle auto-suspend / shutdown** with active-session guard |
| **RemoteApp registry & firewall** | Tedious manual registry + GPO + firewall tweaks | **7-point health check & 1-click Auto-Fix** |

---

## ✨ Key Features

- 🪟 **Seamless Native-Like Windows** — Apps from Windows 7, 8, 10, 11, or Windows Server run side by side with your host apps, with clipboard sync, HiDPI scaling, and multi-monitor dragging.
- 🪶 **Single Portable EXE (~2.5 MB) & Zero Guest Agent** — Written in pure Rust with no runtime dependencies. Nothing to copy, install, or keep running inside your VMs (communicates directly through VMware Tools / `vmrun`).
- ⚡ **Auto-Wake Shortcuts & Upgraded Dark System Tray** — Pin apps to your Windows desktop with real icons, or launch from an instant-open dark Win32 tray menu with native app icons. A live green play badge ▶ on the tray icon shows when any managed VM is running (via zero-subprocess process monitoring), and clean RDP pre-disconnect eliminates stale `0x204` disconnect dialogs on suspend/shutdown.
- 💤 **Per-VM Idle Auto-Reclaim (Auto-Suspend / Shut Down)** — Optionally reclaim RAM & CPU automatically after N idle minutes per VM (default off). Protects active RemoteApp windows, synced guest tray apps, and foreground VMware console sessions, with a live countdown & 1-click **Snooze** in the inspector.
- 🌐 **Live Bilingual UI (English / 简体中文)** — Automatically matches your Windows language and switches live in Settings without restarting (main UI, tray menu, and wake overlay).
- 🩺 **7-Point Health Check & One-Click Auto-Fix** — Automatically checks Windows edition, UAC/elevation, RDP state, listening port match, `TermService`, `TSAppAllowList`, and firewall rules — and fixes everything in one click.
- 🎨 **4 Tunable RDP Presets + Safety Guardrails** — Choose from **Balanced**, **4K Ultra Sharp**, **Office Peripherals**, and **Win7 / Lightweight**, or build custom presets with live security warnings (e.g., before exposing full local drives).
- 🔒 **Per-User DPAPI Encryption & Optional `.rdp` Signing** — Guest passwords are encrypted per-user with Windows DPAPI on disk and injected via Win32 `CredWriteW` (never exposed in command lines). Built-in self-signed cert wizard eliminates Windows "Unknown Publisher" prompts locally.

---

## 📸 Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-vm-grid-en.png" alt="Per-VM Workspace & Grid View" />
      <br />
      <b>Per-VM Workspace & Grid View</b><br />
      <sub>Manage Apps, Discover software, run Health Checks, or open Full Desktop per VM.</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-settings-en.png" alt="Settings, Live Language Switch & RDP Presets" />
      <br />
      <b>Settings, RDP Presets & Live Language Switch</b><br />
      <sub>Tune display/device presets, switch UI language instantly, enable tray & autostart.</sub>
    </td>
  </tr>
</table>

---

## 🚀 Quick Start in 3 Steps

> [!TIP]
> **Requirements**: Windows 10/11 (x64) host with **VMware Workstation Pro / Player**, and Windows 7–11 / Server guest VMs with **VMware Tools** installed and a password-protected Administrator account.

1. **Download & Run**  
   Grab the latest single-file `vmware-remoteapp.exe` from [GitHub Releases](https://github.com/xxblog/vmware-remoteapp/releases) and launch it directly — no installation required. Your local VMware VMs are discovered automatically.
2. **Enter Password & Auto-Fix**  
   Click a VM in the left rail → open **Settings** to save its Windows Administrator username & password → open **Health** and click **One-Click Auto-Fix** to enable RemoteApp policies and firewall rules automatically.
3. **Add Apps & Launch**  
   Open **Discover** to scan your VM's Desktop & Start Menu (or enter any portable `.exe` path) and publish apps. Return to **All Apps** to launch immediately, pin favorites, or send auto-wake shortcuts straight to your desktop!

---

## ❓ FAQ

- **Do I need to install any companion software inside my VM?**  
  No. As long as standard **VMware Tools** is installed, everything runs over VMware's built-in `vmrun` channel with zero leftover daemons or background agents.
- **Does it work with older Windows 7 VMs?**  
  Yes! The built-in guest script engine is fully PowerShell 2.0 compatible and ships with a dedicated **Win7 / Lightweight** preset.
- **What happens if my VM changes DHCP IP or is turned off when I click a desktop shortcut?**  
  Desktop shortcuts call `vmware-remoteapp.exe --launch ...` dynamically rather than hardcoding an IP. If the VM is off or suspended, a compact wake window starts it headlessly, reads the fresh IP, and opens your app seamlessly.
- **How are my VM passwords stored?**  
  Passwords are encrypted with **Windows DPAPI** (tied to your current Windows user account) before being written to disk, and handed to `mstsc` via the native Win32 `CredWriteW` API.

---

## ⚙️ Advanced Usage & Building from Source

<details>
<summary><b>⌨️ Keyboard Shortcuts</b></summary>

| Shortcut | Action |
| --- | --- |
| `Ctrl+F` | Focus the search bar |
| `Ctrl+B` | Expand / collapse the left VM rail |
| `Ctrl+I` | Show / hide the right Inspector panel |
| `Tab` | Cycle sub-views inside a VM workspace |
| `F5` | Refresh the active view (Apps / Discover / Health) |
| `Ctrl+Shift+R` | Rescan local VMware VMs and live states |
| `↑` / `↓` | Move selection (`↓` from search bar jumps into results) |
| `Enter` | Launch the selected app (or top search result) |
| `Ctrl+D` | Create an auto-wake desktop shortcut |
| `Ctrl+E` | Edit the selected app's name, path, or arguments |
| `Delete` | Remove selected/checked app(s) with confirmation |
| `Esc` | Layered dismiss: modal → log drawer → multi-select → search |

</details>

<details>
<summary><b>💻 Command-Line Interface (CLI)</b></summary>

Desktop shortcuts and automation scripts can invoke the binary directly:

```powershell
# Launch a published RemoteApp (wakes the VM headlessly if stopped or suspended)
.\vmware-remoteapp.exe --launch "<vm_id>" "<app_alias>"

# Launch the full remote desktop of a VM
.\vmware-remoteapp.exe --desktop "<vm_id>"

# Start silently minimized to the system tray (used by Windows startup integration)
.\vmware-remoteapp.exe --autostart
```

</details>

<details>
<summary><b>📁 Local Data Storage</b></summary>

All configuration, DPAPI-encrypted credentials, extracted app icons, and temporary `.rdp` files are stored cleanly under your user profile:

```text
%APPDATA%\VMware-RemoteApp-Studio\
├── bin\vmware-remoteapp.exe  # Stable launcher mirror (keeps shortcuts & autostart valid even if you move/delete the original EXE)
├── store.json                # VMs, presets, language & UI prefs (atomic writes)
└── vms\<vm_id>\
    ├── icons\                # Extracted .png / .ico app icons & custom VM badges
    └── rdp\                  # Dynamically generated UTF-16 LE BOM .rdp files
```

</details>

<details>
<summary><b>🛠️ Build from Source</b></summary>

Prerequisites:
- [Rust](https://rustup.rs/) (`stable-x86_64-pc-windows-msvc` toolchain)
- Windows SDK (`build.rs` auto-locates `rc.exe` to embed the multi-resolution icon)

```powershell
# One-click standalone release build -> dist\vmware-remoteapp.exe
.\build.ps1

# Or run checks and unit tests directly
cargo check --all-targets --locked
cargo test --all-targets --locked
```

</details>

---

## 📄 License

Licensed under the [MIT License](LICENSE). If this project saves you time, consider giving it a ⭐ on GitHub!
