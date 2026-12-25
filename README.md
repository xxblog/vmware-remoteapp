<div align="center">

<img src="docs/assets/logo.png" width="112" height="112" alt="VMware RemoteApp Studio Logo" />

# VMware RemoteApp Studio

**Run any Windows app inside your VMware Workstation / Player VMs as a seamless, standalone window on your Windows desktop — no full VM screen, no guest agent to install.**

<sub>A lightweight <b>VMware Unity mode alternative</b> for <b>Windows hosts</b> — think <b>WinApps for Windows + VMware</b>, with desktop shortcuts, dark system tray, headless auto-wake & idle auto-suspend.</sub>

<br />

[![Download Latest Release](https://img.shields.io/badge/⬇️_Download_Latest_EXE-v1.0.2_Portable_(~2.6_MB)-22C55E?style=for-the-badge)](https://github.com/xxblog/vmware-remoteapp/releases/latest)
[![简体中文说明](https://img.shields.io/badge/🇨🇳_阅读简体中文完整说明-README__ZH.md-6E7BF2?style=for-the-badge)](README_ZH.md)

[![Latest Release](https://img.shields.io/github/v/release/xxblog/vmware-remoteapp?style=flat-square&color=6E7BF2&label=Release)](https://github.com/xxblog/vmware-remoteapp/releases)
[![CI Status](https://img.shields.io/github/actions/workflow/status/xxblog/vmware-remoteapp/ci.yml?style=flat-square&label=CI%20Build)](https://github.com/xxblog/vmware-remoteapp/actions)
[![Platform](https://img.shields.io/badge/Host-Windows%2010%2F11%20x64-0078D4?style=flat-square)](https://github.com/xxblog/vmware-remoteapp/releases)
[![Guests](https://img.shields.io/badge/Guests-Win7--Win11%20Pro%2FEnt%20%2F%20Server-34D399?style=flat-square)](#-can-i-use-this-30-second-checklist)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue?style=flat-square)](LICENSE)

[30s Checklist](#-can-i-use-this-30-second-checklist) · [Compare Alternatives](#-how-it-compares) · [Key Features](#-key-features) · [Quick Start](#-quick-start-in-3-steps) · [Security & Uninstall](#%EF%B8%8F-security-transparency--clean-uninstall) · [FAQ](#-faq)

</div>

> 🇨🇳 **中文用户速览**：专为 **Windows 宿主机 + VMware Workstation / Player** 打造的轻量级 **VMware Unity 融合模式替代工具**。不用打开笨重的整个虚拟机桌面，也不用往虚拟机里安装任何软件，即可把虚拟机里的**微信、QQ、办公/财务/旧版应用**直接做成宿主机**桌面快捷方式**，双击作为**无缝独立窗口**运行（关机状态自动后台开机，用完还能自动挂起省内存）。👉 **[点击查看完整简体中文说明与上手指南 (README_ZH.md)](README_ZH.md)**

<div align="center">
<img src="docs/assets/preview-all-apps-en.png" alt="VMware RemoteApp Studio — Unified All Apps Launcher" width="960" />
</div>

---

## ✅ Can I Use This? (30-Second Checklist)

Before downloading, make sure your setup matches these 4 requirements so everything works on the first try:

| Requirement | Supported | Important Note |
| --- | --- | --- |
| **Host PC** | ✅ Windows 10 / 11 (64-bit) | With **VMware Workstation Pro** or **VMware Player** installed |
| **Guest VM Edition** | ✅ Windows 7 / 8 / 10 / 11 **Pro / Enterprise / Ultimate / Server** | ❌ **Windows Home edition VMs are NOT supported** (check `Settings → System → About` inside your VM; your **host** PC can be Home or Pro) |
| **Guest Account Password** | ✅ Local Administrator account **with a password set** | ❌ Blank passwords are blocked by VMware Tools & Windows RDP |
| **Guest Software** | ✅ Standard **VMware Tools** only | 🎉 **Zero third-party guest agent** — nothing else to install inside the VM |

---

## 🆚 How It Compares

Looking for a replacement after **VMware Workstation removed Unity Mode**, or searching for a **WinApps alternative on a Windows host**?

| Scenario | Traditional VMware Window | WinApps / Cassowary | RemoteApp Tool | **VMware RemoteApp Studio** |
| --- | --- | --- | --- | --- |
| **Host OS** | Windows / Linux | Linux hosts only | Windows | ✅ **Windows 10/11 + VMware** |
| **Seamless standalone app windows** | ❌ Full nested desktop (Unity removed) | ✅ Yes | ✅ Yes | ✅ **Yes (native taskbar & multi-monitor)** |
| **Nothing installed inside the VM** | ✅ Yes | ⚠️ Manual RDP setup | ❌ Must run inside VM + .NET | ✅ **Zero guest agent (uses `vmrun` / VMware Tools)** |
| **Auto-wake stopped/suspended VM** | ❌ Manual boot first | ⚠️ Manual / Docker | ❌ Fails if VM is off | ✅ **Headless auto-wake + dynamic DHCP IP** |
| **Auto-suspend idle VM to save RAM** | ❌ Stays running forever | ❌ No | ❌ No | ✅ **Per-VM idle auto-suspend / shutdown** |
| **Desktop shortcuts & system tray** | ❌ No | ✅ Linux `.desktop` | ⚠️ Breaks when DHCP IP changes | ✅ **Auto-wake shortcuts + instant dark tray with app icons** |

---

## ✨ Key Features

- 🪟 **Seamless Native-Like Windows (VMware Unity Mode Replacement)** — Apps from Windows 7, 8, 10, 11, or Server VMs float directly on your host desktop and taskbar with clipboard sync, HiDPI scaling, and multi-monitor dragging.
- 🪶 **Single Portable ~2.6 MB EXE · Zero Guest Agent** — Written in pure Rust with zero runtime dependencies. Communicates cleanly over VMware Tools (`vmrun`) without installing or leaving any background daemon inside your VMs.
- ⚡ **Auto-Wake Desktop Shortcuts & Instant Dark System Tray** — Pin VM apps to your Windows desktop with their real icons, or launch from an instant-open dark Win32 tray menu displaying native app icons. A live **green play badge ▶** on the tray icon shows at a glance when any managed VM is running (via zero-subprocess kernel process watching), and clean RDP pre-disconnect eliminates stale `0x204` disconnect popups on suspend/shutdown.
- 💤 **Per-VM Idle Auto-Reclaim (Save RAM & CPU Automatically)** — Optionally auto-suspend or shut down each VM after `1–240` idle minutes (disabled by default). Automatically protects active RemoteApp windows, synced guest tray icons (e.g. WeChat/QQ minimized to tray), and foreground VMware console sessions — with a live countdown and 1-click **Snooze** in the inspector.
- 🩺 **7-Point Health Check & 1-Click Auto-Fix** — No need to touch Registry Editor or Windows Firewall manually. Automatically verifies OS edition, UAC elevation, RDP status, listening port, `TermService`, `TSAppAllowList`, and firewall rules, fixing them in one click.
- 🎨 **4 Tunable RDP Presets + Safety Guardrails** — Built-in **Balanced**, **4K Ultra Sharp**, **Office Peripherals**, and **Win7 / Lightweight** presets with live warnings before enabling high-privilege options like full local drive redirection.
- 🌐 **Live Bilingual UI (English / 简体中文)** — Matches your Windows language automatically and switches live in Settings without restarting (main UI, system tray, and wake window).

---

## 📸 Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-vm-grid-en.png" alt="Per-VM Workspace & Grid View" />
      <br />
      <b>Per-VM Workspace & Grid View</b><br />
      <sub>Manage Apps, Discover software, run Health Checks, or open Full Desktop (VMware / RDP).</sub>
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

1. **Download & Double-Click**  
   Grab the single-file `vmware-remoteapp.exe` from [GitHub Releases](https://github.com/xxblog/vmware-remoteapp/releases/latest) and run it directly — no installer needed. Your local VMware VMs are discovered automatically.
2. **Enter VM Password & Click Auto-Fix**  
   Select your VM in the left rail → open **Settings** to save its Windows Administrator username & password → switch to **Health** and click **One-Click Auto-Fix** to configure RemoteApp policies and firewall rules automatically.
3. **Add Apps & Launch Seamlessly**  
   Open **Discover** to scan your VM's Desktop & Start Menu (or type any portable `.exe` path) and add apps. Return to **All Apps** to double-click launch, pin favorites to the tray, or click **Send to Desktop** for auto-wake shortcuts!

---

## 🛡️ Security, Transparency & Clean Uninstall

Because this tool manages VM credentials and configures RemoteApp policies, here is **exactly** what it does:

- **100% Open Source & CI-Built Binaries**: Every release EXE is compiled automatically from this public repository by [GitHub Actions](https://github.com/xxblog/vmware-remoteapp/actions) with zero telemetry and zero network calls outside your local machine.
- **Local DPAPI Password Encryption**: Guest passwords are encrypted per-Windows-user via **Windows DPAPI** before hitting disk, and handed to `mstsc.exe` via the native Win32 `CredWriteW` API (never passed in plaintext command lines).
- **Only 3 Native Windows Settings Touched Inside the VM**: One-Click Auto-Fix only enables standard RDP (`fDenyTSConnections=0`), initializes Windows' built-in `TSAppAllowList` registry key, and adds an inbound firewall rule for your chosen RDP port. No third-party binaries or services are installed in the VM.
- **Zero-Trace Uninstall**: Disable Windows Startup in Settings (if enabled), close the app, delete `vmware-remoteapp.exe`, and remove `%APPDATA%\VMware-RemoteApp-Studio`.

---

## ❓ FAQ

- **Can I use a Windows 10/11 Home edition VM?**  
  No — Microsoft disables Remote Desktop / RemoteApp hosting on Windows Home editions. Please use Windows Pro, Enterprise, Ultimate, or Server inside the VM (your **host** PC can be Home or Pro).
- **Will the VM keep eating RAM after I close my apps?**  
  Not if you enable **Auto-reclaim VM when idle** in that VM's **Settings** tab! Set your preferred timeout (1–240 min) and action (Suspend or Shut Down), and the app will quietly reclaim the VM once all RemoteApp sessions close.
- **What if an app like WeChat or QQ is minimized to the taskbar tray?**  
  RemoteApp syncs guest tray icons directly to your host Windows notification area. As long as that synced tray app is still running, the RDP session stays active — **idle auto-reclaim will NOT suspend or disconnect it** until you actually exit the tray app.
- **What happens if my VM changes DHCP IP or is powered off when I click a desktop shortcut?**  
  Desktop shortcuts run via a stable launcher mirror (`%APPDATA%\VMware-RemoteApp-Studio\bin\vmware-remoteapp.exe --launch ...`), so they never break even if you move the downloaded EXE or the VM gets a new DHCP IP. Stopped/suspended VMs wake headlessly in the background automatically.
- **Why does Windows SmartScreen show "Windows protected your PC" on first launch?**  
  Like most free open-source indie tools, the EXE does not carry a paid commercial code-signing certificate. Click **"More info" → "Run anyway"** to launch, or verify the automated [GitHub Actions Release build](https://github.com/xxblog/vmware-remoteapp/actions) / compile locally via `.\build.ps1`.
- **Apps won't connect or something went wrong — where do I check?**  
  First run **Health → One-Click Auto-Fix** for that VM; if issues persist, click **Logs** at the bottom-right corner of the app to inspect or copy detailed error logs when opening a GitHub Issue.
- **Apps look blurry or tiny on a 4K / HiDPI display — how do I fix it?**  
  Open **Settings** → assign the built-in **4K Ultra Sharp** preset to your VM (or enable DPI scaling inside your custom preset).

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

Desktop shortcuts and third-party launchers (Raycast / Flow Launcher / PowerToys Run) can invoke the binary directly:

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
