# Rust 核心

仓库里存在**两套独立**的 Rust 代码，理解它们的区别是读懂本项目的前提。

| | `src/rust/` | `rust-core/` |
| --- | --- | --- |
| 状态 | **已发布**，编译进 APK 的 `liblx_music_core.so` | 工作区；`crates/android` 已编译为 `liblx_music_android.so` 接入 APK（原生音源 + 音乐平台账号登录），player / lyric 桥尚未被 RN 侧调用 |
| Cargo 包 | 单 crate `lx-music-core`（lib `lx_music_core`，约 6,600 行含测试） | 工作区，7 个 crate（约 7,200 行） |
| JNI 目标类 | `cn.toside.music.mobile.RustBridge`（40 个导出符号） | `com.lx.music.musicsource.MusicSourceBridge`（**已接线**，`RustSourceModule.kt` 声明并调用）；`core.RustCoreBridge` / `player.PlayerBridge` / `lyric.LyricBridge` 三个仍无 Kotlin 声明 |
| 调用方 | `RustBridgeKotlin.kt` → `LXMusicCoreModule.kt`（RN 模块 `LXMusicCore`） | `MusicSourceBridge.kt` → `RustSourceModule.kt`（RN 模块 `RustSource`）→ `utils/nativeModules/rustSource.ts` → `core/musicAuth.ts` 与 `musicSdk/native-source.ts` |
| 音源 | kw / kg / mg 原生 + tx / wy（JS 占位） | kw / kg / mg / tx / wy 五源原生 |
| 音频 | Symphonia 解码 + PCM 缓冲队列（供 AudioTrack 拉取） | CPAL 输出 + Symphonia + rubato 重采样 + ringbuf |
| 测试 | 128 单元测试 + 19 端到端测试 | 各 crate 单测 + `tests/fixtures/` 样本 |
| 依赖 | reqwest、aes/cbc/hmac/sha2、symphonia、rquickjs（可选） | 另含 cpal、rubato、ringbuf、tokio 等 |

---

## 一、`src/rust/`（已发布核心）

### 1.1 模块结构

```mermaid
flowchart TB
    JNI["jni_bridge.rs<br/>40 个 #[no_mangle] extern \"C\"<br/>ffi_guard! catch_unwind"]
    JNI --> P["player.rs<br/>PlayerEngine"]
    JNI --> L["lyric.rs<br/>LyricEngine"]
    JNI --> JS["js_engine.rs（rquickjs）<br/>仅 feature = js-engine"]
    JNI --> A["audio_decoder.rs + audio_output.rs<br/>Symphonia + PCM 队列"]
    JNI -. "init_engines 注册，但 JNI 暂未路由" .-> SM["sources/mod.rs<br/>SourceManager"]
    SM --> KW["sources/kw.rs"]
    SM --> KG["sources/kg.rs"]
    SM --> MG["sources/mg.rs"]
    JS --> MS["music_source.rs<br/>模型 / SourceType / MusicSourceManager"]
    KW --> HU["http_utils.rs"]
    KG --> HU
    MG --> HU
    KW --> CU["crypto_utils.rs"]
    KG --> CU
    MG --> CU
```

### 1.2 `jni_bridge.rs`：40 个 JNI 导出

全部函数使用 `ffi_guard!` / `ffi_guard_value!` / `ffi_guard_void!` 宏包裹 `std::panic::catch_unwind`：

- 字符串返回型：panic 时返回兜底字符串（如 `"Error: panic in ..."` 或 `"[]"` / `"null"` / `"{}"`），绝不把 panic 抛回 JVM；
- 值返回型：返回 `false` / `0` / `null`；
- 引擎存放在 `static Mutex<Option<...>>` 中，由 `init_engines()`（`Once`）一次性创建，同时向 `SourceManager` 注册 kw/kg/mg 原生源与 tx/wy JS 源。

| 分类 | JNI 函数（对应 `RustBridgeKotlin.kt`） | 数量 | 说明 |
| --- | --- | ---: | --- |
| 初始化 | `initEngine(): Boolean`、`isInitialized(): Boolean` | 2 | `isInitialized` 检查 Player 与 Lyric 引擎是否就绪 |
| 音源 | `loadSource`、`searchMusic`、`getMusicUrl`、`getLyric`、`getPic`、`getSources` | 6 | 返回 JSON 字符串或 `Array<String>`（`[id, name, ...]` 扁平数组）；**实现基于 `js_engine`，见 1.3** |
| 播放 | `playerPlay`、`playerPause`、`playerStop`、`playerToggle`、`playerNext`、`playerPrev`、`playerSeek(Long)`、`playerSetVolume(Float)`、`playerSetPlaybackRate(Float)`、`playerSetPlayMode(Int)`、`playerSetPlaylist(String JSON)`、`playerPlayAtIndex(Int)`、`playerGetState(): String(JSON)`、`playerAddToPlaylist(String JSON)`、`playerRemoveFromPlaylist(Int)`、`playerClearPlaylist` | 16 | 纯状态机操作，不直接发声；`playerGetState` 输出当前曲目、状态、进度、列表等 JSON |
| 歌词 | `lyricSetLyric(String lrc, String translation)`、`lyricGetCurrentLine(Double)`、`lyricGetLineIndex(Double): Int`、`lyricGetLines(): String(JSON)`、`lyricSetPlaybackRate(Float)`、`lyricToggleTranslation(Boolean)`、`lyricIsShowTranslation(): Boolean`、`lyricClear` | 8 | 基于时间的二分查找（性能优化项之一） |
| 音频 | `audioProbeFormat`、`audioDecode`、`audioDecodeResampled`、`audioQueueBuffer`、`audioDequeueBuffer`、`audioBufferSizeBytes`、`audioBufferCount`、`audioIsPlaying` | 8 | **Kotlin 侧尚未声明**（`RustBridgeKotlin.kt` 中无 `audio*` external fun），目前仅作为库能力存在 |

符号命名规则：`Java_cn_toside_music_mobile_RustBridge_<方法名>`。`lib.rs` 中 `jni_bridge` 模块带 `#[cfg(target_os = "android")]`，桌面平台不编译 JNI 层。

### 1.3 音源能力的真实现状（重要）

`searchMusic / getMusicUrl / getLyric / getPic / loadSource / getSources` 在 `jni_bridge.rs` 中全部走 `get_js_engine()`（rquickjs），并且被 `#[cfg(feature = "js-engine")]` 门控：

- `Cargo.toml` 默认 `features.default = []`，**release 构建命令未启用 `js-engine`**；
- 因此当前发布的 `.so` 中，这 6 个函数分别返回 `"[]"`、`"null"`、`"null"`、`"null"`、`"JS engine not available"`、空数组；
- `init_engines()` 虽然向 `SourceManager` 注册了 kw/kg/mg 原生源，但目前**没有任何 JNI 函数路由到 `SourceManager::native_*`**，原生源只在 Rust 内部与单元测试中被使用。

结论：`src/rust` 的**播放器状态机、歌词引擎**可通过 JNI 完整使用；**音源部分**目前是"原生实现已写好但未接通 JNI + JS 源需要 `--features js-engine` 且需自行编译 rquickjs"。这也是为什么应用主干的搜索/取 URL 仍由 JS 层 `musicSdk` 承担（见 [Music-Sources](Music-Sources)）。

### 1.4 其他模块

| 模块 | 要点 |
| --- | --- |
| `player.rs`（907 行） | `PlayerEngine` + `PlayerState`：播放/暂停/停止、`PlayMode`（整数映射 `0` 列表循环 / `1` 随机 / `2` 顺序播完停止 / `3` 单曲循环）、`played_list` 限长、进度更新、倍速 0.5–2.0、音量 0–1、JSON 导入播放列表 |
| `lyric.rs`（637 行） | `LyricEngine`：LRC 解析（含多时间标签）、翻译行对齐、播放速率换算、二分查找当前行索引、`isShowTranslation` 开关 |
| `music_source.rs`（500 行） | `MusicInfo`、`QualityInfo`、`SearchResult`、`LyricInfo`、`SourceType`；`MusicSourceManager` 注册表 |
| `sources/mod.rs` + `kw/kg/mg.rs` | `MusicSourceApi` trait：`search / get_music_url / get_lyric / get_pic`；`SourceManager` 管理 native 与 js 源；`decode_name`（HTML 实体）、`format_play_time`、`size_format/parse_size` 等公共函数 |
| `audio_decoder.rs` | `AudioDecoder`：Symphonia 探测（codec / sampleRate / channels / duration），解码 MP3/AAC/FLAC/MP4/WAV/PCM 为 i16 PCM，可重采样到目标采样率；解码结果以 base64 经 JNI 返回 |
| `audio_output.rs` | `AudioOutput`：PCM `VecDeque` 缓冲队列（容量有界）、`queue_buffer / dequeue_buffer / buffer_size / buffer_count`，并维护"是否正在播放"标志 |
| `js_engine.rs`（447 行） | rquickjs 封装：`new / load_source / search / get_music_url / get_lyric / get_pic / get_sources`，异步调用通过 `full-async` 特性执行；仅 `js-engine` 特性下编译 |
| `crypto_utils.rs` | AES-CBC/ECB、HMAC、SHA-256、MD5、base64/hex |
| `http_utils.rs` | 基于 reqwest blocking + rustls 的 `HttpClient` |

### 1.5 降级与容错设计

```mermaid
flowchart LR
    A["TS / RN 调用 NativeModules.LXMusicCore"] --> B["LXMusicCoreModule.kt<br/>try { RustBridge.xxx } catch (t: Throwable) → promise.reject"]
    B --> C["RustBridgeKotlin.kt<br/>object RustBridge · ensureLoaded()"]
    C -->|库缺失或加载失败| D["isAvailable = false<br/>调用方降级：功能停用，不闪退"]
    C -->|加载成功| E["JNI 函数"]
    E -->|Rust panic| F["ffi_guard! catch_unwind<br/>返回兜底值 / 错误 JSON"]
    E -->|正常| G["JSON / Boolean / 数组结果"]
```

- Kotlin `object` 初始化失败会被 JVM 永久毒化，因此 `ensureLoaded()` 在 `init` 里吞掉异常并只置 `isAvailable=false`，由调用方判断。
- `LXMusicCoreModule` 的每个 `@ReactMethod` 都捕获 `Throwable` 后 `promise.reject`。
- 这一点在 v1.9.3 变更中被强调："Rust 库缺失不再闪退（加载失败仅停用 Rust 功能）"。

### 1.6 构建与测试

```bash
# 在仓库根目录
cd src/rust
cargo test                              # 桌面运行单元测试（不含 #[cfg(target_os = "android")] 的 JNI 模块）
cargo ndk -t armeabi-v7a -t arm64-v8a -o ../../android/app/src/main/jniLibs build --release
```

- release profile：`opt-level = 3`、`lto = true`、`codegen-units = 1`、`strip = true`（显著减小 `.so` 体积）。
- 输出：`android/app/src/main/jniLibs/<abi>/liblx_music_core.so`。`.gitignore` 含 `*.so`，两个原生库都不入库，本地 `cargo ndk` 或 CI（`release.yml` / `beta-pack.yml`）必须重新编译出 `armeabi-v7a` + `arm64-v8a` 两份。
- 测试规模：128 个单元测试（`cargo test`）+ `tests/e2e_full_pipeline.rs` 中 19 个端到端测试（覆盖初始化、播放、歌词、解码、音源、加密、并发）。
- 需要 JS 源能力时：`cargo ndk --features js-engine ...`（会引入 rquickjs 与 bindgen 构建开销；CI 当前未启用）。

---

## 二、`rust-core/`（下一代工作区）

`rust-core/Cargo.toml` 为 Cargo workspace，目录见 [Directory-Structure](Directory-Structure)。

```mermaid
flowchart TB
    subgraph Crate["crates/android —— JNI 边界"]
        B1["com.lx.music.core.RustCoreBridge"]
        B2["com.lx.music.player.PlayerBridge"]
        B3["com.lx.music.musicsource.MusicSourceBridge"]
        B4["com.lx.music.lyric.LyricBridge"]
    end
    subgraph Biz["业务 crate"]
        P["player<br/>AudioEngine(CPAL+Symphonia)<br/>Decoder · Playlist · Events"]
        L["lyric<br/>Parser(LRC/KRC/YRC/QRC) · Sync · Manager · Types"]
        S["music-source<br/>kuwo · kugou · qq_music · netease · migu<br/>qq_auth · kg_auth · kw_auth · wy_auth · cookies<br/>crypto · utils"]
    end
    CM["common<br/>models · error · utils"]
    B1 --> P & L & S
    B2 --> P
    B3 --> S
    B4 --> L
    P --> CM
    L --> CM
    S --> CM
```

| Crate | 依赖要点 | 与 `src/rust` 的差异 |
| --- | --- | --- |
| `common` | 纯 Rust | 把模型/错误/工具独立成 crate |
| `player` | `cpal`（桌面/Android 音频输出抽象）、`symphonia`、`rubato`（重采样）、`ringbuf` | 从"状态机 + PCM 队列"升级为带真实音频输出引擎；`playlist.rs` 独立 |
| `lyric` | — | 支持 LRC / KRC / YRC / QRC 四种格式，`types.rs` / `parser.rs` / `sync.rs` / `manager.rs` 分层 |
| `music-source` | reqwest、aes、cbc、hmac、sha2、rand | 五源全部原生（QQ 按 `tx_qrc.json` 解密、网易 eapi/weapi 加密）；`sources/` 模块化；`{qq,kg,kw,wy}_auth.rs` 实现平台登录态（出码 / 轮询 / 凭据换发 / 保活探活） |
| `android` | `jni`、`android_logger`、`tokio` | 导出符号前缀为 `Java_com_lx_music_*`；`musicsource.MusicSourceBridge` 一侧已在 `android/app/src/main/java/com/lx/music/musicsource/MusicSourceBridge.kt` 声明并由 `RustSourceModule.kt` 调用，其余三个桥类（`core/player/lyric`）没有 Kotlin 声明，符号闲置 |

测试夹具（`rust-core/tests/fixtures/`）：

- `kw_lyric.json`：酷我歌词响应样本
- `mg_mrc.json`：咪咕 MRC 加密歌词样本
- `tx_qrc.json`：QQ 音乐 QRC 加密歌词样本

接线进度（详见 [Roadmap](Roadmap)）：

1. ✅ `com.lx.music.musicsource.MusicSourceBridge` 已有 Kotlin 声明，并由 `RustSourceModule.kt`（RN 模块 `RustSource`）包装成 Promise 接口，在 `LXMusicPackage.kt` 注册；
2. ✅ 与 JS musicSdk 的替换边界采用“包装而非替换”：`musicSdk/index.js` 的 `wrapSource()` 在 `common.apiSource === 'native'` 且原生就绪时把五源的搜索 / 取 URL / 歌词 / 封面改派到 `musicSdk/native-source.ts`；播放器仍由 `react-native-track-player` 承担；
3. ✅ `music-source` 的网络调用跑在 crate 内共享的 `tokio` runtime + `reqwest`（rustls）上，JNI 调用在 Kotlin 侧的单线程 worker 里 `block_on`，单步 20s 超时、跨源 60s，全部 `catch_unwind`；
4. ⏳ `player` / `lyric` / `core` 三个桥仍未接线（CPAL/rubato 与现有 TrackPlayer 的边界待定）；`.so` 体积评估与双 ABI 交叉编译已进入 CI（见 [Build-and-Release](Build-and-Release)）。

凭据的加解密**不在 Rust 侧**：Rust 只在进程内存里持有登录态，落盘交给 `CredentialStoreModule.kt` 的 Android Keystore AES-256-GCM（见 [Security](Security) 第 6 节）。

---

## 三、两套 Rust 与 JS 主干的对比一览

| 能力 | JS 主干（当前生效） | `src/rust`（`liblx_music_core.so`） | `rust-core`（`liblx_music_android.so`，音源/登录已接线） |
| --- | --- | --- | --- |
| 搜索 / URL / 歌单 | `utils/musicSdk/*`（默认路径） | 原生源已写，JNI 未路由；JS 源需 `js-engine` | **五源原生，已接线**（`native` 音源，可选启用） |
| 播放 | `react-native-track-player` + `core/player` | `PlayerEngine` 状态机（JNI 可用） | `AudioEngine`（CPAL） |
| 歌词解析 | `lrc-file-parser` + `core/lyric.ts` | `LyricEngine`（JNI 可用） | 四格式解析器 + 管理器 |
| 解码输出 | ExoPlayer 内置 | Symphonia + PCM 队列（Kotlin 未声明） | Symphonia + rubato + CPAL + ringbuf |
| 加密 | JS 实现 + `CryptoModule`（RSA/AES） | `crypto_utils.rs` | `music-source/src/crypto.rs` |
| 平台账号登录 | 无（依赖 Cookie 手工导入） | 无 | `{qq,kg,kw,wy}_auth.rs` + JNI，凭据由 Keystore 加密落盘 |

**维护原则**：改动 Rust 相关代码前，先确认你要改的是哪一套；CI 构建的永远是 `src/rust`（`release.yml` 注释明确写了这一点）。
