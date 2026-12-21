# 目录结构（代码地图）

```text
lx-music-rust/
├── src/                      React Native 应用源码（TypeScript）
│   ├── app.ts                入口：全局异常处理、字体/窗口初始化、启动导航与 init
│   ├── rust/                 已发布的 Rust 核心（crate `lx-music-core`）
│   ├── android/  cpp/        早期重写尝试的残留副本（未参与构建，见下）
│   ├── components/           通用组件与业务组件
│   ├── screens/              页面（Home / PlayDetail / SonglistDetail / Comment）
│   ├── navigation/           react-native-navigation 注册与事件
│   ├── store/                事件驱动状态（player/setting/theme/search/list/...）
│   ├── core/                 业务核心逻辑（player/music/search/lyric/sync/userApi/musicAuth/credentialStore/...）
│   ├── plugins/              与外部 SDK 的适配层（track-player / lyric / sync / storage）
│   ├── utils/                工具（musicSdk、request、日志、上报、诊断、完整性校验…）
│   ├── config/               常量、默认设置、迁移、混淆凭证（reportRelay/reportToken/integrityRelay）
│   ├── event/                全局事件对象（stateEvent / appEvent / listEvent / dislikeEvent）
│   ├── lang/                 i18n 文案（zh-cn / zh-tw / en-us）
│   ├── theme/                颜色与排版
│   ├── types/                TS 全局类型声明（LX 命名空间等）
│   └── resources/            图标等静态资源
├── android/                  Android 原生工程
│   └── app/src/main/
│       ├── AndroidManifest.xml
│       ├── java/cn/toside/music/mobile/    Java / Kotlin 源码（见下表）
│       ├── jniLibs/                        cargo-ndk 输出目录（liblx_music_core.so / liblx_music_android.so；`.gitignore` 含 `*.so`，产物不入库）
│       ├── assets/  res/                   资源
│       └── cpp/                            （遗留）CMake 配置
├── rust-core/                Rust 工作区（5 crates；`crates/android` 已接入为 `liblx_music_android.so`）
├── scripts/                  凭证生成与混淆脚本（gen-report-relay / gen-report-token / lib-obfuscate / build-hybrid.ps1）
├── publish/                  应用内更新版本清单（version.json）与发布辅助脚本
├── .github/                  Actions 工作流、复合动作、Issue 模板
├── doc/                      README 用图（icon 等）
├── CHANGELOG.md              更新日志（含上游历史）
├── package.json              版本号（version / versionCode）与依赖
└── wiki/                     本 Wiki 的 Markdown 源文件（可同步到 GitHub Wiki）
```

## `src/` 详细说明

| 路径 | 职责 | 关键文件 |
| --- | --- | --- |
| `src/app.ts` | RN 入口。先装 `errorHandle`，并行读字体与窗口尺寸，初始化导航后执行 `core/init`，进入首页后检查更新/深链/协议 | `app.ts` |
| `src/core/init/` | 启动初始化流水线 | `index.ts`、`player/`、`dataInit.ts`、`theme.ts`、`i18n.ts`、`sync.ts`、`deeplink/`、`userApi/`、`common.ts` |
| `src/core/player/` | 播放控制与状态操作 | `player.ts`、`playInfo.ts`、`playStatus.ts`、`progress.ts`、`playedList.ts`、`tempPlayList.ts`、`timeoutExit.ts`、`utils.ts` |
| `src/core/music/` | 歌曲 URL / 封面 / 歌词获取与换源 | `getMusicUrl`、`getPicPath`、`getLyricInfo` 等 |
| `src/core/search/`、`songlist.ts`、`leaderboard.ts`、`hotSearch.ts`、`list.ts` | 搜索、歌单、排行榜、热搜与列表管理 | — |
| `src/core/lyric.ts`、`desktopLyric.ts` | 歌词解析/缓存/桌面歌词开关 | — |
| `src/core/userApi.ts`、`apiSource.ts`、`syncSourceList.ts` | 自定义源生命周期、默认音源（apiSource，含 `native`）选择与回退 | — |
| `src/core/musicAuth.ts` | 音乐平台登录态 store：出码/轮询、Cookie 导入、启动恢复、保活与 QQ 会话续期，`useSyncExternalStore` 暴露快照 |
| `src/core/credentialStore.ts` | 凭据读写封装（`CredentialKey = tx/kg/kw/wy`），原生 `CredentialStore` 缺失或解密失败一律按未登录处理 |
| `src/core/sync.ts` | 同步初始化与状态 | — |
| `src/core/version.ts` | 应用内检查更新 | — |
| `src/core/common.ts`、`theme.ts`、`dislikeList.ts` | 设置读写、协议弹窗、主题与不喜欢列表 | — |
| `src/plugins/player/` | TrackPlayer 封装 | `index.ts`（初始化/降级）、`utils.ts`（setResource 等）、`service.ts`（媒体键）、`playList.ts`（队列与元数据）、`hook.ts` |
| `src/plugins/lyric.ts`、`storage.ts` | 歌词插件入口、持久化 | — |
| `src/plugins/sync/` | 同步客户端（见 [Sync](Sync)） | `client/auth.ts`、`client/client.ts`、`client/sync/`、`client/modules/{list,dislike}` |
| `src/utils/musicSdk/` | 官方音源 JS 实现 + `native` 音源包装 | `index.js`（`wrapSource`）、`native-source.ts`、`api-source-info.ts`、`api-source.js`、`options.js`、`kw/`、`kg/`、`tx/`、`wy/`、`mg/` |
| `src/utils/request.js` | 统一 HTTP 请求（超时、取消、响应体上限分流、错误本地化） | — |
| `src/utils/log.ts`、`bootLog.ts` | 错误日志读写与轮转；启动日志缓冲 | — |
| `src/utils/errorHandle.ts`、`errorReport.ts` | JS 全局异常处理；错误日志自动上报 | — |
| `src/utils/diagnostics.ts`、`integrityCheck.ts` | 面包屑对照与服务器二次校验（TS 侧） | — |
| `src/utils/rust/index.ts` | 自定义源 QuickJS 桥（命名沿用 RustBridge） | — |
| `src/utils/lxMusicCore.ts` | 指向 `LXMusicCoreModule` 的封装，**目前无引用** | — |
| `src/utils/fs.ts`、`data.ts`、`tools.ts`、`music.ts`、`lrcTools.ts`、`nativeModules/*` | 文件、数据、通用工具、原生模块 TS 封装 | `nativeModules/rustSource.ts`（`RustSource` 信封 `{ok,data,error}`） |
| `src/screens/` | `Home`（主界面与设置页，含 `Views/Setting/settings/CustomSource`、`settings/Other/MusicAuthSettings.tsx`）、`PlayDetail`、`SonglistDetail`、`Comment` | — |
| `src/store/<name>/` | 每个 store 一个目录：`state.ts`（初始状态）、`action.ts`（修改并广播 `state_event`）、`hook.ts`（`useState + useEffect` 订阅） | `player/`、`setting/`、`theme/`、`search/`、`list/`、`songlist/`、`leaderboard/`、`sync/`、`version/` 等 |
| `src/config/` | `constant.ts`、`defaultSetting.ts`、`setting.ts`、`migrate*.ts`；`reportRelay.ts`、`reportToken.ts`、`integrityRelay.ts`（混淆后的凭证） | — |

## `android/` 原生源码

| 路径（`android/app/src/main/java/cn/toside/music/mobile/` 下） | 说明 |
| --- | --- |
| `MainApplication.java` | 注册 7 个 RN Package；`onCreate` 按 `AppIntegrity → CrashSaver → Diagnostics → super.onCreate` 顺序执行；`onTrimMemory/onLowMemory` 转发给 `Diagnostics` |
| `MainActivity.java` | `extends NavigationActivity`（react-native-navigation） |
| `RustBridgeKotlin.kt` | `object RustBridge`：`ensureLoaded()` 安全加载 `lx_music_core`；32 个 `external fun` |
| `LXMusicCoreModule.kt` / `LXMusicPackage.kt` | RN 模块 `LXMusicCore`，委派给 `RustBridge`，异常捕获后 `reject`；`LXMusicPackage` 同时注册 `RustSourceModule` 与 `CredentialStoreModule` |
| `RustSourceModule.kt` | RN 模块 `RustSource`：`liblx_music_android.so` 的 JS 门面（原生音源搜索/取 URL/歌词/封面 + 四平台登录接口），单线程 worker 串行调用，异常统一 `reject` |
| `CredentialStoreModule.kt` | RN 模块 `CredentialStore`：Android Keystore AES-256-GCM 加解密，落盘 `credential_secure`（见 [Security](Security) 第 6 节） |
| `../com/lx/music/musicsource/MusicSourceBridge.kt` | `System.loadLibrary("lx_music_android")` + `external fun` 声明，是 `rust-core/crates/android` JNI 符号唯一有 Kotlin 声明的桥 |
| `RustBridgeModule.java` / `RustBridgePackage.java` | RN 模块 `RustBridge`：Java QuickJS 自定义源引擎 |
| `AppIntegrity.kt` | 签名证书 SHA-256 本地校验与自毁 |
| `CrashSaver.kt` | 原生未捕获异常处理器链，崩溃信息落盘 |
| `Diagnostics.kt` | 面包屑、ANR 看门狗、退出原因、内存回调 |
| `userApi/` | QuickJS 封装：`UserApiModule`、`QuickJS`、`JavaScriptThread`、`JsHandler`、`Console` |
| `lyric/` | 桌面歌词：`LyricModule`、`LyricPlayer`、`LyricView`、`LyricTextView`、`LyricSwitchView`、`Lyric`、`LyricEvent` |
| `cache/` | `CacheModule`、`CacheClearAsyncTask` |
| `crypto/` | `CryptoModule`、`AES`、`RSA` |
| `utils/` | `UtilsModule`、`BatteryOptimizationUtil`、`NotificationPermissionUtil` 等 |

### 容易踩坑的遗留目录

- `src/android/`、`src/cpp/`、`android/app/src/main/cpp/`：早期“TurboModule + C++ 桥”设想的残留副本（`LXMusicCoreModule.kt`、`RustBridge.kt`、`lx_music_jni.cpp`、`CMakeLists.txt`），**不在 Gradle 源集内**，符号也与 `src/rust` 不匹配，可忽略。
- `android/settings.gradle.kts`：未被使用，实际生效的是 `android/settings.gradle`（只包含 `:app`）。
- `android/README.md`、根目录 `README_RUST_REWRITE.md`、`RUST_INTEGRATION_GUIDE.md`：历史文档，内容已过时，以本 Wiki 与主 `README.md` 为准。
- `rust-core/crates/{core,player,lyric}` 之外的 `com.lx.music.core/player/lyric` 三个桥类没有 Kotlin 声明，JNI 符号闲置；只有 `musicsource.MusicSourceBridge` 真正被应用调用（`rust-core` 的 `player`/`lyric` 能力当前仍由 `src/rust` 与 `react-native-track-player` 提供）。

## `src/rust/`（已发布核心）

| 文件 | 行数（约） | 职责 |
| --- | ---: | --- |
| `lib.rs` | 35 | crate 入口与模块导出、`#[cfg]` 特性 |
| `jni_bridge.rs` | 941 | 40 个 JNI 导出 + `ffi_guard!` 宏（`catch_unwind`） |
| `player.rs` | 907 | 播放引擎状态机、队列、模式、进度、音量、倍速 |
| `lyric.rs` | 637 | LRC/KRC 解析、翻译/罗马音、播放速率、二分查找当前行 |
| `music_source.rs` | 500 | `MusicSourceApi` trait、`SourceManager`、JS 源占位（tx/wy） |
| `js_engine.rs` | 447 | rquickjs 脚本引擎（可选特性 `js-engine`，默认关闭） |
| `crypto_utils.rs` | 391 | AES / HMAC / SHA-256 / MD5 |
| `sources/mod.rs` | 352 | 音源注册与公共 HTTP / JSON 辅助 |
| `sources/kw.rs` `kg.rs` `mg.rs` | 314 / 317 / 273 | 酷我、酷狗、咪咕原生实现 |
| `audio_decoder.rs` | 298 | Symphonia 解码 → i16 PCM / 重采样 |
| `audio_output.rs` | 258 | PCM 缓冲队列（`VecDeque`）与 AudioTrack 拉取 |
| `http_utils.rs` | 141 | reqwest 封装 |
| `tests/e2e_full_pipeline.rs` | — | 19 个端到端测试 |

## `rust-core/`（下一代工作区）

| Crate | 职责 |
| --- | --- |
| `crates/common` | `MusicInfo`、`LyricInfo` 等模型，错误类型，工具函数 |
| `crates/player` | 音频引擎（CPAL + Symphonia + rubato + ringbuf）、解码器、播放列表、事件 |
| `crates/lyric` | LRC/KRC/YRC/QRC 解析、同步、歌词管理器 |
| `crates/music-source` | 五源原生实现（`kw/kg/tx/wy/mg`）+ 登录态 `{qq,kg,kw,wy}_auth.rs` + `cookies.rs` + `crypto.rs` + 工具；`tests/fixtures/` 含三份解密样本；`examples/login_probe.rs` 是主机侧扫码验证台 |
| `crates/android` | JNI 绑定（`music_source_ffi.rs` / `player_ffi.rs` / `lyric_ffi.rs`），目标类为 `com.lx.music.musicsource.MusicSourceBridge`（已接线）与 `core/player/lyric` 三个未接线桥 |

## 其他

- `.github/workflows/`：`release.yml`、`auto-build.yml`、`beta-pack.yml`、`build-test.yml`、`publish-version-info.yml`（详见 [Build-and-Release](Build-and-Release)）。
- `.github/actions/`：`setup`（Node/Java/Rust/NDK 缓存与依赖安装）、`upload-artifact`（上传 APK 到 Actions Artifacts）。
- `scripts/`：`gen-report-relay.mjs`、`gen-report-token.mjs`、`lib-obfuscate.mjs`、`build-hybrid.ps1`。
- `publish/`：`version.json`（应用内更新清单）、`changeLog.md`、`utils/`（更新清单构建辅助）。
- `FAQ.md`：常见问题。
- `doc/`、`Gemfile`、`shim.js`、`index.js`、`babel.config.js`、`metro.config.js`、`tsconfig.json`、`.eslintrc.cjs`：标准 RN 工程文件与上游文档相关文件。
