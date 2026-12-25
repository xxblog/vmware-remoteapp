<div align="center">

<img src="docs/assets/logo.png" width="112" height="112" alt="VMware RemoteApp Studio 图标" />

# VMware RemoteApp Studio

**不用打开笨重的整个虚拟机桌面，直接把 VMware 虚拟机里的微信、QQ、办公/财务/旧版软件变成宿主机桌面的独立无缝窗口 —— 免安装单文件、零虚拟机客户端、双击自动后台开机、用完自动挂起省内存。**

<sub>专为 <b>Windows 宿主机 + VMware Workstation / Player</b> 打造的轻量级 <b>VMware Unity 融合模式替代方案</b> · <b>Windows 宿主机版 WinApps</b></sub>

<br />

[![立即下载最新版](https://img.shields.io/badge/⬇️_立即下载免安装单文件-v1.0.2_绿色版_(约_2.6_MB)-22C55E?style=for-the-badge)](https://github.com/xxblog/vmware-remoteapp/releases/latest)
[![English README](https://img.shields.io/badge/🌐_English_Documentation-README.md-6E7BF2?style=for-the-badge)](README.md)

[![Latest Release](https://img.shields.io/github/v/release/xxblog/vmware-remoteapp?style=flat-square&color=6E7BF2&label=最新版本)](https://github.com/xxblog/vmware-remoteapp/releases)
[![CI Status](https://img.shields.io/github/actions/workflow/status/xxblog/vmware-remoteapp/ci.yml?style=flat-square&label=自动构建)](https://github.com/xxblog/vmware-remoteapp/actions)
[![Platform](https://img.shields.io/badge/宿主机-Windows%2010%2F11%20x64-0078D4?style=flat-square)](https://github.com/xxblog/vmware-remoteapp/releases)
[![Guests](https://img.shields.io/badge/虚拟机支持-Win7--Win11%20专业%2F企业版%20%2F%20Server-34D399?style=flat-square)](#-30-秒确认你的电脑能不能用)
[![License: MIT](https://img.shields.io/badge/开源协议-MIT-blue?style=flat-square)](LICENSE)

[能不能用](#-30-秒确认你的电脑能不能用) · [和其他方案对比](#-和其他方案有什么区别) · [核心亮点](#-核心亮点) · [3 步上手](#-3-步极简上手) · [安全与卸载](#%EF%B8%8F-安全透明与零残留卸载) · [排雷 FAQ](#-新手排雷-faq)

<br />

<img src="docs/assets/preview-all-apps-zh.png" alt="VMware RemoteApp Studio — 全部应用统一启动台" width="960" />

</div>

---

## ✅ 30 秒确认你的电脑能不能用

下载前先对照这 4 条，确保一次配置成功、不踩坑：

| 项目 | 支持要求 | 避坑提醒 |
| --- | --- | --- |
| **宿主机（主力电脑）** | ✅ Windows 10 / 11（64 位） | 已安装 **VMware Workstation Pro** 或 **VMware Player**（宿主机家庭版/专业版均可） |
| **虚拟机里的系统** | ✅ Windows 7 / 8 / 10 / 11 **专业版 / 企业版 / 旗舰版 / Server** | ❌ **虚拟机里不能是 Windows 家庭版（Home）**（在虚拟机打开「设置 → 系统 → 关于」即可查看版本） |
| **虚拟机管理员账号** | ✅ 本地管理员账户，且**已设置开机密码** | ❌ 不能是空密码（VMware Tools 与 Windows 远程连接均禁止空密码） |
| **虚拟机里要装什么** | ✅ 只需装 VMware 自带的 **VMware Tools** | 🎉 **零第三方代理客户端**，不用往虚拟机拷任何软件 |

---

## 🆚 和其他方案有什么区别？

VMware Workstation 新版本取消了 **Unity（融合模式）**，而 GitHub 上很火的 WinApps / Cassowary 都是给 **Linux 宿主机** 做的。如果你是 **Windows 宿主机 + VMware**，一眼看懂差距：

| 常见场景 | 传统打开 VMware 虚拟机 | WinApps / Cassowary | RemoteApp Tool | **VMware RemoteApp Studio** |
| --- | --- | --- | --- | --- |
| **宿主机系统** | Windows / Linux | 仅支持 Linux 宿主机 | Windows | ✅ **专为 Windows 宿主机 + VMware 打造** |
| **软件独立无缝弹窗** | ❌ 只能看整个虚拟机大桌面 | ✅ 支持 | ✅ 支持 | ✅ **独立原生窗口，融入本机任务栏与多屏** |
| **虚拟机里免装软件** | ✅ 免装 | ⚠️ 需手动配虚拟机 | ❌ 需在虚拟机内安装与运行 | ✅ **零虚拟机插件（直接复用 VMware Tools）** |
| **关机/挂起自动唤醒** | ❌ 必须先手动开机 | ⚠️ 需手动或容器 | ❌ 关机直接报错连不上 | ✅ **后台悄悄开机 + 自动识别最新局域网地址** |
| **用完自动休眠省内存** | ❌ 一直在后台吃几 GB 内存 | ❌ 不支持 | ❌ 不支持 | ✅ **单机空闲自动挂起 / 关机（防误杀）** |
| **桌面快捷方式 & 托盘** | ❌ 不支持 | ✅ Linux 菜单 | ⚠️ 虚拟机换 IP 即失效 | ✅ **真图标永不失效快捷方式 + 秒弹深色托盘** |

---

## ✨ 核心亮点

- 🪟 **VMware Unity 融合模式无缝替代** — Windows 7、8、10、11 及 Windows Server 虚拟机里的软件（微信、QQ、ERP、财务软件、旧版应用等）直接以独立窗口运行在本机桌面，支持剪贴板互通、4K 高分屏缩放与多屏自由拖动。
- 🪶 **约 2.6 MB 绿色免安装单文件，零虚拟机端插件** — 下载后双击即用，只复用 VMware 自带的 VMware Tools 通信，不往虚拟机拷任何程序、不常驻任何第三方后台服务。
- ⚡ **自动唤醒桌面快捷方式 & 升级版深色系统托盘** — 一键把虚拟机应用连同原生图标发送到 Windows 桌面，或在 **0 延迟秒弹**的深色系统托盘菜单（带软件专属小图标）里直接点开。托盘图标右下角会在库内虚拟机运行时自动亮起**绿色播放三角 ▶**，挂起或关机前自动静默断开连接，不再弹出烦人的「远程连接已断开」报错窗。
- 💤 **单机空闲自动回收（用完自动挂起 / 关机省内存）** — 可为每台虚拟机单独开启空闲自动回收（默认关闭，自定义 `1–240` 分钟与挂起/关机动作）；自动保护正在使用的远程窗口、同步到宿主机右下角的托盘软件（如挂机中的微信/QQ）以及 VMware 前台控制台，右侧栏实时显示倒计时并支持一键「延后」。
- 🩺 **小白友好：7 项环境体检 & 一键自动修复** — 完全不用自己研究注册表和防火墙！点一下自动检查系统版本、管理员权限、远程桌面开关、端口、系统服务与防火墙规则，一键配齐全部环境。
- 🎨 **4 套开箱即用的体验预设 + 安全护栏** — 内置「均衡日常」「4K 极清」「办公外设协作」「Win7 / 极速轻量」4 套预设，支持自由细调；开启全盘映射等高权限项时自动给出安全提醒。
- 🌐 **实时中英双语切换（跟随系统 / 简体中文 / English）** — 自动适配当前 Windows 语言，设置页点一下即可无重启实时切换主界面、托盘菜单与唤醒浮窗语言。

---

## 📸 界面预览

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-vm-grid-zh.png" alt="单机工作台与卡片网格视图" />
      <br />
      <b>单机工作台 & 卡片网格视图</b><br />
      <sub>按虚拟机清晰划分「应用启动台 / 添加应用 / 环境检测 / 设置」，支持 VMware / RDP 双模式打开桌面。</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-settings-zh.png" alt="全局设置、RDP 体验预设与实时中英文切换" />
      <br />
      <b>全局设置、RDP 预设与双语实时切换</b><br />
      <sub>精细调节画面与外设预设，无重启切换中英文界面，一键开启系统托盘与开机静默自启。</sub>
    </td>
  </tr>
</table>

---

## 🚀 3 步极简上手

1. **下载双击运行**  
   前往 [GitHub Releases](https://github.com/xxblog/vmware-remoteapp/releases/latest) 下载单文件 `vmware-remoteapp.exe`，免安装双击即用。首次打开会自动扫描你电脑上的 VMware 虚拟机。
2. **填密码 & 一键修复环境**  
   在左侧导航栏点选一台虚拟机 → 进入「设置」填写虚拟机 Windows 管理员用户名和密码并保存 → 切到「环境检测」点一下 **一键修复全部问题**，自动配好虚拟机内的 RemoteApp 环境。
3. **扫出软件 & 发送到桌面**  
   切到「添加应用」一键扫描虚拟机桌面与开始菜单软件（也支持手动填写绿色版 `.exe` 路径），勾选添加即可回到「全部应用」双击秒开、点亮星标加入托盘速启，或右键**发送到桌面**！

---

## 🛡️ 安全透明与零残留卸载

因为工具需要保存虚拟机密码并帮你配置虚拟机环境，这里把所有底层动作透明公开：

- **公开源码 + 自动流水线构建**：Releases 里的单文件 `.exe` 全部由 [GitHub Actions](https://github.com/xxblog/vmware-remoteapp/actions) 直接从本仓库公开源码自动编译，**无任何遥测上报、无后台联网上传**。
- **密码仅在本机加密保存**：虚拟机密码经 Windows 系统自带加密机制绑定你当前电脑账号后落盘（别人拷贝配置文件也无法解密），启动时直接安全交给系统自带远程桌面程序，不会在命令行里出现明文。
- **零第三方植入，只动 3 处系统原生开关**：「一键修复」只在虚拟机里开启 Windows 自带的远程桌面开关、登记远程应用白名单并放行对应防火墙端口，**不向虚拟机安装任何第三方软件、驱动或常驻后台服务**。
- **100% 零残留卸载**：若开启过开机自启，先在「设置」中关闭；退出软件后直接删除 `vmware-remoteapp.exe` 与 `%APPDATA%\VMware-RemoteApp-Studio` 目录即可彻底清理干净。

<details>
<summary><b>🔍 查看底层技术实现细节（面向进阶用户）</b></summary>

- 宿主机与虚拟机通信：通过 VMware 官方 `vmrun.exe` 通道直通执行临时 PowerShell 脚本（兼容 Win7 PS 2.0），执行完毕自动清理临时文件。
- 凭据加密与注入：使用 Win32 `CryptProtectData` (DPAPI) 绑定当前用户加密落盘，连接前调用原生 `CredWriteW` 写入凭据管理器。
- 虚拟机注册表与防火墙修改项：仅设置 `fDenyTSConnections=0`、初始化 `HKLM\...\TSAppAllowList\Applications`、放行防火墙 RDP 监听端口。

</details>

---

## ❓ 新手排雷 FAQ

- **虚拟机里装的是 Windows 10/11 家庭版（Home）能用吗？怎么查看我的虚拟机版本？**  
  在虚拟机里打开 `设置 → 系统 → 关于` 即可看到 Windows 规格。微软在家庭版里移除了远程应用服务端能力，因此虚拟机需使用 **专业版 / 企业版 / 旗舰版 / Server**（宿主机主力电脑不限版本，家庭版完全可以运行本软件）。
- **软件用完关掉后，虚拟机还会一直在后台吃内存吗？**  
  可以在该虚拟机的「设置」里勾选**「空闲自动回收」**，自定义空闲时间（1–240 分钟）和动作（默认挂起，可选关机）。当你退出所有远程应用后，右侧栏会显示倒计时（支持一键延后），到期后自动挂起释放内存和 CPU。
- **微信 / QQ 关掉聊天窗口、缩在宿主机右下角托盘里时，会被当成空闲挂起掉线吗？**  
  不会！只要同步到宿主机右下角托盘里的虚拟机软件（不管是 QQ、微信还是其他托盘软件）还没真正退出，连接就一直保持活跃，**绝不会误挂起**；等你右键托盘图标彻底退出后，才会开始空闲倒计时。
- **虚拟机重启后局域网 IP 变了，或者我把下载的 `.exe` 移走了，桌面快捷方式会失效吗？**  
  不会！软件会自动维护固定启动副本并采用动态唤醒调度，既不怕原 `.exe` 移动/改名，也不怕虚拟机换 IP 或处于关机/挂起状态。
- **首次打开出现 Windows 蓝色提示「Windows 已保护你的电脑」怎么办？**  
  个人免费开源软件未购买昂贵的商业代码签名证书，Windows 首次打开新编译的 `.exe` 会给出常规拦截提示。点击弹窗里的 **「更多信息」→「仍要运行」** 即可正常打开；如果你希望自行核验，可在 [GitHub Actions](https://github.com/xxblog/vmware-remoteapp/actions) 查看从公开源码自动构建的记录，或本地执行 `.\build.ps1` 自行编译。
- **遇到软件连不上或报错怎么排查？**  
  优先在对应虚拟机页面点「环境检测 → 一键修复」；如果仍有异常，点击主界面右下角 **「日志」** 按钮即可查看详细报错并一键复制，欢迎提交 GitHub Issue 反馈。
- **4K 高分屏下虚拟机里的软件画面发糊或字太小怎么办？**  
  进入「设置」或该虚拟机的「设置」，把体验预设切换为内置的 **「4K 极清」** 预设（或在自定义预设里勾选 DPI 缩放）即可立刻变清晰。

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
