# OhmyTaskbar：任务栏歌词控件

在 Windows 任务栏托盘左侧显示封面、当前歌词和歌名；鼠标移上去原地向上展开，可以控制播放、
拖动进度、喜欢、打开主界面。迷你模式按钮改为只隐藏主窗口，不再弹出原生悬浮窗。

由两部分组成，**两部分都要有才能用**：

| 部分 | 位置 | 作用 |
|---|---|---|
| 插件 | `manifest.json` `ncm.js` `link.js` `main.js` | 在网易云页面里读播放状态和歌词、执行命令 |
| 控件 | `widget/`（Rust + Tauri） | 任务栏上的窗口 |

两者经 `ws://127.0.0.1:27631` 通信，控件只接受 `orpheus://` 来源的连接。

## 使用

需要 Windows 11、WebView2（系统自带）、Rust（在 1.97 上编译通过）。

```powershell
# 1. 编译控件
cargo build --release --manifest-path plugins\src\OhmyTaskbar\widget\src-tauri\Cargo.toml

# 2. 打包插件到你的插件目录
py tools\pack_plugin.py plugins\src\OhmyTaskbar -o <插件目录> --runtime-only

# 3. 启动控件（之后照常用 BetterNCM 启动网易云）
plugins\src\OhmyTaskbar\widget\src-tauri\target\release\ohmy-widget.exe
```

控件常驻，网易云没开时自动隐藏；要开机自启，把 exe 的快捷方式放进启动文件夹即可。
日志在 `%LOCALAPPDATA%\ohmy-ncm\widget.log`。

控件上的提示：

- **未连接**：网易云在运行，但插件 15 秒没连上。多半是网易云没有经 BetterNCM 启动。
- **不兼容**：插件启动自检失败，展开后列出失败项。网易云内部名字变了，只需要改 `ncm.js`。
- **没有生效：xxx**：命令发出后 2 秒内播放状态没变化，提示 5 秒。

## 已知限制

- 只在主屏的底部任务栏显示，不支持任务栏自动隐藏。
- 只显示原文逐行歌词，没有翻译和逐字。
- 本地导入的歌曲没有歌词。
- 控件启动时网易云处于暂停，进度先显示 0:00，继续播放后恢复。

## 测试

```powershell
cargo test --manifest-path plugins\src\OhmyTaskbar\widget\src-tauri\Cargo.toml --test link_contract
node --test plugins\src\OhmyTaskbar\widget\tests\lyrics.test.mjs
```

设计与协议见 [DESIGN.md](DESIGN.md)。
