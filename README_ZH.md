<div align="center">

<img src="docs/assets/logo.png" width="112" height="112" alt="VMware RemoteApp Studio 图标" />

# VMware RemoteApp Studio

**像打开本机软件一样，直接运行 VMware 虚拟机里的任意 Windows 程序 —— 无需打开笨重的整个虚拟机桌面，也无需往虚拟机里安装任何软件。**

<sub>轻量级 <b>VMware Unity 替代方案</b> · <b>Windows 宿主机版 WinApps</b></sub>

[![Latest Release](https://img.shields.io/github/v/release/xxblog/vmware-remoteapp?style=flat-square&color=6E7BF2&label=最新版本)](https://github.com/xxblog/vmware-remoteapp/releases)
[![CI Status](https://img.shields.io/github/actions/workflow/status/xxblog/vmware-remoteapp/ci.yml?style=flat-square&label=自动构建)](https://github.com/xxblog/vmware-remoteapp/actions)
[![Platform](https://img.shields.io/badge/宿主机-Windows%2010%2F11%20x64-0078D4?style=flat-square)](https://github.com/xxblog/vmware-remoteapp/releases)
[![Guests](https://img.shields.io/badge/支持虚拟机-Win7%20--%20Win11%20%2F%20Server-34D399?style=flat-square)](#-3-步快速上手)
[![Size](https://img.shields.io/badge/免安装单文件-~2.5%20MB%20纯%20Rust-F59E0B?style=flat-square)](https://github.com/xxblog/vmware-remoteapp/releases)
[![License: MIT](https://img.shields.io/badge/开源协议-MIT-blue?style=flat-square)](LICENSE)

[English](README.md) | **简体中文**

[界面预览](#-界面预览) · [解决什么痛点](#-为什么使用-vmware-remoteapp-studio) · [核心亮点](#-核心亮点) · [3 步快速上手](#-3-步快速上手) · [常见问题](#-常见问题)

<br />

<img src="docs/assets/preview-all-apps-zh.png" alt="VMware RemoteApp Studio — 全部应用统一启动台" width="960" />

</div>

---

## 🤔 为什么使用 VMware RemoteApp Studio？

日常工作里，你可能需要在 VMware 虚拟机里装微信多开、旧版 ERP / 财务软件、公司内网客户端、Adobe / Office 或测试软件，不想把主力电脑装得乱七八糟；但每次为了用一个小软件，都要打开整个虚拟机桌面，既占屏幕、切换又麻烦。

**VMware RemoteApp Studio** 可以把 VMware Workstation / Player 里的任意 Windows 软件，直接变成宿主机上的**独立无缝窗口**——放进任务栏、发送到桌面快捷方式，或者从系统托盘一键秒开，连虚拟机本身都不用前台打开！

| 常见场景 | 传统打开 VMware 虚拟机 | 使用 VMware RemoteApp Studio |
| --- | --- | --- |
| **启动虚拟机里的软件** | 先开 VMware → 等开机进桌面 → 再找图标双击 | 启动台 / 系统托盘 / 桌面快捷方式 **一键直达** |
| **日常窗口体验** | 被困在一个嵌套的大桌面窗口里，切换割裂 | **独立原生窗口**，自由拖到多屏、融入本机任务栏 |
| **虚拟机里要装东西吗** | 很多同类方案要拷代理端、开服务、配端口 | **零虚拟机端安装**，只要装了标准 VMware Tools 即可 |
| **虚拟机处于关机/挂起** | 必须先手动开机，再查最新的局域网 IP | **后台自动静默开机**，自动拿到最新 IP 并直接弹窗启动 |
| **关掉软件后的内存占用** | 虚拟机一直在后台白白占用几 GB 内存 | 可选**单机空闲自动挂起 / 关机**，保护活跃会话与同步托盘 |
| **RemoteApp 复杂配置** | 手动改注册表、查端口、开服务、放行防火墙 | 内置 **7 项深度环境体检 + 一键自动修复** |

---

## ✨ 核心亮点

- 🪟 **像原生软件一样丝滑使用** — Windows 7、8、10、11 及 Windows Server 虚拟机里的软件直接以独立窗口运行在本机桌面，支持剪贴板互通、4K 高分屏缩放与多屏自由拖动。
- 🪶 **约 2.5 MB 免安装单文件，零虚拟机端代理** — 纯 Rust 原生编译，下载双击即用。仅通过 VMware Tools（`vmrun`）通信，不往虚拟机拷任何 exe、不常驻额外后台服务。
- ⚡ **自动唤醒快捷方式 & 升级版深色系统托盘** — 一键把虚拟机软件连同原生图标发送到 Windows 桌面，或从 0 延迟秒弹的深色托盘菜单（带软件专属图标）右键速启。托盘右下角会在库内虚拟机运行时自动亮起绿色播放三角 ▶（零子进程监听），且挂起/关机前自动静默断开目标 RDP 连接，彻底告别 `0x204` 断连弹窗。
- 💤 **单机空闲自动回收（自动挂起 / 关机）** — 可为每台虚拟机单独开启空闲回收（默认关闭，自定义 1–240 分钟与挂起/关机动作）；自动保护活跃远程窗口、同步到宿主机的托盘应用及 VMware 前台控制台，右侧检视栏实时展示倒计时并支持一键「延后」。
- 🌐 **实时中英双语切换（跟随系统 / 简体中文 / English）** — 默认自动识别 Windows 语言，在设置页点一下即可实时切换主界面、托盘菜单与唤醒浮窗语言，无需重启软件。
- 🩺 **小白友好：7 项体检 & 一键修复** — 不懂注册表和防火墙也没关系！自动检查系统版本、管理员权限、RDP 开关、监听端口、系统服务、白名单与防火墙规则，点一下**一键修复**全部自动配好。
- 🎨 **4 套开箱即用的体验预设 + 安全护栏** — 内置「均衡日常」「4K 极清」「办公外设协作」「Win7 / 极速轻量」4 套预设，支持自定义调整；打开全盘映射等高风险项时自动弹出安全提醒。
- 🔒 **本机加密与免警告签名** — 虚拟机密码经 **Windows DPAPI** 绑定当前系统用户加密保存，连接时通过原生 Win32 `CredWriteW` 注入，绝不经命令行明文暴露；另提供一键本机自签证书向导，告别“未知发布者”安全提示。

---

## 📸 界面预览

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-vm-grid-zh.png" alt="单机工作台与卡片网格视图" />
      <br />
      <b>单机工作台 & 卡片网格视图</b><br />
      <sub>按虚拟机清晰划分「应用启动台 / 添加应用 / 环境检测 / 设置」，随时一键切换完整桌面。</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-settings-zh.png" alt="全局设置、RDP 体验预设与实时中英文切换" />
      <br />
      <b>全局设置、RDP 预设与双语实时切换</b><br />
      <sub>精细调节画面与外设预设，无重启切换中英文界面，轻松开启系统托盘与开机静默自启。</sub>
    </td>
  </tr>
</table>

---

## 🚀 3 步快速上手

> [!TIP]
> **运行前提**：宿主机为 Windows 10/11（x64）并已安装 **VMware Workstation Pro / Player**；虚拟机为 Windows 7–11 / Server，已安装 **VMware Tools** 且本地管理员账号设置了密码。

1. **下载直接运行**  
   前往 [GitHub Releases](https://github.com/xxblog/vmware-remoteapp/releases) 下载单文件 `vmware-remoteapp.exe`，免安装双击即用。首次打开会自动扫描你电脑上的 VMware 虚拟机。
2. **填密码 & 一键修复环境**  
   在左侧导航栏点选一台虚拟机 → 进入「设置」填写 Windows 管理员用户名和密码并保存 → 切到「环境检测」点一下 **一键修复全部问题**，自动配好虚拟机内的 RemoteApp 环境。
3. **扫出软件 & 直接使用**  
   切到「添加应用」一键扫描虚拟机桌面与开始菜单软件（也支持手动填写绿色版 `.exe` 路径），勾选添加即可回到「全部应用」双击秒开，或右键**发送到桌面**！

---

## ❓ 常见问题

- **需要在虚拟机里安装额外客户端吗？**  
  不需要！只要虚拟机里装了 VMware 自带的 **VMware Tools**，所有扫描、配置、图标提取都走底层安全通道完成，虚拟机里不留任何第三方常驻进程。
- **支持老旧的 Windows 7 虚拟机吗？**  
  完全支持！内置脚本引擎专为 PowerShell 2.0 深度兼容，并自带「Win7 / 极速轻量」优化预设。
- **虚拟机重启后 IP 变了，或者当时是关机状态，桌面快捷方式还能用吗？**  
  完全能用！生成的桌面快捷方式通过 `--launch` 动态调度，而不是写死旧 IP。双击时如果虚拟机已关机或挂起，会自动在后台静默开机、获取最新 IP 后无缝启动软件。
- **保存的虚拟机密码安全吗？**  
  安全。密码在落盘前会通过 **Windows DPAPI** 绑定你当前 Windows 账号加密，连配置文件拷贝到别人电脑上也无法解密；启动连接时直接通过系统 `CredWriteW` 接口写入凭据，不会在命令行里出现明文。

---

## ⚙️ 进阶功能与本地源码构建

<details>
<summary><b>⌨️ 常用快捷键速查</b></summary>

| 快捷键 | 功能说明 |
| --- | --- |
| `Ctrl+F` | 聚焦当前页面搜索框 |
| `Ctrl+B` | 展开 / 折叠左侧虚拟机导航轨 |
| `Ctrl+I` | 显示 / 隐藏右侧检视栏 |
| `Tab` | 在单机工作台的 4 个子视图间轮切 |
| `F5` | 刷新当前视图（应用启动台 / 扫描软件 / 环境检测） |
| `Ctrl+Shift+R` | 全局重新扫描本机 VMware 虚拟机及实时状态 |
| `↑` / `↓` | 上下切换选中应用（在搜索框内按 `↓` 直接跳入列表） |
| `Enter` | 立即启动当前选中应用（或在搜索框中直启首项） |
| `Ctrl+D` | 为当前选中应用创建桌面快捷方式 |
| `Ctrl+E` | 编辑当前选中应用的名称、路径与启动参数 |
| `Delete` | 移除当前选中或勾选的应用（带安全确认弹窗） |
| `Esc` | 分层关闭：弹窗 → 日志抽屉 → 多选模式 → 清空搜索 |

</details>

<details>
<summary><b>💻 命令行调用接口</b></summary>

桌面快捷方式和第三方启动器（如 Raycast / Flow Launcher / PowerToys Run）可直接调用：

```powershell
# 启动指定虚拟机的指定 RemoteApp（已开机零闪烁直连，关机/挂起自动无头唤醒）
.\vmware-remoteapp.exe --launch "<vm_id>" "<app_alias>"

# 打开指定虚拟机的完整远程桌面
.\vmware-remoteapp.exe --desktop "<vm_id>"

# 开机静默启动并最小化至系统托盘
.\vmware-remoteapp.exe --autostart
```

</details>

<details>
<summary><b>📁 本地数据存储目录</b></summary>

所有配置文件、加密凭据、提取图标与临时 `.rdp` 文件均统一保存在当前用户目录下：

```text
%APPDATA%\VMware-RemoteApp-Studio\
├── bin\vmware-remoteapp.exe  # 固定启动器副本（原单文件随意移动或删除，桌面快捷方式与开机自启永不失效）
├── store.json                # 虚拟机配置、预设、语言与界面偏好（原子写盘）
└── vms\<vm_id>\
    ├── icons\                # 提取的应用 .png / .ico 图标与自定义虚拟机徽标
    └── rdp\                  # 运行期动态生成的 UTF-16 LE BOM .rdp 文件
```

</details>

<details>
<summary><b>🛠️ 从源码本地构建</b></summary>

构建环境：
- [Rust](https://rustup.rs/)（`stable-x86_64-pc-windows-msvc` 工具链）
- Windows SDK（`build.rs` 会自动查找 `rc.exe` 嵌入多分辨率图标）

```powershell
# 一键编译优化单文件 Release 版 -> dist\vmware-remoteapp.exe
.\build.ps1

# 或直接运行编译检查与单元测试
cargo check --all-targets --locked
cargo test --all-targets --locked
```

</details>

---

## 📄 开源协议

本项目基于 [MIT License](LICENSE) 开源。如果这个工具帮到了你，欢迎点一个 ⭐ Star 支持！
