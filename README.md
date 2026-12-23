# Remote GPU Monitor for Windows (Rust)

基于 [`remote-gpu-monitor`](https://github.com/NevinRock/remote-gpu-monitor) 移植并重写的 **纯 Rust + 原生 Win32** Windows 系统托盘远程 NVIDIA GPU 监视器。

- **单文件 `.exe` 独立运行**：图标与高 DPI 清单全部内嵌，无需 Python、无需 WebView2、无需任何外部运行时。
- **极致轻量**：私有内存仅数 MB，事件驱动消息循环（待机 CPU ~0.00%）。
- **多服务器管理与切换**：支持配置多台服务器并在悬浮面板左上角或托盘右键菜单一键切换，按服务器缓存最近快照。
- **完整特性**：OpenSSH 短连接只读查询（Win32 Job Object 清理整个 SSH/ProxyJump 进程树）、主/备用线路自动回退、电池省电间隔、深色/浅色主题、中文/English 切换、点击 GPU 卡片展开计算进程、一键置顶、可选开机自启。

## 运行要求

- Windows 10 / 11 (x64)
- Windows 自带 OpenSSH 客户端（`ssh.exe`）
- 远程服务器具备可用 `nvidia-smi`，并在 `%USERPROFILE%\.ssh\config` 配置好免密登录的主机别名

## 构建与运行

```powershell
# 编译 Release 单文件可执行程序
cargo build --release

# 运行单元测试
cargo test
```

编译产物位于 `target\release\remote-gpu-monitor.exe`，可直接复制到任意位置双击启动：
- `remote-gpu-monitor.exe`：后台常驻系统托盘
- `remote-gpu-monitor.exe --show`：启动后立即弹出监视面板
- `remote-gpu-monitor.exe --settings`：启动后直接打开连接设置窗口

## 配置与数据

- 配置文件保存于 `%APPDATA%\remote-gpu-monitor-windows\config.json`（完全兼容旧版单服务器配置并自动迁移）。
- 快照仅保存在内存中，不落盘缓存。
- 仅在勾选 **开机自动启动** 并保存时写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`。
