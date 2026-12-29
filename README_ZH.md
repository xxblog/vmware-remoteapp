<div align="center">

<img src="docs/assets/logo.png" width="76" height="76" alt="VMware RemoteApp Studio" />

# VMware RemoteApp Studio

将 VMware Workstation / Player 虚拟机中的 Windows 软件以独立窗口直接运行在宿主机桌面上 —— 面向 Windows 宿主机的轻量级 VMware Unity 融合模式替代工具，免安装单文件、零虚拟机客户端。

[![Release](https://img.shields.io/github/v/release/xxblog/vmware-remoteapp?style=flat-square&color=555&label=版本)](https://github.com/xxblog/vmware-remoteapp/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/xxblog/vmware-remoteapp/ci.yml?style=flat-square&label=构建)](https://github.com/xxblog/vmware-remoteapp/actions)
[![License](https://img.shields.io/github/license/xxblog/vmware-remoteapp?style=flat-square&color=555&label=协议)](LICENSE)

[下载最新版本](https://github.com/xxblog/vmware-remoteapp/releases/latest) · [快速上手](#快速上手) · [更新日志](CHANGELOG.md) · [常见问题](#常见问题) · [English](README.md)

<br />

<img src="docs/assets/preview-all-apps-zh.png" alt="VMware RemoteApp Studio" width="920" />

</div>

---

## 简介

VMware RemoteApp Studio 可以把本机 VMware Windows 虚拟机里安装的软件（如微信、QQ、办公套件、财务或旧版工具）直接变成宿主机桌面的独立无缝窗口，无需每次打开整个虚拟机桌面，支持剪贴板互通、高分屏缩放与多屏拖动。

程序为约 2.6 MB 的纯 Rust 单文件绿色版，仅通过 VMware 自带的 VMware Tools 通道通信，不往虚拟机里安装任何第三方软件或后台服务。

## 使用前提

| 项目 | 要求 | 说明 |
| --- | --- | --- |
| **宿主机系统** | Windows 10 / 11（64 位） | 家庭版或专业版均可，已安装 VMware Workstation Pro 或 Player |
| **虚拟机系统** | Windows 7 / 8 / 10 / 11 专业版 / 企业版 / 旗舰版 / Server | 不支持 Windows 家庭版虚拟机（可在虚拟机「设置 → 系统 → 关于」中查看版本） |
| **虚拟机账号** | 本地管理员账户，且已设置开机密码 | VMware Tools 与 Windows 远程应用均不允许空密码 |
| **虚拟机组件** | 官方 VMware Tools | 无需额外安装任何代理客户端 |

## 主要功能

- **独立无缝窗口** — 在 Windows 宿主机上恢复类似 VMware Unity 融合模式的体验，虚拟机里的应用直接出现在本机任务栏并自由跨屏拖动。
- **零虚拟机端插件** — 单文件绿色版，无需在虚拟机内拷贝程序或常驻服务，软件扫描、白名单配置与图标提取均自动完成并清理临时文件。
- **自动唤醒桌面快捷方式** — 一键将虚拟机应用连同原图标发送到宿主机桌面。快捷方式通过固定启动副本调度，虚拟机处于关机或挂起状态时会自动后台静默开机并获取最新局域网地址。
- **深色系统托盘（后台 0% CPU 休眠）** — 0 延迟秒弹的右键托盘菜单，支持展示软件专属图标、快速启动收藏应用与控制虚拟机电源；关闭窗口收进托盘或最小化后自动进入 0% CPU 深度休眠。库内虚拟机运行时，托盘右下角自动显示绿色播放角标；挂起或关机前会自动静默断开对应远程连接，避免弹出断连报错窗。
- **单机空闲自动挂起 / 关机** — 支持按虚拟机单独开启空闲自动挂起或关机（1–240 分钟，默认关闭），释放闲置内存。自动保护活跃远程窗口、同步到宿主机右下角的托盘软件（如挂机中的微信/QQ）以及 VMware 前台控制台，右侧栏实时显示倒计时并支持延后。
- **7 项环境体检与一键修复** — 自动检测系统版本、管理员权限、远程桌面开关、监听端口、系统服务与防火墙规则，并提供一键修复。
- **RDP 连接预设与双语界面** — 内置「默认」「高分屏（2K/4K）」「共享磁盘与外设」「轻量（兼容 Win7）」4 套预设，支持设置页实时切换简体中文 / English，无需重启。
- **应用内安全更新** — 支持启动时 24 小时节流检查与「设置 → 关于」手动检查 GitHub Releases 新版本，强制核对 `SHA256SUMS.txt` 后原地热替换并平滑重启。

## 方案对比

| 特性 | 传统 VMware 桌面窗口 | WinApps / Cassowary | RemoteApp Tool | VMware RemoteApp Studio |
| --- | --- | --- | --- | --- |
| 宿主机系统 | Windows / Linux | 仅 Linux 宿主机 | Windows | Windows + VMware |
| 独立无缝应用窗口 | 否（新版已移除 Unity） | 是 | 是 | 是 |
| 虚拟机免装第三方软件 | 是 | 需手动配置 | 否（需在虚拟机运行） | 是 |
| 关机后台唤醒与动态 IP | 否 | 需手动或容器 | 否 | 是 |
| 用完空闲自动挂起省内存 | 否 | 否 | 否 | 是 |
| 桌面快捷方式与系统托盘 | 否 | Linux 菜单 | 换 IP 后失效 | 是 |

## 界面预览

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-vm-grid-zh.png" alt="单机工作台" />
      <br />
      <sub>单机工作台：应用列表、添加应用、环境检测与连接设置</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-settings-zh.png" alt="全局设置与预设" />
      <br />
      <sub>全局设置：语言切换、系统托盘、开机自启与 RDP 连接预设</sub>
    </td>
  </tr>
</table>

## 快速上手

1. **下载运行** — 前往 [Releases](https://github.com/xxblog/vmware-remoteapp/releases/latest) 下载单文件 `vmware-remoteapp.exe`，直接双击即可自动发现本机 VMware 虚拟机。
2. **填写账号密码并修复环境** — 在左侧选中虚拟机，于「设置」保存 Windows 管理员用户名和密码，随后切换到「环境检测」点击 **一键修复**。
3. **添加软件并启动** — 在「添加应用」扫描虚拟机软件（或手动填写 `.exe` 路径）并添加，即可在「全部应用」、系统托盘或桌面快捷方式中直接启动。

## 安全与卸载

- **公开源码与自动构建** — Releases 发布的单文件均由 [GitHub Actions](https://github.com/xxblog/vmware-remoteapp/actions) 直接从公开源码编译并附带 `SHA256SUMS.txt`，无遥测统计；仅在检查更新时访问 GitHub Releases（可在设置中关闭），且应用内更新前强制校验 `SHA256SUMS.txt`。
- **本机加密凭据** — 虚拟机密码通过 Windows 原生 DPAPI 绑定当前系统账户加密保存，连接时经 Win32 接口注入，不通过命令行暴露明文。
- **仅修改 3 处系统原生开关** — 「一键修复」只在虚拟机内开启远程桌面、登记系统自带的 RemoteApp 白名单并放行对应端口，不植入第三方程序或常驻服务。
- **干净卸载** — 若开启过开机自启，先在「设置」中关闭；退出后删除 `vmware-remoteapp.exe` 与 `%APPDATA%\VMware-RemoteApp-Studio` 即可完全清除。

<details>
<summary><strong>查看底层技术细节</strong></summary>

- 宿主机通过 VMware 官方 `vmrun.exe` 通道向客户机下发临时 PowerShell 脚本（兼容 Win7 PS 2.0），执行完成后自动删除临时文件。
- 密码经 `CryptProtectData` (DPAPI) 加密存储，连接前调用 `CredWriteW` 写入凭据管理器。
- 一键修复仅修改 `fDenyTSConnections=0`、`HKLM\...\TSAppAllowList\Applications` 及对应 TCP 端口的入站防火墙规则。

</details>

## 常见问题

**虚拟机里是 Windows 10/11 家庭版能用吗？**  
不能。微软在家庭版系统中移除了远程应用服务端功能，虚拟机需使用专业版、企业版、旗舰版或 Server（宿主机电脑不限版本）。

**微信或 QQ 关掉窗口、缩在宿主机右下角托盘里时会被误挂起吗？**  
不会。同步到宿主机右下角托盘的虚拟机应用会保持远程会话活跃，只有等你彻底退出这些托盘应用、会话真正断开后，空闲自动回收才会开始计时。

**移动了下载的 `.exe` 或虚拟机重启换了 IP，桌面快捷方式会失效吗？**  
不会。程序会自动维护固定启动副本并在每次启动时动态获取虚拟机最新局域网 IP。

**首次运行出现 Windows「已保护你的电脑」蓝色提示怎么办？**  
个人开源软件未购买商业代码签名证书，Windows 首次运行新编译的可执行文件会给出常规提示。点击弹窗中的 **更多信息 → 仍要运行** 即可，或通过 [GitHub Actions](https://github.com/xxblog/vmware-remoteapp/actions) 核对构建记录、使用 `.\build.ps1` 本地自行编译。

**4K 高分屏下应用画面模糊或偏小怎么调整？**  
在虚拟机「设置」中将连接预设切换为内置的 **高分屏（2K/4K）**，或在自定义预设里开启 DPI 缩放即可。

**遇到无法连接或报错时如何排查？**  
先对该虚拟机运行「环境检测 → 一键修复」；如仍有异常，点击主窗口右下角 **日志** 按钮即可查看或一键复制完整日志用于反馈。

---

<details>
<summary><strong>快捷键一览</strong></summary>

| 快捷键 | 功能说明 |
| --- | --- |
| `Ctrl+F` | 聚焦搜索框 |
| `Ctrl+B` | 展开 / 折叠左侧导航轨 |
| `Ctrl+I` | 显示 / 隐藏右侧栏 |
| `Tab` | 切换单机工作台子视图 |
| `F5` | 刷新当前视图（应用 / 添加 / 检测） |
| `Ctrl+Shift+R` | 全局重新扫描本机虚拟机与运行状态 |
| `↑` / `↓` | 上下切换选中项（搜索框内按 `↓` 进入列表） |
| `Enter` | 启动当前选中应用 |
| `Ctrl+D` | 创建桌面快捷方式 |
| `Ctrl+E` | 编辑选中应用名称、路径与参数 |
| `Delete` | 移除选中应用 |
| `Esc` | 依次关闭弹窗、日志抽屉、多选状态或搜索内容 |

</details>

<details>
<summary><strong>命令行接口</strong></summary>

```powershell
# 启动指定应用（关机或挂起状态自动后台无头唤醒）
.\vmware-remoteapp.exe --launch "<vm_id>" "<app_alias>"

# 打开虚拟机完整远程桌面
.\vmware-remoteapp.exe --desktop "<vm_id>"

# 开机静默启动并驻留系统托盘
.\vmware-remoteapp.exe --autostart
```

</details>

<details>
<summary><strong>本地数据目录</strong></summary>

```text
%APPDATA%\VMware-RemoteApp-Studio\
├── bin\vmware-remoteapp.exe  # 固定启动副本（保障快捷方式与开机自启不失效）
├── store.json                # 虚拟机配置、预设、语言与界面偏好（原子写盘）
└── vms\<vm_id>\
    ├── icons\                # 提取的应用 .png / .ico 图标与虚拟机自定义徽标
    └── rdp\                  # 动态生成的 UTF-16 LE BOM .rdp 文件
```

</details>

<details>
<summary><strong>从源码构建</strong></summary>

需要 [Rust](https://rustup.rs/)（`stable-x86_64-pc-windows-msvc`）与 Windows SDK（`build.rs` 自动定位 `rc.exe` 嵌入图标）。

```powershell
# 一键编译优化单文件 Release 版 -> dist\vmware-remoteapp.exe
.\build.ps1

# 或运行编译检查与单元测试
cargo check --all-targets --locked
cargo test --all-targets --locked
```

</details>

## 开源协议

[MIT](LICENSE)
