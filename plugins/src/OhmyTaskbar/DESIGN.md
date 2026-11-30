# 任务栏歌词控件 设计说明

源码注释里的 "spec 5.x" 指本文的章节号。

## 1. 意图

网易云音乐自带的"迷你模式"悬浮窗由原生代码绘制（窗口名 `mini_player`，皮肤在签名过的 `.skin` 包里），没法换皮。本插件做一个新的播放控件**固定在 Windows 任务栏右下角**，取代它的角色，作为日常快捷控制入口。

成功的样子：只要网易云开着，任务栏托盘左边就有一块好看的小控件，显示封面、当前歌词和歌名。鼠标放上去时它原地向上长高，可以控制播放。点网易云的迷你模式按钮时，不再出现旧悬浮窗。

## 2. 目标 / 非目标 / 反目标

**目标**
- 平时：托盘左侧约 236×40 的区域，显示小封面、当前句歌词、小字「歌名 · 歌手」，无底板，融入任务栏。
- 悬停：原地向上拉伸到约 330×124 的卡片。封面放大成正方形占满左侧；右上依次是当前句（加粗）、下一句（淡色）、歌名；右下的进度条和按钮从底部淡入。鼠标离开后缩回。
- 按钮：喜欢、上一首、播放/暂停、下一首、打开主界面。进度条可拖动跳转。
- 生命周期：网易云运行且插件已连上时显示，网易云退出时隐藏。
- 迷你模式按钮改为"只隐藏主窗口"，不再弹出原生 `mini_player`。
- 颜色跟随 Windows 任务栏的深浅色。
- 空间不够时（任务栏图标区延伸到控件位置）：先缩成只剩封面的 40×40 小方块（`CoverOnly`），连这块都放不下才隐藏。`CoverOnly` 状态下悬停照样展开成完整卡片，卡片临时盖住部分图标可以接受。
- 点任务栏时，控件被任务栏压住一瞬间再浮上来的短暂闪烁可以接受，靠周期性重新置顶即可。

**非目标（v1 不做）**
- 逐字歌词、翻译歌词、罗马音。只显示原文的逐行歌词。
- 多显示器（只出现在主屏任务栏）、竖向或顶部任务栏、任务栏自动隐藏。
- 开机自启。
- 控制网易云以外的播放器。
- 不注入时的降级（例如改读系统媒体控制）。

**反目标（出现即算失败，哪怕功能能跑）**
- 抢焦点：点控件或悬停时，当前正在打字的窗口失去焦点。被激活后再把焦点还回去同样算违反，因为会打断输入法组字。
- 挡住任务栏图标，或在全屏游戏、视频上方露出来。
- 收起状态下透明区域吃掉鼠标点击（点不到下面的任务栏）。
- 网易云页面升级导致适配失效时**静默**坏掉。下面三类失效必须在控件上可见：启动自检失败；按钮命令发出后没生效（短暂提示）；网易云在运行但插件迟迟连不上。

## 3. 约束

- 网易云 3.1.43.205627，x64，CEF 91（Chromium 91.0.4472.169），Windows 11（26200）。3.1.44.205670 上也已实测。
- 由 BetterNCM-v3 注入。插件只依赖"能在页面里执行一段 JS"，不使用 BetterNCM 的其他 API。
- 页面 CSP 的 `connect-src` 允许 `ws:` / `http:`（实测），页面可以直连本机 WebSocket。
- 网易云前端会独立热更新（`web.pack` 换哈希），页面内部的名字随时可能漂移。

## 4. 方案

| 方案 | 做法 | 取舍 |
|---|---|---|
| **A（采用）** | Tauri 小程序（Rust + WebView2）负责任务栏窗口和动画；网易云里的插件经本机 WebSocket 推送状态和歌词，并执行命令 | 全部功能都能做，界面用 HTML/CSS 写；多占约 40–80MB 内存；必须用带插件的方式启动网易云 |
| B | 独立程序只读 Windows 系统媒体控制，不注入 | 不依赖注入；拿不到歌词、喜欢状态，去不掉原生悬浮窗，核心功能缺失 |
| C | C# 原生小程序 + 同一个插件 | 原生毛玻璃、略省内存；样式要用 XAML 写 |

选 A 的理由：歌词和去掉原生悬浮窗都离不开注入。

## 5. 架构

### 5.1 模块地图

两个进程、三个模块组。依赖只能朝箭头方向。

```
网易云页面（CEF）                         任务栏控件进程（Tauri）
┌───────────────────────────┐   WS     ┌───────────────────────────────────┐
│ plugin/main.js            │ ───────▶ │ src-tauri/link.rs   WS 服务端      │
│  ├ ncm.js   网易云适配层  │ ◀─────── │ src-tauri/taskbar.rs 定位/置顶/全屏│
│  └ link.js  WS 客户端     │          │ src-tauri/window_fx.rs 可见区域    │
└───────────────────────────┘          │ src-tauri/theme.rs   任务栏深浅色  │
                                       │ ui/  widget.js · lyrics.js · css   │
                                       └───────────────────────────────────┘
```

| 模块 | 职责（一句话） | 不许依赖 |
|---|---|---|
| `plugin/ncm.js` | **唯一**知道网易云内部名字的地方：找 store、读状态、订阅进度、发动作、拦截迷你模式，以及启动自检 | 不认识协议和 WebSocket |
| `plugin/link.js` | WebSocket 客户端：连接、断线重连、编解码协议消息 | 不认识网易云内部名字 |
| `plugin/main.js` | 把 ncm 的事件接到 link 上，把 link 的命令转给 ncm；节流进度 | 不直接碰 store 或 channel |
| `src-tauri/link.rs` | WS 服务端：校验 Origin 和协议版本、保留最近一份快照、在插件和 UI 之间转发 | 不碰窗口和 Win32 |
| `src-tauri/taskbar.rs` | 找主屏任务栏和托盘位置、计算控件锚点、保持置顶、检测全屏 | 不认识协议 |
| `src-tauri/window_fx.rs` | 窗口尺寸固定为展开尺寸，按模式（收起/展开）用 `SetWindowRgn` 切换可见且可点的区域；设置不抢焦点的窗口样式 | 不认识协议 |
| `src-tauri/theme.rs` | 读取任务栏深浅色（`SystemUsesLightTheme`）并监听变化 | — |
| `ui/lyrics.js` | 纯函数：按播放位置选出当前句和下一句 | 不碰 DOM |
| `ui/widget.js` | 渲染、位置插值、悬停状态机、发命令 | 不认识网易云内部名字 |

### 5.2 网易云适配层契约（3.1.43 实测）

`ncm.js` 只依赖下面这些名字，全部集中在这一个文件的顶部常量里：

| 用途 | 3.1.43 上的实现 |
|---|---|
| 找 store | 从 `#root` 的 React 容器 fiber 往下广度遍历，找 `memoizedProps.store.getState`（实测第 3 个节点命中） |
| 播放状态 | `state.playing`：`playingState`（2 = 播放中）、`resourceTrackId`、`resourceName`、`resourceArtists[].name`、`resourceCoverUrl`、`resourceDuration`（秒） |
| 歌词 | `state["async:lyric"]`：`lyricLines[] = {time 秒, lyric}`、`resourceTrackId`。`time` 已由客户端叠加用户调的偏移，直接用；`time` 不是有限数的行丢弃 |
| 取歌词 | 网易云只在显示歌词的界面打开时才拉歌词，所以插件自己派发 `dispatch({type:"async:lyric/fetchLyric", payload:{force:true}})`（订阅时与切歌后，歌词缺失才发；同一首歌的歌词由有变无时再发一次，因为旧歌的迟到响应会覆盖它） |
| 喜欢状态 | `state["async:hostResource"].likeTracksMap[trackId]` |
| 进度 | `legacyNativeCmder.appendRegisterCall("PlayProgress","audioplayer",fn)`，回调参数为 `(playId, 秒, 缓冲比例)`，约每 30ms 一次；卸载用 `removeRegisterCall` |
| 播放/暂停/上一首/下一首 | `dispatch({type:"playing/onMiniPlayerAction", payload:{actionType:"play"\|"pause"\|"prev"\|"next", from:"miniPlayer"}})`（复用原生迷你窗的命令入口） |
| 跳转 | `dispatch({type:"playing/setPlayingPosition", payload:{duration: 秒}})` |
| 喜欢 | `dispatch({type:"async:hostResource/setLike", payload:{isLike, resourceType, resource, from}})`：`resource` 取 `playing.curPlaying.track`，`from` 为 `"sysTray"`（照抄系统托盘菜单，实测有效）；只有 `resourceType` 为 `"track"` 的资源可喜欢 |
| 打开主界面 | `dispatch({type:"app/activeWindow", payload:{}})` |
| 拦截迷你模式 | 标题栏按钮、托盘菜单、快捷键走不同的 dispatch，最后都落到 `channel.call("winhelper.setNativeWindowShow", cb, ["mini_player", true, …])`。把 `channel.call` 换成访问器，吞掉这一次调用，再派发 `app/onUpdate {isMiniMode:false}`（否则"打开主界面"失效）。其他插件会反复改写 `channel.call`，所以每次赋值都检查是不是本层函数，不是就重新套上 |

**自检**：插件加载时逐项检查上表（store 找到了吗？各个 state 路径在吗？`legacyNativeCmder.appendRegisterCall`、`channel.call` 存在吗？），结果作为 `hello.adapter` 上报。任何一项失败，控件显示"不兼容"，并在悬停卡片里列出失败项。

**命令生效核对**：动作名漂移时，dva 会静默忽略 dispatch，所以 `exec` 发出命令后要核对 state 有没有在 2 秒内变化（订阅 store，第一次变化即通过）。对应关系：toggle 看播放状态，prev/next 看 `state.playing` 对象有没有换，like 看 `likeTracksMap[trackId]`，seek 看下一次进度回调的位置（暂停时没有进度回调，不核对）。没变化就发一条 `adapter` 消息（`ok:false`，`failed` 里写命令名）。控件收到后在歌词行提示 5 秒"没有生效：<命令>"，按钮照常可用；不进入"不兼容"状态，因为正常操作也可能没变化（电台第一首点上一首、只有一首歌点下一首、喜欢时没联网）。`showMain` 不核对。

### 5.3 核心类型（协议 v1）

WebSocket 文本帧，每帧一个 JSON。插件是客户端，控件是服务端。

```ts
// 插件 → 控件
type Hello    = { type: "hello"; proto: 1; adapter: { ok: boolean; failed: string[] } };
type Track    = { type: "track"; title: string; artists: string[];
                  coverUrl: string; durationSec: number; liked: boolean; playing: boolean; canLike: boolean };
type Lyrics   = { type: "lyrics"; lines: { t: number; text: string }[] };                 // 无歌词时为 []；切歌时先于 track 发出
type Progress = { type: "progress"; posSec: number };                                     // 节流到约 4Hz；暂停只看 status
type Status   = { type: "status"; playing: boolean; liked: boolean };                     // 播放/喜欢状态单独变化时发
type Adapter  = { type: "adapter"; ok: boolean; failed: string[] };                       // 命令没生效；控件只做 5 秒提示，不进快照

// 控件 → 插件
type Cmd = { type: "cmd"; op: "toggle" | "prev" | "next" | "like" | "showMain" }
         | { type: "cmd"; op: "seek"; posSec: number };
```

Rust 侧对应的类型（serde 打 `tag = "type"`）：

```rust
enum FromPlugin { Hello(Hello), Track(Track), Lyrics(Lyrics), Progress(Progress), Status(Status), Adapter(Adapter) }
enum ToPlugin   { Cmd(Cmd) }

struct Snapshot {            // link.rs 持有，UI 重载时整份重放
    hello: Option<Hello>,
    track: Option<Track>,
    lyrics: Option<Lyrics>,
    last_progress: Option<Progress>,
}

enum Fit       { Full, CoverOnly }                                  // 236 宽放得下 → Full；只放得下 40 → CoverOnly
enum Presence  { Hidden, NotConnected { fit: Fit }, Live { fit: Fit } } // taskbar.rs 轮询给出的显示判定，见 5.5
enum WidgetMode { Collapsed, Expanded }                             // 只在 Presence != Hidden 时有意义
```

### 5.4 接缝签名

**插件内**

```ts
// ncm.js
export function init(): { ok: boolean; failed: string[] };
export function snapshot(): { track: TrackData | null; lyrics: LyricLine[]; playing: boolean; liked: boolean }; // TrackData 不含 liked/playing
export function onChange(cb: (kind: "track" | "lyrics" | "status") => void): () => void; // 基于 store.subscribe 比较差异
export function onProgress(cb: (posSec: number) => void): () => void;
export function exec(cmd: Cmd, onDegraded: (s: { ok: false; failed: string[] }) => void): void; // 由 main 转成 adapter 消息
export function interceptMiniMode(): () => void;

// link.js
export function connect(url: string, handlers: { onOpen(): void; onCmd(c: Cmd): void }): { send(m: object): void; close(): void };
```

**控件内（Rust ↔ UI，Tauri 的 command 和事件）**

```rust
#[tauri::command] fn send_cmd(cmd: Cmd) -> Result<(), String>;       // UI → 插件
#[tauri::command] fn set_mode(mode: WidgetMode) -> Result<(), String>; // UI 通知收起/展开，由 Rust 改窗口区域
#[tauri::command] fn get_snapshot() -> Snapshot;                          // UI 启动或重载时调用；顺带重发 presence、theme
// 事件 Rust → UI：
//   "plugin-msg"  载荷为 FromPlugin
//   "presence"    载荷为 Presence
//   "theme"       载荷为 { light: bool }
```

```rust
// taskbar.rs
fn anchor() -> Option<Anchor>;           // None = 找不到任务栏、托盘或图标区右缘
struct Anchor { right: i32, bottom: i32, dpi_scale: f64, available_width: i32 }
// right/bottom = 收起态的右下角（物理像素），available_width = 图标区右缘到托盘左缘的宽度（UI Automation 读取）
fn primary_is_fullscreen() -> bool;      // 按 z 序找主屏上第一个普通窗口，看它是否铺满主屏；与前台窗口在哪块屏无关

// window_fx.rs
fn apply(window: &WebviewWindow, mode: WidgetMode, display: &Display) -> Result<(), FxError>; // Display = { presence, anchor }；只在主线程调用
```

### 5.5 状态归属与并发

- **唯一真相源是网易云的 store。** 插件不缓存业务状态，每次都从 store 或进度回调现读现发。
- **`link.rs` 的 tokio 任务持有 `Snapshot` 和当前连接。** 同一时刻只保留一个插件连接，新连接替换旧连接（页面重载就是这种情况）。连接断开或被替换时清空整份 `Snapshot`。对 `taskbar.rs` 只发布"是否已连接"一个布尔值。
- **`taskbar.rs` 有一个约 1 秒一次的轮询线程**（前台窗口变化时由系统事件钩子提前唤醒），计算 `anchor()`、全屏状态，以及 `cloudmusic.exe` 是否在运行，变化时通知 `window_fx` 和 UI。显示判定只有一处，就是这个任务，产出 `Presence`：
  - `anchor()` 为 None 或主屏上有全屏窗口 → `Hidden`；
  - 先按 `available_width` 算 `Fit`：放得下 236+8 → `Full`；放得下 40+8 → `CoverOnly`；都放不下 → `Hidden`；
  - 否则，插件已连接 → `Live(fit)`（`hello.adapter.ok` 为 false 时 UI 显示"不兼容"）；
  - 否则，`cloudmusic.exe` 在运行且已持续 15 秒未连上 → `NotConnected(fit)`（收起态显示"未连接"，悬停卡片提示用 BetterNCM 启动网易云）；
  - 其余情况 → `Hidden`。

  `Fit` 只决定收起态的尺寸，展开态永远是完整卡片。

  `Presence` 不是 `Hidden` 时，轮询顺带重新置顶。
- **UI 持有渲染状态**：插值后的播放位置、悬停模式。
- **悬停状态机（只在 `widget.js` 里，四个状态）**：
  - `collapsed` →（鼠标进入）→ `expanding`：`set_mode(Expanded)` 让 Rust 把窗口区域放开到整个展开尺寸，成功后再加 CSS 类 → `expanded`；失败则复位
  - `expanded` →（鼠标离开超过 150ms，拖动进度条时不算）→ `collapsing`：去掉 CSS 类，动画结束（`transitionend`，不触发时有兜底计时）后 → `collapsed`，调 `set_mode(Collapsed)`，Rust 把窗口区域收回到右下角的收起尺寸
  - `collapsing` 中鼠标再进入 → 直接回 `expanded`；`Presence` 变为 `Hidden` 或页面加载时，任何状态都复位到 `collapsed`
  - 窗口区域**只由 Rust 改**，在收到 `set_mode` 或 `Fit` 变化时改；窗口本身从不改尺寸（改尺寸会让 WebView2 跳一帧旧画面）。区域外的点击落到下层窗口（对应反目标 3）。设了区域后系统会画标题栏，故窗口用 `noRedirectionBitmap`（原因见 window_fx.rs）。

### 5.6 规则落点表

| 规则 | 唯一落点 |
|---|---|
| 网易云内部名字与自检 | `plugin/ncm.js` |
| 歌词时间（客户端已叠加偏移，原样发出）与切歌时歌词的重置 | `plugin/ncm.js` |
| 进度节流（约 4Hz） | `plugin/main.js` |
| 当前句/下一句的选择 | `ui/lyrics.js` |
| 两次进度消息之间的位置插值 | `ui/widget.js` |
| Origin 校验（只接受 `orpheus://` 来源）与协议版本校验 | `src-tauri/link.rs` |
| 控件锚点（托盘左缘往左 8px，在任务栏内垂直居中）与 `Fit` 判定（图标区右缘到托盘左缘的可用宽度） | `src-tauri/taskbar.rs` |
| 显示判定 `Presence`（锚点、全屏、连接状态、`cloudmusic.exe` 进程与 15 秒宽限） | `src-tauri/taskbar.rs` 的轮询任务 |
| 命令生效核对（2 秒内 state 是否变化） | `plugin/ncm.js` |
| 窗口区域（收起/只剩封面/展开）的切换 | `src-tauri/window_fx.rs` |
| 深浅色 | `src-tauri/theme.rs` 读取，UI 只切换 CSS 变量 |

### 5.7 错误流向

| 错误 | 发生处 | 结果 |
|---|---|---|
| 适配自检失败（store 或名字漂移） | `ncm.js` | 通过 `hello.adapter.failed` 上报；控件显示"不兼容"，卡片里列出失败项；插件不发 track/progress，但继续保持连接 |
| `exec` 时动作抛错，或核对发现命令没生效 | `ncm.js` | 打印到控制台，并发 `adapter` 消息（`ok:false`）；命令丢弃，不重试；控件提示 5 秒"没有生效" |
| WS 断开 | `link.js` / `link.rs` | 插件按指数退避重连（1s 起，上限 10s）；控件清空快照，再由 `Presence` 规则决定隐藏还是显示"未连接" |
| Origin 不符 | `link.rs` | 拒绝握手并写日志；不影响已有连接 |
| 协议版本不符 | `link.rs` | 收到 hello 后关闭连接并写日志；不影响已有连接 |
| 找不到任务栏、托盘或图标区右缘 | `taskbar.rs` | `anchor()` 返回 None，控件隐藏，下一轮再试 |
| 设置窗口区域失败 | `window_fx.rs` | 返回 `FxError`，记一次日志，窗口区域保持不变 |

Rust 侧：`LinkError`、`FxError` 是各模块自己的错误枚举，只在 Tauri command 的边界上转成字符串给 UI。日志写到 `%LOCALAPPDATA%\ohmy-ncm\widget.log`。

## 6. 视觉规格

- 收起：236×40，封面 32px、圆角 6；歌词 12.5px；歌名 10.5px、55% 不透明度；无底板，悬停时出现 8% 白色底。
- 展开：330×124、圆角 12（CSS 画），底色是 88% 不透明的纯色，不用系统毛玻璃（它会铺满整个窗口，动画期间露出一层浅色）；封面 102px、圆角 10；当前句 13.5px 加粗；下一句 11.5px、45% 不透明度；进度条高 3px、强调色 `#ff4d5e`；按钮 28px，播放键是 32px 白色圆底。
- 动画：尺寸 0.34s `cubic-bezier(.2,.85,.2,1)`；底部控件淡入延迟 0.1s 并上移 12px；下一句延迟 0.08s 出现。
- 收起状态下歌词放不下时，慢速横向滚动。
- 浅色任务栏下文字和底色反相，强调色不变。
