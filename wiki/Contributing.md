# 贡献指南

本仓库是 [lyswhut/lx-music-mobile](https://github.com/lyswhut/lx-music-mobile) 的 fork，维护重心是**同步上游**并叠加**车机稳定性、可观测性与防重打包加固**。提交前请先读 [Roadmap](Roadmap) 的「同步上游检查清单」。

## 1. 分支与 PR 流程

```mermaid
flowchart LR
    F["fork / feature 分支"] -->|"PR"| D["dev"]
    D -->|"PR 触发 build-test.yml<br/>Node 20 · lint · build-test"| D
    D -->|"合并"| M["main"]
    M -->|"push 触发 release.yml<br/>构建 + 签名校验 + Release + tag"| R["GitHub Release<br/>v{version}"]
    B["beta 分支 push"] -->|"beta-pack.yml<br/>assembleRelease"| BA["Artifacts"]
    M -.->|"需预览发布时手工建 tag<br/>+ 更新 publish/version.json"| P["v{version}-preview.N"]
```

- 日常开发提交到分支后向 `dev` 提 PR（`build-test.yml` 校验 `npm run lint` 与 `npm run build-test`）。
- `main` 的 push 会触发正式发布流水线（`release.yml`），请勿把未验证的提交直接推到 `main`。
- 预览版发布见 [App-Update](App-Update) 第 4 节；正式版发布时从 `publish/version.json` 移除 `tag`。
- **不要**提交服务器 IP、私钥、Token 明文；`src/config/` 下的混淆文件由脚本生成（见 [Security](Security)）。

## 2. 代码约定

### 2.1 TypeScript / JS

- ESLint 规则以 `.eslintrc.cjs` 为准：`standard` + `react` + `react-hooks` + `react-native`，TS 文件叠加 `standard-with-typescript`。
- 关键规则：`react-native/no-raw-text: error`（文本必须包在 `<Text>` 或 `SafeText` 中，否则运行时崩溃）、`react-native/no-inline-styles: error`、`space-before-function-paren: never`、`comma-dangle: always-multiline`、`no-var`。
- 新增用户可见文本使用 `SafeText` 或 `<Text>`；不要绕过 lint。
- 本地校验：`npm run lint`、`npm run build-test`。

### 2.2 状态管理

- 没有 Redux。每个 store 位于 `src/store/<name>/`，通过 `global.state_event` 派发事件，页面用 `hook.ts`（`useState` + `useEffect` 订阅）或 `src/store/Provider/` 读取。
- 新增全局状态时沿用该模式，不要引入新的状态库。

### 2.3 日志与降噪（重要）

- 只有真正的异常才 `log.error`：它会触发 `errorReport.ts` 的合并上报。网络超时、`Connect service failed`、`Missing auth code`、`queue_exhausted` 等常态一律 `log.warn`（见 [Observability](Observability) 的网络类列表）。
- 面包屑只用 `breadcrumb(tag, detail)` / `breadcrumbWithMemory(tag)`；**禁止记录搜索词等隐私内容**，只记录长度、来源、页数等定位信息。
- 新增高频事件注意 30 秒去重与限频，避免 2GB 车机上刷屏。
- 播放器、原生模块调用保持降级与 `catch`，参考 `src/plugins/player/*` 的既有写法，避免未处理 Promise 拒绝。

### 2.4 原生层

- Android 原生位于 `android/app/src/main/java/cn/toside/music/mobile/`（Kotlin/Java 混编）；`MainApplication.java` 中注册顺序与 `onCreate` 调用顺序（`AppIntegrity → CrashSaver → Diagnostics → super.onCreate`）属于加固逻辑，改动需审慎。
- `src/rust` 内 JNI 导出必须经 `ffi_guard!` / `ffi_guard_value!` / `ffi_guard_void!` 包裹 `catch_unwind`，禁止 panic 穿透到 JVM。
- Rust 改动后跑 `cd src/rust && cargo test`。

### 2.5 提交信息

沿用仓库的 Conventional Commits 风格，常带 scope 与中文描述，并在括号中标注版本号与 issue，例如：

```text
fix(player,request,sync): 无损音乐预检误判/队列末尾复位报错/同步授权码未处理拒绝（issue #25 #26 #27，版本 1.9.4(88)）
fix(update): jsDelivr 固定 @main 并忽略无 versionCode 的旧清单
chore(update): 版本清单指向 1.9.4(89)
```

常见 `type`：`fix`、`feat`、`chore`、`build`、`ci`、`docs`。

## 3. 版本与发布需要同步改动的地方

| 文件 | 何时改 | 说明 |
| --- | --- | --- |
| `package.json` | 对齐上游版本号时 | `version` 与 `versionCode` 是构建的单一来源 |
| `publish/version.json` | 每次准备让客户端看到更新时 | `version / versionCode / desc / history`，预览版临时加 `tag` |
| `CHANGELOG.md` | 每次功能或修复 | 记录本次修复与对应 issue / versionCode |
| `publish/changeLog.md` | 发布流水线自动追加 | Release job 会把 `MD5` 追加到该文件，无需手改 |
| `src/config/reportRelay.ts` 等 | 仅轮换密钥时由脚本生成 | 禁止手改 |

`versionCode` 必须**单调递增**，客户端只认它判定新旧（`version` 字符串可能相对历史预览版回退）。

## 4. 本地开发与调试

```bash
# 依赖
npm ci

# 跑 lint / 类型构建测试
npm run lint
npm run build-test

# Rust 单元测试
cd src/rust && cargo test

# 编译 Rust 到 jniLibs（之后再做 Android 构建）
cargo ndk -t armeabi-v7a -t arm64-v8a -o ../../android/app/src/main/jniLibs build --release
```

- Metro / adb 调试脚本见 `package.json` 的 `scripts` 与 [Build-and-Release](Build-and-Release) 第 1 节。
- 修改 Rust 后需重新执行 `cargo ndk`（或对应 debug 构建脚本），Gradle 不会自动编译 Rust。
- 调试原生播放/歌词时，优先在真机或模拟器查看 `error.log` 与面包屑；车机问题请附带 `memory.trim` 与退出原因。

## 5. 文档

- 用户与架构文档集中在 `wiki/`（本 Wiki），提交大改动时同步更新对应页面。
- 若修改了更新流程、上报策略、加密校验或 Rust 现状，请同步 [App-Update](App-Update)、[Observability](Observability)、[Security](Security)、[Rust-Core](Rust-Core)。
