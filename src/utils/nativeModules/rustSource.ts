import { NativeModules } from 'react-native'

export interface NativeMusicInfo {
  id: string
  name: string
  singer: string[]
  album_name: string
  interval: number
  source: string
  quality: Record<string, string>
  pic_url?: string | null
}

export interface NativeLyricInfo {
  lyric: string
  tlyric?: string
  rlyric?: string
  lxlyric?: string
}

export interface NativeStepReport {
  ok: boolean
  elapsedMs: number
  value?: unknown
  error?: string
}

export interface NativeSourceReport {
  source: string
  sourceName: string
  keyword: string
  ok: boolean
  totalMs: number
  items: NativeMusicInfo[]
  search: NativeStepReport
  url: NativeStepReport
  lyric: NativeStepReport
  pic: NativeStepReport
}

export interface QqCredential {
  uin: string
  musickey: string
  refreshToken: string
  accessToken: string
  openid: string
  unionid: string
  refreshKey: string
  loginType: number
  keyCreatedAt: number
  keyExpiresAt: number
  accessTokenExpiresAt: number
}

export interface QqEnsureResult {
  refreshed: boolean
  credential: QqCredential
}

export interface QqLoginInfo {
  uin: string
  nick: string
  avatar: string
}

export interface KgCredential {
  guid: string
  mid: string
  dfid: string
  dfidRegistered?: boolean
  dev: string
  token: string
  userid: string
  vipType: string
  vipToken: string
  nickname: string
  avatar: string
  createdAt: number
  validatedAt: number
}

export interface KgQrCreateResult {
  key: string
  imageDataUrl: string
  url: string
  expiresAt: number
  credential: KgCredential
  warning?: string
}

export interface KgQrCheckResult {
  status: 'expired' | 'waiting' | 'scanned' | 'success' | 'unknown'
  message: string
  credential?: KgCredential
}

export interface KgUserInfo {
  userid: string
  nickname: string
  pic: string
  signature: string
  username: string
}

export interface KgSessionState {
  credential: KgCredential
  info: KgUserInfo
}

export interface KwCredential {
  userid: string
  websid: string
  t3kwid: string
  t3: string
  uname3: string
  pic3: string
  cookie: string
  createdAt: number
  validatedAt: number
}

export interface KwLoginInfo {
  userid: string
  nickname: string
  avatar: string
}

export interface KwValidateResult {
  credential: KwCredential
  info: KwLoginInfo
}

export interface QqQrCreateResult {
  key: string
  imageDataUrl: string
  expiresAt: number
}

export type QrStatus = 'expired' | 'waiting' | 'scanned' | 'success' | 'failed'

export interface QqQrCheckResult {
  status: QrStatus
  message: string
  credential?: QqCredential
}

export interface WyCredential {
  musicU: string
  csrf: string
  cookie: string
  userid: string
  nickname: string
  avatar: string
  vipType: number
  createdAt: number
  validatedAt: number
}

export interface WyLoginInfo {
  userid: string
  nickname: string
  avatar: string
  vipType: number
}

export interface WyValidateResult {
  credential: WyCredential
  info: WyLoginInfo
}

export interface WyQrCreateResult {
  key: string
  url: string
  expiresAt: number
}

export interface WyQrCheckResult {
  status: QrStatus
  message: string
  credential?: WyCredential
}

export interface QsCredential {
  cookie: string
  sessionid: string
  nickname: string
  avatar: string
  userid: string
  vip: boolean
  createdAt: number
  validatedAt: number
}

export interface QsLoginInfo {
  userid: string
  nickname: string
  avatar: string
  vip: boolean
}

export interface QsValidateResult {
  credential: QsCredential
  info: QsLoginInfo
}

export interface QsQrCreateResult {
  key: string
  url: string
  expiresAt: number
}

export interface QsQrCheckResult {
  status: QrStatus
  message: string
  credential?: QsCredential
}

interface Envelope<T> {
  ok: boolean
  data?: T
  error?: string
}

interface RustSourceNativeModule {
  isAvailable: () => Promise<boolean>
  testAllSources: (keyword: string, limit: number) => Promise<string>
  testSource: (sourceId: string, keyword: string, limit: number) => Promise<string>
  search: (sourceId: string, keyword: string, page: number, limit: number) => Promise<string>
  getMusicUrl: (musicInfoJson: string, quality: string) => Promise<string>
  getLyric: (musicInfoJson: string) => Promise<string>
  getPic: (musicInfoJson: string) => Promise<string>
  getAvailableSources: () => Promise<string>
  qqParseCookie: (cookie: string) => Promise<string>
  qqSetCredential: (credentialJson: string) => Promise<string>
  qqGetCredential: () => Promise<string>
  qqClearCredential: () => Promise<string>
  qqEnsureSession: () => Promise<string>
  qqRefreshCredential: () => Promise<string>
  qqLoginInfo: () => Promise<string>
  qqQrCreate: () => Promise<string>
  qqQrCheck: (key: string) => Promise<string>
  kgSetCredential: (credentialJson: string) => Promise<string>
  kgGetCredential: () => Promise<string>
  kgClearCredential: () => Promise<string>
  kgLogout: () => Promise<string>
  kgQrCreate: () => Promise<string>
  kgQrCheck: (key: string) => Promise<string>
  kgValidate: () => Promise<string>
  kwParseCookie: (cookie: string) => Promise<string>
  kwSetCredential: (credentialJson: string) => Promise<string>
  kwGetCredential: () => Promise<string>
  kwClearCredential: () => Promise<string>
  kwValidate: () => Promise<string>
  wyParseCookie: (cookie: string) => Promise<string>
  wySetCredential: (credentialJson: string) => Promise<string>
  wyGetCredential: () => Promise<string>
  wyClearCredential: () => Promise<string>
  wyValidate: () => Promise<string>
  wyQrCreate: () => Promise<string>
  wyQrCheck: (key: string) => Promise<string>
  qsParseCookie: (cookie: string) => Promise<string>
  qsSetCredential: (credentialJson: string) => Promise<string>
  qsGetCredential: () => Promise<string>
  qsClearCredential: () => Promise<string>
  qsValidate: () => Promise<string>
  qsQrCreate: () => Promise<string>
  qsQrCheck: (key: string) => Promise<string>
}

type RustSourceMethod = Exclude<keyof RustSourceNativeModule, 'isAvailable'>

const nativeModule = NativeModules.RustSource as RustSourceNativeModule | undefined

async function callNative<T>(method: RustSourceMethod, ...args: unknown[]): Promise<T> {
  if (!nativeModule) throw new Error('RustSource native module unavailable')
  const methodFn = nativeModule[method] as (...methodArgs: unknown[]) => Promise<string>
  const raw = await methodFn(...args)
  const envelope = JSON.parse(raw) as Envelope<T>
  if (!envelope.ok) throw new Error(envelope.error ?? 'native source error')
  return envelope.data as T
}

export const isRustSourceAvailable = async(): Promise<boolean> => {
  if (!nativeModule) return false
  try {
    return await nativeModule.isAvailable()
  } catch {
    return false
  }
}

export const testAllSources = async(keyword: string, limit = 3) =>
  callNative<NativeSourceReport[]>('testAllSources', keyword, limit)

export const testSource = async(sourceId: string, keyword: string, limit = 3) =>
  callNative<NativeSourceReport>('testSource', sourceId, keyword, limit)

export const search = async(sourceId: string, keyword: string, page = 1, limit = 30) =>
  callNative<NativeMusicInfo[]>('search', sourceId, keyword, page, limit)

export const getMusicUrl = async(musicInfo: NativeMusicInfo, quality = 'hq') =>
  callNative<string>('getMusicUrl', JSON.stringify(musicInfo), quality)

export const getLyric = async(musicInfo: NativeMusicInfo) =>
  callNative<NativeLyricInfo>('getLyric', JSON.stringify(musicInfo))

export const getPic = async(musicInfo: NativeMusicInfo) =>
  callNative<string>('getPic', JSON.stringify(musicInfo))

export const getAvailableSources = async() => callNative<string[]>('getAvailableSources')

export const qqParseCookie = async(cookie: string) => callNative<QqCredential>('qqParseCookie', cookie)

export const qqSetCredential = async(credential: QqCredential) =>
  callNative<QqCredential>('qqSetCredential', JSON.stringify(credential))

export const qqGetCredential = async() => (await callNative<QqCredential | null>('qqGetCredential')) ?? null

export const qqClearCredential = async() => callNative<boolean>('qqClearCredential')

export const qqEnsureSession = async() => callNative<QqEnsureResult>('qqEnsureSession')

export const qqRefreshCredential = async() => callNative<QqCredential>('qqRefreshCredential')

export const qqLoginInfo = async() => callNative<QqLoginInfo>('qqLoginInfo')

export const kgSetCredential = async(credential: KgCredential) =>
  callNative<KgCredential>('kgSetCredential', JSON.stringify(credential))

export const kgGetCredential = async() => (await callNative<KgCredential | null>('kgGetCredential')) ?? null

export const kgClearCredential = async() => callNative<boolean>('kgClearCredential')

export const kgLogout = async() => (await callNative<KgCredential | null>('kgLogout')) ?? null

export const kgQrCreate = async() => callNative<KgQrCreateResult>('kgQrCreate')

export const kgQrCheck = async(key: string) => callNative<KgQrCheckResult>('kgQrCheck', key)

export const kgValidate = async() => callNative<KgSessionState>('kgValidate')

export const kwParseCookie = async(cookie: string) => callNative<KwCredential>('kwParseCookie', cookie)

export const kwSetCredential = async(credential: KwCredential) =>
  callNative<KwCredential>('kwSetCredential', JSON.stringify(credential))

export const kwGetCredential = async() => (await callNative<KwCredential | null>('kwGetCredential')) ?? null

export const kwClearCredential = async() => callNative<boolean>('kwClearCredential')

export const kwValidate = async() => callNative<KwValidateResult>('kwValidate')

export const qqQrCreate = async() => callNative<QqQrCreateResult>('qqQrCreate')

export const qqQrCheck = async(key: string) => callNative<QqQrCheckResult>('qqQrCheck', key)

export const wyParseCookie = async(cookie: string) => callNative<WyCredential>('wyParseCookie', cookie)

export const wySetCredential = async(credential: WyCredential) =>
  callNative<WyCredential>('wySetCredential', JSON.stringify(credential))

export const wyGetCredential = async() => (await callNative<WyCredential | null>('wyGetCredential')) ?? null

export const wyClearCredential = async() => callNative<boolean>('wyClearCredential')

export const wyValidate = async() => callNative<WyValidateResult>('wyValidate')

export const wyQrCreate = async() => callNative<WyQrCreateResult>('wyQrCreate')

export const wyQrCheck = async(key: string) => callNative<WyQrCheckResult>('wyQrCheck', key)

export const qsParseCookie = async(cookie: string) => callNative<QsCredential>('qsParseCookie', cookie)

export const qsSetCredential = async(credential: QsCredential) =>
  callNative<QsCredential>('qsSetCredential', JSON.stringify(credential))

export const qsGetCredential = async() => (await callNative<QsCredential | null>('qsGetCredential')) ?? null

export const qsClearCredential = async() => callNative<boolean>('qsClearCredential')

export const qsValidate = async() => callNative<QsValidateResult>('qsValidate')

export const qsQrCreate = async() => callNative<QsQrCreateResult>('qsQrCreate')

export const qsQrCheck = async(key: string) => callNative<QsQrCheckResult>('qsQrCheck', key)
