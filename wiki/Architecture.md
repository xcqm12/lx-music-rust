# 架构总览

本页描述应用**实际运行时**的架构（以 `main` 分支当前代码为准）。如果你只想记住一件事，请记住下面这个分工：

- **它仍然是一个标准的 LX Music Mobile（React Native 旧架构）应用**：UI、搜索、播放、歌词、同步主干都在 TypeScript + Android 原生模块里。
- **Rust 以"能力模块"形态存在**：`src/rust/` 编译成 `liblx_music_core.so`，由 `LXMusicCoreModule` → `RustBridgeKotlin` → JNI 调用（播放器状态机 / 歌词 / 解码）；`rust-core/crates/android` 编译成 `liblx_music_android.so`，由 `RustSourceModule` → `MusicSourceBridge` → JNI 调用（原生音源 + 音乐平台账号登录），其播放器/歌词桥尚未接线。

## 1. 技术选型（已核实）

| 维度 | 现状 | 说明 |
| --- | --- | --- |
| React Native | `0.73.11`，React `18.2.0` | `android/gradle.properties` 中 `newArchEnabled=false` |
| JS 引擎 | Hermes | `hermesEnabled=true` |
| 导航 | `react-native-navigation` 7.39.2 | 原生导航，`src/navigation` 注册，`MainActivity extends NavigationActivity` |
| 状态管理 | 自定义事件驱动 store | 每个 store 一个目录（`state.ts` / `action.ts` / `hook.ts`），通过 `global.state_event` 通知 | 
| 播放内核 | `react-native-track-player`（lyswhut fork，指向 GitHub commit） | 基于 Media3/ExoPlayer，支持缓存、audio offload、蓝牙元数据 |
| 歌词解析 | `lrc-file-parser` 2.5.0 | JS 层逐行/逐字解析；Rust 侧另有独立歌词引擎 |
| 本地存储 | `@react-native-async-storage/async-storage`、`react-native-fs`、自定义 `fs.ts` | 主题、设置、播放列表持久化 |
| 数据压缩/编码 | `pako`（zlib）、`react-native-quick-base64`、`react-native-quick-md5`、`@craftzdog/react-native-buffer` | 同步与自定义源通信 |
| 原生错误处理 | `react-native-exception-handler` | JS 全局异常弹窗 + 原生崩溃落盘 |
| 构建 | AGP 8.6.1、Gradle 8.8、Kotlin 1.9.24、CMake 3.18.1、NDK 26.1.10909125 | minSdk 21、targetSdk 29、compileSdk 36、buildTools 35.0.0 |

> 旧 README 中写的 "TurboModule (RN 0.68+)" 是早期设想；因为 `newArchEnabled=false`，实际走的是旧架构 `NativeModules` 桥。`src/utils/lxMusicCore.ts` 这份标注 "TurboModule" 的 TS 封装也没有被任何页面引用。

## 2. 分层架构图

```mermaid
flowchart TB
    subgraph RN["React Native 应用（单进程，Hermes）"]
        direction TB
        UI["screens/ · components/ · navigation/<br/>页面、弹窗、桌面歌词设置等"]
        ST["store/<br/>player · setting · theme · common · search · list · songlist ..."]
        CORE["core/<br/>player · music · search · lyric · sync · userApi · apiSource · version · init"]
        PL["plugins/<br/>player（TrackPlayer）· lyric.ts · sync/ · storage.ts"]
        UT["utils/<br/>musicSdk · request.js · errorReport.ts · errorHandle.ts<br/>integrityCheck.ts · diagnostics.ts · log.ts · rust/"]
    end

    subgraph AND["Android 原生层（Java / Kotlin）"]
        direction TB
        MN["NativeModules 包<br/>Cache · Lyric · Utils · Crypto · UserApi · RustBridge(Java QuickJS) · LXMusicCore"]
        LIFE["Application 生命周期<br/>AppIntegrity.check → CrashSaver.install → Diagnostics.install"]
        RB["RustBridgeKotlin.kt<br/>object RustBridge · 32 个 external fun"]
    end

    subgraph NATIVE_LIB["动态库"]
        SO["liblx_music_core.so<br/>src/rust · 40 个 JNI 导出"]
        M3["Media3 / ExoPlayer<br/>track-player fork"]
        QJS["QuickJS<br/>用户自定义源沙箱"]
        LRCV["LyricView 悬浮窗<br/>桌面歌词"]
    end

    UI --> ST
    UI --> CORE
    ST <--> CORE
    CORE --> PL
    CORE --> UT
    PL --> M3
    MN --> QJS
    MN --> LRCV
    MN --> RB
    RB --> SO

    UI -. "NativeModules" .-> MN
    UT -. "NativeModules" .-> MN
    LIFE -. "首启检查" .-> MN
```

## 3. Android 原生模块清单

`MainApplication.java` 注册的 RN Package（顺序即加载顺序）：

| Package | 模块名 | 职责 | 关键文件 |
| --- | --- | --- | --- |
| `CachePackage` | `CacheModule` | 清理缓存（含 AsyncTask） | `cache/CacheModule.java` |
| `LyricPackage` | `LyricModule` | 桌面歌词悬浮窗：`LyricPlayer`、`LyricView`、切歌/锁定/触摸事件 | `lyric/LyricModule.java` |
| `UtilsPackage` | `UtilsModule` | 电量优化白名单、通知权限、退出应用、设备信息等 | `utils/UtilsModule.java` |
| `CryptoPackage` | `CryptoModule` | RSA / AES 加解密（供同步、自定义源） | `crypto/CryptoModule.java` |
| `UserApiPackage` | `UserApiModule` | QuickJS 运行用户自定义源脚本，带 `Console`、`JavaScriptThread` | `userApi/UserApiModule.java` |
| `RustBridgePackage` | `RustBridgeModule` | **Java 版 QuickJS 音源引擎**（历史命名）：`initEngine / loadSource / search / getMusicInfo / getSources / removeSource / validateCode` | `RustBridgeModule.java` |
| `LXMusicPackage` | `LXMusicCoreModule` | **真正的 Rust 桥**：捕获 `Throwable` 后委派 `RustBridgeKotlin` | `LXMusicCoreModule.kt`、`RustBridgeKotlin.kt` |

此外不属于 RN Package、但由 `Application` 直接安装的 Kotlin 组件：

| 组件 | 职责 |
| --- | --- |
| `AppIntegrity` | `onCreate` 最早期本地签名校验（防重打包自毁） |
| `CrashSaver` | 链接原生崩溃处理器，把崩溃栈写入文件，下次启动并入错误日志 |
| `Diagnostics` | 面包屑环形日志、主线程 ANR 看门狗、ActivityManager 退出原因、`onTrimMemory` 处理、图片缓存清理 |

> 易混淆点：RN 里 `NativeModules.RustBridge` 来自 `RustBridgePackage`（Java QuickJS），`src/utils/rust/index.ts` 的 `rustBridge` 封装的就是它；真正调用 `.so` 的 `NativeModules.LXMusicCore` 目前没有活跃的 TS 调用方。

## 4. 启动流程

```mermaid
sequenceDiagram
    autonumber
    participant OS as Android
    participant App as MainApplication
    participant JS as React Native (Hermes)
    participant Init as core/init
    participant Nav as react-native-navigation

    OS->>App: onCreate()
    App->>App: AppIntegrity.check(this) 本地签名校验
    App->>App: CrashSaver.install(this) 崩溃落盘
    App->>App: Diagnostics.install(this) 面包屑 + ANR 看门狗
    App->>OS: super.onCreate() 初始化 ReactHost
    OS->>JS: 加载 index.js → src/app.ts
    JS->>JS: utils/errorHandle（全局 JS 异常）
    JS->>JS: bootLog / listenLaunchEvent（深链）
    JS->>JS: 并行 getFontSize() + windowSizeTools.init()
    JS->>Nav: initNavigation(callback)
    Nav->>Init: handleInit() → core/init default()
    Init->>Init: initSetting()
    Init->>Init: Promise.allSettled([initTheme, initI18n, initUserApi])
    Init->>Init: setApiSource → registerPlaybackService()
    Init->>Init: await initPlayer → dataInit → initCommonState
    Init->>Init: initSync（后台）· initErrorReport（后台）· initIntegrityCheck（45s 延迟）
    Nav->>Nav: pushHomeScreen()
    Nav->>Init: handlePushedHomeScreen()
    Init->>Init: cheatTip / 协议弹窗 / checkUpdate() / initDeeplink()
```

启动阶段的重要细节：

- `initLog()` 在 `core/init` 加载之前调用，之后的初始化错误可被记录。
- `theme / i18n / userApi` 三路并行（车机 eMMC 上可显著缩短冷启动），失败只记日志不阻断；`initPlayer` 依赖 i18n 先就绪，保持 `await`。
- `initErrorReport()` 自带 30 秒延迟，`initIntegrityCheck()` 自带 45 秒延迟，均不阻塞启动。
- 深链与检查更新只在首次进入首页且用户已同意协议时执行。

## 5. 播放链路

```mermaid
sequenceDiagram
    autonumber
    participant UI as 页面 / 通知栏 / 桌面歌词
    participant P as core/player/player.ts
    participant M as core/music
    participant SRC as 音源（apiSource → musicSdk 或 userApi）
    participant TP as plugins/player（track-player fork）
    participant ST as store/player
    participant LY as core/lyric + lrc-file-parser

    UI->>P: playList(listId, index) / togglePlay()
    P->>M: getLyricInfo / getPicPath
    P->>M: getMusicUrl(musicInfo, quality, ...)
    M->>SRC: 按 apiSource 路由（kw/kg/tx/wy/mg 或 user_api_*）
    SRC-->>M: URL（可能经过音质降级 / 换源）
    M-->>P: url
    P->>TP: setResource(musicInfo, url, nowPlayTime)
    TP->>TP: reset + add 当前 track（及 defaultUrl 占位 track）+ play
    TP-->>P: PlaybackProgressUpdated / State 事件
    P->>ST: 更新 playStatus / playInfo / progress
    ST-->>UI: 事件驱动刷新
    P->>LY: 加载 lrc 文本（译/罗马音）
    LY-->>UI: 当前行 / 当前字
    Note over P,TP: 播放出错时刷新 URL 或自动切下一曲；<br/>预加载使用 preloadNextMusic / watchList
```

播放相关模块分工：

| 模块 | 职责 |
| --- | --- |
| `src/core/player/player.ts` | 播控主入口：`playList / playListById / playNext / playPrev / play / pause / stop / togglePlay / setMusicUrl / dislikeMusic / collectMusic` |
| `src/core/player/*.ts` | `playInfo`、`playStatus`、`playedList`、`progress`、`tempPlayList`、`timeoutExit` 等状态操作 |
| `src/core/init/player/*.ts` | 启动时订阅事件并首次异步读盘：`player`、`playerEvent`、`lyric`、`preloadNextMusic`、`watchList` 等 |
| `src/plugins/player/index.ts` | `initial()`：迁移缓存 → `TrackPlayer.setupPlayer({...})` → 失败降级为 `setupPlayer()` → 同步音量/倍速/选项 |
| `src/plugins/player/utils.ts` | `setResource / setPlay / setPause / setStop / setCurrentTime / updateMetaData / onStateChange` 等 |
| `src/plugins/player/service.ts` | `registerPlaybackService()`：监听 `RemotePlay / RemotePause / RemoteNext / RemotePrevious / RemoteStop` 等媒体键与耳机事件 |
| `src/plugins/player/playList.ts` | 维护 `TrackPlayer` 队列（真实 URL track + `defaultUrl` 占位 track）与封面/蓝牙完整歌词元数据 |

更多细节见 [Playback-and-Lyrics](Playback-and-Lyrics)。

## 6. 搜索与音源链路

```mermaid
flowchart LR
    A["core/search · 页面调用"] --> B["apiSource / 音源选择"]
    B -->|"kw / kg / tx / wy / mg"| C["utils/musicSdk/<source>/musicSearch.js<br/>等 20+ 接口模块"]
    B -->|"user_api_*"| D["core/userApi + UserApiModule（QuickJS）"]
    C --> E["utils/request.js<br/>超时 / 取消 / 响应上限 / 错误文案映射"]
    D --> F["自定义源脚本<br/>（用户导入的 JS）"]
    E --> G["官方平台 HTTP API"]
    F --> H["脚本作者指定的在线接口"]
    G --> A
    H --> A
```

- `src/utils/musicSdk/` 每个源目录包含统一的对外导出（如 `musicSearch`、`leaderboard`、`songList`、`lyric`、`hotSearch`、`musicInfo` 等），由 `musicSdk/index.js` 汇总。
- 自定义源（userApi）是 LX Music 的核心特性之一：用户通过脚本提供 `musicUrl` 等能力，默认源/脚本切换逻辑在 `core/apiSource.ts` 与 `core/userApi.ts`。
- 低内存策略：搜索请求在内存紧张时会串行化并写入诊断面包屑（见 [Observability](Observability)），避免车机 2GB 设备闪退。

详见 [Music-Sources](Music-Sources)。

## 7. 歌词链路

```mermaid
flowchart LR
    A["core/music getLyricInfo"] --> B["音源歌词接口<br/>（musicSdk 或自定义源）"]
    B --> C["core/lyric.ts 解析原始 LRC<br/>（含翻译 / 罗马音 / 逐字）"]
    C --> ST["store/player musicInfo.lrc"]
    ST --> P1["页面歌词组件<br/>lrc-file-parser 逐行/逐字播放"]
    ST --> P2["桌面歌词 LyricModule<br/>悬浮窗 LyricPlayer / LyricView"]
    ST --> P3["通知栏 / 蓝牙<br/>NowPlayingTitles（可配完整歌词）"]
    R["src/rust/lyric.rs<br/>独立 Rust 歌词引擎（JNI）"] -. "未接入主流程" .-> ST
```

## 8. Rust 在架构中的真实位置

```mermaid
flowchart LR
    subgraph ACTIVE["已接线（但无活跃 TS 调用方）"]
        A1["LXMusicCoreModule.kt<br/>NativeModules.LXMusicCore"] --> A2["RustBridgeKotlin.kt<br/>object RustBridge · System.loadLibrary"]
        A2 --> A3["Java_cn_toside_music_mobile_RustBridge_*<br/>40 个 JNI 导出"]
        A3 --> A4["lx_music_core crate<br/>player · lyric · music_source · audio · sources"]
    end

    subgraph CUSTOM["自定义源界面实际使用"]
        B1["CustomSource/index.tsx"] --> B2["utils/rust/index.ts<br/>rustBridge"] --> B3["RustBridgeModule.java<br/>QuickJS 沙箱（非 Rust）"]
    end

    subgraph DEAD["未接线"]
        C1["utils/lxMusicCore.ts"] -. "无引用" .-> A1
        C2["rust-core/ 工作区<br/>5 crates · 7,207 行"] -. "无调用方" .-> A4
    end
```

| 层 | 文件 | 说明 |
| --- | --- | --- |
| RN 桥接 | `android/.../LXMusicCoreModule.kt` | 继承 `ReactContextBaseJavaModule`，方法名与 `RustBridgeKotlin` 对应，任何异常只 `reject` 不崩溃 |
| JNI 声明 | `android/.../RustBridgeKotlin.kt` | `object RustBridge`，`ensureLoaded()` 用 try/catch 包住 `System.loadLibrary("lx_music_core")`，加载失败返回默认值优雅降级 |
| JNI 实现 | `src/rust/src/jni_bridge.rs` | 40 个 `#[no_mangle] extern "C"` 函数，全部套 `catch_unwind` 宏，参数解析失败返回错误 JSON 而非 `panic` 穿透 |
| Rust 业务 | `src/rust/src/{player,music_source,lyric,audio_decoder,audio_output,js_engine,crypto_utils,http_utils}.rs` + `sources/{kw,kg,mg}.rs` | 见 [Rust-Core](Rust-Core) |

`LXMusicCoreModule` 目前只在 `MainApplication` 里被注册；TS 侧只有 `src/utils/lxMusicCore.ts` 这个未被引用的封装，`src/utils/rust/index.ts` 则指向 Java QuickJS 模块。

## 9. 原生/JS 边界上的加固点

| 机制 | 所在位置 | 触发时机 |
| --- | --- | --- |
| 本地签名校验 + 自毁 | `AppIntegrity.kt` | `Application.onCreate` 第一步（非 debug 构建） |
| 服务器二次校验 | `src/utils/integrityCheck.ts` + `src/config/integrityRelay.ts` | 启动后约 45 秒，异步、fail-open |
| 原生崩溃落盘 | `CrashSaver.kt` | 任意线程未捕获异常 |
| 面包屑 + ANR 看门狗 | `Diagnostics.kt` / `diagnostics.ts` | 启动后全程；主线程阻塞 12 秒触发 ANR 转储 |
| JS 全局异常处理 | `utils/errorHandle.ts` | JS 未捕获异常 / Promise rejection |
| 错误日志自动上报 | `utils/errorReport.ts` + `reportRelay.ts` | 写入 ERROR 日志后 15 秒合并触发，6 小时内最多一次 |

见 [Observability](Observability) 与 [Security](Security)。

## 10. 未来架构（rust-core 工作区，规划中）

```mermaid
flowchart TB
    subgraph NEW["rust-core/ 工作区（7,207 行）"]
        COMMON["crates/common<br/>模型 · 错误 · 工具"]
        PLAYER["crates/player<br/>CPAL 输出 · Symphonia 解码 · rubato 重采样 · ringbuf 环形缓冲 · 播放列表"]
        LYRIC["crates/lyric<br/>LRC / KRC / YRC / QRC 解析 · 同步 · 管理器"]
        SRC["crates/music-source<br/>kw · kg · mg · tx · wy 五源原生实现 + crypto"]
        AND["crates/android<br/>JNI 目标：com.lx.music.core.RustCoreBridge<br/>com.lx.music.player.PlayerBridge<br/>com.lx.music.musicsource.MusicSourceBridge<br/>com.lx.music.lyric.LyricBridge"]
    end
    AND --> PLAYER
    AND --> LYRIC
    AND --> SRC
    PLAYER --> COMMON
    LYRIC --> COMMON
    SRC --> COMMON
    NEW -. "规划：替换 JS musicSdk / track-player / lrc-file-parser" .-> APP["当前 RN 应用"]
```

迁移路线与差距见 [Rust-Core](Rust-Core) 与 [Roadmap](Roadmap)。
