# 数据同步

数据同步由独立的服务端项目 [lx-music-sync-server](https://github.com/lyswhut/lx-music-sync-server) 提供（上游从 v1.0.0 起发布）；本客户端负责连接、认证与增量同步。客户端实现位于 `src/plugins/sync/` 与 `src/core/sync.ts`、`src/core/init/sync.ts`。

## 1. 插件结构

```text
src/plugins/sync/
├── index.ts                  导出 connectServer / disconnectServer / getStatus
├── client/
│   ├── index.ts              连接入口（认证 → WebSocket → 同步模块）
│   ├── auth.ts               hello 探测 / serverId / codeAuth / keyAuth
│   ├── client.ts             WebSocket 连接、心跳、message2call RPC、重连
│   ├── utils.ts              AES / RSA 封装、HTTP 请求
│   ├── sync/
│   │   ├── index.ts          可被服务端调用的 callObj
│   │   └── handler.ts        同步流程处理
│   └── modules/
│       ├── index.ts
│       ├── list/             歌单同步（handler / index / localEvent）
│       └── dislike/          不喜欢列表同步（handler / index / localEvent）
├── constants.ts              SYNC_CODE（协议常量）
├── data.ts                   同步地址、授权密钥缓存（getSyncHost / getSyncAuthKey / setSyncAuthKey）
├── listEvent.ts / dislikeEvent.ts   本地变更事件 → 触发同步
├── log.ts
└── utils.ts
```

## 2. 连接与认证流程

```mermaid
sequenceDiagram
    autonumber
    participant App as core/init/sync.ts
    participant P as plugins/sync（client）
    participant A as auth.ts
    participant S as lx-music-sync-server

    App->>App: 读取设置 sync.enable 与 getSyncHost()
    alt 未启用或无地址
        App->>App: 关闭 sync.enable（无地址时）并返回
    end
    App->>P: connectServer(host)（失败只 log.warn，不产生未处理拒绝）
    P->>A: auth(urlInfo, authCode?)
    A->>S: GET /hello（协议版本协商）
    S-->>A: Hello 消息（版本高/低均报错）
    A->>S: GET /id（serverId）
    alt 提供了授权码（首次）
        A->>A: key = base64(md5(authCode)[0:16])<br/>生成临时 RSA 密钥对
        A->>S: GET /ah  header m = AES(认证消息 + 公钥 + 设备名)
        S-->>A: base64(RSA 加密的 KeyInfo：clientId + key)
        A->>A: RSA 解密 → setSyncAuthKey(serverId, keyInfo) 缓存
    else 已有缓存的 KeyInfo
        A->>S: GET /ah header i=clientId, m=AES(认证消息 + 设备名)
        S-->>A: AES(hello) 校验
    end
    A-->>P: KeyInfo
    P->>S: WebSocket {httpProtocol→ws}//host/socket?i=clientId&t=AES(connectMsg, key)
    S-->>P: 连接建立，message2call RPC 就绪
    P->>S: 同步模块：list / dislike 增量对齐
```

要点：

- **协议探测**：`GET /hello` 校验服务端版本与客户端 `SYNC_CODE` 是否匹配，不一致直接报错（高/低版本均有对应提示）。
- **授权码认证**（`codeAuth`）：`key = Buffer.from(md5(authCode).substring(0, 16)).toString('base64')`；客户端生成一次性 RSA 密钥对，把公钥与设备名用 AES 加密后发给 `/ah`，服务端返回 RSA 加密的 `KeyInfo`（`clientId` + `key`），客户端用私钥解密并缓存（`setSyncAuthKey`，按 `serverId` 区分）。
- **后续免授权码认证**（`keyAuth`）：用缓存的 `KeyInfo.key` 做 AES 握手。
- 未提供授权码且无缓存时抛出 `missingAuthCode`（`Missing auth code`）；启动时同步服务离线/地址失效时错误信息为 `Connect service failed`。这两类在 `errorHandle.ts` 中被识别为**常态**，记为 `log.warn` 而不触发自动上报（issue #19、#27 修复）。

## 3. 通信层（`client.ts`）

- 传输：`WebSocket`，地址 `ws(s)://host/socket?i=<clientId>&t=<AES(connectMsg, key)>`。
- 心跳：`heartbeatTools` 定时发送/接收 `ping`；失败累计后提示 `Connect timeout, try reconnect...` 并重连，成功连接后 `failedNum` 归零。
- RPC：使用 `message2call`（`createMsg2call`）把同步动作抽象为可双向调用的方法，业务代码只关心模块方法。
- 断开：`disconnect()` 清理心跳定时器与失败计数。

## 4. 同步模块

| 模块 | 目录 | 同步内容 |
| --- | --- | --- |
| 歌单 `list` | `client/modules/list/` | 歌单（歌曲列表）的新增/修改/删除/排序；`handler.ts` 处理远端变更，`localEvent.ts` 监听本地列表事件并推送 |
| 不喜欢 `dislike` | `client/modules/dislike/` | 不喜欢列表的增量同步 |

- RPC 方法集合定义在 `client/sync/index.ts` 的 `callObj`，同步流程在 `client/sync/handler.ts`。
- 本地事件源：`listEvent.ts`、`dislikeEvent.ts`（与 `core/list.ts`、`core/dislikeList.ts` 的 store 事件衔接）。
- 相关 store：`src/store/sync/`（状态与消息）；`src/core/sync.ts` 负责把状态/消息/模式选择弹窗暴露给 UI（`selectSyncMode` 等）。

## 5. 配置与排障

- 同步地址与授权码在应用设置中配置；`sync.enable` 关闭时启动不连接。
- 启动连接逻辑在 `core/init/index.ts` 中以 `void initSync(setting)` 异步执行，不阻塞启动；连接结果通过同步状态提示反馈，不弹错误框。
- 若提示 `Missing auth code`：同步已开启但本机没有该服务器的授权码，重新输入授权码连接一次即可。
- 若提示 `Connect service failed`：同步服务未运行或地址不可达，属离线常态。
- 服务端版本不匹配：升级服务端或客户端到兼容版本。
