# 错误日志与可观测性

本 fork 的一大特色是面向**车机（无法抓 logcat）**的可观测性：JS 错误、原生崩溃、疑似 ANR、系统退出原因、低内存调度都会被落到本地，合并进「设置 → 其他 → 错误日志」，并按策略自动上报为 GitHub Issue。

## 1. 全链路总览

```mermaid
flowchart TB
    subgraph Runtime["运行时采集"]
        JS1["JS 未捕获异常 / 原生异常回调<br/>errorHandle.ts"]
        JS2["Hermes 未处理 Promise 拒绝<br/>errorHandle.ts"]
        JS3["业务/诊断面包屑<br/>utils/diagnostics.ts → recordBreadcrumb"]
        NAT1["原生未捕获异常<br/>CrashSaver.kt"]
        NAT2["主线程阻塞 12s<br/>Diagnostics ANR 看门狗"]
        NAT3["onTrimMemory / onLowMemory"]
        NAT4["API 30+ 退出原因<br/>ActivityManager.getHistoricalProcessExitReasons"]
    end

    subgraph Disk["本地落盘"]
        F1["error.log<br/>temporaryDirectoryPath"]
        F2["breadcrumbs.log<br/>filesDir/diagnostics/"]
        F3["crash-*.txt（最多 5 个）<br/>filesDir/crash/"]
    end

    JS1 -->|"log.error"| F1
    JS2 -->|"WARN / ERROR"| F1
    JS3 --> F2
    NAT3 --> F2
    NAT4 --> F2
    NAT1 --> F3
    NAT2 -->|"CrashSaver.saveReport"| F3

    subgraph Boot["下次启动合并"]
        M1["initLog() → 合并 breadcrumbs.log<br/>追加 [BREADCRUMBS] 段并删除"]
        M2["合并 crash-*.txt<br/>追加 [CRASH] 段并删除"]
    end
    F2 --> M1 --> F1
    F3 --> M2 --> F1

    subgraph Report["自动上报 errorReport.ts"]
        R1["log.error 监听 → 15s 合并 → upload('error')"]
        R2["启动 30s 后 → upload('startup')"]
        R3["手动 → upload('manual')"]
        R4["通道：HTTPS 中转 → SSH 中转 → 直连 GitHub API"]
    end
    F1 --> Report
    Report --> GH["GitHub Issues（本仓库）"]
```

## 2. 错误日志 `error.log`

文件：`src/utils/log.ts`

- 路径：`temporaryDirectoryPath + '/error.log'`。
- 格式：`<时间> <LEVEL> <内容>`（`LEVEL` 为 `LOG / WARN / ERROR`），分段追加 `\n----lx log----\n`。
- 轮转：写入前若文件超过 `1MB`，只保留尾部 `256KB` 重写，并加上 `[LOG ROTATED] 旧日志已截断，仅保留尾部` 标记。
- 读取：`getLogs()` 最多返回末尾 512KB；清空即重写为空文件。
- 启动缓冲：`initLog()` 之前的日志先暂存在内存 `tempLog`，初始化后一次性写入。
- 启动合并（按顺序）：
  1. `privateStorageDirectoryPath/diagnostics/breadcrumbs.log` → 追加 `[BREADCRUMBS] 上次运行最后操作` 段（超过 32768 字符只保留尾部）后删除；
  2. `filesDir/crash/crash-*.txt` → 逐个追加 `[CRASH] ...` 段后删除。
- 对外钩子：`setLogErrorListener(fn)` 专供 `errorReport.ts` 监听 `log.error`。

## 3. JS 异常处理 `errorHandle.ts`

在 `app.ts` 第一行导入。**仅在非开发构建生效**（`process.env.NODE_ENV !== 'development'`）：

| 来源 | 处理 |
| --- | --- |
| `react-native-exception-handler` JS 异常 | 致命错误（白名单 `Failed to construct 'Response'` 除外）弹 `Alert.alert('Unexpected error occurred')` 提示截图并反馈；所有情况均 `log.error(e.stack)` |
| `setNativeExceptionHandler` | `log.error('[NATIVE CRASH] app=.. api=.. 时间\n' + errorString)`；真正的同步兜底由 `CrashSaver` 负责 |
| Hermes `enablePromiseRejectionTracker` | 未处理拒绝进入 `handleUnhandledRejection` |

未处理拒绝的降噪规则：

- **网络类**（`请求超时`、`无法连接到服务器`、`接口无法访问`、`取消http请求`、`服务器繁忙`、`socket hang up`、`Network request failed`、`Aborted`、`timed out`、`timeout`，以及同步相关的 `Connect service failed`、`Missing auth code`、播放相关的 `There is no tracks left to play`）记为 **`log.warn`**，不触发自动上报；
- 其余记为 `log.error`；
- **30 秒窗口去重**：相同文本只记第一条，重复次数以 `(+N in 30s)` 附在下一次写入里。

## 4. 原生崩溃落盘 `CrashSaver.kt`

- `install(context)`：链接 `Thread.setDefaultUncaughtExceptionHandler`，记录后交还给上一个处理器。
- 崩溃文件 `filesDir/crash/crash-yyyyMMdd-HHmmss[-SSS].txt`，头部包含设备/系统/进程/内存信息（`memoryClass`、`largeMemoryClass` 等）。
- 限制：单条栈最多 `60,000` 字符、报告正文最多 `160,000` 字符；保留最近 `5` 个文件，超出删除最旧的。
- `saveReport(context, title, body)` 也被 ANR 看门狗复用，写入同样的 crash 目录。

## 5. 诊断 `Diagnostics.kt` + `utils/diagnostics.ts`

由 `MainApplication.onCreate` 在 `CrashSaver.install` 之后调用 `Diagnostics.install(this)`。

### 5.1 面包屑

- 文件：`filesDir/diagnostics/breadcrumbs.log`；超过 `96KB` 时保留尾部 `48KB` 并写 `--- trimmed ---`。
- 写入接口：
  - 原生 `Diagnostics.breadcrumb(context, tag, detail)`；
  - TS `breadcrumb(tag, detail)`、`breadcrumbWithMemory(tag)`（附带 `avail=..MB low=.. heap=used/max MB` 内存快照）。
- **降噪**：
  - 相同 key 在 `30s` 内的重复被合并计数（`MAX_TRACKED_KEYS = 200`）；
  - `memory.trim`：每级别每小时最多 1 条（`TRIM_MIN_GAP_MS`），启动后 `60s` 安静期（`STARTUP_TRIM_GRACE_MS`），且仅在系统确认低内存（`isSystemLowMemory`）时写入——2G 车机 `LOW/CRITICAL` 是常态，避免刷屏。
- 隐私：**不记录搜索词等隐私内容**，只记录长度、来源、页数等定位信息。

### 5.2 主线程 ANR 看门狗

- 守护线程 `lx-anr-watchdog`，每 `5s` 检查一次主线程心跳；
- 主线程阻塞超过 `12s`（`WATCHDOG_TIMEOUT`）触发转储：抓取全部线程栈（上限 `160,000` 字符），调用 `CrashSaver.saveReport(context, "疑似 ANR（主线程阻塞 Xms）", ...)`；
- 启动后 `60s` 宽限期（`WATCHDOG_GRACE`），两次转储最小间隔 `30s`（`WATCHDOG_MIN_GAP`）。

### 5.3 退出原因（API 30+）

- 启动时调用 `ActivityManager.getHistoricalProcessExitReasons(pkg, 0, 10)`，按上次处理的时间戳增量写入 `breadcrumbs.log`（`[exit] REASON`）。
- 映射：`ANR / CRASH / NATIVE_CRASH / LOW_MEMORY / EXIT_SELF / SIGNALED / INIT_FAILURE / PERMISSION_CHANGE / USER_REQUESTED` 等。
- **良性退出**（`REASON_EXIT_SELF`、`REASON_USER_REQUESTED`、`REASON_USER_STOPPED` 等）不记为崩溃（issue #19 修复）。

### 5.4 内存回调

- `MainApplication.onTrimMemory(level)` → `Diagnostics.onTrimMemory`：记录受限频的 `memory.trim` 面包屑，并释放图片缓存；
- `onLowMemory()` → 写 `memory.low` 面包屑 + `clearImageCache()`（清 Fresco 缓存）。
- `Diagnostics.memoryInfo()` / `getMemoryInfo` 提供 `availMemMB / lowMemory / heapUsedMB / heapMaxMB` 等字段。

## 6. 自动上报 `errorReport.ts`

### 6.1 触发与节流

| 参数 | 值 | 含义 |
| --- | ---: | --- |
| `STARTUP_DELAY` | 30 秒 | 启动后延迟检查（此时 CrashSaver 崩溃日志已并入 `error.log`） |
| `COALESCE_DELAY` | 15 秒 | `log.error` 触发后合并窗口，多条错误合并为一次 |
| `MIN_UPLOAD_INTERVAL` | 6 小时 | 两次成功上传最小间隔 |
| `MIN_ATTEMPT_INTERVAL` | 30 分钟 | 两次尝试（含失败）最小间隔 |
| `MAX_LOG_LENGTH` | 48,000 字符 | 上报正文上限（GitHub issue 正文上限 65536，留余量），超出保留尾部 |

自动触发（`startup` / `error`）还满足以下闸门才会上传：

```mermaid
flowchart TD
    A["upload(trigger)"] --> B{"自动上传开关开启?"}
    B -->|否| X1["跳过：自动上传已关闭"]
    B -->|是| C{"正在上传中?"}
    C -->|是| X2["跳过：正在上传中"]
    C -->|否| D{"日志非空?"}
    D -->|否| X3["跳过：日志为空"]
    D -->|是| E{"trigger == manual 或 hasRealError(log)?"}
    E -->|否| X4["跳过：日志无实际错误内容"]
    E -->|是| F["截取尾部 48000 字符<br/>hashLog(尾部 4000 字符)（FNV-1a）"]
    F --> G{"manual?"}
    G -->|是| I["进入上传"]
    G -->|否| H{"距上次尝试 ≥30min · 距上次成功 ≥6h<br/>hash 变化 · ERROR 计数增加?"}
    H -->|否| X5["跳过并说明原因"]
    H -->|是| I
    I --> J["通道顺序：HTTPS(443) 中转 → SSH 中转 → 直连 GitHub API"]
    J --> K{"成功?"}
    K -->|是| L["记录 lastUploadAt · lastLogHash · lastUploadedErrorCount"]
    K -->|否| M["返回各通道失败原因拼接"]
```

- 「上次上报后无新 ERROR」闸门：日志尾部 hash 变化可能只是 INFO 滚动，只有 `errorCount` 相对上次上报增加才说明有新问题。
- 状态持久化在 AsyncStorage：`@error_report_state`（`lastAttemptAt / lastUploadAt / lastLogHash / lastUploadedErrorCount / errorCountTotal`）、`@error_report_token`（用户自填的直连 Token）。
- Issue 标题格式：`[自动错误上报] v{app} API{Platform.Version} {abi} {摘要}`（≤200 字符）；摘要取自日志关键行，修复过本地化时间戳混入标题的问题。

### 6.2 上传通道

| 优先级 | 通道 | 说明 |
| ---: | --- | --- |
| 1 | **HTTPS(443) 中转** `uploadViaHttp` | `relay.httpUrl` + 请求头 `X-LX-Report-Token`；车机网络常封禁非标 SSH 端口，走 443 同域更可靠 |
| 2 | **SSH 中转** `uploadViaRelay` | JSch 连接自建服务器，证书/主机指纹校验 `hostKeySha256`；GitHub 凭证仅存服务端，APK 内不含 |
| 3 | **直连 GitHub API** `uploadDirect` | 使用混淆内嵌的细粒度 PAT（或用户自填 Token）直接 `POST /repos/xcqm12/lx-music-rust/issues` |

- 若某通道返回 `skipFallback`（如限流/重复内容判重），立即停止尝试后续通道，避免无谓重试。
- 服务端另有频率限制与重复内容判重。

### 6.3 用户可见入口

「设置 → 其他 → 错误日志」页面（`src/screens/Home/Views/Setting/settings/...`）：

- 查看 / 清空日志（`clearLogs()` 删除后总是重建空文件，即使 unlink 失败也不会中断清空）；
- 自动上报开关（默认开启）、「立即上传」按钮（`uploadNow()` → `upload('manual')`，跳过自动节流与 `hasRealError` 过滤）；
- 填写自己的直连 Token（`setErrorReportToken` / `getErrorReportToken`）。

## 7. 诊断文件清单

| 文件 | 位置 | 合并时机 | 上限策略 |
| --- | --- | --- | --- |
| `error.log` | 临时目录（`temporaryDirectoryPath`） | 常驻 | 写前 >1MB 截尾到 256KB；读取最多 512KB |
| `breadcrumbs.log` | `filesDir/diagnostics/` | 下次启动合并后删除 | >96KB 截尾到 48KB |
| `crash-*.txt` | `filesDir/crash/` | 下次启动合并后删除 | 单文件 ≤160,000 字符；最多 5 个 |
| 上报状态 | AsyncStorage `@error_report_state` | 常驻 | 仅计数/时间/hash |
