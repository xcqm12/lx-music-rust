# 构建、CI 与发布

## 1. 环境要求

| 工具 | 版本 | 来源 |
| --- | --- | --- |
| Node.js | 18（`.nvmrc` = `v18`） | CI 用 `node-version-file: .nvmrc` |
| Java | 17 | CI 用 `microsoft` 发行版 |
| Android SDK | `compileSdk 36`、`buildTools 35.0.0`、`minSdk 21`、`targetSdk 29` | `android/build.gradle` |
| Android NDK | `26.1.10909125` | `android/build.gradle`，CI 缺失时用 `sdkmanager` 安装 |
| Rust | stable + 4 个 Android target：`aarch64-linux-android`、`armv7-linux-androideabi`、`x86_64-linux-android`、`i686-linux-android` | `rustup target add ...` |
| cargo-ndk | 最新 | `cargo install cargo-ndk` |
| Gradle / AGP / Kotlin | Gradle 8.8 / AGP 8.6.1 / Kotlin 1.9.24 | `android/build.gradle`、`gradle-wrapper.properties` |
| CMake | 3.18.1 | 供 RN / 原生依赖使用 |

## 2. 本地构建

```bash
# 1) JS 依赖
npm ci

# 2) 编译播放器/歌词核心（src/rust）
cd src/rust
cargo ndk -t armeabi-v7a -t arm64-v8a -o ../../android/app/src/main/jniLibs build --release
# 输出：android/app/src/main/jniLibs/{armeabi-v7a,arm64-v8a}/liblx_music_core.so

# 2b) 编译原生音源 + 音乐平台登录（rust-core 工作区，包名 lx-music-android）
cd ../../rust-core
cargo ndk -t armeabi-v7a -t arm64-v8a -o ../android/app/src/main/jniLibs build --release -p lx-music-android
# 输出：android/app/src/main/jniLibs/{armeabi-v7a,arm64-v8a}/liblx_music_android.so
cd ..

# Windows 主机上 rust-core 的交叉链接需要 --target 垫片：直接把
# CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER 指向 NDK 的 clang.exe 会在链接期报
# `lld: error: unknown argument: -z`（宿主 triple 未带上），需要用一个小程序
# 先补 `--target=aarch64-linux-android21` 再转发参数；Linux/macOS 上 cargo-ndk 无此问题。

# 3) 打包 APK
cd ../../android
./gradlew assembleRelease --no-daemon        # 或 gradlew.bat（Windows）
# 可选：-PMYAPP_UPLOAD_STORE_FILE=... -PMYAPP_UPLOAD_KEY_ALIAS=... \
#        -PMYAPP_UPLOAD_STORE_PASSWORD=... -PMYAPP_UPLOAD_KEY_PASSWORD=...
```

调试：

```bash
npm start                                  # Metro
npm run dev                                # react-native run-android --active-arch-only
npm run menu                               # adb shell input keyevent 82（调试菜单）
npm run lint                               # ESLint（含 react-native/no-raw-text）
npm run build-test                         # 仅打 JS bundle 的快速构建检查
```

### 2.1 版本号与 APK 命名

- 版本号唯一来源：`package.json` 的 `version` 与 `versionCode`。`android/app/build.gradle` 用 `JsonSlurper` 读取后写入 `defaultConfig`。
- ABI 裁剪：`android/gradle.properties` 中 `reactNativeArchitectures=armeabi-v7a,arm64-v8a`，`abiFilters` 仅包含这两个 ABI。x86/x86_64 仅用于模拟器调试。
- APK 拆分（`splits.abi`，`universalApk true`）：
  - `lx-music-mobile-v{version}-{abi}.apk`，`versionCodeOverride = versionCode * 1000 + abiCode`，其中 `armeabi-v7a=1`、`x86=2`、`arm64-v8a=3`、`x86_64=4`；
  - `lx-music-mobile-v{version}-universal.apk`（不覆盖 versionCode）。
- Release 构建启用 R8（`minifyEnabled enableProguardInReleaseBuilds`）。
- `jniLibs.srcDirs = ['src/main/jniLibs']`——**不要**指向 `src/rust/target`（其下 `aarch64-linux-android/release/` 等非标准 ABI 目录会导致 `mergeReleaseNativeLibs` 失败）。

### 2.2 签名配置（本地）

`signingConfigs.release` 的优先级：

1. Gradle 属性 `MYAPP_UPLOAD_STORE_FILE / MYAPP_UPLOAD_STORE_PASSWORD / MYAPP_UPLOAD_KEY_ALIAS / MYAPP_UPLOAD_KEY_PASSWORD`（CI 用 `-P` 传入）；
2. `android/keystore.properties`（`storeFile / storePassword / keyAlias / keyPassword`）；
3. 回退到 `android/app/debug.keystore`（`androiddebugkey` / `android`）。

同时 `build.gradle` 在构建期从同一个 keystore 计算证书 **SHA-256 指纹**，注入 `BuildConfig.SIGNING_CERT_SHA256`，供运行时 `AppIntegrity` 本地校验使用（见 [Security](Security)）。

> 回退到 debug 签名是为了让本地构建不中断；**正式发布必须由 CI 的签名守卫拦截**（见 3.1）。

## 3. CI 工作流

| 工作流 | 触发 | 做什么 |
| --- | --- | --- |
| `release.yml`（"Build"） | push `main` / `lx-music-rust-old` | 编译 Rust（ARM 双架构）→ 签名的 Release APK → 签名校验 → 打 tag → 上传 Artifacts → 创建 GitHub Release |
| `auto-build.yml`（"Auto Build"） | push `main`、`workflow_dispatch` | 仅 `assembleRelease` 并上传 Artifacts（**不编译 Rust**、不建 Release） |
| `beta-pack.yml`（"Build Beta"） | push `beta` | 编译两套 `.so`（`src/rust` + `rust-core`）→ 签名 Release APK → 上传 Artifacts（测试版试包） |
| `build-test.yml`（"Run build test"） | PR 到 `dev` | Node 20 + `npm ci` + `npm run lint` + `npm run build-test` |
| `publish-version-info.yml` | Release `published`、`workflow_dispatch` | 用 `secrets.PAT` 对 `lyswhut/lx-music-mobile-version-info` 发 `repository-dispatch`（未配置 PAT 时跳过） |

复合动作：`.github/actions/setup`（Node / Java 17 / Rust + 4 targets / npm 缓存 / `npm ci`）、`.github/actions/upload-artifact`（上传 arm64-v8a、armeabi-v7a、universal 等 APK）。

### 3.1 `release.yml` 发布流水线

```mermaid
flowchart TB
    A["git push origin main"] --> B["Setup Env<br/>Node · Java 17 · Rust · 4 targets · npm ci"]
    B --> C{"secrets 是否配置<br/>LX_REPORT_RELAY / LX_REPORT_TOKEN"}
    C -->|是| D["node scripts/gen-report-relay.mjs --env<br/>node scripts/gen-report-token.mjs --env<br/>重写 reportRelay.ts / reportToken.ts"]
    C -->|否| E["沿用仓库内已提交的混淆凭证"]
    D --> F["cargo ndk -t armeabi-v7a -t arm64-v8a<br/>src/rust → android/app/src/main/jniLibs"]
    E --> F
    F --> G{"secrets.KEYSTORE_* 是否完整"}
    G -->|是| H["./gradlew assembleRelease<br/>-PMYAPP_UPLOAD_*"]
    G -->|否| I["./gradlew assembleRelease<br/>（回退 debug.keystore）"]
    H --> J{"apksigner verify<br/>证书含 'Android Debug' ?"}
    I --> J
    J -->|是| K["失败：拒绝发布"]
    J -->|否| L["创建并推送 tag v{package.json version}<br/>（已存在则跳过）"]
    L --> M["上传 Artifacts"]
    M --> N["Release Job：合并下载 Artifacts<br/>MD5 写入 publish/changeLog.md"]
    N --> O{"gh release view v{version} 已存在?"}
    O -->|是| P["跳过发布（仅保留 Artifact）"]
    O -->|否| Q["softprops/action-gh-release@v2<br/>tag=v{version} · prerelease=false<br/>files: arm64-v8a · armeabi-v7a · universal"]
```

要点：

- **签名守卫**：`apksigner verify --print-certs` 检查 `*-armeabi-v7a.apk`，若证书为 `Android Debug` 立即 `exit 1`——防止 secrets 缺失时静默回退 debug 签名（覆盖安装已发布版本会失败）。
- **tag 已存在则跳过**：正式版 tag/Release 已存在时（重复 push 或预览版流程），仍上传 Artifact 但不覆盖 Release，便于手动发布预览版。
- **Release 说明**来自 `publish/changeLog.md`（`publish/index.js` 系列脚本从 `CHANGELOG.md` / 版本信息生成）。
- 发布产物承诺：`-arm64-v8a.apk`、`-armeabi-v7a.apk`、`-universal.apk` 三个文件；x86* 不再进入发布包。

### 3.2 Secrets 一览

| Secret | 用途 | 缺失时 |
| --- | --- | --- |
| `KEYSTORE_STORE_FILE_BASE64` | base64 编码的 keystore 文件内容 | 回退 debug 签名（发布被守卫拦截） |
| `KEYSTORE_STORE_FILE` | 解码后的 keystore 文件名（放在 `android/app/` 下，构建后删除） | 同上 |
| `KEYSTORE_KEY_ALIAS` | 密钥别名 | 同上 |
| `KEYSTORE_PASSWORD` / `KEYSTORE_KEY_PASSWORD` | 库密码 / 密钥密码 | 同上 |
| `LX_REPORT_RELAY` | 覆盖中转上报凭证，JSON：`{"host","port","user","key","hostKeySha256"}` | 使用已提交的 `src/config/reportRelay.ts` |
| `LX_REPORT_TOKEN` | 覆盖直连上报 PAT（仅需本仓库 Issues: write） | 使用已提交的 `src/config/reportToken.ts` |
| `PAT` | `publish-version-info.yml` 向上游版本信息服务发 dispatch | 该工作流跳过 |

凭证轮换命令（本地执行后提交生成的 TS 文件）：

```bash
node scripts/gen-report-relay.mjs --host <ip> --port <port> --user <user> \
  --key-file <私钥路径> --host-key-sha256 <指纹>     # 写入 src/config/reportRelay.ts，脚本自带 roundtrip 自测
node scripts/gen-report-token.mjs --token <PAT>       # 写入 src/config/reportToken.ts
```

另有遗留脚本 `scripts/build-hybrid.ps1`（早期 C++ TurboModule 设想的构建脚本），当前流程不使用。

## 4. 版本号与发布节奏

| 规则 | 说明 |
| --- | --- |
| `package.json.version` | 与上游 `lx-music-mobile` 对齐（当前 `1.9.4`）；fork 修复不单独改主版本号 |
| `package.json.versionCode` | 每次发版**严格递增**（当前 `89`）；Android 只按 versionCode 判断升级 |
| 正式版 tag | `v{version}`，如 `v1.9.4`；由 CI 在 push main 时自动打 tag 并建 Release |
| 预览版 | 手动创建 Release，tag 形如 `v1.9.4-preview.3`，APK 取最近一次 main 构建的 Artifact；`publish/version.json` 中同时写 `versionCode` 与 `tag`，客户端据此下载预览版（见 [App-Update](App-Update)） |
| 上游同步 | 合入上游代码后版本号对齐上游，但 versionCode 必须继续递增（例如上游 1.9.4 用 85，fork 已到 89） |
| 应用内更新清单 | `publish/version.json` 的 `version/versionCode/desc` 随发版提交到 `main` |

完整发版步骤见 [Contributing](Contributing) 与 [Roadmap](Roadmap)。

## 5. 常见构建问题

| 现象 | 原因 / 解决 |
| --- | --- |
| `mergeReleaseNativeLibs` 失败 / 找不到 `.so` | 没有先编译 `src/rust`，或把 `jniLibs.srcDirs` 改到了 `target` 目录 |
| 运行时报 `UnsatisfiedLinkError` 或 Rust 功能静默不可用 | `.gitignore` 含 `*.so`，仓库**不提交任何原生库**：`liblx_music_core.so` 缺失时 `RustBridgeKotlin` 降级（播放器/歌词回退 JS），`liblx_music_android.so` 缺失时 `RustSource` 报不可用（`native` 音源与音乐平台登录停用）；两者都不闪退 |
| 发布流程报 `Release APK 使用了 debug 签名` | `KEYSTORE_*` secrets 不完整；补全后重跑 |
| 覆盖安装旧版失败 | 新旧 APK 签名证书不同（换过 keystore）。更换证书前必须先更新服务器白名单，见 [Security](Security) |
| `cargo ndk` 报错找不到 target | 未执行 `rustup target add aarch64-linux-android armv7-linux-androideabi` 或未装 cargo-ndk |
| 新版 `publish/version.json` 没生效 | 客户端镜像固定读取 `@main` 且忽略无 `versionCode` 的旧清单；确认改动已推到 `main` 且包含 `versionCode` |
