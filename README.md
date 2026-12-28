# v2rayN Speed Widget

跨平台轻量桌面悬浮窗插件（Tauri v2 + Rust），用于在桌面实时显示 [v2rayN](https://github.com/2dust/v2rayN) 的代理状态：

- **实时代理速度**：代理上传 / 下载速率（支持 Xray / v2fly 与 sing-box / mihomo 内核）与实时趋势折线图
- **流量统计**：支持切换查看当前节点的 **今日 / 总计 / 本次会话** 上传与下载流量（兼容 v2rayN `guiNDB.db` 历史基线 + 实时字节增量）
- **正在连接的节点**：实时展示当前节点名称、协议徽章与连接状态，切换节点时自动同步
- **桌面悬浮窗体验**：无边框透明圆角、窗口置顶、位置锁定、紧凑胶囊 / 标准卡片一键切换、深色 / 浅色主题、不透明度调节、系统托盘与位置记忆；Windows 下使用 `WS_EX_TOOLWINDOW` 避免占用任务栏与 Alt+Tab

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

### 4. 在 Linux / WSL2 下交叉编译 Windows 安装包与 `.exe`

前置依赖：`rustup target add x86_64-pc-windows-msvc`、`cargo-xwin`、`clang`（提供 `clang-cl`）、`lld`、`llvm`、`nsis`。

```bash
# 编译绿色单文件 .exe + Windows NSIS 安装包
pnpm tauri:build:win

# 仅编译绿色单文件 .exe（跳过 NSIS 打包）
pnpm tauri:build:win:exe
```

> **代理提示**：如果终端配置了 `HTTPS_PROXY=socks5h://...`，Tauri CLI 内置下载器拉取 `nsis_tauri_utils.zip` 时不支持 `socks5h://`，可改为本地 mixed 端口的 `http://` 代理（例如 `HTTPS_PROXY=http://127.0.0.1:10828`）。

构建产物位于：
- 绿色单文件可执行程序：`src-tauri/target/x86_64-pc-windows-msvc/release/v2rayn-speed-widget.exe`
- Windows NSIS 安装程序：`src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/`
