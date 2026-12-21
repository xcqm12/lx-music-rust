# 故障排查

本页分两部分：**用户 / 车机侧问题**（看不到 logcat 时如何取证）与**开发 / 构建侧问题**（本地编译、CI、签名）。原则：先看「设置 → 其他 → 错误日志」，那里已经合并了 JS 错误、原生崩溃（`crash-*.txt`）、上次运行的面包屑和退出原因。

## 1. 如何取证（车机尤其重要）

| 想看的 | 位置 / 入口 | 说明 |
| --- | --- | --- |
| 综合错误日志 | 设置 → 其他 → 错误日志 | `error.log`，启动时已并入 `breadcrumbs.log` 与 `crash-*.txt` |
| 上次运行的最后操作 | `error.log` 中的 `[BREADCRUMBS]` 段 | 来源 `filesDir/diagnostics/breadcrumbs.log`，合并后删除 |
| 原生崩溃 / 疑似 ANR | `error.log` 中的 `[CRASH]` 段 | 来源 `filesDir/crash/crash-*.txt`，最多保留 5 个，合并后删除 |
| 系统退出原因 | `[exit] REASON` 面包屑（API 30+） | `EXIT_SELF / USER_REQUESTED / ANR / LOW_MEMORY / ...` |
| 低内存事件 | `memory.trim` / `memory.low` 面包屑 | 仅在系统确认低内存时记录 `trim`，自带 `avail / heap` 快照 |
| 上传状态 | AsyncStorage `@error_report_state` | `lastAttemptAt / lastUploadAt / lastLogHash / lastUploadedErrorCount / errorCountTotal` |

- 日志无法在应用内清空是历史问题（已修复）：现在 `clearLogs()` 先删后重建空文件，即使 unlink 失败也不会中断；但已合入 `error.log` 的崩溃段只能靠「清空日志」移除，不会立刻重新生成。
- 若怀疑是重打包校验与服务器联动的误杀，先查 `error.log` 末尾；`DENY` 仅在**服务器返回 `DENY <指纹>` 且该指纹与本地实测一致**时才触发自毁，其它情况一律放行（见 [Security](Security)）。

## 2. 用户 / 车机侧常见问题

### 2.1 检查更新失败、卡在「检查中」或提示未知版本

| 现象 | 原因 | 处理 |
| --- | --- | --- |
| 一直转圈 | 旧版顺序重试且 raw 被黑洞；现为 4 源并行 + 单源 8s + 整体 20s `withTimeout` | 确认版本 ≥ versionCode 86；20s 后必然离开 `checking` |
| 提示已是最新但实际有更新 | 早期版本只看字符串比较 | 现以 `versionCode` 为准（缺失 `versionCode` 的清单会被直接丢弃） |
| 提示安装 `1.9.7` 预览版 / 安装失败 | 旧清单来自 jsDelivr 无 `@main` 解析到旧 tag | 清单已固定 `@main`（`raw.githubusercontent main` + `cdn/fastly/gcore.jsdelivr @main`）；清一次应用缓存后重试 |
| 更新弹窗空白 | 首次检查未完成 | 现用 `localVersionInfo` 兜底；等首次检查结束即可 |
| 点「打开更新窗口」没反应 | overlay 被返回键/手势关闭后未重置标志 | 已由 `resetModalVisible()` 修复 |
| 忽略版本后又提示 / 不能分别忽略预览与正式版 | 忽略键现为 `tag ?? version` | 升级到最新版 |

下载地址规则见 [App-Update](App-Update)：`releases/download/{tag 或 v版本号}/lx-music-mobile-v{version}-{abi}.apk`，ABI 顺序 `arm64-v8a → armeabi-v7a → x86_64 → x86 → universal`。

### 2.2 无损音乐被误判 / 提示无版权或无法播放

- 响应体上限已按类型分流：文本 8MB、二进制 64MB；**无损预检的 HEAD 请求不再受体积限制**（issue #26）。刷新音源或换网络重试。
- 仍是旧行为说明版本低于 versionCode 88。
- 换源失败、`queue_exhausted` 属于队列播完的常态，不应出现在错误日志里（issue #25）。

### 2.3 搜索 / 歌单 / 联想词闪退

- 低内存车机上 `removeClippedSubviews` 曾导致列表闪退，已关闭相关用法；「歌单 · 全部音源」改为低内存串行搜索。
- 若仍闪退：查 `error.log` 是否有 `[CRASH]` 或 `[NATIVE CRASH]`；附带 `memory.trim` 快照与 `heap` 数据可判断是否 OOM。

### 2.4 同步报错

| 提示 | 性质 | 处理 |
| --- | --- | --- |
| `Connect service failed` | 离线常态（服务未启动 / 地址不可达） | 记 `WARN`，不上报；检查同步服务与网络 |
| `Missing auth code` | 本机无该服务器授权码 | 重新输入授权码连接一次；记 `WARN`，不上报 |
| 服务端版本不匹配 | `/hello` 协议协商失败 | 升级客户端或 [lx-music-sync-server](https://github.com/lyswhut/lx-music-sync-server) 到兼容版本 |

### 2.5 日志不断提示「无实际错误内容」或自动上报没动静

- 自动上报需要同时满足：开关开启、不在上传中、日志非空、对自动触发存在真实 `ERROR`（`hasRealError`）、距上次尝试 ≥ 30 分钟、距上次成功 ≥ 6 小时、日志尾部 hash 变化、**且 ERROR 计数较上次上报增加**。
- 想立即上报：在错误日志页点「立即上传」（`manual` 跳过节流与 `hasRealError` 过滤）。
- 若提示中转限流/重复（`skipFallback`），客户端不会再回退后续通道。

### 2.6 应用被清空数据 / 自行退出

这是防重打包的双层校验触发了 `selfDestruct` 的唯一预期路径：安装包签名证书与构建期 `SIGNING_CERT_SHA256` 不一致（本地层），或服务器白名单明确拒绝且指纹与本地一致（服务端层）。正常从 Releases 下载的包不会触发；debug 构建完全跳过。详见 [Security](Security)。

## 3. 开发 / 构建侧常见问题

### 3.1 运行时找不到 Rust 库 / `UnsatisfiedLinkError`

| 检查项 | 说明 |
| --- | --- |
| `android/app/src/main/jniLibs/<abi>/liblx_music_core.so` 是否存在 | `src/rust` 需先用 `cargo ndk` 编到该目录，`assembleRelease` 不会自动编译 Rust |
| 是否只编了 debug 或漏了 `--release` | 命令：`cd src/rust && cargo ndk -t armeabi-v7a -t arm64-v8a -o ../../android/app/src/main/jniLibs build --release` |
| NDK 版本 | 固定 `26.1.10909125`，CMake `3.18.1`；版本不符 `cargo ndk` 或 Gradle 会报错 |
| 缺库时会怎样 | 原生侧对缺失/加载失败做了降级，不会直接闪退；但 JNI 播放器/歌词引擎不可用，播放回退到 JS 侧 |

注意 `RustBridgeModule`（Java QuickJS 自定义音源引擎）与 `src/rust` 无关；`src/rust` 的 JNI 类名是 `cn.toside.music.mobile.RustBridge`（Kotlin `RustBridgeKotlin.kt`）。`rust-core/crates/android` 的符号指向 `com.lx.music.*`，其中只有 `musicsource.MusicSourceBridge`（`liblx_music_android.so`）已接线，供 RN 模块 `RustSource` 使用。

### 3.1.1 原生音源 / 音乐平台登录不可用

| 检查项 | 说明 |
| --- | --- |
| `jniLibs/<abi>/liblx_music_android.so` 是否存在 | 缺它 = `native` 音源与「设置 → 其他 → 音乐源账号」全部停用；`auto-build.yml` 不编译 Rust，用它产出的包测原生功能前必须确认该库已打进 APK |
| `NativeModules.RustSource` / `CredentialStore` 是否就绪 | JS 侧 `isNativeSourceReady()` 与 `isCredentialStoreAvailable()` 为假时会自动回退到 JS 音源路径，UI 不报错也不闪退 |
| Android 版本 < 6.0 | `CredentialStore` 依赖 Keystore AES-GCM，低版本按“不可用”处理，凭据无法保存 |
| 登录卡片根本不显示 | 四个平台（QQ / 网易云 / 酷狗 / 酷我）**都已登录**时该卡片整体收起，属预期行为；确认方式是凭据文件 `shared_prefs/credential_secure.xml` 出现对应键名 |
| 酷我为什么没有扫码按钮 | 官方没有 Web 扫码登录接口，只提供 Cookie 导入（界面已写明） |
| 汽水音乐去哪了 | 曾在 `rust-core` 实现 ByteDance Passport 扫码，因 `check_qrconnect` 在出口 IP 层被持续限流无法验证，已在 v1.9.4-preview 阶段整体移除；重新接入前先看 [Music-Sources](Music-Sources) 第 4 节的告警 |

### 3.2 音源 JNI 总返回空

`src/rust` 的 `loadSource / searchMusic / getMusicUrl / getLyric / getPic / getSources` 目前路由到 `js_engine`（rquickjs），并受 `js-engine` 特性门控；默认特性为空，CI 发布构建也未启用 → 返回 `"[]"` / `"null"` / `"JS engine not available"`。原生 kw/kg/mg 源虽已注册进 `SourceManager`，但没有 JNI 导出调用它们。属**已知现状**而非环境故障，见 [Rust-Core](Rust-Core)。

### 3.3 构建报错与签名守卫

| 现象 | 原因 | 处理 |
| --- | --- | --- |
| `release.yml` 在 `apksigner verify` 阶段失败 | 证书主题含 `Android Debug`，说明 `KEYSTORE_*` secrets 缺失、回退到了 `debug.keystore` | 配置 `KEYSTORE_*` secrets 或本地 `android/keystore.properties` / `MYAPP_UPLOAD_*` Gradle 属性 |
| 本地 release 签名用错 keystore | 签名优先级：`MYAPP_UPLOAD_*` 属性 → `android/keystore.properties` → `debug.keystore` | 按优先级放置配置；`BuildConfig.SIGNING_CERT_SHA256` 会随实际 keystore 变化 |
| 新版本装好后被服务器 `DENY` 自毁 | 换证书后未先更新服务器白名单 | **先**把新证书 SHA-256（冒号分隔小写）加入 `/etc/report-relay/allow_certs`，**再**发布 APK |
| 误发 debug key 包 | 同上守卫 | 更新 `KEYSTORE_*` 后重跑 CI |

### 3.4 其它构建问题

- Node 版本：开发与 `release.yml` 使用 `.nvmrc`（v18），`build-test.yml` 用 Node 20；Java 17（Microsoft OpenJDK）；Rust 需安装 4 个 Android target（见 [Build-and-Release](Build-and-Release)）。
- `assembleRelease` 只产出 `armeabi-v7a, arm64-v8a`，另有 universal APK；versionCode 拆分规则为 `package.json 的 versionCode * 1000 + abiCode`（armeabi-v7a=1 / x86=2 / arm64-v8a=3 / x86_64=4），universal 保持原 versionCode。
- 检查更新/清单类问题改的是 `publish/version.json`（`version`、`versionCode`、`desc`、可选 `tag`、`history`），改完记得提交到 `main`。
- 混淆凭证文件（`src/config/reportRelay.ts`、`reportToken.ts`、`integrityRelay.ts`）**不要手改**；轮换方式见 [Security](Security) 第 2.3 节。

## 4. 相关页面

- [Observability](Observability)：日志格式、上报闸门与通道
- [Security](Security)：双层校验与 fail-open 边界
- [Sync](Sync)：同步认证与错误语义
- [App-Update](App-Update)：更新检查与下载
- [Build-and-Release](Build-and-Release)：环境、CI 与发布流程
- [Rust-Core](Rust-Core)：Rust 两套实现的现状与差距
