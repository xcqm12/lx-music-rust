# LX Music 移动版 · Rust 重写 — Wiki

> 基于 React Native + Rust 的 Android 音乐播放器，fork 自 [lyswhut/lx-music-mobile](https://github.com/lyswhut/lx-music-mobile)，仓库地址：[xcqm12/lx-music-rust](https://github.com/xcqm12/lx-music-rust)。

[![Release](https://img.shields.io/github/release/xcqm12/lx-music-rust)](https://github.com/xcqm12/lx-music-rust/releases)
[![License](https://img.shields.io/github/license/xcqm12/lx-music-rust)](https://github.com/xcqm12/lx-music-rust/blob/main/LICENSE)

## 一分钟速览

| 项目 | 现状 |
| --- | --- |
| 当前版本 | `1.9.4`（versionCode `89`，与上游版本号对齐） |
| 支持平台 | Android 5.0+（minSdk 21 / targetSdk 29 / compileSdk 36） |
| 发布架构 | `arm64-v8a`、`armeabi-v7a`（另附 universal APK） |
| UI 层 | React Native 0.73.11 + TypeScript，Hermes 引擎，**旧架构**（`newArchEnabled=false`，走 `NativeModules` 桥而非 TurboModule） |
| 状态管理 | 轻量事件驱动 store：各模块 `state.ts / action.ts / hook.ts`，通过 `global.state_event`（mitt 风格事件总线）+ `useState/useEffect` 订阅，无 Redux |
| 播放器 | [lyswhut 维护的 react-native-track-player fork](https://github.com/lyswhut/react-native-track-player)（Media3/ExoPlayer），`src/plugins/player/service.ts` 注册 Remote 事件 |
| 原生模块 | 7 个 React Native `NativeModules` 包（Cache / Lyric / Utils / Crypto / UserApi / RustBridge / LXMusicCore） |
| Rust 核心（已发布） | `src/rust/` → `liblx_music_core.so`（JNI 40 个导出函数） |
| Rust 下一代 | `rust-core/` 工作区（5 个 crate）；`crates/android` 已作为 `liblx_music_android.so` 接入（原生音源 + 账号登录），播放器/歌词桥尚未接线 |
| 许可证 | Apache-2.0 + 补充协议 |

## 最重要的三件事

1. **这个仓库有两套 Rust 代码，只有一套在 APK 里。**
   - `src/rust/`（crate `lx-music-core`，~6,600 行）是实际编译进 `liblx_music_core.so`、通过 JNI 暴露给 `RustBridgeKotlin.kt` 的实现。
   - `rust-core/`（7 个 Cargo crate，~7,200 行）是下一代重写工作区，目前没有 Gradle / RN 入口引用它。

2. **日常播放、搜索、歌词仍主要运行在 JS 层。**
   应用真正的“主干”是 `react-native-track-player` + `src/utils/musicSdk/`（官方音源 JS 实现）+ `lrc-file-parser`。Rust 核心目前是以“能力模块”形态并行存在（可被原生模块调用、带完整降级），而不是替换了主干。

3. **错误上报、崩溃落盘、防重打包自毁是本 fork 的特色加固。**
   面向车机等无法抓 logcat 的场景：`CrashSaver` + `Diagnostics`（面包屑/ANR 看门狗/退出原因）+ 自动上报 GitHub Issue（SSH 中转优先、直连兜底）+ 本地 & 服务器双层签名校验。详见 [Observability](Observability) 与 [Security](Security)。

## 高层架构

```mermaid
flowchart TB
    subgraph UI["表现层 · React Native 0.73（旧架构 Bridge）"]
        Screens["screens/ · 页面与组件"]
        Store["store/ · 事件驱动 state + hook"]
    end

    subgraph Core["业务核心 · TypeScript · src/core"]
        CPlayer["core/player"]
        CSearch["core/search · songlist · leaderboard"]
        CLyric["core/lyric"]
        CUserApi["core/userApi · apiSource"]
        CSync["core/sync"]
        CInit["core/init"]
    end

    subgraph Plugins["插件层 · src/plugins"]
        PPlayer["plugins/player<br/>TrackPlayer 封装"]
        PLyric["plugins/lyric.ts"]
        PSync["plugins/sync<br/>WebSocket 同步"]
    end

    subgraph JS["JS 运行时能力"]
        SDK["utils/musicSdk<br/>kw / kg / tx / wy / mg"]
        Req["utils/request.js"]
        Lrc["lrc-file-parser"]
        RL["react-native-track-player"]
    end

    subgraph Native["Android 原生 · NativeModules"]
        N1["LyricModule · 桌面歌词悬浮窗"]
        N2["UserApiModule · QuickJS 自定义源"]
        N3["RustBridgeModule · Java QuickJS 源引擎"]
        N4["LXMusicCoreModule → RustBridgeKotlin · JNI"]
        N5["Cache / Crypto / Utils"]
        N6["AppIntegrity / CrashSaver / Diagnostics"]
    end

    subgraph Rust["Rust"]
        R1["liblx_music_core.so<br/>src/rust · 已发布"]
        R2["rust-core/ 工作区<br/>crates/android 已接入"]
    end

    Screens --> Store --> Core
    Core --> Plugins
    Core --> SDK
    Core --> Lrc
    Plugins --> RL
    Plugins --> SDK
    SDK --> Req
    Core --> N1
    Core --> N2
    N3 --> JS
    N4 --> R1
    N2 -. "预留" .-> R1
    N6 --> N4
```

> 注：`RustBridgeModule`（Java）名字里带 Rust，实际是 **Java 版 QuickJS 自定义源引擎**；真正调用 Rust `.so` 的是 `LXMusicCoreModule.kt` → `RustBridgeKotlin.kt` → JNI。详见 [Architecture](Architecture)。

## Wiki 目录

| 页面 | 内容 |
| --- | --- |
| [Architecture](Architecture) | 分层架构、启动流程、播放/搜索/歌词/更新时序、原生模块清单 |
| [Directory-Structure](Directory-Structure) | 仓库目录地图与每个目录的职责 |
| [Rust-Core](Rust-Core) | `src/rust`（已发布）与 `rust-core/`（下一代）逐模块说明、JNI 全表、构建 |
| [Music-Sources](Music-Sources) | 官方音源 JS、自定义源 QuickJS、Rust 原生源、换源匹配 |
| [Playback-and-Lyrics](Playback-and-Lyrics) | 播放状态机、TrackPlayer 配置、歌词解析与桌面歌词 |
| [Build-and-Release](Build-and-Release) | 本地构建、版本号规则、CI 工作流、发布清单与签名守卫 |
| [App-Update](App-Update) | 应用内检查更新：4 镜像并行、预览 tag、版本比较 |
| [Observability](Observability) | 错误日志、面包屑、ANR 看门狗、CrashSaver、自动上报 |
| [Security](Security) | 防重打包双层校验、SSH 中转、凭证混淆、维护者操作清单 |
| [Sync](Sync) | lx-music-sync-server 数据同步 |
| [Troubleshooting](Troubleshooting) | 用户与开发者常见问题排查 |
| [Roadmap](Roadmap) | 版本演进、上游同步策略、Rust 迁移路线 |
| [Contributing](Contributing) | 分支约定、代码规范、提交与发布流程 |

## 相关链接

- 上游原版：[lyswhut/lx-music-mobile](https://github.com/lyswhut/lx-music-mobile)
- 桌面版：[lyswhut/lx-music-desktop](https://github.com/lyswhut/lx-music-desktop)
- 数据同步服务：[lyswhut/lx-music-sync-server](https://github.com/lyswhut/lx-music-sync-server)
- 使用文档：[lyswhut.github.io/lx-music-doc](https://lyswhut.github.io/lx-music-doc/mobile/faq)
- [更新日志 CHANGELOG.md](https://github.com/xcqm12/lx-music-rust/blob/main/CHANGELOG.md)
- [GitHub Releases](https://github.com/xcqm12/lx-music-rust/releases)
