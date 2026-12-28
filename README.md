# v2rayN Speed Widget

跨平台轻量桌面悬浮窗插件（Tauri v2 + Rust），用于在桌面实时显示 [v2rayN](https://github.com/2dust/v2rayN) 的代理状态：

- **实时双通道速度**：区分 **Proxy（代理）** 与 **Direct（直连）** 两条通道的上传 / 下载实时速率，配双色迷你趋势折线图（Xray/v2fly 原生双通道分离；sing-box/mihomo Clash `/traffic` 展示代理/混合速率并明确标注直连不支持）
- **分类流量统计**：分别统计 **Proxy / Direct / Total（总流量）** 的下行、上行与双向小计，支持切换 **Today / Total / Session（今日 / 累计 / 会话）**
- **正在连接的节点**：实时展示当前节点名称、协议徽章与连接状态，切换节点时自动同步
- **默认英文，支持中文切换**：悬浮窗界面与系统托盘菜单默认 English，可在设置中一键切换为中文
- **绿色免安装单文件运行**：Windows 默认构建为独立的绿色便携 `.exe`（依赖 Windows 10/11 系统自带 WebView2 与 `winsqlite3.dll`，无需安装步骤，双击即用）
- **桌面悬浮窗体验**：无边框透明圆角、窗口置顶、位置锁定、紧凑双通道条 / 标准卡片一键切换、深色 / 浅色主题、不透明度调节、系统托盘与位置记忆；Windows 下使用 `WS_EX_TOOLWINDOW` 避免占用任务栏与 Alt+Tab

## 数据采集原理（方案 A：零侵入旁路采集）

无需修改官方 v2rayN 源码，开箱即用：

1. 自动发现 v2rayN 数据目录（支持便携版同级目录、Windows `%LocalAppData%\v2rayN`、Linux `~/.local/share/v2rayN`、macOS `~/Library/Application Support/v2rayN`，也支持 `V2RAYN_DATA_DIR` 环境变量或在悬浮窗设置中手动指定）。
2. 监听 `guiConfigs/guiNConfig.json` 与 `binConfigs/config.json`（TUN 模式下优先 `configPre.json`），实时感知节点切换与内核监控口。
3. 以只读模式查询 `guiConfigs/guiNDB.db` 获取节点信息与 `ServerStatItem` 历史流量基线（动态调用系统自带 SQLite：`winsqlite3.dll` / `libsqlite3.so` / `libsqlite3.dylib`，零额外 C 编译依赖）。
4. 直连本地代理内核监控口：
   - **Xray / v2fly**：轮询 `http://127.0.0.1:<StatePort>/debug/vars`
   - **sing-box / mihomo**：订阅 `ws://127.0.0.1:<StatePort2>/traffic`

> **提示**：若使用 Xray 内核，请确保 v2rayN 设置中已开启「显示实时网速」或「启用流量统计」，否则 Xray 不会监听本地 metrics 端口。

## 开发与构建

### 1. 安装前端依赖

```bash
pnpm install
```

### 2. 本地开发预览（当前平台）

```bash
pnpm tauri dev
```

### 3. 运行测试与检查

```bash
pnpm build
cd src-tauri && cargo test
```

### 4. 在 Linux / WSL2 下交叉编译 Windows 绿色单文件 `.exe`

前置依赖：`rustup target add x86_64-pc-windows-msvc`、`cargo-xwin`、`clang`（提供 `clang-cl`）、`lld`、`llvm`（若需额外打包 NSIS 安装程序，再安装 `nsis`）。

```bash
# 默认：仅构建绿色免安装单文件 .exe（无需安装，拷贝即可运行）
pnpm tauri:build:win

# 可选：同时打包 Windows NSIS 安装程序
pnpm tauri:build:win:nsis
```

> **代理提示**：仅运行可选的 `tauri:build:win:nsis` 时，如果终端配置了 `HTTPS_PROXY=socks5h://...`，Tauri CLI 内置下载器拉取 `nsis_tauri_utils.zip` 不支持 `socks5h://`，可改为本地 mixed 端口的 `http://` 代理（例如 `HTTPS_PROXY=http://127.0.0.1:10828`）。默认单 `.exe` 构建完全离线，不受影响。

构建产物位于：
- 绿色免安装单文件 `.exe`：`src-tauri/target/x86_64-pc-windows-msvc/release/v2rayn-speed-widget.exe`
- 可选 Windows NSIS 安装程序：`src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/`
