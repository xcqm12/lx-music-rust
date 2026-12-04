// 防逆向·服务器端二次校验（挑战-响应版）：
// 1. 向服务器请求一次性 nonce（独立 SSH 会话，stdin = "CHALLENGE"）；
// 2. Rust 层以构建期注入的密钥对 nonce|证书|bundle|so 计算 HMAC，JS 接触不到密钥；
// 3. 携带签名上报快照，服务器比对签名与白名单，明确 DENY 且与本地快照一致时才自毁。
// 判负结论同时交给 Rust 层复核并排程自毁（延迟 + 复核），即使这里的即时调用被
// patch 掉仍会生效——JS 只传话。超时/网络失败/配置异常一律放行（fail-open）。
// 旧服务器（不认识 CHALLENGE）或旧 .so（取不到快照）回退为不签名的历史协议。
import { acceptIntegrityVerdict, getRuntimeSnapshot, getSigningCertSha256, reportViaSsh, selfDestruct, signIntegrityPayload } from '@/utils/nativeModules/utils'
import getIntegrityRelayConfig from '@/config/integrityRelay'

const CHECK_DELAY = 45000 // 启动检查延迟，避让错误上报的启动检查（30s）与初始化网络
const CHECK_TIMEOUT = 15000

type RelayConfig = ReturnType<typeof getIntegrityRelayConfig>

interface Snapshot {
  certSha256: string
  bundleSha256: string
  soSha256: string
}

const normalize = (text: string) => {
  return text.replace(/:/g, '').trim().toLowerCase()
}

const parseSnapshot = (raw: string): Snapshot | null => {
  try {
    const parsed = JSON.parse(raw) as Snapshot
    return parsed.certSha256 ? parsed : null
  } catch {
    return null
  }
}

const sendToIntegrityServer = async(config: NonNullable<RelayConfig>, payload: string) => {
  return reportViaSsh({
    host: config.host,
    port: config.port,
    username: config.user,
    hostKeySha256: config.hostKeySha256,
    privateKey: config.key,
    timeout: CHECK_TIMEOUT,
  }, payload)
}

/** 向服务器请求一次性 nonce；服务器不支持挑战协议时返回 null（走历史协议） */
const requestChallenge = async(config: NonNullable<RelayConfig>): Promise<string | null> => {
  const { code, output } = await sendToIntegrityServer(config, 'CHALLENGE')
  if (code !== 0 || !output.startsWith('NONCE ')) return null
  return output.slice(6).trim() || null
}

const runIntegrityCheck = async() => {
  try {
    const config = getIntegrityRelayConfig()
    if (!config) return
    // 快照优先走 Rust 原生（含 bundle/.so 哈希）；旧 .so 回退为仅证书指纹
    const snapshot = parseSnapshot(await getRuntimeSnapshot())
    const localFingerprint = snapshot ? snapshot.certSha256 : await getSigningCertSha256()
    // debug 构建 / 构建期无签名配置 / 运行时取不到指纹 → 放行
    if (!localFingerprint) return

    const payload: Record<string, string> = {
      certSha256: localFingerprint,
      version: process.versions?.app ?? '',
    }
    if (snapshot) {
      payload.bundleSha256 = snapshot.bundleSha256
      payload.soSha256 = snapshot.soSha256
    }
    // 挑战-响应：签名在 Rust 层完成；任一环节不可用（旧服务器 / 未注入密钥）即不签名
    const nonce = snapshot ? await requestChallenge(config) : null
    const signature = nonce ? await signIntegrityPayload(nonce) : ''
    if (nonce && signature) {
      payload.nonce = nonce
      payload.sig = signature
    }

    const { code, output } = await sendToIntegrityServer(config, JSON.stringify(payload))
    if (code !== 0) return
    if (!output.startsWith('DENY')) {
      console.log('integrity check:', output.slice(0, 60))
      return
    }
    // 仅当服务器否认的条目（指纹/bundle/so 哈希）与本地实测完全一致才自毁，防服务器配置错误误杀
    const denied = normalize(output.slice(4))
    const locals = snapshot
      ? [snapshot.certSha256, snapshot.bundleSha256, snapshot.soSha256]
      : [localFingerprint]
    if (denied && locals.some(value => value && normalize(value) === denied)) {
      console.log('integrity check: server denied this build, self-destructing')
      // 先交给 Rust 层复核并排程自毁（延迟 + 复核），再走即时自毁
      void acceptIntegrityVerdict(denied)
      selfDestruct()
    }
  } catch (err) {
    console.log('integrity check skipped:', (err as Error).message)
  }
}

/** 注册启动检查（每轮启动一次，结果不影响本地校验的即时判定） */
export const initIntegrityCheck = () => {
  setTimeout(() => {
    void runIntegrityCheck()
  }, CHECK_DELAY)
}
