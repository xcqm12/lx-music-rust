# 应用内更新

相关文件：`src/utils/version.js`（拉清单、下载、安装）、`src/core/version.ts`（状态机、弹窗、超时、忽略版本）、`publish/version.json`（远端版本清单）、`src/config/constant.ts`（`APP_PROVIDER_NAME`）。

## 1. 版本清单 `publish/version.json`

提交在 `main` 分支，由应用直接从 GitHub 读取：

```json
{
  "version": "1.9.4",
  "versionCode": 89,
  "desc": "本次更新说明……",
  "tag": "v1.9.4-preview.3",        // 可选：预览版发布在独立 tag 时提供
  "history": [
    { "version": "1.9.6", "desc": "上一个版本的说明……" }
  ]
}
```

- `versionCode`：**决定是否有更新的唯一依据**（见 2.1）；缺失该字段的清单一律视为旧 tag 残留而丢弃。
- `tag`：可选。存在时表示 APK 位于独立 Release tag（如预览版 `v1.9.4-preview.3`），下载地址用它；不存在时回退 `v{version}`。
- `desc` / `history`：更新弹窗正文与历史说明。

## 2. 检查更新流程

```mermaid
sequenceDiagram
    autonumber
    participant UI as 设置页 / 更新弹窗 / 启动后首次
    participant C as core/version.ts checkUpdate()
    participant V as utils/version.js getVersionInfo()
    participant M as 4 个镜像（并行）
    participant N as store/version

    UI->>C: checkUpdate()（并发去重 checkingPromise）
    C->>N: status = 'checking'
    C->>V: withTimeout(getVersionInfo(), 20s)
    par 并行请求，先成功先返回（单源 8s 超时）
        V->>M: raw.githubusercontent.com/xcqm12/lx-music-rust/main/publish/version.json
        V->>M: cdn.jsdelivr.net/gh/xcqm12/lx-music-rust@main/publish/version.json
        V->>M: fastly.jsdelivr.net/gh/xcqm12/lx-music-rust@main/publish/version.json
        V->>M: gcore.jsdelivr.net/gh/xcqm12/lx-music-rust@main/publish/version.json
    end
    M-->>V: 首个合法 JSON（含 version 与 versionCode）
    V-->>C: info
    alt 拉取成功
        C->>C: remoteVersionCode > localVersionCode ?
        C->>N: isLatest / newVersion / status='idle'
        alt 有新版本且不在忽略列表
            C->>UI: showModal() 更新弹窗
        end
    else 全部失败或 20s 超时
        C->>N: isUnknown=true · status='error' · 用 localVersionInfo 兜底填充
        C->>UI: 7 天内首次失败提示 toast（version_tip_unknown）
    end
```

### 2.1 关键设计（都来自实际踩坑修复）

| 设计 | 原因 |
| --- | --- |
| 仓库常量 `REPO = 'xcqm12/lx-music-rust'` | 不用 `package.json.author` 或上游 npm/gitee 源，避免被导向上游无 Rust 集成的 APK |
| jsDelivr 必须带 `@main` | 不带版本的 `gh/<repo>/<path>` 会解析到仓库中最高的 tag（本 fork 保留着早期 `v1.9.7` 等 tag），返回旧清单；车机网络上 raw.githubusercontent 常被黑洞、jsDelivr 先返回，用户会被提示安装旧的 1.9.7 预览版（降级、安装失败） |
| 拒绝无 `versionCode` 的清单 | 只有老 tag 的清单才缺该字段（自 versionCode 85 起都有） |
| **用 `versionCode` 判断新旧** | 正式版版本号与上游对齐后字符串可能相对旧预览版"回退"（如 `1.9.4 < 1.9.7`）；仅当远端未提供 versionCode 时才退回 `compareVer` 字符串比较 |
| 4 源并行、单源 8 秒、整体 20 秒兜底超时 | 旧实现顺序重试（每源 3 次 × 10 秒）在 raw 被黑洞时最长约 2 分钟，表现为"检查更新卡住"；现改为并行先成功先返回 + `withTimeout(..., 20000)` 强制离开 checking 状态 |
| `checkingPromise` 并发去重 | 设置页与弹窗可能同时触发检查，避免多轮请求互相覆盖状态 |
| 每次检查显式重置 `isLatest` | 否则此前"已是最新"的状态会一直保留，有更新也不提示 |
| `localVersionInfo` 兜底 | 首次检查未完成或失败时，更新窗口用本地内置的当前版本信息填充，不再空白 |
| `resetModalVisible()` | overlay 被返回键/手势关闭时不走 `hideModal`，不重置标志会导致"点打开更新窗口没反应" |
| 忽略版本按 `tag ?? version` 记录 | 预览版和正式版可分别忽略 |

## 3. 下载与安装

```mermaid
flowchart LR
    A["downloadUpdate()<br/>status='downloading'"] --> B["getTargetAbi()<br/>getSupportedAbis() 按序匹配<br/>arm64-v8a → armeabi-v7a → x86_64 → x86 → universal"]
    B --> C["URL：<br/>github.com/xcqm12/lx-music-rust/releases/download/{tag}/{name}-v{version}-{abi}.apk<br/>tag 默认 v{version}"]
    C --> D["downloadFile → 临时目录 /lx-music-mobile.apk<br/>progressInterval 500ms<br/>connectionTimeout 20s · readTimeout 30s"]
    D --> E["installApk(path, APP_PROVIDER_NAME)<br/>UtilsModule → FileProvider 安装"]
    E --> F["status='downloaded'"]
    D -. 失败 .-> G["status='error'"]
```

- 新任务会先 `stopDownload(downloadJobId)` 取消上一次下载。
- 安装依赖 `UtilsModule.installApk` 与 `FileProvider`（authority 由 `APP_PROVIDER_NAME` 指定）。

## 4. 预览版发布流程（维护者）

1. 推送到 `main`，等待 `release.yml` 的 Android 作业完成并产出 Artifacts（正式版 Release 已存在时该作业会跳过建 Release，但 Artifact 仍会上传——issue #4）。
2. 手动创建一个 GitHub Release，tag 填 `v{version}-preview.N`，上传对应 APK。
3. 把 `publish/version.json` 的 `versionCode` 递增、`tag` 指向该预览 tag，提交到 `main`。
4. 客户端在下一次检查时按 versionCode 判定为"有更新"，并按 `tag` 下载预览版 APK。

正式版发布时移除 `tag` 字段，让下载地址回到 `v{version}`。
