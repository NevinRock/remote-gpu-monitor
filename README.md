# Remote GPU Monitor for Windows

基于 [`remote-gpu-monitor`](https://github.com/NevinRock/remote-gpu-monitor)（GNOME Shell 扩展）移植的 **Windows 原生系统托盘监视器**。

通过本机 OpenSSH 短连接只读查询远程 NVIDIA GPU 状态（利用率、显存、温度、功率及每个 GPU 上的计算进程），支持主/备用线路自动回退、省电模式、深色/浅色主题、中文/English 切换与可选开机自启。

**零第三方 Python 依赖**（纯 Python 标准库 + Win32 API `ctypes` + `tkinter`）。

## 运行要求

- Windows 10 / 11
- Python 3.10+（包含 `tkinter`）
- Windows 自带 OpenSSH 客户端（`ssh.exe`）
- 远程服务器具备可用 `nvidia-smi`，并在 `%USERPROFILE%\.ssh\config` 配置好免密登录的主机别名（支持 `ProxyJump`）

## 启动方式

- 双击 `run.bat`：后台无控制台窗口启动，常驻系统托盘。
- 双击 `run_debug.bat`：带控制台窗口启动并直接打开监视面板（便于排查问题）。
- 命令行参数：
  - `python main.py --show`：启动后立即弹出监视面板
  - `python main.py --settings`：启动后直接打开连接设置窗口

## 使用说明

1. 首次启动且未配置主机时，会自动打开 **连接设置** 窗口。
2. 填写 `%USERPROFILE%\.ssh\config` 中的主机别名作为 **主要 SSH 别名**（可选填写备用别名）。
   - 请先在 PowerShell/终端运行一次 `ssh <别名>` 确认主机密钥与免密登录。
   - 采集器强制开启 `StrictHostKeyChecking=yes` 与 `BatchMode=yes`，不会修改你的 SSH 配置或凭据。
3. 点击 **测试** 验证连接并解析 GPU 数据，然后点击 **保存并应用**。
4. 系统托盘操作：
   - **左键点击托盘图标**：显示 / 隐藏监视面板
   - **右键点击托盘图标**：快捷菜单（打开面板、立即刷新、暂停/恢复、复制 GPU 状态、连接设置、停止监控、退出）
   - **点击某张 GPU 卡片**：展开 / 收起该卡上的计算进程（用户、PID、显存、运行时长、项目路径、命令）
   - **置顶按钮**：将监视面板固定在屏幕最前（训练期间实时查看）

## 配置与数据

- 配置文件保存于：`%APPDATA%\remote-gpu-monitor-windows\config.json`
- 快照仅保留在内存中，不落盘缓存。
- 仅在用户点击 **复制 GPU 状态** 时写入剪贴板（含完整 GPU UUID）。
- 仅在用户勾选 **开机自动启动** 并保存时写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`。

## 与原项目模块对照

| 原 GNOME 扩展 | Windows 版 |
| --- | --- |
| `lib/parser.js` | `gpu_monitor/parser.py` |
| `lib/collector.js` (`setsid` + `kill`) | `gpu_monitor/collector.py` (`CREATE_NEW_PROCESS_GROUP` + `taskkill /T /F`) |
| `lib/monitor.js` (UPower D-Bus) | `gpu_monitor/monitor.py` + `gpu_monitor/power.py` (`GetSystemPowerStatus`) |
| `lib/policy.js` | `gpu_monitor/policy.py` |
| `lib/config.js` (GSettings) | `gpu_monitor/config.py` (JSON + 可选开机自启) |
| `lib/i18n.js` | `gpu_monitor/i18n.py` |
| `extension.js` + `stylesheet.css` | `gpu_monitor/tray.py` + `gpu_monitor/popup.py` + `gpu_monitor/theme.py` |
| `prefs.js` | `gpu_monitor/settings_ui.py` |

## 运行单元测试

```powershell
python -m unittest discover -s tests -v
```
