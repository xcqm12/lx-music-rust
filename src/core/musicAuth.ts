import { AppState, type AppStateStatus } from 'react-native'

import {
  clearStoredCredential,
  loadStoredCredential,
  saveStoredCredential,
  type CredentialKey,
} from '@/core/credentialStore'
import {
  isRustSourceAvailable,
  kgGetCredential,
  kgLogout,
  kgQrCheck,
  kgQrCreate,
  kgSetCredential,
  kgValidate,
  kwClearCredential,
  kwGetCredential,
  kwParseCookie,
  kwSetCredential,
  kwValidate,
  qqClearCredential,
  qqEnsureSession,
  qqLoginInfo,
  qqParseCookie,
  qqQrCheck,
  qqQrCreate,
  qqRefreshCredential,
  qqSetCredential,
  qsClearCredential,
  qsGetCredential,
  qsParseCookie,
  qsSetCredential,
  qsValidate,
  qsQrCheck,
  qsQrCreate,
  wyClearCredential,
  wyGetCredential,
  wyParseCookie,
  wySetCredential,
  wyValidate,
  wyQrCheck,
  wyQrCreate,
  type KgCredential,
  type KgQrCheckResult,
  type KwCredential,
  type QqCredential,
  type QqQrCheckResult,
  type QsCredential,
  type QsQrCheckResult,
  type WyCredential,
  type WyQrCheckResult,
} from '@/utils/nativeModules/rustSource'
import { createQrDataUrl } from '@/utils/qrcode'

export interface AuthAccountView {
  loaded: boolean
  loggedIn: boolean
  busy: boolean
  error: string
  nickname: string
  avatar: string
  accountId: string
  vip: boolean
  /** 毫秒时间戳；QQ 为 musickey 过期时间，酷狗/酷我最近校验时间为 validatedAt */
  expiresAt: number
  validatedAt: number
  notice: string
}

export interface MusicAuthSnapshot {
  qq: AuthAccountView
  kg: AuthAccountView
  kw: AuthAccountView
  wy: AuthAccountView
  qishui: AuthAccountView
}

export type AuthProvider = keyof MusicAuthSnapshot

export interface KgQrSession {
  key: string
  imageDataUrl: string
  url: string
  expiresAt: number
}

/** 前端渲染二维码的会话（网易云/汽水由链接本地生成 PNG） */
export interface AuthQrSession {
  key: string
  imageDataUrl: string
  url: string
  expiresAt: number
}

const KEEPALIVE_INTERVAL_MS = 30 * 60 * 1000
const ACTIVE_CHECK_MIN_GAP_MS = 60 * 1000

const createEmptyView = (): AuthAccountView => ({
  loaded: false,
  loggedIn: false,
  busy: false,
  error: '',
  nickname: '',
  avatar: '',
  accountId: '',
  vip: false,
  expiresAt: 0,
  validatedAt: 0,
  notice: '',
})

let snapshot: MusicAuthSnapshot = {
  qq: createEmptyView(),
  kg: createEmptyView(),
  kw: createEmptyView(),
  wy: createEmptyView(),
  qishui: createEmptyView(),
}
const listeners = new Set<() => void>()

const notify = () => {
  for (const listener of listeners) listener()
}

const patch = (provider: AuthProvider, next: Partial<AuthAccountView>) => {
  snapshot = { ...snapshot, [provider]: { ...snapshot[provider], ...next } }
  notify()
}

export const subscribeMusicAuth = (listener: () => void) => {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export const getMusicAuthSnapshot = (): MusicAuthSnapshot => snapshot

const errorMessage = (err: unknown): string => {
  const raw = err instanceof Error ? err.message : String(err)
  return raw.replace(/^Music source error:\s*/, '')
}

const decodeMaybe = (value?: string | null): string => {
  if (!value) return ''
  if (!/%[0-9A-Fa-f]{2}/.test(value)) return value
  try {
    return decodeURIComponent(value)
  } catch {
    return value
  }
}

const toMillis = (secs?: number): number => (secs && secs > 0 ? secs * 1000 : 0)

const qqIsComplete = (cred: QqCredential | null): cred is QqCredential =>
  !!cred && !!cred.uin && !!cred.musickey

const qqView = (cred: QqCredential): Partial<AuthAccountView> => ({
  loggedIn: true,
  accountId: cred.uin,
  expiresAt: toMillis(cred.keyExpiresAt),
})

const kgHasDevice = (cred: KgCredential | null): boolean =>
  !!cred && !!cred.mid && /^\d+$/.test(cred.mid)

const kgIsLoggedIn = (cred: KgCredential | null): boolean =>
  kgHasDevice(cred) && !!cred!.token && !!cred!.userid

const kgView = (cred: KgCredential): Partial<AuthAccountView> => ({
  loggedIn: kgIsLoggedIn(cred),
  nickname: cred.nickname ?? '',
  avatar: cred.avatar ?? '',
  accountId: cred.userid ?? '',
  vip: !!cred.vipType && cred.vipType !== '0',
  validatedAt: toMillis(cred.validatedAt),
})

const kwIsLoggedIn = (cred: KwCredential | null): cred is KwCredential =>
  !!cred && !!cred.userid && !!cred.websid

const kwView = (cred: KwCredential): Partial<AuthAccountView> => ({
  loggedIn: true,
  nickname: decodeMaybe(cred.uname3),
  avatar: cred.pic3 ?? '',
  accountId: cred.userid ?? '',
  validatedAt: toMillis(cred.validatedAt),
})

const wyIsLoggedIn = (cred: WyCredential | null): cred is WyCredential => !!cred && !!cred.musicU

const wyView = (cred: WyCredential): Partial<AuthAccountView> => ({
  loggedIn: true,
  nickname: cred.nickname ?? '',
  avatar: cred.avatar ?? '',
  accountId: cred.userid ?? '',
  vip: (cred.vipType ?? 0) > 0,
  validatedAt: toMillis(cred.validatedAt),
})

const qsIsLoggedIn = (cred: QsCredential | null): cred is QsCredential =>
  !!cred && !!cred.cookie && /(?:^|;\s*)(?:sessionid|sessionid_ss|sid_tt|sid_guard)=/.test(cred.cookie)

const qsView = (cred: QsCredential): Partial<AuthAccountView> => ({
  loggedIn: true,
  nickname: cred.nickname ?? '',
  avatar: cred.avatar ?? '',
  accountId: cred.userid ?? '',
  vip: !!cred.vip,
  validatedAt: toMillis(cred.validatedAt),
})

const signedOutView = (): Partial<AuthAccountView> => ({
  loggedIn: false,
  nickname: '',
  avatar: '',
  accountId: '',
  vip: false,
  expiresAt: 0,
  validatedAt: 0,
})

let qqCred: QqCredential | null = null
let kgCred: KgCredential | null = null
let kwCred: KwCredential | null = null
let wyCred: WyCredential | null = null
let qsCred: QsCredential | null = null

const persistCredential = async(key: CredentialKey, cred: unknown): Promise<boolean> => {
  return await saveStoredCredential(key, JSON.stringify(cred))
}

// ---------------------------------------------------------------------------
// QQ 音乐（Cookie 导入 + refresh_token 续期）
// ---------------------------------------------------------------------------

let qqEnsureInFlight: Promise<void> | null = null

const refreshQqProfileInternal = async(silent: boolean): Promise<void> => {
  if (!qqIsComplete(qqCred)) return
  try {
    const info = await qqLoginInfo()
    patch('qq', {
      nickname: info.nick || snapshot.qq.nickname,
      avatar: info.avatar || snapshot.qq.avatar,
      accountId: info.uin || qqCred.uin,
    })
  } catch (err) {
    if (!silent) patch('qq', { error: errorMessage(err) })
  }
}

const ensureQqSessionInternal = async(): Promise<boolean> => {
  if (!qqIsComplete(qqCred)) return false
  try {
    const res = await qqEnsureSession()
    if (res.credential) {
      // eslint-disable-next-line require-atomic-updates
      qqCred = res.credential
      patch('qq', { ...qqView(res.credential), error: '' })
      if (res.refreshed) await persistCredential('tx', res.credential)
    }
    return res.refreshed
  } catch (err) {
    patch('qq', { error: errorMessage(err) })
    return false
  }
}

/** 按需续期 QQ 音乐会话（未临近过期时 Rust 侧不发网络请求） */
export const ensureQqSession = async(): Promise<void> => {
  if (qqEnsureInFlight) return qqEnsureInFlight
  if (!qqIsComplete(qqCred) || snapshot.qq.busy) return
  qqEnsureInFlight = (async() => {
    patch('qq', { busy: true })
    try {
      const refreshed = await ensureQqSessionInternal()
      if (refreshed || !snapshot.qq.nickname) await refreshQqProfileInternal(true)
    } finally {
      patch('qq', { busy: false })
      qqEnsureInFlight = null
    }
  })()
  return qqEnsureInFlight
}

export const loginQqWithCookie = async(cookie: string): Promise<void> => {
  const trimmed = cookie.trim()
  if (!trimmed) throw new Error('Cookie 不能为空')
  patch('qq', { busy: true, error: '', notice: '' })
  try {
    const parsed = await qqParseCookie(trimmed)
    const set = await qqSetCredential(parsed)
    qqCred = set
    await persistCredential('tx', set)
    patch('qq', { ...qqView(set), loaded: true, notice: '' })
    const refreshed = await ensureQqSessionInternal()
    if (refreshed && qqCred) await persistCredential('tx', qqCred)
    await refreshQqProfileInternal(false)
    if (snapshot.qq.error) throw new Error(snapshot.qq.error)
  } catch (err) {
    const msg = errorMessage(err)
    patch('qq', { error: msg })
    throw new Error(msg)
  } finally {
    patch('qq', { busy: false })
  }
}

export const refreshQqNow = async(): Promise<void> => {
  if (!qqIsComplete(qqCred) || snapshot.qq.busy) return
  patch('qq', { busy: true, error: '' })
  try {
    const next = await qqRefreshCredential()
    // eslint-disable-next-line require-atomic-updates
    qqCred = next
    await persistCredential('tx', next)
    patch('qq', { ...qqView(next), error: '' })
    await refreshQqProfileInternal(true)
  } catch (err) {
    patch('qq', { error: errorMessage(err) })
  } finally {
    patch('qq', { busy: false })
  }
}

export const logoutQq = async(): Promise<void> => {
  if (snapshot.qq.busy) return
  patch('qq', { busy: true, error: '' })
  try {
    await qqClearCredential()
    await clearStoredCredential('tx')
    qqCred = null
    patch('qq', {
      loggedIn: false,
      nickname: '',
      avatar: '',
      accountId: '',
      vip: false,
      expiresAt: 0,
      validatedAt: 0,
      error: '',
      notice: '',
    })
  } catch (err) {
    patch('qq', { error: errorMessage(err) })
  } finally {
    patch('qq', { busy: false })
  }
}

// ---------------------------------------------------------------------------
// 酷狗音乐（扫码登录 + get_my_userinfo 探活）
// ---------------------------------------------------------------------------

const applyKgCredential = async(
  cred: KgCredential | null,
  clearWhenMissing: boolean,
): Promise<void> => {
  kgCred = cred
  if (cred && kgHasDevice(cred)) await persistCredential('kg', cred)
  else if (clearWhenMissing) await clearStoredCredential('kg')
  if (cred) {
    patch('kg', { ...kgView(cred), loaded: true })
  } else {
    patch('kg', {
      loggedIn: false,
      nickname: '',
      avatar: '',
      accountId: '',
      vip: false,
      validatedAt: 0,
    })
  }
}

export const createKgQrLogin = async(): Promise<KgQrSession> => {
  patch('kg', { error: '', notice: '' })
  try {
    const res = await kgQrCreate()
    await applyKgCredential(res.credential, false)
    if (res.warning) patch('kg', { notice: res.warning })
    return {
      key: res.key,
      imageDataUrl: res.imageDataUrl,
      url: res.url,
      expiresAt: res.expiresAt,
    }
  } catch (err) {
    const msg = errorMessage(err)
    patch('kg', { error: msg })
    throw new Error(msg)
  }
}

export const checkKgQrLogin = async(key: string): Promise<KgQrCheckResult> => {
  const res = await kgQrCheck(key)
  if (res.status === 'success' && res.credential) {
    await applyKgCredential(res.credential, false)
    patch('kg', { error: '', notice: '' })
  }
  return res
}

export const validateKg = async(): Promise<void> => {
  if (!kgIsLoggedIn(kgCred) || snapshot.kg.busy) return
  patch('kg', { busy: true })
  try {
    const res = await kgValidate()
    // eslint-disable-next-line require-atomic-updates
    kgCred = res.credential
    if (kgHasDevice(res.credential)) await persistCredential('kg', res.credential)
    patch('kg', {
      ...kgView(res.credential),
      nickname: res.info.nickname || res.credential.nickname || snapshot.kg.nickname,
      avatar: res.info.pic || res.credential.avatar || snapshot.kg.avatar,
      accountId: res.info.userid || res.credential.userid || '',
      error: '',
    })
  } catch (err) {
    const msg = errorMessage(err)
    try {
      const current = await kgGetCredential()
      await applyKgCredential(current, current == null)
    } catch {}
    patch('kg', { error: msg })
  } finally {
    patch('kg', { busy: false })
  }
}

export const logoutKg = async(): Promise<void> => {
  if (snapshot.kg.busy) return
  patch('kg', { busy: true, error: '', notice: '' })
  try {
    const remaining = await kgLogout()
    await applyKgCredential(remaining, remaining == null)
    patch('kg', { error: '', notice: '' })
  } catch (err) {
    patch('kg', { error: errorMessage(err) })
  } finally {
    patch('kg', { busy: false })
  }
}

// ---------------------------------------------------------------------------
// 酷我音乐（Cookie 导入 + 首页 SSR 校验）
// ---------------------------------------------------------------------------

const applyKwCredential = async(cred: KwCredential | null): Promise<void> => {
  kwCred = cred
  if (cred && kwIsLoggedIn(cred)) {
    await persistCredential('kw', cred)
    patch('kw', { ...kwView(cred), loaded: true })
  } else if (cred == null) {
    await clearStoredCredential('kw')
    patch('kw', {
      loggedIn: false,
      nickname: '',
      avatar: '',
      accountId: '',
      vip: false,
      validatedAt: 0,
    })
  }
}

export const loginKwWithCookie = async(cookie: string): Promise<void> => {
  const trimmed = cookie.trim()
  if (!trimmed) throw new Error('Cookie 不能为空')
  patch('kw', { busy: true, error: '', notice: '' })
  try {
    const parsed = await kwParseCookie(trimmed)
    const set = await kwSetCredential(parsed)
    kwCred = set
    patch('kw', { ...kwView(set), loaded: true })
    try {
      const res = await kwValidate()
      kwCred = res.credential
      await persistCredential('kw', res.credential)
      patch('kw', {
        ...kwView(res.credential),
        nickname: res.info.nickname || decodeMaybe(res.credential.uname3),
        avatar: res.info.avatar || res.credential.pic3 || '',
        accountId: res.info.userid || res.credential.userid || '',
        error: '',
      })
    } catch (err) {
      const msg = errorMessage(err)
      const current = await kwGetCredential().catch(() => null)
      if (current == null) {
        await applyKwCredential(null)
      } else {
        kwCred = current
        await persistCredential('kw', current)
        patch('kw', { ...kwView(current) })
      }
      patch('kw', { error: msg })
      throw new Error(msg)
    }
  } catch (err) {
    const msg = errorMessage(err)
    patch('kw', { error: msg })
    throw new Error(msg)
  } finally {
    patch('kw', { busy: false })
  }
}

export const validateKw = async(): Promise<void> => {
  if (!kwIsLoggedIn(kwCred) || snapshot.kw.busy) return
  patch('kw', { busy: true })
  try {
    const res = await kwValidate()
    // eslint-disable-next-line require-atomic-updates
    kwCred = res.credential
    await persistCredential('kw', res.credential)
    patch('kw', {
      ...kwView(res.credential),
      nickname: res.info.nickname || decodeMaybe(res.credential.uname3),
      avatar: res.info.avatar || res.credential.pic3 || '',
      accountId: res.info.userid || res.credential.userid || '',
      error: '',
    })
  } catch (err) {
    const msg = errorMessage(err)
    try {
      const current = await kwGetCredential()
      if (current == null) await applyKwCredential(null)
    } catch {}
    patch('kw', { error: msg })
  } finally {
    patch('kw', { busy: false })
  }
}

export const logoutKw = async(): Promise<void> => {
  if (snapshot.kw.busy) return
  patch('kw', { busy: true, error: '', notice: '' })
  try {
    await kwClearCredential()
    await applyKwCredential(null)
    patch('kw', { error: '', notice: '' })
  } catch (err) {
    patch('kw', { error: errorMessage(err) })
  } finally {
    patch('kw', { busy: false })
  }
}

// ---------------------------------------------------------------------------
// QQ 音乐扫码登录（xlogin → ptqrshow → OAuth → musicu QQLogin）
// ---------------------------------------------------------------------------

export const createQqQrLogin = async(): Promise<AuthQrSession> => {
  patch('qq', { error: '', notice: '' })
  try {
    const res = await qqQrCreate()
    return { key: res.key, imageDataUrl: res.imageDataUrl, url: '', expiresAt: res.expiresAt }
  } catch (err) {
    const msg = errorMessage(err)
    patch('qq', { error: msg })
    throw new Error(msg)
  }
}

export const checkQqQrLogin = async(key: string): Promise<QqQrCheckResult> => {
  const res = await qqQrCheck(key)
  if (res.status === 'success' && res.credential) {
    // eslint-disable-next-line require-atomic-updates
    qqCred = res.credential
    await persistCredential('tx', res.credential)
    patch('qq', { ...qqView(res.credential), loaded: true, error: '', notice: '' })
    void refreshQqProfileInternal(true)
  }
  return res
}

// ---------------------------------------------------------------------------
// 网易云音乐（Cookie 导入 / 扫码登录 + nuser/account 探活）
// ---------------------------------------------------------------------------

const applyWyCredential = async(cred: WyCredential | null): Promise<void> => {
  wyCred = cred
  if (cred && wyIsLoggedIn(cred)) {
    await persistCredential('wy', cred)
    patch('wy', { ...wyView(cred), loaded: true })
  } else {
    await clearStoredCredential('wy')
    patch('wy', { ...signedOutView(), loaded: true })
  }
}

export const loginWyWithCookie = async(cookie: string): Promise<void> => {
  const trimmed = cookie.trim()
  if (!trimmed) throw new Error('Cookie 不能为空')
  patch('wy', { busy: true, error: '', notice: '' })
  try {
    const parsed = await wyParseCookie(trimmed)
    const set = await wySetCredential(parsed)
    wyCred = set
    patch('wy', { ...wyView(set), loaded: true })
    const res = await wyValidate()
    wyCred = res.credential
    await persistCredential('wy', res.credential)
    patch('wy', { ...wyView(res.credential), error: '' })
  } catch (err) {
    const msg = errorMessage(err)
    const current = await wyGetCredential().catch(() => null)
    if (current == null) await applyWyCredential(null)
    patch('wy', { error: msg })
    throw new Error(msg)
  } finally {
    patch('wy', { busy: false })
  }
}

/** 生成网易云登录二维码（链接由前端渲染成 PNG） */
export const createWyQrLogin = async(): Promise<AuthQrSession> => {
  patch('wy', { error: '', notice: '' })
  try {
    const res = await wyQrCreate()
    return {
      key: res.key,
      imageDataUrl: createQrDataUrl(res.url),
      url: res.url,
      expiresAt: res.expiresAt,
    }
  } catch (err) {
    const msg = errorMessage(err)
    patch('wy', { error: msg })
    throw new Error(msg)
  }
}

export const checkWyQrLogin = async(key: string): Promise<WyQrCheckResult> => {
  const res = await wyQrCheck(key)
  if (res.status === 'success' && res.credential) {
    await applyWyCredential(res.credential)
    patch('wy', { error: '', notice: '' })
  }
  return res
}

export const validateWy = async(): Promise<void> => {
  if (!wyIsLoggedIn(wyCred) || snapshot.wy.busy) return
  patch('wy', { busy: true })
  try {
    const res = await wyValidate()
    // eslint-disable-next-line require-atomic-updates
    wyCred = res.credential
    await persistCredential('wy', res.credential)
    patch('wy', { ...wyView(res.credential), error: '' })
  } catch (err) {
    const msg = errorMessage(err)
    const current = await wyGetCredential().catch(() => null)
    if (current == null) await applyWyCredential(null)
    patch('wy', { error: msg })
  } finally {
    patch('wy', { busy: false })
  }
}

export const logoutWy = async(): Promise<void> => {
  if (snapshot.wy.busy) return
  patch('wy', { busy: true, error: '', notice: '' })
  try {
    await wyClearCredential()
    await applyWyCredential(null)
  } catch (err) {
    patch('wy', { error: errorMessage(err) })
  } finally {
    patch('wy', { busy: false })
  }
}

// ---------------------------------------------------------------------------
// 汽水音乐（Cookie 导入 / 扫码登录 + luna/pc/me 探活）
// ---------------------------------------------------------------------------

const applyQsCredential = async(cred: QsCredential | null): Promise<void> => {
  qsCred = cred
  if (cred && qsIsLoggedIn(cred)) {
    await persistCredential('qs', cred)
    patch('qishui', { ...qsView(cred), loaded: true })
  } else {
    await clearStoredCredential('qs')
    patch('qishui', { ...signedOutView(), loaded: true })
  }
}

export const loginQsWithCookie = async(cookie: string): Promise<void> => {
  const trimmed = cookie.trim()
  if (!trimmed) throw new Error('Cookie 不能为空')
  patch('qishui', { busy: true, error: '', notice: '' })
  try {
    const parsed = await qsParseCookie(trimmed)
    const set = await qsSetCredential(parsed)
    qsCred = set
    patch('qishui', { ...qsView(set), loaded: true })
    const res = await qsValidate()
    qsCred = res.credential
    await persistCredential('qs', res.credential)
    patch('qishui', { ...qsView(res.credential), error: '' })
  } catch (err) {
    const msg = errorMessage(err)
    const current = await qsGetCredential().catch(() => null)
    if (current == null) await applyQsCredential(null)
    patch('qishui', { error: msg })
    throw new Error(msg)
  } finally {
    patch('qishui', { busy: false })
  }
}

/** 生成汽水登录二维码（链接由前端渲染成 PNG） */
export const createQsQrLogin = async(): Promise<AuthQrSession> => {
  patch('qishui', { error: '', notice: '' })
  try {
    const res = await qsQrCreate()
    return {
      key: res.key,
      imageDataUrl: createQrDataUrl(res.url),
      url: res.url,
      expiresAt: res.expiresAt,
    }
  } catch (err) {
    const msg = errorMessage(err)
    patch('qishui', { error: msg })
    throw new Error(msg)
  }
}

export const checkQsQrLogin = async(key: string): Promise<QsQrCheckResult> => {
  const res = await qsQrCheck(key)
  if (res.status === 'success' && res.credential) {
    await applyQsCredential(res.credential)
    patch('qishui', { error: '', notice: '' })
  }
  return res
}

export const validateQs = async(): Promise<void> => {
  if (!qsIsLoggedIn(qsCred) || snapshot.qishui.busy) return
  patch('qishui', { busy: true })
  try {
    const res = await qsValidate()
    // eslint-disable-next-line require-atomic-updates
    qsCred = res.credential
    await persistCredential('qs', res.credential)
    patch('qishui', { ...qsView(res.credential), error: '' })
  } catch (err) {
    const msg = errorMessage(err)
    const current = await qsGetCredential().catch(() => null)
    if (current == null) await applyQsCredential(null)
    patch('qishui', { error: msg })
  } finally {
    patch('qishui', { busy: false })
  }
}

export const logoutQs = async(): Promise<void> => {
  if (snapshot.qishui.busy) return
  patch('qishui', { busy: true, error: '', notice: '' })
  try {
    await qsClearCredential()
    await applyQsCredential(null)
  } catch (err) {
    patch('qishui', { error: errorMessage(err) })
  } finally {
    patch('qishui', { busy: false })
  }
}

// ---------------------------------------------------------------------------
// 初始化 + 保活
// ---------------------------------------------------------------------------

let inited = false
let keepaliveTimer: ReturnType<typeof setInterval> | null = null
let appStateSub: { remove: () => void } | null = null
let lastKeepaliveAt = 0

const CREDENTIAL_KEYS: Record<AuthProvider, CredentialKey> = {
  qq: 'tx',
  kg: 'kg',
  kw: 'kw',
  wy: 'wy',
  qishui: 'qs',
}

const loadStoredProvider = async(provider: AuthProvider): Promise<void> => {
  const key = CREDENTIAL_KEYS[provider]
  const raw = await loadStoredCredential(key)
  if (!raw) return
  try {
    const parsed: unknown = JSON.parse(raw)
    if (provider === 'qq') {
      const cred = parsed as QqCredential
      if (!qqIsComplete(cred)) {
        await clearStoredCredential(key)
        return
      }
      const set = await qqSetCredential(cred)
      qqCred = set
      patch('qq', { ...qqView(set), loaded: true })
    } else if (provider === 'kg') {
      const cred = parsed as KgCredential
      if (!kgHasDevice(cred)) {
        await clearStoredCredential(key)
        return
      }
      const set = await kgSetCredential(cred)
      kgCred = set
      patch('kg', { ...kgView(set), loaded: true })
    } else if (provider === 'wy') {
      const cred = parsed as WyCredential
      if (!wyIsLoggedIn(cred)) {
        await clearStoredCredential(key)
        return
      }
      const set = await wySetCredential(cred)
      wyCred = set
      patch('wy', { ...wyView(set), loaded: true })
    } else if (provider === 'qishui') {
      const cred = parsed as QsCredential
      if (!qsIsLoggedIn(cred)) {
        await clearStoredCredential(key)
        return
      }
      const set = await qsSetCredential(cred)
      qsCred = set
      patch('qishui', { ...qsView(set), loaded: true })
    } else {
      const cred = parsed as KwCredential
      if (!kwIsLoggedIn(cred)) {
        await clearStoredCredential(key)
        return
      }
      const set = await kwSetCredential(cred)
      kwCred = set
      patch('kw', { ...kwView(set), loaded: true })
    }
  } catch (err) {
    console.log(`restore credential [${provider}] failed:`, err)
    await clearStoredCredential(key)
  }
}

const runKeepalive = async(): Promise<void> => {
  lastKeepaliveAt = Date.now()
  const jobs: Array<Promise<void>> = []
  if (qqIsComplete(qqCred)) jobs.push(ensureQqSession())
  if (kgIsLoggedIn(kgCred)) jobs.push(validateKg())
  if (kwIsLoggedIn(kwCred)) jobs.push(validateKw())
  if (wyIsLoggedIn(wyCred)) jobs.push(validateWy())
  if (qsIsLoggedIn(qsCred)) jobs.push(validateQs())
  await Promise.allSettled(jobs)
}

const PROVIDERS: AuthProvider[] = ['qq', 'kg', 'kw', 'wy', 'qishui']

export const initMusicAuth = async(): Promise<void> => {
  if (inited) return
  inited = true
  try {
    const available = await isRustSourceAvailable()
    if (!available) {
      for (const provider of PROVIDERS) patch(provider, { loaded: true })
      return
    }
    await Promise.allSettled(PROVIDERS.map(async p => loadStoredProvider(p)))
    for (const provider of PROVIDERS) patch(provider, { loaded: true })
    // 启动校验/续期放到后台，不阻塞应用初始化
    void runKeepalive()
    if (keepaliveTimer == null) {
      keepaliveTimer = setInterval(() => {
        void runKeepalive()
      }, KEEPALIVE_INTERVAL_MS)
    }
    if (appStateSub == null) {
      let prev: AppStateStatus = AppState.currentState
      appStateSub = AppState.addEventListener('change', (next: AppStateStatus) => {
        const becameActive = next === 'active' && prev !== 'active'
        prev = next
        if (becameActive && Date.now() - lastKeepaliveAt >= ACTIVE_CHECK_MIN_GAP_MS) {
          void runKeepalive()
        }
      })
    }
  } catch (err) {
    console.log('initMusicAuth failed:', err)
  }
}

/** 播放前准备：QQ 音乐在 musickey 临近过期时先续期 */
export const preparePlaybackAuth = async(source: string): Promise<void> => {
  if (source !== 'tx') return
  await ensureQqSession()
}
