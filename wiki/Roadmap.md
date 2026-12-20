# 版本演进与路线图

## 1. 这个 fork 的定位

- 起点：fork 自 [lyswhut/lx-music-mobile](https://github.com/lyswhut/lx-music-mobile)，保留原 React Native UI 层，尝试用 Rust 重写核心。
- 实际落地：Rust 以 `liblx_music_core.so`（`src/rust`）的形式打包进 APK，具备完整的 JNI 播放器状态机/歌词引擎/音频解码/原生音源实现，但主干仍由 JS 层承担；`rust-core/` 是下一代重写的并行工作区。
- 维护重点：在**同步上游**的基础上，针对**车机（低内存、无 logcat、Android 5/6）**做稳定性、可观测性与防重打包加固。
- 版本策略：`version` 与上游对齐（当前 `1.9.4`），fork 自身修复以递增 `versionCode` + 预览 tag（`v1.9.4-preview.N`）发布，版本号字符串不变。

## 2. 时间线

```mermaid
timeline
    title xcqm12/lx-music-rust 版本演进
    2026-06 初始化 : 建仓与初版 README : README_RUST_REWRITE / RUST_INTEGRATION_GUIDE : rust-core 工作区搭建
    2026-06 v1.8.5 : SafeText 组件 : react-native/no-raw-text : rust-core 多架构编译修复
    2026-06 v1.8.6 : Text 崩溃修复 : 正式版签名打包 : ESLint 规则
    2026-11 v1.9.1 : 同步上游 v1.9.1 : 恢复 SevenZeroMeowTeam 正式签名 : CI 全自动构建发布
    2026-11 v1.9.2 : 同步上游 v1.9.2 : 默认禁用音频卸载 : 更新指向 fork 仓库
    2026-11 v1.9.3 : 车机闪退加固 : CrashSaver / Rust 库缺失降级 / JNI panic 防护 / largeHeap
    2026-11 v1.9.4 : 车机适配 : 自动上报 GitHub Issues（SSH 中转优先/直连兜底） : 本地签名校验自毁
    2026-11 车机深度适配 : 443 HTTPS 上报通道 : 服务器端二次校验 : 面包屑与 ANR 监测
    2026-11 v1.9.5~1.9.7 : 搜索闪退修复 : 自动上报误报治理 : 无损误伤修复 : 服务器端二次校验（integrity-verify）
    2026-12 v1.9.4 (85) : 正式版版本号对齐上游 : 应用内更新改用 versionCode 判定
    2026-12 (86 / preview.3) : 检查更新并行镜像 + 20s 兜底 : 更新窗口空白 : 日志无法清空 : 同步/队列错误降噪
    2026-12 v1.9.4 (88~89) : 无损预检 HEAD 不限体积 : 清单固定 @main 并忽略无 versionCode 旧清单
```

### 各阶段要点（摘自 `CHANGELOG.md` 与 `git log`）

| 版本 / 日期 | 主题 | 关键变更 |
| --- | --- | --- |
| 2026-06 初始阶段 | Rust 重写起步 | 仓库建立；`rust-core/` 五源原生实现与工作区搭建；早期 TurboModule/C++ 设想（残留于 `src/android`、`src/cpp`）；README 与集成指南 |
| 1.8.5 | Rust 核心模块整理 | `SafeText` 组件；`crypto` 重写；JNI 生命周期修复；多架构构建 |
| 1.8.6 | 文本渲染稳定性 | 修复 `Text strings must be rendered within a <Text>`；ESLint `react-native/no-raw-text`；正式签名打包配置 |
| 1.9.1 | 同步上游 1.9.1 | 自动换源匹配优化；歌曲菜单「清理缓存」；恢复正式签名；CI 全自动构建发布（后修正为编译 `src/rust`） |
| 1.9.2 | 同步上游 1.9.2 | kg 歌单修复；默认禁用音频卸载；更新检查改指 fork 仓库 |
| 1.9.3 | 车机闪退加固 | 原生崩溃落盘（CrashSaver）；largeHeap；播放器初始化降级重试；Rust 库缺失不闪退 + JNI `catch_unwind`；CI 签名校验 |
| 1.9.4 | 车机适配（fork 首个 1.9.4） | 错误日志自动上报（SSH 中转优先/直连兜底，后增 HTTPS 443 中转）；防重打包本地自毁；主题切换闪退修复 |
| 1.9.4 预览阶段 | 深度适配与降噪 | 2G+32G 车机内存优化；面包屑 + ANR 看门狗 + 退出原因；歌单/联想词搜索 `removeClippedSubviews` 闪退修复；443 HTTPS 上报通道；`memory.trim` 降噪；服务器端二次校验（`integrity-verify`）；自动上报误报治理 |
| 1.9.5 | 搜索闪退与上报治理 | 歌单/联想词搜索闪退彻底修复；歌单「全部音源」低内存串行；日志仅含运行信息时不上报；`memory.trim` 仅在 `lowMemory=true` 时记录 |
| 1.9.6 | 上报二次治理 | 网络类拒绝降为 WARN；30s 去重；无新 ERROR 闸门；issue 标题修复 |
| 1.9.7 | 无损误伤修复 | 响应上限按类型分流（8MB 文本 / 64MB 二进制）；上报标题分诊 |
| 1.9.4（85） | 与上游版本号对齐 | 同步上游 v1.9.4；应用内更新改用 `versionCode` 判定；此前的 1.9.4~1.9.7 修复全部并入 |
| 1.9.4（86，预览） | 同步/诊断 | `Connect service failed` 不再产生未处理拒绝（#19）；良性退出不记崩溃 |
| 1.9.4-preview.3（87） | 更新与日志体验 | 4 镜像并行 + 8s/20s 超时；更新窗口空白；日志无法清空；检查状态边界；清单支持 `tag` 字段 |
| 1.9.4（87 正式资产替换） | 清单去 tag | 正式版 v1.9.4 资产替换为 87 修复构建，清单移除 `tag`，新旧客户端由同一正式资产交付 |
| 1.9.4（88） | 三项 issue 修复 | 无损预检 HEAD 不限体积（#26）；`queue_exhausted` 不再报错（#25）；同步缺授权码不报错（#27） |
| 1.9.4（89，当前） | 清单镜像 | jsDelivr 固定 `@main`；忽略无 `versionCode` 的旧清单，避免提示安装旧 1.9.7 预览版 |

> 上表中 "1.9.4（85）" 及之后为同一版本字符串下递增的 versionCode；提交历史中可见 `chore(update): 版本清单指向 …` 系列提交。

## 3. Rust 迁移现状与路线

```mermaid
flowchart LR
    subgraph NOW["现在"]
        N1["JS 主干<br/>musicSdk · TrackPlayer · lrc-file-parser"]
        N2["src/rust<br/>player / lyric / audio / kw·kg·mg<br/>JNI 可用但音源未路由"]
        N3["rust-core<br/>5 源 · CPAL · 四格式歌词<br/>未接线"]
    end
    subgraph NEXT["下一步（建议顺序）"]
        S1["1. 明确替换边界<br/>先接 PlayerEngine + LyricEngine 或先接 music-source？"]
        S2["2. 打通音源<br/>JNI 路由到 SourceManager 或补 Kotlin 侧 JS 源调用"]
        S3["3. 决定 rust-core 去留<br/>新建 com.lx.music.* 桥接或把符号迁到 cn.toside.*"]
        S4["4. 渐进切换<br/>按设置开关灰度，保留 JS 回退"]
    end
    NOW --> NEXT
```

| 差距 | 说明 | 建议 |
| --- | --- | --- |
| `src/rust` 音源 JNI 未路由 | `searchMusic / getMusicUrl / getLyric / getPic / getSources / loadSource` 走 `js_engine` 且被 `js-engine` 特性门控，release 构建未启用 | 要么把原生源接入 JNI（`SourceManager::native_*`），要么开启 `js-engine` 并验证 rquickjs 在 Android 的构建与体积 |
| 音频 JNI 未声明 | `audio*` 8 个函数在 Kotlin 无 `external fun` | 接入 `RustBridgeKotlin` 并在 JS 侧替换或补充 ExoPlayer 路径 |
| `LXMusicCoreModule` 无活跃调用方 | TS 侧只有未被引用的 `utils/lxMusicCore.ts` | 规划新接口时一并设计事件/进度回调（当前仅轮询 `playerGetState`） |
| `rust-core` 桥接类不存在 | JNI 符号指向 `com.lx.music.*`（早期 Compose 版本包名） | 重命名符号或新建对应包；补 `cargo ndk` 交叉编译验证 |
| 双份加密/歌词/音源实现 | `src/rust` 与 `rust-core` 功能重叠 | 收敛为一份，避免修 bug 时两边不同步 |

## 4. 同步上游检查清单（维护者）

1. `git fetch upstream`（lyswhut/lx-music-mobile），合并/变基上游 release 到 `main`。
2. 处理冲突时保留本 fork 的加固文件：
   `AppIntegrity.kt`、`CrashSaver.kt`、`Diagnostics.kt`、`MainApplication.java` 的安装顺序、`utils/errorHandle.ts`、`utils/errorReport.ts`、`utils/integrityCheck.ts`、`utils/version.js`、`core/version.ts`、`config/{reportRelay,reportToken,integrityRelay}.ts`、`plugins/player/*` 中的降级与 `catch`、`utils/request.js` 的分流上限。
3. 检查上游 `package.json` 的 `version`；若对齐上游版本号，确保本 fork 的 `versionCode` 继续大于历史值。
4. 检查上游是否改动了 `react-native-track-player` 引用、`lrc-file-parser` 版本、RN 版本、媒体键事件名。
5. 更新 `CHANGELOG.md` 与 `publish/version.json`（`version / versionCode / desc / history`）。
6. 本地跑 `npm run lint`、`npm run build-test`、`cd src/rust && cargo test`。
7. 推送 `main`，等待 `release.yml` 完成并核对签名校验通过、Release 资产齐全（arm64-v8a / armeabi-v7a / universal）。
8. 如为预览版：按 [App-Update](App-Update) 第 4 节创建预览 tag 并在清单中写 `tag`。

## 5. 已知待办 / 想法池

- `rust-core` 的接入与收敛（见第 3 节）。
- 清理早期残留：`src/android/`、`src/cpp/`、`android/app/src/main/cpp/`、`android/settings.gradle.kts`、`android/README.md`、`README_RUST_REWRITE.md`、`RUST_INTEGRATION_GUIDE.md`、`scripts/build-hybrid.ps1`、`src/utils/lxMusicCore.ts`。
- `upload-artifact` 复合动作仍保留 x86/x86_64 上传步骤，但发布已只产 ARM 双架构 + universal，可按需精简。
- `IntegrityRelay.ts` 缺少独立生成脚本（目前需手工调用 `lib-obfuscate.mjs`）。
- 车机低内存场景的持续观察：面包屑中的 `memory.trim` / `heap` 数据可用于后续调优。

> 本页的时间线基于 `git log` 与 `CHANGELOG.md` / `publish/version.json` 整理；早期预览版号（1.9.4~1.9.7）与正式版号（1.9.4 + versionCode）的对应关系以 CHANGELOG 为准。
