pub const APPEARANCES: [&str; 2] = ["dark", "light"];

pub fn tr(lang: &str, key: &str) -> &'static str {
    let en = lang == "en";
    match key {
        "appTitle" => "Remote GPU Monitor",
        "language" => if en { "Language" } else { "语言" },
        "appearance" => if en { "Appearance" } else { "外观" },
        "theme" => if en { "Panel theme" } else { "面板主题" },
        "dark" => if en { "Dark" } else { "深色" },
        "light" => if en { "Light" } else { "浅色" },
        "connection" => if en { "Servers & Connection" } else { "服务器与连接" },
        "connectionHint" => if en {
            "Add multiple servers and switch them from the top-left of the panel. Use aliases from %USERPROFILE%\\.ssh\\config and run ssh <alias> once in a terminal first."
        } else {
            "可配置多台服务器并在面板左上角一键切换。使用 %USERPROFILE%\\.ssh\\config 中的主机别名，请先在终端运行 ssh <别名> 确认主机密钥与免密登录。"
        },
        "addServer" => if en { "+ Add" } else { "+ 添加" },
        "removeServer" => if en { "Remove" } else { "删除" },
        "manageServers" => if en { "Manage servers…" } else { "管理服务器…" },
        "displayName" => if en { "Display name" } else { "显示名称" },
        "primaryHost" => if en { "Primary SSH alias" } else { "主要 SSH 别名" },
        "fallbackHost" => if en { "Fallback SSH alias (optional)" } else { "备用 SSH 别名（可选）" },
        "sshConfigPath" => if en { "SSH config path (optional)" } else { "SSH 配置路径（可选）" },
        "sshExecutable" => if en { "SSH executable (optional)" } else { "SSH 程序路径（可选）" },
        "browse" => if en { "Browse…" } else { "浏览…" },
        "testConnection" => if en { "Test Connection" } else { "测试连接" },
        "testHint" => if en { "Runs one bounded GPU query and validates its data" } else { "执行一次限时 GPU 查询并验证返回数据" },
        "test" => if en { "Test" } else { "测试" },
        "testing" => if en { "Testing…" } else { "正在测试…" },
        "enterHost" => if en { "Enter a primary SSH alias first" } else { "请先填写主要 SSH 别名" },
        "polling" => if en { "Polling" } else { "刷新" },
        "baseInterval" => if en { "Base refresh interval" } else { "基本刷新间隔" },
        "batteryInterval" => if en { "Battery refresh interval" } else { "电池刷新间隔" },
        "powerAware" => if en { "Save battery power" } else { "省电模式" },
        "powerAwareHint" => if en { "Use the battery interval when Windows reports battery power" } else { "Windows 报告使用电池时自动切换为电池刷新间隔" },
        "windowsOptions" => if en { "Windows Options" } else { "Windows 选项" },
        "autoStart" => if en { "Start with Windows" } else { "开机自动启动" },
        "autoStartHint" => if en { "Launch automatically in the system tray at sign-in" } else { "登录 Windows 时自动在系统托盘后台运行" },
        "openGitHub" => if en { "GitHub" } else { "GitHub 仓库" },
        "vram" => if en { "VRAM" } else { "显存" },
        "free" => if en { "Free" } else { "空闲" },
        "primaryRoute" => if en { "Primary" } else { "主线路" },
        "fallbackRoute" => if en { "Fallback" } else { "备用线路" },
        "connecting" => if en { "Connecting" } else { "连接中" },
        "connected" => if en { "Connected" } else { "已连接" },
        "refreshing" => if en { "Refreshing" } else { "刷新中" },
        "stale" => if en { "Data stale" } else { "数据已过期" },
        "error" => if en { "Connection error" } else { "连接错误" },
        "paused" => if en { "Paused" } else { "已暂停" },
        "noData" => if en { "No GPU data yet" } else { "暂无 GPU 数据" },
        "noHostHint" => if en { "Open Connection settings… to configure an SSH host alias" } else { "点击「连接设置…」配置 SSH 主机别名" },
        "batteryMode" => if en { " · battery mode" } else { " · 电池模式" },
        "errorDetails" => if en { "Error details" } else { "错误详情" },
        "refreshNow" => if en { "Refresh now" } else { "立即刷新" },
        "resume" => if en { "Resume" } else { "恢复刷新" },
        "pause" => if en { "Pause" } else { "暂停刷新" },
        "refreshInterval" => if en { "Refresh interval" } else { "刷新间隔" },
        "copyStatus" => if en { "Copy GPU status" } else { "复制 GPU 状态" },
        "copied" => if en { "Copied to clipboard" } else { "已复制到剪贴板" },
        "connectionSettings" => if en { "Connection settings…" } else { "连接设置…" },
        "showPanel" => if en { "Show monitor panel" } else { "打开监视面板" },
        "exit" => if en { "Exit" } else { "退出程序" },
        "close" => if en { "Close" } else { "关闭" },
        "save" => if en { "Save & Apply" } else { "保存并应用" },
        "savedHint" => if en { "Settings saved and applied" } else { "设置已保存并生效" },
        "pinWindow" => if en { "Pin" } else { "置顶" },
        "unpinWindow" => if en { "Unpin" } else { "取消置顶" },
        "server" => if en { "Server" } else { "服务器" },
        "status" => if en { "Status" } else { "状态" },
        "route" => if en { "Route" } else { "线路" },
        "lastSample" => if en { "Last successful sample" } else { "上次成功采样" },
        "isStale" => if en { "Stale" } else { "数据过期" },
        "yes" => if en { "Yes" } else { "是" },
        "no" => if en { "No" } else { "否" },
        "utilization" => if en { "Utilization" } else { "利用率" },
        "temperature" => if en { "Temperature" } else { "温度" },
        "power" => if en { "Power" } else { "功率" },
        "noProcesses" => if en { "No visible compute processes" } else { "没有可见的计算进程" },
        "unknownUser" => if en { "unknown user" } else { "未知用户" },
        "alreadyRunning" => if en {
            "Remote GPU Monitor is already running in the system tray."
        } else {
            "Remote GPU Monitor 已在系统托盘中运行。"
        },
        "filterAllFiles" => if en { "All files" } else { "所有文件" },
        "filterExeFiles" => if en { "Executable files" } else { "可执行文件" },
        "selectSshConfig" => if en { "Select SSH config file" } else { "选择 SSH 配置文件" },
        "selectSshExe" => if en { "Select SSH executable" } else { "选择 SSH 程序" },
        "autoStartError" => if en { "Unable to update Windows startup registry entry" } else { "无法修改开机自启注册表项" },
        _ => "",
    }
}

pub fn tr_seconds(lang: &str, seconds: u32) -> String {
    if lang == "en" {
        format!("{seconds} seconds")
    } else {
        format!("{seconds} 秒")
    }
}

pub fn tr_gpu_count(lang: &str, count: usize) -> String {
    if lang == "en" {
        format!("{count} GPUs")
    } else {
        format!("{count} 张 GPU")
    }
}

pub fn tr_process_count(lang: &str, count: usize) -> String {
    if lang == "en" {
        format!("{count} processes")
    } else {
        format!("{count} 个进程")
    }
}

pub fn tr_default_server(lang: &str, index: usize) -> String {
    if lang == "en" {
        format!("Server {index}")
    } else {
        format!("服务器 {index}")
    }
}

pub fn tr_updated(lang: &str, time_str: &str, age_sec: u64, route: &str) -> String {
    let age = if age_sec < 60 {
        if lang == "en" { format!("{age_sec} sec ago") } else { format!("{age_sec} 秒前") }
    } else {
        let m = age_sec / 60;
        if lang == "en" { format!("{m} min ago") } else { format!("{m} 分钟前") }
    };
    if lang == "en" {
        format!("Last updated {time_str} · {age} · {route}")
    } else {
        format!("上次更新 {time_str} · {age} · {route}")
    }
}

pub fn tr_historical(lang: &str, state_lbl: &str) -> String {
    if lang == "en" {
        format!("{state_lbl} · Historical readings below")
    } else {
        format!("{state_lbl} · 以下为历史读数")
    }
}

pub fn tr_refresh_status(lang: &str, seconds: u32, on_battery: bool) -> String {
    let bat = if on_battery { tr(lang, "batteryMode") } else { "" };
    if lang == "en" {
        format!("Refresh every {seconds} sec{bat}")
    } else {
        format!("刷新间隔 {seconds} 秒{bat}")
    }
}

pub fn tr_test_success(lang: &str, route: &str, count: usize, name: &str) -> String {
    if lang == "en" {
        format!("Connected via {route}: {count} GPU(s), {name}")
    } else {
        format!("已通过{route}连接：{count} 张 GPU，{name}")
    }
}
