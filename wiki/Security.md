# 安全与防重打包

本 fork 增加了两层防逆向校验（本地 + 服务器端）、一套带中转的错误上报通道，以及音乐平台账号凭据的 Keystore 静态加密（见第 6 节）。防重打包机制遵循 **fail-open**（失败放行，绝不误伤正常安装）原则。

## 1. 双层校验总览

```mermaid
flowchart TB
    subgraph Build["构建期（android/app/build.gradle）"]
        B1["signingCertSha256()<br/>从 MYAPP_UPLOAD_* 属性 / android/keystore.properties / debug.keystore<br/>加载 keystore，计算证书 SHA-256（冒号分隔小写十六进制）"]
        B2["BuildConfig.SIGNING_CERT_SHA256"]
        B1 --> B2
    end

    subgraph L1["第一层：本地校验 · AppIntegrity.kt（Application.onCreate 第一时间）"]
        A1{"BuildConfig.DEBUG？"} -->|是| P1["跳过"]
        A1 -->|否| A2{"expected 为空？"}
        A2 -->|是| P2["放行（构建期未取得指纹）"]
        A2 -->|否| A3{"运行时读取当前 APK 签名指纹"}
        A3 -->|null| P3["放行（读不到签名信息）"]
        A3 -->|有| A4{"actual == expected（忽略大小写）？"}
        A4 -->|是| P4["通过"]
        A4 -->|否| D["selfDestruct()<br/>clearApplicationUserData() 清空数据<br/>失败则 killProcess + exit"]
    end

    subgraph L2["第二层：服务器端二次校验 · integrityCheck.ts（启动后 45s，超时 15s）"]
        C1{"integrityRelay 配置存在？"} -->|否| Q1["跳过"]
        C1 -->|是| C2{"getSigningCertSha256() 为空？"}
        C2 -->|是| Q2["放行（debug / 无签名配置）"]
        C2 -->|否| C3["SSH 上报 JSON：{ certSha256, version }<br/>hostKeySha256 校验主机指纹"]
        C3 -->|"退出码 != 0（不可达/超时）"| Q3["放行"]
        C3 -->|"输出以 DENY 开头"| C4{"DENY 后的指纹（去冒号小写）<br/>== 本地实测指纹？"}
        C4 -->|否| Q4["不处理（防服务器配置错误误杀）"]
        C4 -->|是| D2["selfDestruct()"]
        C3 -->|"其它输出（OK / ERR / 日志）"| Q5["通过"]
    end

    B2 --> A2
    L1 --> L2
```

### 1.1 本地校验 `AppIntegrity.kt`

- 时机：`MainApplication.onCreate` 中 `super.onCreate()` **之前**第一步调用 `AppIntegrity.check(this)`。
- 期望值：`BuildConfig.SIGNING_CERT_SHA256`（由 `build.gradle` 在构建期根据实际使用的 keystore 计算生成，格式 `aa:bb:cc:...` 小写）。
- 实测值：`PackageManager.getPackageInfo`，API 28+ 用 `GET_SIGNING_CERTIFICATES` → `signingInfo.apkContentsSigners`，更低版本用 `GET_SIGNATURES`；取第一张证书的 SHA-256，同样格式化为冒号分隔小写十六进制。
- 不一致 → `selfDestruct(context)`：
  - 非 debug 构建才执行；
  - 优先 `ActivityManager.clearApplicationUserData()`（由 `system_server` 清空应用数据并终止进程）；
  - 返回 false 或抛异常时兜底 `Process.killProcess(myPid())` + `Runtime.exit(0)`。
- 任何异常（`catch Throwable`）都只忽略，不阻塞启动。

### 1.2 服务器端二次校验 `src/utils/integrityCheck.ts`

本地校验可被 smali 补丁摘除，因此再向自建服务器上报一次运行时指纹，由服务端比对发布证书白名单：

- 启动后 `CHECK_DELAY = 45,000ms` 执行（错开 30 秒的错误上报启动检查与初始化网络），SSH 超时 `CHECK_TIMEOUT = 15,000ms`。
- 调用原生 `getSigningCertSha256()` 获取**运行时实测指纹**，经 `reportViaSsh({ host, port, username, hostKeySha256, privateKey, timeout }, JSON.stringify({ certSha256, version }))` 上报。
- 服务端逻辑在受限的 `integrity-verify` 端点（`authorized_keys` 的 `ForceCommand` 限定，只做指纹比对）：
  - 指纹在白名单 → 返回正常输出；
  - 指纹明确不在白名单 → 返回 `DENY <fingerprint>`；
  - 白名单缺失或为空、配置异常 → 返回 `ERR` 而非 `DENY`。
- 客户端仅在 **`code === 0` 且 `output` 以 `DENY` 开头 且 `DENY` 后的指纹与本地实测指纹一致**（去掉冒号、转小写后比较）时调用原生 `selfDestruct()`；其它一切情况（网络失败、`code != 0`、超时、`ERR`、指纹不一致）都放行。
- 配置来源：`src/config/integrityRelay.ts`（混淆后的 `{host, port, user, key, hostKeySha256}`，导出 `RelayConfig | null`；解析失败返回 `null` → 跳过）。

### 1.3 fail-open 原则（绝不误伤）

| 场景 | 行为 |
| --- | --- |
| 从 Releases 正常下载安装 | 不受任何影响 |
| 本地 debug 构建 | 跳过全部校验（含 `selfDestruct` 内部也拒绝在 debug 执行） |
| 构建期未取得指纹 / 运行时读不到签名信息 | 放行 |
| 服务器不可达、SSH 超时、认证失败、配置解析失败 | 放行 |
| 白名单缺失/为空 | 服务器返回 `ERR`，客户端不处理 |
| 服务器 `DENY` 的指纹与本地实测不一致 | 不执行自毁 |
| 不做 root / 调试器检测 | 车机普遍 root 且常见 `ro.debuggable=1`，检测会大面积误伤 |

`selfDestruct` 的原生实现同时导出了给 TS 调用的入口（`utils/nativeModules/utils.ts` 中的 `selfDestruct`），与本地校验共用同一逻辑。

## 2. 中转服务器与凭证

### 2.1 用途

同一个自建服务器承担两类职责（细节以服务端运维为准，仓库内不包含服务端代码与密钥明文）：

1. **错误上报中转**：接收客户端上传的 issue 标题/正文，由服务端持有 GitHub 凭证代为创建 Issue；APK 内**不含**该 GitHub 凭证。提供 HTTPS(443) 与 SSH 两种入口。
2. **`integrity-verify` 受限端点**：只允许执行证书指纹白名单比对。

### 2.2 通道与主机校验

- SSH 通道（错误上报与完整性校验共用原生 `reportViaSsh`，基于 JSch）：连接前校验服务器主机密钥指纹 `hostKeySha256`，防止中间人。
- 错误上报的通道优先级：**HTTPS(443) 中转 → SSH 中转 → 直连 GitHub API**；前两者失败时才尝试直连，若中转返回限流/重复（`skipFallback`）则不再回退。
- 直连 GitHub API 使用的 PAT 为细粒度 Token，**仅授予本仓库 Issues: write**。

### 2.3 凭证混淆

`src/config/reportRelay.ts`、`src/config/reportToken.ts`、`src/config/integrityRelay.ts` 由脚本生成、**不要手改**：

- 方案（`scripts/lib-obfuscate.mjs`）：UTF-8 字节 → 32 字节随机密钥 XOR（密钥拆两半存放 `k[0]`、`k[1]`）→ 切成 5 片并按 Fisher-Yates 乱序存放（置换表 `p` 单独存放）→ 输出无特征字符串的 TS 模块，运行时 `d()` 解码（手写 UTF-8 解码，Hermes 无 `TextDecoder`）。
- 定位：**只能防自动扫描，挡不住有意逆向**；真正的止损靠最小权限、可轮换与服务端限流/判重。
- 生成脚本：
  - `scripts/gen-report-relay.mjs`：生成 `reportRelay.ts`（支持 `--host --port --user --key-file --host-key-sha256`，可选 `--http-url --http-token`，以及 CI 用的 `--env` 读取 `LX_REPORT_RELAY` JSON；脚本带 roundtrip 自测）。
  - `scripts/gen-report-token.mjs`：生成 `reportToken.ts`（`--env` 读取 `LX_REPORT_TOKEN`）。
  - `integrityRelay.ts` 结构同 `RelayConfig`（`host / port / user / key / hostKeySha256`），同样用 `lib-obfuscate.mjs` 的 `obfuscate()` 输出；仓库内没有单独的生成脚本，轮换 SSH 密钥时需用 `node -e` 调用 `obfuscate()` 重新生成（或临时复用 `gen-report-relay.mjs` 的渲染逻辑）。

## 3. CI 侧的签名保护

- `release.yml` 在打包后执行 `apksigner verify --print-certs` 检查 `*-armeabi-v7a.apk`；若证书主题包含 `Android Debug`（`KEYSTORE_*` secrets 缺失导致 `build.gradle` 回退 `debug.keystore`）直接失败，**拒绝发布**。
- CI 可选 secrets `LX_REPORT_RELAY` / `LX_REPORT_TOKEN` 非空时会用 `node scripts/gen-*.mjs --env` 在构建工作区重新生成混淆凭证（不提交回仓库）；为空则使用仓库内已提交文件。

## 4. 维护者操作清单（务必遵守）

1. **更换签名证书前**，先把新证书的 SHA-256 指纹加入服务器的发布证书白名单（README 中提到的 `/etc/report-relay/allow_certs`），**再发布**新 APK。顺序颠倒会导致新版本合法安装被服务器判定 `DENY` 并自毁。
2. 轮换 SSH 密钥对后，在本地运行 `gen-report-relay.mjs ...` 重新生成 `reportRelay.ts`，并按 2.3 的方式重新生成 `integrityRelay.ts`，一并提交；若密钥同时用于 CI，更新对应 secrets。
3. 轮换 GitHub 直连 PAT 后运行 `gen-report-token.mjs --token <新 PAT>` 并提交，同时更新 `LX_REPORT_TOKEN` secret（如有使用）。
4. PAT 权限保持最小：仅 `Issues: write`（以及 `publish-version-info` 用的 `PAT` 需要的 dispatch 权限，分开管理）。
5. 不要在任何文档、Issue、日志中粘贴服务器 IP、私钥、Token 明文；混淆文件虽然是数组，也不要整段贴出。

## 5. 威胁模型与边界

| 威胁 | 缓解 | 局限 |
| --- | --- | --- |
| 第三方重打包并重新签名 | 本地指纹校验立即自毁 | 可被 smali 补丁摘除 |
| 摘除本地校验后二次分发 | 服务器端指纹白名单 + 远程判定（可轮换） | 服务器不可达时 fail-open；离线安装首启不会自毁 |
| 抓包窃取 GitHub 凭证 | APK 不含服务端 GitHub 凭证；直连 Token 仅 Issues: write 且混淆 | 混淆不防逆向；直连 Token 泄露后需手动轮换 |
| 中间人劫持上报/校验 | SSH 主机密钥指纹校验、HTTPS 中转 | 依赖中转域名与证书安全 |
| 刷 Issue | 客户端 6h/30min 节流 + 无新错误闸门；服务端频率限制与判重 | — |
| 本地日志泄露搜索隐私 | 面包屑只记长度/来源/页数，不记关键词 | 错误栈中可能间接含 URL 参数 |
| 设备丢失后音乐账号凭据被提取 | 凭据以 Android Keystore 内不可导出的 AES-256-GCM 密钥加密落盘（第 6 节） | 应用在自己进程内仍可解密；已 root 且系统 Keystore 后端为软件实现时保护强度下降 |

## 6. 音乐账号凭据存储（Keystore 静态加密）

设置 → 其他 → 音乐源账号 登录得到的凭据（`tx` / `wy` / `kg` / `kw`，见 [Music-Sources](Music-Sources) 第 4 节）**不会以明文落到任何可读文件**：

```text
TS      src/core/credentialStore.ts   → NativeModules.CredentialStore（load / save / clear）
Kotlin  CredentialStoreModule.kt
        ├─ 密钥：AndroidKeyStore 别名 lx_credential_key_v1
        │        AES-256-GCM · 无填充 · setRandomizedEncryptionRequired(true) · 不可导出
        │        （不绑定生物识别，不设置失效策略，保证车机常态可用）
        └─ 落盘：SharedPreferences "credential_secure"
                 value = base64(iv) + ":" + base64(ciphertext)
```

要点：

- 密钥只存在于 Keystore 后端（硬件或 TEE），应用代码拿不到密钥字节，卸载应用即销毁，因此备份 APK 数据不再等于备份登录态。
- 明文只在两处短暂存在：加密前的 JSON 字符串，以及 Rust 进程内存中的登录态（`rust-core/crates/music-source/src/*_auth.rs`）；Rust 侧不落盘凭据，加解密完全由 Kotlin 承担。
- 版本门槛：`KeyGenParameterSpec` 需要 Android 6.0+，低于此 `getOrCreateKey()` 抛错；JS 侧 `isCredentialStoreAvailable()` 为假或调用异常时按“不可用”处理，登录功能停用，不影响播放与搜索。
- 解密失败（密钥被轮换、恢复出厂、跨设备拷贝数据、GCM 校验不通过）统一返回 `null` → store 判定为未登录并清掉该键，不抛给 UI。
- 日志侧约束：原生与 JS 的错误信息、面包屑只允许出现昵称与字段长度，禁止输出 cookie / `musickey` / `MUSIC_U` / `token`；调试用的 `login_probe` 同样只打印 `xxx.len=N` 与昵称。
