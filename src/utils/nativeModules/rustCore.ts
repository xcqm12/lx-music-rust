import { NativeModules } from 'react-native'
import { Dirs, FileSystem } from 'react-native-file-system'
import { fromByteArray } from 'react-native-quick-base64'

import type { NativeMusicInfo } from './rustSource'

/**
 * rust-core（liblx_music_android.so）的 core / player / lyric 三套桥接。
 *
 * 音源与平台账号登录在 rustSource.ts，两套桥接共用同一个 .so，但注册为不同的
 * React Native 模块，避免自检调用干扰正在播放的曲目。
 */

type Envelope<T> = { ok: true, data: T } | { ok: false, error?: string }

export type PlayStateName = 'Idle' | 'Playing' | 'Paused' | 'Stopped' | 'Buffering' | 'Error'

export type PlayModeName = 'order' | 'loop' | 'random' | 'single'

export type QualityName = 'lq' | 'mq' | 'hq' | 'sq' | 'hires'

export type LyricFormatName = 'lrc' | 'krc' | 'yrc' | 'qrc' | 'auto'

export interface NativePlayerConfig {
  volume: number
  play_mode: PlayModeName
  play_quality: QualityName
  audio_offload: boolean
  handle_audio_focus: boolean
  /** 缓存上限（MB） */
  max_cache_size: number
}

export interface NativePlayProgress {
  /** 秒 */
  position: number
  /** 秒 */
  duration: number
  /** 秒 */
  buffered: number
}

export interface NativeLyricLine {
  /** 毫秒 */
  start_time: number
  /** 毫秒 */
  duration: number
  text: string
  translation?: string | null
  romaji?: string | null
  words?: unknown[]
}

export interface NativeParsedLyric {
  title?: string | null
  artist?: string | null
  album?: string | null
  lyricist?: string | null
  length?: number | null
  offset: number
  lines: NativeLyricLine[]
  has_word_timing: boolean
}

export interface NativeLyricInfo {
  lyric: string
  tlyric?: string
  rlyric?: string
  lxlyric?: string
}

interface RustCoreNativeModule {
  isAvailable: () => Promise<boolean>
  initLogging: () => Promise<string>
  getVersion: () => Promise<string>
  playerInitialize: (configJson: string) => Promise<string>
  playerPlay: () => Promise<string>
  playerPause: () => Promise<string>
  playerStop: () => Promise<string>
  playerSeek: (positionMs: number) => Promise<string>
  playerSetVolume: (volume: number) => Promise<string>
  playerGetVolume: () => Promise<string>
  playerSetPlayMode: (modeJson: string) => Promise<string>
  playerPlayTrack: (musicInfoJson: string) => Promise<string>
  playerNext: () => Promise<string>
  playerPrevious: () => Promise<string>
  playerAddToPlaylist: (musicInfoJson: string) => Promise<string>
  playerGetState: () => Promise<string>
  playerGetProgress: () => Promise<string>
  lyricInitialize: () => Promise<string>
  lyricLoadLyric: (lyricInfoJson: string) => Promise<string>
  lyricGetCurrentLyric: () => Promise<string>
  lyricGetCurrentLine: (timeMs: number) => Promise<string>
  lyricGetCurrentLineIndex: (timeMs: number) => Promise<string>
  lyricGetTranslation: (timeMs: number) => Promise<string>
  lyricGetRomaji: (timeMs: number) => Promise<string>
  lyricClear: () => Promise<string>
  lyricParseFile: (content: string, format: string) => Promise<string>
}

const nativeModule = NativeModules.RustCore as RustCoreNativeModule | undefined

const call = async<T>(method: keyof RustCoreNativeModule, ...args: unknown[]): Promise<T> => {
  if (!nativeModule) throw new Error('RustCore native module unavailable')
  const methodFn = nativeModule[method] as (...methodArgs: unknown[]) => Promise<string>
  const envelope = JSON.parse(await methodFn(...args)) as Envelope<T>
  if (!envelope.ok) throw new Error(envelope.error ?? `RustCore.${method as string} failed`)
  return envelope.data
}

export const isRustCoreAvailable = async(): Promise<boolean> => {
  if (!nativeModule) return false
  try {
    return await nativeModule.isAvailable()
  } catch {
    return false
  }
}

// ---- core ----
export const coreInitLogging = async() => call<boolean>('initLogging')
export const coreGetVersion = async() => call<string>('getVersion')

// ---- player ----
export const playerInitialize = async(config: NativePlayerConfig) =>
  call<boolean>('playerInitialize', JSON.stringify(config))
export const playerPlay = async() => call<boolean>('playerPlay')
export const playerPause = async() => call<boolean>('playerPause')
export const playerStop = async() => call<boolean>('playerStop')
export const playerSeek = async(positionMs: number) => call<boolean>('playerSeek', positionMs)
export const playerSetVolume = async(volume: number) => call<boolean>('playerSetVolume', volume)
export const playerGetVolume = async() => call<number>('playerGetVolume')
export const playerSetPlayMode = async(mode: PlayModeName) => call<boolean>('playerSetPlayMode', JSON.stringify(mode))
export const playerPlayTrack = async(musicInfo: NativeMusicInfo) =>
  call<boolean>('playerPlayTrack', JSON.stringify(musicInfo))
export const playerNext = async() => call<boolean>('playerNext')
export const playerPrevious = async() => call<boolean>('playerPrevious')
export const playerAddToPlaylist = async(musicInfo: NativeMusicInfo) =>
  call<boolean>('playerAddToPlaylist', JSON.stringify(musicInfo))
export const playerGetState = async() => call<PlayStateName>('playerGetState')
export const playerGetProgress = async() => call<NativePlayProgress>('playerGetProgress')

// ---- lyric ----
export const lyricInitialize = async() => call<boolean>('lyricInitialize')
export const lyricLoadLyric = async(info: NativeLyricInfo) => call<boolean>('lyricLoadLyric', JSON.stringify(info))
export const lyricGetCurrentLyric = async() => call<NativeParsedLyric | Record<string, never>>('lyricGetCurrentLyric')
export const lyricGetCurrentLine = async(timeMs: number) =>
  call<NativeLyricLine | Record<string, never>>('lyricGetCurrentLine', timeMs)
export const lyricGetCurrentLineIndex = async(timeMs: number) => call<number>('lyricGetCurrentLineIndex', timeMs)
export const lyricGetTranslation = async(timeMs: number) => call<string>('lyricGetTranslation', timeMs)
export const lyricGetRomaji = async(timeMs: number) => call<string>('lyricGetRomaji', timeMs)
export const lyricClear = async() => call<boolean>('lyricClear')
export const lyricParseFile = async(content: string, format: LyricFormatName) =>
  call<NativeParsedLyric | Record<string, never>>('lyricParseFile', content, format)

export interface RustCoreStep {
  name: string
  ok: boolean
  detail?: string
  error?: string
  elapsedMs: number
}

export interface RustCoreSelfTestReport {
  ok: boolean
  elapsedMs: number
  steps: RustCoreStep[]
}

const SAMPLE_RATE = 8000
const SAMPLE_SECONDS = 3
const TEST_VOLUME = 0.72
const SEEK_TO_MS = 1500
const PLAY_SETTLE_MS = 900
const STATE_SETTLE_MS = 300

const MAIN_LRC = [
  '[00:00.00]第一行',
  '[00:02.00]第二行',
  '[00:04.00]第三行',
  '[00:06.00]第四行',
].join('\n')

const TRANSLATE_LRC = [
  '[00:00.00]line one',
  '[00:02.00]line two',
  '[00:04.00]line three',
  '[00:06.00]line four',
].join('\n')

const ROMAJI_LRC = [
  '[00:00.00]dai ikkou',
  '[00:02.00]dai nikou',
  '[00:04.00]dai sankou',
  '[00:06.00]dai yonkou',
].join('\n')

const PLAY_STATE_NAMES: string[] = ['Idle', 'Playing', 'Paused', 'Stopped', 'Buffering', 'Error']

const toErrorMessage = (error: unknown): string => error instanceof Error ? error.message : String(error)

const expect = (cond: boolean, message: string): void => {
  if (!cond) throw new Error(message)
}

const delay = async(ms: number) => new Promise<void>(resolve => { setTimeout(resolve, ms) })

const writeAscii = (view: DataView, offset: number, text: string) => {
  for (let i = 0; i < text.length; i++) {
    view.setUint8(offset + i, text.charCodeAt(i))
  }
}

/** 生成一段本地 WAV，自检因此不依赖网络与登录态 */
const buildTestWavBase64 = (): string => {
  const sampleCount = SAMPLE_RATE * SAMPLE_SECONDS
  const dataSize = sampleCount * 2
  const buffer = new ArrayBuffer(44 + dataSize)
  const view = new DataView(buffer)

  writeAscii(view, 0, 'RIFF')
  view.setUint32(4, 36 + dataSize, true)
  writeAscii(view, 8, 'WAVE')
  writeAscii(view, 12, 'fmt ')
  view.setUint32(16, 16, true)
  view.setUint16(20, 1, true)
  view.setUint16(22, 1, true)
  view.setUint32(24, SAMPLE_RATE, true)
  view.setUint32(28, SAMPLE_RATE * 2, true)
  view.setUint16(32, 2, true)
  view.setUint16(34, 16, true)
  writeAscii(view, 36, 'data')
  view.setUint32(40, dataSize, true)

  for (let i = 0; i < sampleCount; i++) {
    view.setInt16(44 + i * 2, Math.round(Math.sin((2 * Math.PI * 440 * i) / SAMPLE_RATE) * 12000), true)
  }

  return fromByteArray(new Uint8Array(buffer))
}

const makeTrack = (id: string, name: string, path: string): NativeMusicInfo => ({
  id,
  name,
  singer: ['接线自检'],
  album_name: 'rust-core self test',
  interval: SAMPLE_SECONDS,
  source: 'local',
  quality: { hq: path },
  pic_url: null,
})

const runStep = async(name: string, fn: () => Promise<string | undefined>): Promise<RustCoreStep> => {
  const started = Date.now()
  try {
    return { name, ok: true, detail: await fn(), elapsedMs: Date.now() - started }
  } catch (error) {
    return { name, ok: false, error: toErrorMessage(error), elapsedMs: Date.now() - started }
  }
}

/**
 * 在设备上按顺序验证 core / player / lyric 接线，每步单独捕获异常，
 * 前面的失败不会掩盖后面的结论。
 */
export const runRustCoreSelfTest = async(): Promise<RustCoreSelfTestReport> => {
  const started = Date.now()
  const steps: RustCoreStep[] = []
  const push = async(name: string, fn: () => Promise<string | undefined>) => {
    steps.push(await runStep(name, fn))
  }

  if (!await isRustCoreAvailable()) {
    steps.push({
      name: 'available',
      ok: false,
      error: 'liblx_music_android.so 未加载（检查 jniLibs 是否编出当前 ABI）',
      elapsedMs: 0,
    })
    return { ok: false, elapsedMs: Date.now() - started, steps }
  }
  steps.push({ name: 'available', ok: true, detail: 'liblx_music_android.so 已加载', elapsedMs: 0 })

  await push('core.getVersion', async() => {
    const version = await coreGetVersion()
    expect(!!version, 'getVersion 返回空字符串')
    return `version=${version}`
  })
  await push('core.initLogging', async() => {
    expect(await coreInitLogging(), 'initLogging 未返回 true')
    return 'Rust 日志已接到 logcat'
  })

  await push('player.initialize', async() => {
    await playerInitialize({
      volume: TEST_VOLUME,
      play_mode: 'order',
      play_quality: 'hq',
      audio_offload: false,
      handle_audio_focus: false,
      max_cache_size: 64,
    })
    // 配置 JSON 解析失败时 Rust 静默回落到默认音量 1.0，所以用音量确认初始化真的生效
    const volume = await playerGetVolume()
    expect(Math.abs(volume - TEST_VOLUME) < 0.01, `初始化后音量为 ${volume}，配置未被接受`)
    return `volume=${volume}`
  })
  await push('player.getState', async() => {
    const state = await playerGetState()
    expect(PLAY_STATE_NAMES.includes(state), `未知的播放状态文本: ${state}`)
    return `state=${state}`
  })

  await push('lyric.initialize', async() => {
    expect(await lyricInitialize(), 'lyricInitialize 未返回 true')
    return undefined
  })
  await push('lyric.parseFile', async() => {
    const parsed = await lyricParseFile(MAIN_LRC, 'lrc')
    const lines = 'lines' in parsed ? parsed.lines : []
    expect(lines.length === 4, `parseFile 解析出 ${lines.length} 行，期望 4 行`)
    return `lines=${lines.length} hasWordTiming=${!!parsed.has_word_timing}`
  })
  await push('lyric.loadLyric', async() => {
    await lyricLoadLyric({ lyric: MAIN_LRC, tlyric: TRANSLATE_LRC, rlyric: ROMAJI_LRC })
    const current = await lyricGetCurrentLyric()
    const lines = 'lines' in current ? current.lines : []
    expect(lines.length === 4, `当前歌词行数为 ${lines.length}，期望 4 行`)
    return `lines=${lines.length}`
  })
  await push('lyric.getLine', async() => {
    const index = await lyricGetCurrentLineIndex(3000)
    expect(index === 1, `3000ms 的行索引为 ${index}，期望 1`)
    const line = await lyricGetCurrentLine(3000)
    const text = 'text' in line ? line.text : ''
    expect(text === '第二行', `3000ms 的歌词为 "${text}"，期望 "第二行"`)
    const translation = await lyricGetTranslation(3000)
    const romaji = await lyricGetRomaji(3000)
    expect(translation === 'line two', `翻译为 "${translation}"，期望 "line two"`)
    expect(romaji === 'dai nikou', `罗马音为 "${romaji}"，期望 "dai nikou"`)
    return `idx=${index} text=${text} / ${translation} / ${romaji}`
  })
  await push('lyric.clear', async() => {
    await lyricClear()
    const index = await lyricGetCurrentLineIndex(3000)
    expect(index === -1, `清空后行索引为 ${index}，期望 -1`)
    return '清空后返回 -1'
  })

  const wavPath = `${Dirs.CacheDir}/rustcore_selftest.wav`
  await push('player.playTrack', async() => {
    await FileSystem.writeFile(wavPath, buildTestWavBase64(), 'base64')
    await playerPlayTrack(makeTrack('selftest-1', '自检音频', wavPath))
    await delay(PLAY_SETTLE_MS)
    const state = await playerGetState()
    const progress = await playerGetProgress()
    expect(state === 'Playing', `播放后状态为 ${state}，期望 Playing`)
    expect(Math.abs(progress.duration - SAMPLE_SECONDS) < 0.5,
      `解码得到的时长为 ${progress.duration}s，期望约 ${SAMPLE_SECONDS}s`)
    return `state=${state} duration=${progress.duration.toFixed(2)}s position=${progress.position.toFixed(2)}s`
  })
  await push('player.progressAdvances', async() => {
    const first = (await playerGetProgress()).position
    await delay(600)
    const second = (await playerGetProgress()).position
    expect(second > first, `进度未推进：${first} -> ${second}`)
    return `${first.toFixed(2)}s -> ${second.toFixed(2)}s`
  })
  await push('player.pausePlay', async() => {
    await playerPause()
    await delay(STATE_SETTLE_MS)
    const paused = await playerGetState()
    expect(paused === 'Paused', `暂停后状态为 ${paused}，期望 Paused`)
    await playerPlay()
    await delay(STATE_SETTLE_MS)
    const playing = await playerGetState()
    expect(playing === 'Playing', `恢复后状态为 ${playing}，期望 Playing`)
    return 'Paused -> Playing'
  })
  await push('player.seek', async() => {
    await playerSeek(SEEK_TO_MS)
    await delay(STATE_SETTLE_MS)
    const progress = await playerGetProgress()
    expect(progress.position >= SEEK_TO_MS / 1000 - 0.2,
      `跳转后位置为 ${progress.position}s，期望 ≥ ${(SEEK_TO_MS / 1000).toFixed(1)}s`)
    return `position=${progress.position.toFixed(2)}s buffered=${progress.buffered.toFixed(2)}s`
  })
  await push('player.setVolume', async() => {
    await playerSetVolume(0.35)
    const volume = await playerGetVolume()
    expect(Math.abs(volume - 0.35) < 0.01, `设置后音量为 ${volume}`)
    return `volume=${volume}`
  })
  await push('player.playlist', async() => {
    await playerAddToPlaylist(makeTrack('selftest-2', '自检音频 2', wavPath))
    await playerNext()
    await delay(STATE_SETTLE_MS)
    const state = await playerGetState()
    expect(state !== 'Error', `切歌后状态为 ${state}`)
    return `next state=${state}`
  })
  await push('player.setPlayMode', async() => {
    await playerSetPlayMode('loop')
    return 'mode=loop 已下发（FFI 无 getter，仅确认不抛错）'
  })
  await push('player.stop', async() => {
    await playerStop()
    await delay(STATE_SETTLE_MS)
    const state = await playerGetState()
    expect(state === 'Stopped', `停止后状态为 ${state}，期望 Stopped`)
    return `state=${state}`
  })

  try {
    await FileSystem.unlink(wavPath)
  } catch {
    // 临时音频没删掉不影响自检结论
  }

  return {
    ok: steps.every(step => step.ok),
    elapsedMs: Date.now() - started,
    steps,
  }
}
