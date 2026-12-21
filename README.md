<p align="center"><a href="https://github.com/xcqm12/lx-music-rust"><img width="200" src="doc/images/icon.png" alt="lx-music logo"></a></p>

<h1 align="center">LX Music 移动版 - Rust 重写</h1>

<p align="center">
  <a href="https://github.com/xcqm12/lx-music-rust/releases"><img src="https://img.shields.io/github/release/xcqm12/lx-music-rust" alt="Release version"></a>
  <a href="https://github.com/xcqm12/lx-music-rust/actions/workflows/release.yml"><img src="https://github.com/xcqm12/lx-music-rust/workflows/Build/badge.svg" alt="Build status"></a>
  <a href="https://github.com/xcqm12/lx-music-rust/actions/workflows/beta-pack.yml"><img src="https://github.com/xcqm12/lx-music-rust/workflows/Build%20Beta/badge.svg" alt="Build status"></a>
  <!-- <a href="https://github.com/xcqm12/lx-music-rust/releases"><img src="https://img.shields.io/github/downloads/xcqm12/lx-music-rust/latest/total" alt="Downloads"></a> -->
  <a href="https://github.com/xcqm12/lx-music-rust/blob/main/LICENSE"><img src="https://img.shields.io/github/license/xcqm12/lx-music-rust" alt="License"></a>
</p>

<p align="center">基于 React Native（JS 主干）+ Rust 原生核心（liblx_music_core.so）的车机友好版 LX Music 移动版</p>

> **完整文档与架构可视化见 [Wiki 文档目录](wiki/Home.md)**（`wiki/` 目录，含架构、Rust 核心、音源、播放/歌词、构建发布、更新、可观测性、安全、同步、故障排查、路线图）。

## 说明

该项目是 [LX Music 移动版](https://github.com/lyswhut/lx-music-mobile) 的 fork，版本号与上游对齐（当前 `1.9.4`，`versionCode` 以 `package.json` 为准）。定位不是推倒重写，而是：

- **保留**上游 React Native UI 与 JS 主干（搜索/音源/播放/歌词/同步均可用）；
- **叠加**面向车机（低内存、无 logcat、Android 5/6）的稳定性、可观测性与防重打包加固；
- **并行**维护 Rust 核心：`src/rust`（crate `lx-music-core`，打包进 APK 为 `liblx_music_core.so`，JNI 提供播放器状态机、歌词引擎、音频解码与原生音源实现）与 `rust-core/`（下一代重写工作区，其 `crates/android` 已打包为 `liblx_music_android.so`，承担**原生音源**与**音乐平台账号登录**）。

### 技术栈

| 层级 | 技术 |
| --- | --- |
| UI | React Native `0.73.11`（**旧架构** `newArchEnabled=false`，桥接为 `NativeModules`）+ React `18.2.0` + TypeScript |
| JS 引擎 | Hermes（`hermesEnabled=true`） |
| 状态 | 无 Redux；自定义事件驱动 store（`global.state_event` + `useState`/`useEffect`） |
| 导航 | `react-native-navigation` `7.39.2` |
| 播放 | `react-native-track-player`（lyswhut fork，Media3/ExoPlayer） |
| 歌词 | `lrc-file-parser` `2.5.0` |
| 原生桥接 | Kotlin/Java `ReactPackage`（`Cache` / `Lyric` / `Utils` / `Crypto` / `UserApi` / `RustBridge` / `LXMusic`（含 `RustSource`、`CredentialStore`）） |
| 原生核心 | Rust `src/rust` → `liblx_music_core.so`（`cn.toside.music.mobile.RustBridge` JNI，40 个导出）；Rust `rust-core/crates/android` → `liblx_music_android.so`（`com.lx.music.musicsource.MusicSourceBridge` JNI，原生音源 + 账号登录） |
| 构建 | Gradle `8.8` + AGP `8.6.1` + Kotlin `1.9.24` + CMake `3.18.1` + NDK `26.1.10909125` |

已支持的平台：

- Android 5.0+（`minSdk 21`，`targetSdk 29`，`compileSdk 36`）
- 发布架构：`arm64-v8a` + `armeabi-v7a`（另提供 `universal` APK）

***注：目前没有计划支持 iOS 和 HarmonyOS NEXT**。*<br>
*原始项目地址：<https://github.com/lyswhut/lx-music-mobile>*<br>
*桌面版项目地址：<https://github.com/lyswhut/lx-music-desktop>*<br>

软件变化请查看[更新日志](https://github.com/xcqm12/lx-music-rust/blob/main/CHANGELOG.md)。

软件下载请查看 [GitHub Releases](https://github.com/xcqm12/lx-music-rust/releases)。

使用常见问题请参阅[移动版常见问题](https://lyswhut.github.io/lx-music-doc/mobile/faq)与本仓库 Wiki 的[故障排查](wiki/Troubleshooting.md)。

为了提高使用门槛，本软件内的默认设置、UI 操作不以新手友好为目标，所以使用前建议先根据你的喜好浏览调整一遍软件设置，阅读一遍[音乐播放列表机制](https://lyswhut.github.io/lx-music-doc/mobile/faq/playlist)。

### 更新说明

#### 相对上游的 fork 变更

- **可观测性（车机无法抓 logcat）**：JS 错误 / Hermes 未处理拒绝降噪分流、原生崩溃落盘（`CrashSaver`）、面包屑（`Diagnostics`）、主线程 ANR 看门狗、API 30+ 退出原因、低内存回调；启动时合并进 `error.log` 并按策略自动上报 GitHub Issues（HTTPS(443) 中转 → SSH 中转 → 直连 GitHub API）
- **防重打包自毁**：本地签名指纹校验（`AppIntegrity`，构建期写入 `SIGNING_CERT_SHA256`）+ 服务器端二次校验（`integrityCheck`，启动后 45s 上报运行时指纹）；全程 **fail-open**
- **应用内更新**：4 个镜像并行拉取 `publish/version.json`（raw `main` + jsDelivr `@main` 三节点），以 `versionCode` 判定新旧，20s 兜底超时，忽略无 `versionCode` 的旧清单
- **稳定性修复**：歌单/联想词搜索闪退（`removeClippedSubviews`）、低内存串行搜索、`queue_exhausted` 与同步常态错误降噪、无损预检 HEAD 不限体积、队列/同步未处理拒绝治理（#19、#25、#26、#27 等）
- **Rust 核心**：`src/rust` 提供 JNI 播放器/歌词/音频/音源模块，原生库缺失或 panic 时不闪退（`catch_unwind` + 降级）；`rust-core/crates/android` 已打入 APK 为 `liblx_music_android.so`
- **原生音源与账号登录**：音源可选 `native`，由 `liblx_music_android.so` 承担 kw / kg / tx / wy / mg 五源的搜索、取 URL、歌词与封面（音质档位统一 `128k…flac24bit`）；设置 → 其他 → 音乐源账号 支持 QQ音乐 / 网易云 / 酷狗 扫码登录与酷我 Cookie 导入，凭据用 Android Keystore 内不可导出的 AES-256-GCM 密钥加密落盘，启动后自动注入并保活
- **文本渲染稳定性**：`SafeText` 组件 + ESLint `react-native/no-raw-text`，杜绝 `<Text>` 校验崩溃

#### 架构总览

```mermaid
flowchart TB
    subgraph UI["React Native JS 层（主干）"]
        SCREENS["screens / components"]
        STORE["store（事件驱动 state_event）"]
        CORE["core（init · player · lyric · sync · version · userApi）"]
        PLUG["plugins（player · lyric · sync）"]
        SDK["utils/musicSdk（kw · kg · tx · wy · mg）"]
        HARD["utils（log · errorHandle · errorReport · diagnostics · integrityCheck · version）"]
    end

    subgraph NATIVE["Android 原生层（NativeModules，旧架构）"]
        NM["Cache / Lyric / Utils / Crypto / UserApi / LXMusic 模块"]
        RBJ["RustBridge（Java QuickJS 自定义源引擎）"]
        GUARD["AppIntegrity · CrashSaver · Diagnostics（Application.onCreate）"]
    end

    subgraph RUST["src/rust → liblx_music_core.so"]
        RBR["RustBridgeKotlin（JNI）"]
        RMOD["player（状态机）· lyric · audio（Symphonia）· sources（原生 kw/kg/mg）· js_engine（rquickjs，默认未启用）"]
    end

    EXT["lx-music-sync-server · 自建上报/校验中转 · GitHub Issues/Releases"]

    SCREENS --> STORE --> CORE --> PLUG --> SDK
    CORE --> HARD
    PLUG --> NM
    SDK --> NM
    NM --> RBJ
    NM --> RBR --> RMOD
    GUARD -.-> HARD
    CORE -. WebSocket / HTTPS .-> EXT
    HARD -. WebSocket / HTTPS / SSH .-> EXT
```

#### 启动与加固时序

```mermaid
sequenceDiagram
    autonumber
    participant OS as Android
    participant APP as MainApplication.onCreate
    participant JS as app.ts → core/init
    participant G as 加固模块
    OS->>APP: 进程启动
    APP->>G: AppIntegrity.check（本地签名指纹，不一致自毁）
    APP->>G: CrashSaver.install / Diagnostics.install
    APP->>OS: super.onCreate（注册 7 个 ReactPackage）
    OS->>JS: 加载 JS bundle
    JS->>JS: initLog（合并 breadcrumbs.log 与 crash-*.txt）
    JS->>JS: initSetting → 主题/i18n/UserApi → setApiSource
    JS->>JS: initPlayer → dataInit → initCommonState
    JS->>JS: 异步：initSync · initErrorReport（30s 后）· initIntegrityCheck（45s 后）
    JS->>JS: pushHomeScreen → 检查更新 / 协议弹窗
```

更细的架构图（播放、搜索换源、歌词、更新、日志上报、安全校验、同步认证）见 [架构总览](wiki/Architecture.md) 与各专题页。

#### Rust 核心模块

两套 Rust 代码并存，切勿混淆：

| 目录 | crate / 结构 | 是否进 APK | 现状 |
| --- | --- | --- | --- |
| `src/rust` | `lx-music-core`（单 crate） | **是**（`liblx_music_core.so`） | 40 个 JNI 导出：播放器 16、歌词 8、音频 8、音源 6、初始化 2；Kotlin 侧声明 32 个（未声明 `audio*`）；音源 JNI 当前走 `js_engine`（rquickjs）且受 `js-engine` 特性门控，release 默认未启用，原生 kw/kg/mg 已注册在 `SourceManager` 但尚未被 JNI 路由；JS 主干仍使用 JS 音源与 ExoPlayer |
| `rust-core/` | workspace：`common` / `lyric` / `music-source` / `player` / `android` | **否** | 下一代重写工作区，JNI 符号指向 `com.lx.music.*`（无对应桥接类），尚未接线 |

```text
src/rust/                         # 实际打包进 APK（crate: lx-music-core）
├── Cargo.toml                    # 默认特性为空；features 含 js-engine
└── src/
    ├── lib.rs / jni_bridge.rs    # ffi_guard! catch_unwind；Java_cn_toside_music_mobile_RustBridge_*
    ├── player/                   # 播放状态机（PlayMode 0 列表循环 / 1 随机 / 2 顺序播完停止 / 3 单曲循环）
    ├── lyric/                    # 歌词解析与时间轴引擎
    ├── audio/                    # Symphonia 解码
    └── sources/                  # SourceManager + 原生 kw / kg / mg + js_engine（rquickjs）
```

```text
rust-core/                        # 下一代重写工作区（未接线、未打包）
├── crates/
│   ├── common/                   # 公共类型、错误、工具
│   ├── lyric/                    # 歌词解析/同步
│   ├── music-source/             # 5 源原生实现（kw/kg/mg/tx/wy）
│   ├── player/                   # CPAL 音频引擎 + 播放器
│   └── android/                  # JNI 绑定（符号为 com.lx.music.*）
└── fixtures/                     # 歌词/解析测试样本
```

### 错误日志自动上报

车机设备通常无法抓取 logcat，出问题难以反馈。应用在发生错误时可自动将「设置-错误日志」的内容上报为本仓库的 [GitHub issue](https://github.com/xcqm12/lx-music-rust/issues)：

- **三级通道**：优先 HTTPS(443) 中转（车机常封禁非标 SSH 端口）→ SSH 中转（GitHub 凭证仅存服务端，APK 内不含）→ 直连 GitHub API（混淆内嵌细粒度 PAT，仅 Issues: write）；中转返回限流/重复（`skipFallback`）时不再回退
- **触发时机**：`log.error` 后 15 秒合并上传（多条合并为一条）；启动 30 秒后检查一次（此时原生崩溃 / 面包屑已并入日志）；也可在日志页「立即上传」
- **降噪与防刷**：网络超时、`Connect service failed`、`Missing auth code`、`queue_exhausted` 等记 `WARN` 不上报；相同文本 30s 去重；自动上传需距上次尝试 ≥30min、距上次成功 ≥6h、日志尾部 hash 变化且 ERROR 计数增加
- **隐私与开关**：日志可能包含使用记录，默认开启，可在「设置 → 其他 → 错误日志」随时关闭；也可在该页填写自己的直连 Token（仅授予 Issues 权限）
- 详细参数与流程图见 [错误日志与可观测性](wiki/Observability.md)

### 防重打包自毁

为防止 APK 被逆向重打包后二次分发滥用，防逆向采用**本地 + 服务器双层校验**（详见 [安全与防重打包](wiki/Security.md)）：

1. **本地校验（`AppIntegrity`）**：release 包在 `Application.onCreate` 第一时间校验当前签名证书与构建期写入的 `BuildConfig.SIGNING_CERT_SHA256` 是否一致，不一致（即被第三方重签名）将调用 `clearApplicationUserData()` 清空数据并退出。
2. **服务器端二次校验（`integrityCheck`）**：启动后 45 秒把运行时签名指纹上报到自建服务器的 `integrity-verify` 受限端点比对发布证书白名单；服务器返回 `DENY <指纹>` 且与本地实测指纹一致时同样自毁。本地校验可被 smali 补丁摘除，服务器端判定逻辑可远程轮换，补上这一缺口。

安全设计（fail-open，绝不误伤）：

- 从 [Releases](https://github.com/xcqm12/lx-music-rust/releases) 正常下载安装不受任何影响
- 服务器不可达、网络超时、配置解析失败一律放行；白名单缺失/为空时服务器返回 `ERR` 而非 `DENY`，客户端不处理
- 仅当服务器否认的指纹与本地实测指纹完全一致时才执行自毁
- 开发者本地 debug 构建自动跳过全部校验（`selfDestruct` 内部也拒绝在 debug 执行）；不做 root/调试器检测（车机会误伤）
- SSH 通道校验服务器主机密钥指纹 `hostKeySha256`；CI 在打包后用 `apksigner` 拒绝证书含 `Android Debug` 的包发布

> ⚠️ **维护者注意**：更换签名证书时，必须**先把新证书指纹加入服务器白名单**（`/etc/report-relay/allow_certs`，冒号分隔小写十六进制），再发布新 APK——顺序颠倒会导致新版合法安装被服务器判定 DENY 而自毁。

### 架构设计

核心设计要点（完整说明与图见 [架构总览](wiki/Architecture.md)、[目录结构](wiki/Directory-Structure.md)）：

- **React Native 旧架构 + NativeModules**：`MainApplication` 注册 7 个 `ReactPackage`；`LXMusicCoreModule` 是普通 `NativeModule`（不是 TurboModule），桥接到 `RustBridgeKotlin` 调用 JNI；`RustBridgeModule` 是 Java QuickJS 引擎，用于设置里的「自定义源」，与 Rust 无关。
- **JS 主干**：搜索、换源、播放（`react-native-track-player` fork）、歌词（`lrc-file-parser`）、同步（`lx-music-sync-server` 客户端）均由 JS 层实现；`src/rust` 的 JNI 目前作为可降级的能力模块存在（库缺失 / 初始化失败 / panic 均不闪退）。
- **`Application` 层加固**：`AppIntegrity.check → CrashSaver.install → Diagnostics.install → super.onCreate`；`onTrimMemory` / `onLowMemory` 转发给 `Diagnostics`。
- **`src/rust` 音源现状（重要）**：`loadSource / searchMusic / getMusicUrl / getLyric / getPic / getSources` 路由到 `js_engine`（rquickjs）且被 `js-engine` 特性门控；默认特性为空且 CI 发布构建未启用，因此当前返回空值/`JS engine not available`；原生 kw/kg/mg 虽注册在 `SourceManager`，尚无 JNI 入口调用。
- **`rust-core/` 尚未接线**：JNI 符号指向 `com.lx.music.*`，仓库中没有对应包/桥接类；迁移路线见 [路线图](wiki/Roadmap.md)。
- **应用内更新**：`utils/version.js` 从 `xcqm12/lx-music-rust` 的 `publish/version.json` 并行拉取（raw `main` + jsDelivr `@main` ×3），要求含 `version` 与 `versionCode`；`core/version.ts` 用 `versionCode` 判定新旧（缺失才回退字符串比较），支持 `tag` 字段指定预览版 Release，详见 [应用内更新](wiki/App-Update.md)。
- **历史残留**：`src/android/`、`src/cpp/`、`android/app/src/main/cpp/`、`android/settings.gradle.kts`、`src/utils/lxMusicCore.ts`、`README_RUST_REWRITE.md`、`RUST_INTEGRATION_GUIDE.md` 等为早期方案残留，未参与当前构建。

### 构建指南

#### 环境准备

- **Node.js** `18`（见 `.nvmrc`；PR 校验 CI 用 Node 20），**npm** >= 8.5.2
- **Java** 17（CI 使用 Microsoft OpenJDK 17）
- **Rust** (stable) + Android targets：
  `aarch64-linux-android`、`armv7-linux-androideabi`、`x86_64-linux-android`、`i686-linux-android`
  （`rustup target add ...`，并安装 `cargo-ndk`）
- **Android SDK**：`compileSdk 36`、`buildTools 35.0.0`、`targetSdk 29`、`minSdk 21`
- **NDK** `26.1.10909125`、**CMake** `3.18.1`（Gradle `8.8`，AGP `8.6.1`）

#### 构建步骤

`src/rust` 必须先手工编成 `.so` 放进 `android/app/src/main/jniLibs/`，`assembleRelease` 不会自动编译 Rust（CI 的 `release.yml` 也是先 `cargo ndk` 再 `gradlew`）。

**Windows (PowerShell):**

```powershell
# 1. 安装 JS 依赖
npm ci

# 2. 设置 NDK 环境变量（cargo-ndk 使用）
$env:ANDROID_NDK_HOME = "$env:LOCALAPPDATA\Android\Sdk\ndk\26.1.10909125"

# 3. 构建 Rust 核心 (.so) 并直接输出到 jniLibs
cd src\rust
cargo ndk -t armeabi-v7a -t arm64-v8a -o ..\..\android\app\src\main\jniLibs build --release

# 4. 构建 Android APK（release）
cd ..\..\android
.\gradlew.bat assembleRelease --no-daemon
```

**Linux/macOS:**

```bash
# 1. 安装 JS 依赖
npm ci

# 2. 设置 NDK 环境变量（cargo-ndk 使用）
export ANDROID_NDK_HOME=$HOME/Android/Sdk/ndk/26.1.10909125

# 3. 构建 Rust 核心 (.so) 并直接输出到 jniLibs
cd src/rust
cargo ndk -t armeabi-v7a -t arm64-v8a -o ../../android/app/src/main/jniLibs build --release

# 4. 构建 Android APK（release）
cd ../../android
./gradlew assembleRelease --no-daemon
```

构建产物与命名：

- `android/app/build/outputs/apk/release/` 下生成 `lx-music-mobile-v{version}-arm64-v8a.apk`、`-armeabi-v7a.apk`、`-universal.apk`
- 拆分 APK 的 `versionCode = package.json 的 versionCode * 1000 + abiCode`（`armeabi-v7a=1 / x86=2 / arm64-v8a=3 / x86_64=4`；universal 不叠加，保持原 `versionCode`）
- `version` / `versionCode` 来自 `package.json`；APK 文件名中的版本取自 `version`
- 签名优先级：`MYAPP_UPLOAD_*` Gradle 属性 → `android/keystore.properties` → 回退 `debug.keystore`（仅本地调试；CI 会用 `apksigner` 拒绝 debug 证书发布）
- Rust 单元测试：`cd src/rust && cargo test`

更完整的 CI 流程、密钥轮换与发布节奏见 [构建与发布](wiki/Build-and-Release.md)。

#### 调试运行

```bash
# 启动 Metro 开发服务器
npm start

# 安装并运行到设备
npx react-native run-android --active-arch-only

# 打开调试菜单
adb shell input keyevent 82

# 代码检查 / 类型构建测试
npm run lint
npm run build-test
```

#### CI 与可选 secrets

工作流位于 `.github/workflows/`：

| 工作流 | 触发 | 作用 |
| --- | --- | --- |
| `release.yml`（Build） | push `main`（及 `lx-music-rust-old`）、手动 | 安装 Node 18/Java 17/Rust；可选重新生成混淆凭证；`cargo ndk` 编译 `src/rust`；`assembleRelease`；`apksigner` 签名守卫；打 tag `v{version}`；上传 APK 并创建/更新 Release |
| `auto-build.yml` | push `main`、手动 | 仅 `assembleRelease` 构建验证（不含 Rust 编译） |
| `beta-pack.yml` | push `beta` | Beta 打包 |
| `build-test.yml` | PR 指向 `dev` | Node 20 下跑 `npm run lint` 与 `npm run build-test` |
| `publish-version-info.yml` | Release 发布、手动 | 向 `lyswhut/lx-music-mobile-version-info` 派发版本信息（`secrets.PAT`） |

以下 secrets 均为可选，不设置时 CI 使用仓库内已提交的混淆凭证文件构建：

| Secret | 用途 |
| --- | --- |
| `KEYSTORE_*` | 正式签名 keystore 相关配置；缺失会回退 debug keystore 并被签名守卫拦截 |
| `LX_REPORT_RELAY` | 覆盖错误上报的中转凭证，JSON 格式：`{"host":"...","port":54125,"user":"...","key":"<PEM 私钥>","hostKeySha256":"...","httpUrl":"...","httpToken":"..."}`（`httpUrl`/`httpToken` 可选） |
| `LX_REPORT_TOKEN` | 覆盖 GitHub 直连上传凭证（细粒度 PAT，仅授予本仓库 Issues:write 权限） |
| `PAT` | `publish-version-info` 派发版本信息所用 |

凭证轮换：服务器重新生成密钥对后，本地运行 `node scripts/gen-report-relay.mjs --host <ip> --port <port> --user <user> --key-file <私钥路径> --host-key-sha256 <指纹> [--http-url <url> --http-token <token>]` 重新生成 `src/config/reportRelay.ts` 并提交（脚本自带 roundtrip 自测）；`reportToken.ts` 用 `node scripts/gen-report-token.mjs`；`integrityRelay.ts` 无独立生成脚本，需调用 `scripts/lib-obfuscate.mjs` 的 `obfuscate()` 手工重生成（详见 [安全与防重打包](wiki/Security.md) 第 2.3 节）。

### 数据同步服务

从 v1.0.0 起，我们发布了一个独立的[数据同步服务](https://github.com/lyswhut/lx-music-sync-server#readme)。如果你有服务器，可以将其部署到服务器上作为私人多端同步服务使用，详情看该项目说明。

本客户端的连接、授权码认证（`/hello` → `/id` → `/ah`，RSA + AES）与歌单/不喜欢列表增量同步实现见 [数据同步](wiki/Sync.md)。

## 贡献代码

本项目欢迎 PR，但为了 PR 能顺利合并，需要注意以下几点：

- 对于添加新功能的 PR，建议在提交 PR 前先创建 Issue 进行说明，以确认该功能是否确实需要；
- 对于修复 bug 的 PR，请提供修复前后的说明及重现方式；
- 对于其他类型的 PR，则适当附上说明。

贡献代码步骤：

1. 参照[源码使用方法](https://lyswhut.github.io/lx-music-doc/mobile/use-source-code)设置开发环境；
2. 克隆本仓库代码并切换至 `dev` 分支进行开发；
3. 提交 PR 至 `dev` 分支。

编码约定（`SafeText` / lint、日志降噪、`src/rust` 的 `ffi_guard`、提交信息格式、版本与清单联动）见 [贡献指南](wiki/Contributing.md)。

## 项目协议

本项目基于 [Apache License 2.0](https://github.com/xcqm12/lx-music-rust/blob/main/LICENSE) 许可证发行，以下协议是对于 Apache License 2.0 的补充，如有冲突，以以下协议为准。

---

*词语约定：本协议中的"本项目"指 LX Music（洛雪音乐）移动版 Rust 重写项目；"使用者"指签署本协议的使用者；"官方音乐平台"指本项目内置的包括酷我、酷狗、咪咕等音乐源的官方平台统称；"版权数据"指包括但不限于图像、音频、名字等在内的他人拥有所属版权的数据。*

### 一、数据来源

1.1 本项目的各官方平台在线数据来源原理是从其公开服务器中拉取数据（与未登录状态在官方平台 APP 获取的数据相同），经过对数据简单地筛选与合并后进行展示，因此本项目不对数据的合法性、准确性负责。

1.2 本项目本身没有获取某个音频数据的能力，本项目使用的在线音频数据来源来自软件设置内"自定义源"设置所选择的"源"返回的在线链接。例如播放某首歌，本项目所做的只是将希望播放的歌曲名、艺术家等信息传递给"源"，若"源"返回了一个链接，则本项目将认为这就是该歌曲的音频数据而进行使用，至于这是不是正确的音频数据本项目无法校验其准确性，所以使用本项目的过程中可能会出现希望播放的音频与实际播放的音频不对应或者无法播放的问题。

1.3 本项目的非官方平台数据（例如"我的列表"内列表）来自使用者本地系统或者使用者连接的同步服务，本项目不对这些数据的合法性、准确性负责。

### 二、版权数据

2.1 使用本项目的过程中可能会产生版权数据。对于这些版权数据，本项目不拥有它们的所有权。为了避免侵权，使用者务必在 **24 小时内** 清除使用本项目的过程中所产生的版权数据。

### 三、音乐平台别名

3.1 本项目内的官方音乐平台别名为本项目内对官方音乐平台的一个称呼，不包含恶意。如果官方音乐平台觉得不妥，可联系本项目更改或移除。

### 四、资源使用

4.1 本项目内使用的部分包括但不限于字体、图片等资源来源于互联网。如果出现侵权可联系本项目移除。

### 五、免责声明

5.1 由于使用本项目产生的包括由于本协议或由于使用或无法使用本项目而引起的任何性质的任何直接、间接、特殊、偶然或结果性损害（包括但不限于因商誉损失、停工、计算机故障或故障引起的损害赔偿，或任何及所有其他商业损害或损失）由使用者负责。

### 六、使用限制

6.1 本项目完全免费，且开源发布于 GitHub 面向全世界人用作对技术的学习交流。本项目不对项目内的技术可能存在违反当地法律法规的行为作保证。

6.2 **禁止在违反当地法律法规的情况下使用本项目。** 对于使用者在明知或不知当地法律法规不允许的情况下使用本项目所造成的任何违法违规行为由使用者承担，本项目不承担由此造成的任何直接、间接、特殊、偶然或结果性责任。

### 七、版权保护

7.1 音乐平台不易，请尊重版权，支持正版。

### 八、非商业性质

8.1 本项目仅用于对技术可行性的探索及研究，不接受任何商业（包括广告等）合作及捐赠。

### 九、接受协议

9.1 若你使用了本项目，即代表你接受本协议。

若对此有疑问请 mail to: qlm+qlm.org.cn (请将 + 替换成 @)或者提交issues

[维云模型开放平台](https://vsllm.cc/)
