# 播放与歌词

## 1. 播放架构

```mermaid
flowchart TB
    subgraph CTRL["控制层"]
        P["core/player/player.ts<br/>playList · playNext · playPrev · play · pause · stop · togglePlay · setMusicUrl"]
        S["core/player/*<br/>playInfo · playStatus · progress · playedList · tempPlayList · timeoutExit"]
    end
    subgraph PLG["适配层 · plugins/player"]
        I["index.ts<br/>initial() · setupPlayer 降级 · setVolume · setPlaybackRate"]
        U["utils.ts<br/>setResource · setPlay · setPause · setStop · setCurrentTime<br/>updateOptions · migratePlayerCache · updateNowPlayingTitles"]
        Q["playList.ts<br/>buildTracks · 队列维护 · updateMetaData · initTrackInfo"]
        V["service.ts<br/>registerPlaybackService · RemotePlay/RemotePause/RemoteNext/RemotePrevious/RemoteStop/RemoteDuck"]
    end
    TP["react-native-track-player（lyswhut fork, Media3）"]
    AI["core/init/player/playerEvent.ts · watchList.ts · preloadNextMusic.ts"]

    P --> S
    P --> U
    P --> Q
    I --> U
    V --> P
    U --> TP
    Q --> TP
    TP -->|"Event.PlaybackState / 进度 / 错误"| AI
    AI --> S
```

### 1.1 初始化（`plugins/player/index.ts`）

`initial({ volume, playRate, cacheSize, isHandleAudioFocus, isEnableAudioOffload })`：

1. 防重入（`global.lx.playerStatus.isIniting / isInitialized`）。
2. `migratePlayerCache()`：把旧缓存目录 `temporaryDirectoryPath/TrackPlayer` 迁移到 `privateStorageDirectoryPath/TrackPlayer`，迁移超过 2 秒弹提示。
3. `TrackPlayer.setupPlayer({ maxCacheSize: cacheSize * 1024, maxBuffer: 1000, waitForBuffer: true, handleAudioFocus, audioOffload, autoUpdateMetadata: false })`。
4. **兼容性降级**：若完整参数在老设备（车机等）上抛错，打 `console.warn` 后用 `TrackPlayer.setupPlayer()` 最小参数重试一次（v1.9.3）。
5. `updateOptions()`（通知栏按钮能力：Play / Pause / Stop / SeekTo / SkipToNext / SkipToPrevious；紧凑通知：Play / Pause / Stop / SkipToNext）、`setVolume`、`setPlaybackRate`。

> `audioOffload`（音频卸载）自 v1.9.2 起默认关闭，升级用户自动关闭；`autoUpdateMetadata: false` 表示封面/标题由 JS 侧通过 `updateMetaData` / `updateNowPlayingTitles` 主动更新。

### 1.2 资源下发（`setResource` → `TrackPlayer`）

`core/player` 拿到 URL 后调用 `setResource(musicInfo, url, duration)` → `playMusic(musicInfo, url, time)` → `buildTracks(musicInfo, url)`：

- 每首歌会生成 **1~2 个 track**：
  - 真实 track：`id = "${musicId}__//${random}__//${url}"`，`url`、`title`、`artist`、`album`、`artwork`（受「显示通知栏封面」设置控制）、固定 `userAgent`、`lyric`（开启「蓝牙完整歌词」时附带）、`duration`；
  - 占位 track：`id = "${musicId}__//${random}__//default"`，`url = defaultUrl`，`duration = 0`。
- `TrackPlayer.add(tracks)` 后 `getQueue()` 找到新 track 的下标并 `skip` 过去；若需要续播则 `seekTo(time)`。
- `id` 里的 `random` 后缀保证同一首歌重复播放时不会命中 TrackPlayer 对相同 id 的去重/复用逻辑；`isTempId` 依据 `__//default` 后缀识别占位 track。

### 1.3 播放状态机

`PlayStatus` 类型：`None | Ready | Playing | Paused | Stopped | Buffering | Connecting`，由 `onStateChange` 把 `TrackPlayer` 的 `Event.PlaybackState` 映射后派发。

- **进度**：`PlaybackProgressUpdated` / 定时器推动 `store/player` 的 `progress`，并驱动歌词 `play(time)`。
- **切歌**：`playNext / playPrev` 内部按 `playerState.playMode` 计算下一首，维护 `playedList`（上一首栈，限长）与 `tempPlayList`（稍后播放）。
- **预加载**：`core/init/player/preloadNextMusic.ts` 与 `watchList.ts` 预先取下一曲 URL/信息，缩短切歌等待。
- **出错处理**：`playerEvent.ts` 监听播放错误；URL 失效时 `setMusicUrl` 重新取 URL；连续失败则切换下一首；`timeoutExit.ts` 处理播放超时退出。
- **停止复位**：`setStop()` 在 `TrackPlayer.stop()` 后调用 `skipToNext().catch(() => {})`——队列末尾 `queue_exhausted` 拒绝属预期（issue #25），不再冒泡为未处理错误。
- **媒体键**：`service.ts` 注册 `RemotePlay / RemotePause / RemoteNext / RemotePrevious / RemoteStop`（`RemoteStop` 会调用 `exitApp`）以及 `RemoteDuck`（注释保留）。
- **媒体元数据**：`updateMetaData` 根据时长变化延迟刷新当前曲目信息；`updateNowPlayingTitles` 可把标题/歌手/专辑/完整歌词同步给通知栏与蓝牙（对应设置「显示完整蓝牙歌词」）。

### 1.4 缓存与设置项

| 设置 | 影响 |
| --- | --- |
| 播放器缓存大小 | `setupPlayer.maxCacheSize`（KB 换算） |
| 音频卸载 | `setupPlayer.audioOffload`（默认关） |
| 音频焦点 | `setupPlayer.handleAudioFocus` |
| 通知栏封面 / 完整蓝牙歌词 | `buildTracks` 是否附带 `artwork` / `lyric` |
| 播放速率 | `TrackPlayer.setRate`，范围 0.5–2.0 |
| 音量 | `TrackPlayer.setVolume` |

`isCached / getCacheSize / clearCache` 暴露给歌曲菜单「清理缓存」（v1.9.1 新增）。

## 2. 歌词

```mermaid
sequenceDiagram
    autonumber
    participant P as core/player
    participant M as core/music getLyricInfo
    participant C as core/lyric.ts
    participant L as plugins/lyric.ts (lrc-file-parser)
    participant D as desktopLyric / LyricModule
    participant B as 通知栏 / 蓝牙（updateNowPlayingTitles）

    P->>M: 获取歌词（musicSdk 或自定义源）
    M-->>C: 原始 lrc / translation / romalrc
    C->>L: setLyric(lyric, translation, romalrc)
    C->>D: setLyric（若桌面歌词开启）
    C->>B: 附带到 track.lyric（若开启完整蓝牙歌词）
    P->>C: handlePlay(time) / pause()
    C->>L: lrc.play(time) / pause()
    L-->>UI: 当前行、当前字、进度回调
    C->>D: play(time) / pause()
```

### 2.1 JS 侧（主流程）

- `src/plugins/lyric.ts` 封装 `lrc-file-parser`：
  - `new Lyric({ offset: 100 })`（100ms 偏移，上游默认 150）；
  - `setLyric(lyricText, extendedLyrics)` 传入翻译/罗马音扩展歌词；
  - `setPlaybackRate / toggleTranslation / toggleRoma / play(time) / pause`；
  - `useLrcPlay(autoUpdate)` / `useLrcSet` hooks 供页面组件订阅当前行。
- `src/core/lyric.ts`：
  - `handleSetLyric` 同时更新 JS 解析器与桌面歌词（`setDesktopLyric`）；
  - 导出 `handlePlay / pause / stop / setPlaybackRate / toggleTranslation / toggleRoma / setLyric`；
  - `init()` 在启动阶段恢复歌词相关状态。
- 歌词原始格式的解密/解压在音源层完成：kw/kg 的 KRC、tx 的 QRC（`qrcDecode.js`）、mg 的 MRC 均在 `utils/musicSdk/<source>/lyric.js` 处理。

### 2.2 桌面歌词（原生悬浮窗）

- 原生：`lyric/LyricModule.java` 暴露的 RN 方法（部分）：
  `showDesktopLyric / hideDesktopLyric / setLyric / setPlaybackRate / toggleTranslation / toggleRoma / play / pause / toggleLock / setColor / setAlpha / setTextSize / setMaxLineNum / setSingleLine / setShowToggleAnima / setWidth / setLyricTextPosition / setSendLyricTextEvent`。
- 视图：`LyricPlayer`（逐帧/逐字渲染）、`LyricView`、`LyricTextView`、`LyricSwitchView`（锁定/解锁/关闭开关）。
- TS：`core/desktopLyric.ts`、`utils/nativeModules/lyricDesktop.ts`、`components/DesktopLyricEnable.tsx`。
- 依赖悬浮窗权限与通知权限（`NotificationPermissionUtil`）以及忽略电池优化（`BatteryOptimizationUtil`），这些都在 `UtilsModule` 中。

### 2.3 Rust 歌词引擎（已打包，未接入主流程）

`src/rust/src/lyric.rs` 的 `LyricEngine` 通过 JNI（`lyricSetLyric` 等 8 个方法）可独立完成 LRC 解析、翻译对齐、播放速率换算与当前行二分查找，但 `LXMusicCoreModule` 没有活跃的 TS 调用方，因此界面显示的歌词仍来自 `lrc-file-parser`。`rust-core/crates/lyric` 进一步支持 YRC/QRC 等格式，同样未接线。见 [Rust-Core](Rust-Core)。
