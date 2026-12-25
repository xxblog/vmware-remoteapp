# VMware RemoteApp Studio

[English](README.md) | [简体中文](README_ZH.md)

**A single-file, zero-guest-agent Windows RemoteApp studio and command launcher for VMware Workstation / Player — built in pure Rust.**

Powered directly by VMware Tools (`vmrun`), **no agent, server daemon, or extra executable needs to be installed inside your guest VMs**. Discover Windows guests (Windows 7 through Windows 11 / Windows Server), diagnose and auto-fix RemoteApp readiness in one click, scan guest software with native icons, wake stopped or suspended VMs headlessly on demand, and launch seamless RemoteApp windows directly from the app, system tray, or desktop shortcuts.

---

## Key Features

- **Zero Guest Agent & Broad Windows Support (Win7 – Win11 / Server)**
  - Operates strictly through VMware Tools (`vmrun`) with a PowerShell 2.0-compatible guest script engine — nothing to copy or keep running inside the VM.
- **Command Obsidian Dark Workspace**
  - Collapsible VM navigation rail (`64px ⇄ 212px`) with live 4-state badges (Running / Suspended / Stopped / VMX Missing) and custom VM badges (text, color, or custom image).
  - Unified **All Apps** command launcher across all VMs with instant search, **All / Pinned / Recent** filters, **List / Grid** views, multi-select batch actions, and keyboard-first navigation.
  - Context-aware **Inspector** panel (docked on wide windows, overlay drawer on compact windows) for quick power actions, RDP presets, and one-click app/VM controls.
  - Bottom status bar with a resizable activity log drawer (copyable for troubleshooting).
- **Live Bilingual UI (English & Simplified Chinese)**
  - Defaults automatically to your Windows UI language (`System`) and switches live between **English** and **简体中文** in Settings without restarting (including main UI, system tray menu, and wake dialogs).
- **System Tray & Silent Autostart**
  - Custom dark Win32 system tray menu with pinned/recent Quick Launch, per-VM RemoteApp submenus, power controls (Headless Start / Windowed Start / Resume / Suspend / Shutdown), and one-click "Suspend All Running VMs".
  - Supports silent boot to tray (`--autostart`) and single-instance activation.
- **Dynamic Auto-Wake Desktop Shortcuts**
  - Create native-icon desktop `.lnk` shortcuts (compatible with OneDrive redirected desktops).
  - Double-clicking launches `mstsc` immediately if the VM is already online; if stopped or suspended, a compact wake overlay boots the VM headlessly, resolves its current DHCP IP, writes a UTF-16 LE BOM `.rdp` file (preventing non-ASCII title corruption), and launches seamlessly.
- **Optional Local `.rdp` Auto-Signing**
  - Built-in self-signed certificate wizard (`rdpsign.exe`) to eliminate Windows "Unknown Publisher" RemoteApp security prompts locally, with one-click cleanup.
- **7-Point Guest Health Check & One-Click Auto-Fix**
  - Inspects Windows edition/build, administrator elevation & UAC token filtering, RDP enablement, actual listening RDP port consistency, `TermService` status, `TSAppAllowList` policy, and scoped firewall rules — then repairs failing items in a single click.
- **4 Tunable RDP Presets + Safety Guardrails**
  - Ships with **Balanced**, **4K Ultra Sharp**, **Office Peripherals**, and **Win7 / Lightweight** presets, plus custom preset creation, duplication, restore defaults, and real-time warnings for risky redirection combinations (e.g., full drive sharing).
- **Secure Credential & Config Storage**
  - Guest passwords are encrypted per-user with **Windows DPAPI** (`CryptProtectData`) on disk and passed to `mstsc` via Win32 `CredWriteW` (never exposed on command lines).
  - App icons are externalized to standalone `.png`/`.ico` files; `store.json` is written atomically with automatic corrupt-file backup and sanitized JSON import/export.

---

## Requirements

- **Host OS**: Windows 10 / Windows 11 (x64)
- **Hypervisor**: VMware Workstation Pro / Player with `vmrun.exe` available (auto-detected, or configurable in Settings)
- **Guest VMs**: Windows 7 / 8 / 10 / 11 or Windows Server with **VMware Tools** installed and a password-protected local Administrator account

---

## Quick Start

1. Download `vmware-remoteapp.exe` from [GitHub Releases](https://github.com/xxblog/vmware-remoteapp/releases) (or build locally with `.\build.ps1`) and run it directly — no installer required.
2. On first launch, VMware RemoteApp Studio scans your local VMware inventory for Windows VMs (you can also add any `.vmx` manually via **Add VM**).
3. Select a VM in the left rail, open its **Settings** tab, and enter the Windows administrator username and password.
4. Open the **Health** tab and run **One-Click Auto-Fix** to configure RemoteApp registry policies, RDP service, and firewall rules inside the guest.
5. Open the **Discover** tab to scan the guest's Desktop & Start Menu (or manually enter any portable `.exe` path and arguments) and publish apps to your launcher.
6. Return to **Apps** (or **All Apps**) to launch immediately, pin favorites, or send auto-wake shortcuts to your Windows desktop.

---

## Command-Line Interface

Desktop shortcuts and automation scripts can invoke the executable directly:

```powershell
# Launch a published RemoteApp (wakes the VM headlessly if stopped or suspended)
.\vmware-remoteapp.exe --launch "<vm_id>" "<app_alias>"

# Launch the full remote desktop of a VM
.\vmware-remoteapp.exe --desktop "<vm_id>"

# Start silently in the system tray (used by Windows startup integration)
.\vmware-remoteapp.exe --autostart
```

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+F` | Focus the search bar |
| `Ctrl+B` | Expand / collapse the left VM rail |
| `Ctrl+I` | Show / hide the right Inspector panel |
| `Tab` | Cycle sub-views inside a VM workspace |
| `F5` | Refresh the active view (Apps / Discover / Health) |
| `Ctrl+Shift+R` | Rescan local VMware VMs and live states |
| `↑` / `↓` | Move app selection (from search bar, `↓` jumps into results) |
| `Enter` | Launch the selected app (or top search result) |
| `Ctrl+D` | Create a desktop shortcut for the selected app |
| `Ctrl+E` | Edit the selected app's name, path, or arguments |
| `Delete` | Remove the selected or checked app(s) (with confirmation) |
| `Esc` | Layered dismiss: modal → log drawer → multi-select → search query |

---

## Data Storage

All configuration, DPAPI-encrypted credentials, extracted icons, and temporary `.rdp` files stay under your user profile:

```text
%APPDATA%\VMwareRemoteAppStudio\
├── store.json          # VMs, presets, language & UI prefs (atomic writes)
├── icons\              # Extracted .png / .ico app icons & custom VM badges
└── rdp\                # Dynamically generated UTF-16 LE BOM .rdp files
```

---

## Building from Source

Prerequisites:
- [Rust](https://rustup.rs/) (`stable-x86_64-pc-windows-msvc` toolchain)
- Windows SDK (`rc.exe` is auto-located by `build.rs` to embed the multi-resolution application icon)

Build a standalone release binary (`dist\vmware-remoteapp.exe`):

```powershell
.\build.ps1
```

Or run checks and unit tests directly with Cargo:

```powershell
cargo check --all-targets
cargo test --all-targets
cargo build --release
```

---

## License

This project is licensed under the [MIT License](LICENSE).
