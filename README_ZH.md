# VMware RemoteApp Studio

[English](README.md) | [简体中文](README_ZH.md)

**宿主机单文件、零虚拟机客户端的 VMware RemoteApp 管理与启动中心（纯 Rust 原生编译，免安装即用）。**

基于 VMware Tools 底层通道（`vmrun`），**无需在虚拟机内安装任何代理程序、后台服务或额外工具**。支持 Windows 7 至 Windows 11 / Windows Server 虚拟机自动发现、7 项环境深度体检与一键修复、软件扫描与原生图标提取、自动无头唤醒、DPAPI 加密凭据存储，并可通过主工作台、系统托盘或桌面快捷方式一键无缝启动 RemoteApp。

---

## 核心特性

- **零虚拟机端安装 & 全版本 Windows 兼容（Win7 – Win11 / Server）**
  - 仅依赖 VMware Tools（`vmrun`）与内置 PowerShell 2.0 兼容脚本引擎，无需向虚拟机拷贝 exe 或开放额外端口。
- **Command 曜石深色工作台**
  - 可折叠左侧虚拟机导航轨（`64px ⇄ 212px`），实时展示四态运行状态（运行中 / 已挂起 / 已关机 / VMX 缺失），支持自定义虚拟机徽标（文字、配色或本地图片）。
  - 跨虚拟机统一**全部应用**命令启动中心：极速搜索、**全部 / 置顶收藏 / 最近启动**筛选、**列表 / 网格**双视图、多选批量操作与键盘流控制。
  - 智能语境**检视栏**（宽屏右侧常驻、窄屏抽屉覆盖），随时查看详情、切换连接预设并执行常用电源与应用操作。
  - 底部状态栏 + 可拖拽调高的操作日志抽屉（支持一键复制排障）。
- **实时中英双语切换（跟随系统 / 简体中文 / English）**
  - 默认自动跟随 Windows 系统显示语言，可在全局设置中一键无重启实时切换界面、系统托盘菜单与唤醒浮窗语言。
- **原生深色系统托盘与开机静默自启**
  - 自绘深色 Win32 托盘菜单：置顶/最近快捷启动、按虚拟机分组的子菜单、完整电源控制（后台无头启动 / 窗口启动 / 恢复运行 / 挂起 / 安全关机）与一键“挂起全部运行中主机”。
  - 支持开机静默驻留托盘（`--autostart`）及单实例防多开唤醒。
- **动态自动唤醒桌面快捷方式**
  - 一键生成带原生图标的桌面 `.lnk` 快捷方式（自动兼容 OneDrive 重定向桌面路径）。
  - 双击图标时，若虚拟机已在线则零闪烁直连 `mstsc`；若关机或挂起，自动弹出极简唤醒浮窗完成无头开机、获取最新 DHCP IP、生成 UTF-16 LE BOM `.rdp` 文件（根治中文应用名乱码）并无缝启动。
- **可选本机 `.rdp` 自动签名**
  - 内置本机自签证书向导（调用 `rdpsign.exe`），一键消除 RemoteApp 启动时的“未知发布者”安全警告，并支持随时一键清理卸载。
- **7 项环境深度体检与一键修复**
  - 自动检测 Windows 版本（精准区分 Win11 Build）、管理员提权与 UAC 令牌策略、RDP 开关、实际监听端口一致性、`TermService` 服务、`TSAppAllowList` 白名单以及作用域准确的防火墙入站规则，支持一键修复。
- **4 套可调 RDP 预设 + 安全护栏**
  - 内置「均衡日常」「4K 极清」「全外设透传」「Win7 / 极速轻量」4 套预设，支持新建/复制/重命名/恢复默认，并对高风险配置（如全盘映射）提供实时风险提醒与快捷收敛。
- **安全加密与可靠持久化**
  - 管理员密码经 **Windows DPAPI**（`CryptProtectData`）绑定当前用户加密落盘，启动连接时通过 Win32 `CredWriteW` 写入凭据，绝不在命令行明文暴露。
  - 应用图标拆离为独立 `.png`/`.ico` 文件，配置文件采用原子替换写盘与损坏自动备份，并支持脱敏 JSON 导入/导出。

---

## 运行要求

- **宿主机**：Windows 10 / Windows 11（x64）
- **虚拟化软件**：VMware Workstation Pro / Player（自动检测 `vmrun.exe`，也支持在设置中手动指定）
- **虚拟机**：Windows 7 / 8 / 10 / 11 或 Windows Server，需安装 **VMware Tools** 并为本地管理员账号设置密码

---

## 快速上手

1. 从 [GitHub Releases](https://github.com/xxblog/vmware-remoteapp/releases) 下载 `vmware-remoteapp.exe`（或使用 `.\build.ps1` 本地构建），免安装直接运行。
2. 首次打开会自动发现本机 VMware 虚拟机库（也可在「添加虚拟机」手动选取 `.vmx` 文件）。
3. 在左侧导航轨选中一台虚拟机，进入「设置」填写 Windows 管理员用户名与密码并保存。
4. 切换到「环境检测」点击**一键修复全部问题**，自动完成虚拟机内部 RemoteApp 注册表、服务与防火墙配置。
5. 切换到「添加应用」扫描虚拟机桌面与开始菜单软件（或手动填写绿色版 `.exe` 路径与参数）并发布到启动台。
6. 回到「应用启动台」或「全部应用」即可双击/回车秒开，收藏置顶或一键发送到 Windows 桌面。

---

## 命令行接口

桌面快捷方式及外部自动化脚本可直接调用以下参数：

```powershell
# 启动指定虚拟机的指定 RemoteApp（已开机零闪烁直连，关机/挂起自动无头唤醒）
.\vmware-remoteapp.exe --launch "<vm_id>" "<app_alias>"

# 打开指定虚拟机的完整远程桌面
.\vmware-remoteapp.exe --desktop "<vm_id>"

# 开机静默启动并最小化至系统托盘
.\vmware-remoteapp.exe --autostart
```

---

## 常用快捷键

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

---

## 数据存储目录

全部配置、加密凭据、提取图标与临时 `.rdp` 文件均保存在当前用户目录下：

```text
%APPDATA%\VMwareRemoteAppStudio\
├── store.json          # 虚拟机配置、预设、语言与界面偏好（原子写盘）
├── icons\              # 提取的应用 .png / .ico 图标与自定义虚拟机徽标
└── rdp\                # 运行期动态生成的 UTF-16 LE BOM .rdp 文件
```

---

## 本地构建

环境依赖：
- [Rust](https://rustup.rs/)（`stable-x86_64-pc-windows-msvc` 工具链）
- Windows SDK（`build.rs` 自动查找 `rc.exe` 以嵌入多分辨率应用图标）

一键构建单文件发布版（产物输出至 `dist\vmware-remoteapp.exe`）：

```powershell
.\build.ps1
```

或直接使用 Cargo 运行检查、测试与编译：

```powershell
cargo check --all-targets
cargo test --all-targets
cargo build --release
```

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。
