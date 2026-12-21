# 音源体系

本应用的“音源”分为三层：**官方音源（JS）**、**自定义源（QuickJS 用户脚本）**、**Rust 原生源（`native` 音源，已接入）**。选择 `设置 → 音源 → native` 后，内置五源的搜索 / 取 URL / 歌词 / 封面全部改由 `liblx_music_android.so` 完成。

```mermaid
flowchart TB
    subgraph UI["调用方"]
        A1["搜索 / 歌单 / 排行榜 / 歌词 / 封面"]
        A2["播放取 URL（core/music/getMusicUrl）"]
    end

    SW{"apiSource 当前值<br/>common.apiSource：内置 id / user_api_*"}

    subgraph BUILTIN["官方音源 · src/utils/musicSdk（JS，主流程）"]
        B1["kw 酷我"]
        B2["kg 酷狗"]
        B3["tx QQ音乐"]
        B4["wy 网易云音乐"]
        B5["mg 咪咕音乐"]
    end

    subgraph USER["自定义源 · user_api_*"]
        U1["core/userApi.ts<br/>读取脚本 → loadScript"]
        U2["UserApiModule（Java）+ QuickJS<br/>沙箱执行，事件驱动"]
    end

    REQ["utils/request.js<br/>超时 · 取消 · 响应体上限分流"]

    A1 --> SW
    A2 --> SW
    SW -->|"kw / kg / tx / wy / mg"| BUILTIN
    SW -->|"user_api_xxx"| U1 --> U2
    BUILTIN --> REQ
    U2 --> NET["用户脚本自行发请求 / 或经原生桥回调"]
    REQ --> NET
    U2 -. "脚本加载失败：回退到第一个可用内置源" .-> SW

    subgraph NATIVE["Rust 原生源 · liblx_music_android.so"]
        N1["musicSdk/native-source.ts 适配器<br/>RustSourceModule.kt（RN 模块 RustSource）<br/>MusicSourceBridge.kt → music_source_ffi.rs"]
    end
    BUILTIN -. "common.apiSource = native 时<br/>search / getMusicUrl / getLyric / getPic 改走原生" .-> N1
```

## 1. 官方音源（JS，当前实际生效）

目录：`src/utils/musicSdk/`，每个源一个目录，统一由 `index.js` 汇总：

```js
// src/utils/musicSdk/index.js（节选）
const sources = { sources: [
  { name: '酷我音乐', id: 'kw' },
  { name: '酷狗音乐', id: 'kg' },
  { name: 'QQ音乐',  id: 'tx' },
  { name: '网易音乐', id: 'wy' },
  { name: '咪咕音乐', id: 'mg' },
], kw, kg, tx, wy, mg }
```

| 源 id | 目录 | 典型模块 | 备注 |
| --- | --- | --- | --- |
| `kw` | `musicSdk/kw/` | `musicSearch`、`songList`、`leaderboard`、`lyric` + `decodeLyric.js`、`comment`、`hotSearch`、`tipSearch`、`pic`、`album`、`util` | 歌词含加密格式解码 |
| `kg` | `musicSdk/kg/` | 同上 + `musicInfo`、`singer`，`vendors/` 第三方 SDK（含签名/加密实现） | 体积最大的源 |
| `tx` | `musicSdk/tx/` | `musicSearch`、`songList`、`leaderboard`、`lyric` + `qrcDecode.js`、`musicInfo`、`comment`、`hotSearch`、`tipSearch`、`utils/` | QRC 歌词解密在 JS 侧 |
| `wy` | `musicSdk/wy/` | `musicSearch`、`songList`、`leaderboard`、`lyric`、`musicDetail`、`musicInfo`、`comment`、`hotSearch`、`tipSearch`、`utils/` | eapi/weapi 加密在 `utils/` |
| `mg` | `musicSdk/mg/` | `musicSearch`、`songList`、`leaderboard`、`lyric`（含 MRC 解密）、`musicInfo`、`comment`、`hotSearch`、`tipSearch`、`utils/` | `songId.js` 做 ID 映射 |

其余文件：

- `api-source.js` / `api-source-info.ts`：内置音源列表与 `supportQuality`（各源支持的音质档位）。
- `options.js`：请求选项。
- `versionChars.ts`：版本相关字符处理。
- `index.js` 还导出跨源能力，例如 `searchMusic({ name, singer, source, limit })` 会在除指定源外的其他源中并发搜索（用于换源/匹配）。

### 1.1 统一 HTTP 层 `src/utils/request.js`

- 两种取数路径：
  - `fetchData(url, { timeout = 15000, binary, ... })`：基于 `fetch` + `AbortController`，超时中止；
  - 旧式 `request()`：基于 `XMLHttpRequest`，默认 `timeout = 8000`，返回带 `abort()` 的对象。
- **响应体上限按类型分流**（v1.9.6 修复 issue #26 后）：
  - 文本响应 `MAX_TEXT_BYTES = 8 * 1024 * 1024`（8MB）；
  - 二进制/音频响应 `MAX_BINARY_BYTES = 64 * 1024 * 1024`（64MB）；
  - `HEAD` 请求不做体积限制（`isHeadRequest ? Infinity : ...`），避免无损音乐预检误判；
  - 超过上限统一抛出"响应过大"类错误，触发上层换源或刷新 URL。
- 错误文案本地化（超时、网络错误等），并供 `errorHandle.ts` 识别为网络类 `WARN`。

### 1.2 音质与 URL 刷新

- 音质档位由 `supportQuality[apiId]` 决定，取 URL 时若目标档位不可用会按音质从高到低降级。
- 播放过程中 URL 失效（403/404/超时）时，`core/player` 会调用 `setMusicUrl` 重新获取并 `setResource`；同一首歌有刷新次数上限，避免死循环。

## 2. 自定义源（userApi，QuickJS 沙箱）

LX Music 的核心扩展点：用户导入的 `.js` 脚本由原生 **QuickJS** 执行，而不是评估 JS 引擎。

```mermaid
sequenceDiagram
    autonumber
    participant S as 设置页 / 自定义源管理
    participant C as core/userApi.ts
    participant N as utils/nativeModules/userApi.ts
    participant M as UserApiModule (Java)
    participant Q as QuickJS（JavaScriptThread）
    participant B as 回调桥（api-action 事件）

    S->>C: importUserApi / setUserApi(apiId)
    C->>C: 校验脚本、写入本地存储、更新 store/userApi
    C->>N: loadScript({ ...info, script })
    N->>M: UserApiModule.loadScript(ReadableMap)
    M->>Q: 初始化 QuickJS 上下文并执行脚本
    Q->>B: 发出 request / response 等动作
    B->>N: NativeEventEmitter 'api-action'
    N->>C: onScriptAction → 执行网络请求等
    C->>N: sendAction(action, data) 回传结果
    N->>M: 回调到 QuickJS
    C->>C: destroy() 时销毁上下文
```

- 入口：`core/apiSource.ts` 的 `setApiSource(apiId)`：
  - 若 `apiId` 匹配 `^user_api`，调用 `setUserApi(apiId)` 加载脚本；
  - 加载失败时自动回退到 `apiSourceInfo` 中第一个未禁用的内置源，并更新设置；
  - 切回内置源时调用 `destroyUserApi()`，并刷新 `global.lx.qualityList = musicSdk.supportQuality[apiId]`。
- 脚本与宿主的通信：
  - Java 侧：`UserApiModule`（`loadScript / destroy / addListener / removeListeners`），`QuickJS`、`JavaScriptThread`、`JsHandler`、`Console`、`HandlerWhat`、`UtilsEvent`；
  - TS 侧：`utils/nativeModules/userApi.ts` 的 `sendAction`、`onScriptAction`（事件名 `api-action`）、`Actions / ActionsEvent` 类型；
  - 初始化逻辑：`core/init/userApi/index.ts` 与 `request.js`（宿主代发请求）。
- `core/userApi.ts` 还负责：`importUserApi`、`removeUserApi`、`setUserApiAllowShowUpdateAlert`、状态/列表 action、`log`。
- 设置页入口：`src/screens/Home/Views/Setting/settings/CustomSource/index.tsx`。

> 另有一个遗留的 Java 模块 `RustBridgeModule`（`NativeModules.RustBridge`）同样基于 QuickJS 思路实现 `initEngine / loadSource / search / getMusicInfo / getSources / removeSource / validateCode`，TS 封装在 `utils/rust/index.ts`，被自定义源界面引用。它**与 Rust 无关**，只是历史命名的延续。

## 3. Rust 原生源

| 实现 | 位置 | 状态 |
| --- | --- | --- |
| kw / kg / mg | `src/rust/src/sources/{kw,kg,mg}.rs` | `SourceManager` 已注册，但 `src/rust` 的 JNI 音源函数走的是 `js_engine`，未路由到 `native_*`；详见 [Rust-Core](Rust-Core) 1.3 |
| tx / wy | `src/rust/src/music_source.rs`（`register_js` 占位） | 依赖 rquickjs 特性 `js-engine`，release 构建未启用 |
| kw / kg / tx / wy / mg 五源全原生 | `rust-core/crates/music-source/src/sources/` | **已接入**：`crates/android/src/music_source_ffi.rs` 导出 JNI → `MusicSourceBridge.kt` → RN 模块 `RustSource` |

接入方式是“包装内置源”，而不是新增一个假源：`src/utils/musicSdk/index.js` 的 `wrapSource()` 在每个源对象上判断 `isNativeMode()`，为真时把 `search / getMusicUrl / getLyric / getPic` 等改派到 `native-source.ts` 的适配器。`isNativeMode()` 要求原生库就绪（`initNativeSource()` 成功）且 `common.apiSource === 'native'`（`NATIVE_API_ID`）；任一条件不满足即保持 JS 路径，缺 `.so` 时功能降级而不是崩溃。

- 音质档位：`api-source-info.ts` 为 `native` 声明 `128k / 192k / 320k / flac / flac24bit`，五源一致。
- 原生返回的歌曲内部标识（mid / hash / 音质）随歌曲元数据带回，供后续取 URL 复用。
- 单步超时在 Rust 侧统一为 20s（`STEP_TIMEOUT`），跨源搜索 60s；所有导出经 `catch_unwind` 包裹。

## 4. 音乐平台账号登录（原生）

部分能力需要登录态（QQ 的 `q3/qt3` 签名参数、网易云的会员曲目、酷狗的 `hash mid` 等）。登录流程全部写在 Rust 侧，JS 只负责出码、轮询调度与展示：

| 平台 | 源 id | 登录方式 | 凭据键 | 关键落盘内容 |
| --- | --- | --- | --- | --- |
| QQ 音乐 | `tx` | Passport 扫码（`xui/getqrcode` → `ptui/check_scan` → 换 `musickey`） | `tx` | `musickey` + `refresh_token`（可续期 `skey/p_skey`） |
| 网易云音乐 | `wy` | 二维码 + 稳定 PC 客户端指纹 cookie | `wy` | `MUSIC_U`（+ 指纹 cookie） |
| 酷狗音乐 | `kg` | 扫码 | `kg` | `token` / `userid` |
| 酷我音乐 | `kw` | **仅 Cookie 导入**（官方没有 Web 扫码接口） | `kw` | `user` / `token` |

调用链：`screens/Home/Views/Setting/settings/Other/MusicAuthSettings.tsx` → `core/musicAuth.ts`（`useSyncExternalStore` 快照 + 保活）→ `utils/nativeModules/rustSource.ts`（统一 `{ok,data,error}` 信封）→ `RustSourceModule.kt`（串行 worker）→ `MusicSourceBridge.kt` → `music_source_ffi.rs`（`catch_unwind`）→ `rust-core/crates/music-source/src/{qq,wy,kg,kw}_auth.rs`。

- 凭据落盘由 `CredentialStore` 负责（见 [Security](Security) 第 6 节），JS 侧 `CredentialKey` 即上表的 `tx / wy / kg / kw`。
- 启动流水线 `core/init/index.ts` 并行执行 `initNativeSource()` 与 `initMusicAuth()`；后者读取本地凭据 → 调用对应 `*SetCredential` 注入 Rust 内存态 → 按平台做 `*Validate` 保活，QQ 还会在会话密钥失效时用 `refresh_token` 续期。
- 四个平台都已登录后，设置页该卡片整体收起（全部 `loggedIn` 为真即 `return null`），因此“卡片消失 + 凭据文件更新”就是登录成功的可见信号。
- 二维码在前端本地渲染成 PNG（原生返回链接或 base64），UI 轮询节奏 2s，原生侧另有节流。

> **汽水音乐（qishui）已移除**：`rust-core` 内曾实现 ByteDance Passport 扫码（`qishui_auth.rs`），但其 `check_qrconnect` 在出口 IP 层面被持续限流（`error_code=7`，全新二维码的第一次轮询即被拒），无法完成可复现验证，已在 v1.9.4-preview 阶段整体删除（Rust 模块、JNI 导出、Kotlin 声明、store 与设置页卡片、三份 i18n）。如需重新接入，先换网络出口验证服务端是否放行，**不要**用签名伪造或绕过风控的方式实现。

## 5. 换源与匹配

- 当某首歌在当前源无法获取 URL、或连续播放失败时，会按"同名/同歌手/时长相近"到其它音源查找替代歌曲（跨源搜索由 `musicSdk/index.js` 的 `searchMusic` 提供）。
- v1.9.1 起对自动换源匹配机制做过优化（见 `publish/version.json` 历史记录）。
- 搜索结果与歌单的"全部音源"模式在低内存车机上改为**串行请求**，降低内存峰值，并写入诊断面包屑（来源/页数/结果数）。

## 6. 维护提示

- 新增/修改内置源逻辑时，请同步检查 `supportQuality`（`api-source-info.ts`）与 `core/version.ts` 的音质提示。
- 内置源的接口随时可能变化；修复时优先最小改动，并在 `publish/version.json` 的 `desc` 中写明影响的源。
- Rust 侧改音源前先看 [Rust-Core](Rust-Core) 的"两套 Rust"说明，避免改错工程。
- 新增一个平台的登录方式需要同步改六处：`music-source/src/<平台>_auth.rs` → `crates/android/src/music_source_ffi.rs` → `MusicSourceBridge.kt` + `RustSourceModule.kt` → `utils/nativeModules/rustSource.ts` → `core/musicAuth.ts`（含 `CredentialKey`）→ 设置页卡片与三份 `src/lang/*.json`。
