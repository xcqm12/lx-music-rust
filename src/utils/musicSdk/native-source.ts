import settingState from '@/store/setting/state'
import { formatPlayTime } from '@/utils/common'
import { preparePlaybackAuth } from '@/core/musicAuth'
import {
  getAvailableSources,
  getLyric as nativeGetLyric,
  getMusicUrl as nativeGetMusicUrl,
  getPic as nativeGetPic,
  search as nativeSearch,
  type NativeMusicInfo,
} from '@/utils/nativeModules/rustSource'

export const NATIVE_API_ID = 'native'

const QUALITY_TO_NATIVE: Record<string, string> = {
  '128k': 'lq',
  '192k': 'mq',
  '320k': 'hq',
  flac: 'sq',
  flac24bit: 'hires',
  hires: 'hires',
  ape: 'sq',
  wav: 'sq',
}

const NATIVE_QUALITY_TO_LX: Record<string, LX.Quality> = {
  lq: '128k',
  mq: '192k',
  hq: '320k',
  sq: 'flac',
  hires: 'flac24bit',
}

const QUALITY_ORDER: LX.Quality[] = ['128k', '192k', '320k', 'flac', 'flac24bit', 'hires']
const QUALITY_RANK = new Map(QUALITY_ORDER.map((quality, index) => [quality, index]))

/** 旧版 musicSdk 搜索条目结构，仅包含转换需要读取的字段 */
export interface OldSongInfo {
  name?: string
  singer?: string
  source: LX.OnlineSource
  songmid?: string | number
  songId?: string | number
  hash?: string
  copyrightId?: string
  albumName?: string
  interval?: string | null
  img?: string | null
  types?: LX.Music.MusicQualityType[]
  _types?: Partial<Record<LX.Quality, { size?: string | null, hash?: string }>>
  _nativeQuality?: Record<string, string>
}

export interface NativeSearchResult {
  list: OldSongInfo[]
  allPage: number
  total: number
  limit: number
  source: LX.OnlineSource
}

export interface NativeSourceAdapter {
  search: (text: string, page: number, limit: number) => Promise<NativeSearchResult>
  getMusicUrl: (songInfo: OldSongInfo, type?: LX.Quality) => { promise: Promise<{ url: string, type: LX.Quality }> }
  getLyric: (songInfo: OldSongInfo) => { promise: Promise<{ lyric: string, tlyric: string, rlyric: string, lxlyric: string }> }
  getPic: (songInfo: OldSongInfo) => Promise<string>
}

let nativeReady = false

/** 原生库是否已加载可用；在应用初始化阶段调用一次 */
export const initNativeSource = async(): Promise<boolean> => {
  try {
    nativeReady = (await getAvailableSources()).length > 0
  } catch {
    nativeReady = false
  }
  return nativeReady
}

export const isNativeSourceReady = () => nativeReady

/** 只有选中“Rust 原生源”时才接管，用户仍可切回旧版自定义源 */
export const isNativeMode = () => nativeReady && settingState.setting['common.apiSource'] === NATIVE_API_ID

const splitSingers = (singer?: string) =>
  singer ? singer.split(/、|&|;|；|\/|,|，|\|/).map(s => s.trim()).filter(Boolean) : []

const parseInterval = (interval?: string | null): number => {
  const parts = (interval ?? '').split(':')
  let seconds = 0
  let unit = 1
  while (parts.length) {
    seconds += parseInt(parts.pop() ?? '0', 10) * unit
    unit *= 60
  }
  return Number.isNaN(seconds) ? 0 : seconds
}

const buildFallbackQuality = (source: LX.OnlineSource, songInfo: OldSongInfo): Record<string, string> => {
  const quality: Record<string, string> = {}
  if (source == 'kg') {
    const map: Array<[string, LX.Quality]> = [
      ['128k', '128k'],
      ['320k', '320k'],
      ['flac', 'flac'],
      ['flac24bit', 'flac24bit'],
    ]
    for (const [type, lxQuality] of map) {
      const hash = songInfo._types?.[lxQuality]?.hash
      if (hash) quality[QUALITY_TO_NATIVE[type]] = hash
    }
  } else if (source == 'mg') {
    const copyrightId = songInfo.copyrightId
    if (copyrightId) {
      for (const nativeQuality of Object.keys(NATIVE_QUALITY_TO_LX)) {
        quality[nativeQuality] = copyrightId
      }
    }
  }
  return quality
}

const toNativeMusicInfo = (songInfo: OldSongInfo): NativeMusicInfo => {
  const source = songInfo.source
  let id = String(songInfo.songmid ?? '')
  if (source == 'kg') id = String(songInfo.hash ?? id)
  else if (source == 'tx') id = String(songInfo.songId ?? id)

  return {
    id,
    name: songInfo.name ?? '',
    singer: splitSingers(songInfo.singer),
    album_name: songInfo.albumName ?? '',
    interval: parseInterval(songInfo.interval),
    source,
    quality: songInfo._nativeQuality ?? buildFallbackQuality(source, songInfo),
    pic_url: songInfo.img ?? null,
  }
}

const toOldSongInfo = (source: LX.OnlineSource, info: NativeMusicInfo): OldSongInfo => {
  const types: LX.Music.MusicQualityType[] = []
  const qualitys: Partial<Record<LX.Quality, { size: string | null, hash: string }>> = {}
  const nativeQuality: Record<string, string> = {}
  for (const [nativeQualityKey, value] of Object.entries(info.quality ?? {})) {
    const lxQuality = NATIVE_QUALITY_TO_LX[nativeQualityKey]
    if (!lxQuality) continue
    nativeQuality[nativeQualityKey] = value
    if (qualitys[lxQuality]) continue
    types.push({ type: lxQuality, size: null })
    qualitys[lxQuality] = { size: null, hash: value }
  }
  types.sort((a, b) => (QUALITY_RANK.get(a.type) ?? 99) - (QUALITY_RANK.get(b.type) ?? 99))

  const oldInfo: OldSongInfo = {
    name: info.name,
    singer: info.singer?.join('、') ?? '',
    source,
    songmid: info.id,
    albumName: info.album_name,
    interval: formatPlayTime(info.interval ?? 0),
    img: info.pic_url ?? null,
    types,
    _types: qualitys,
    _nativeQuality: nativeQuality,
  }
  switch (source) {
    case 'kg':
      oldInfo.hash = info.id
      break
    case 'tx':
      oldInfo.songId = info.id
      break
    case 'mg':
      oldInfo.copyrightId = Object.values(info.quality ?? {})[0] ?? info.id
      break
  }
  return oldInfo
}

export const createNativeSourceAdapter = (source: LX.OnlineSource): NativeSourceAdapter => ({
  async search(text, page, limit) {
    const list = await nativeSearch(source, text, page, limit)
    const allPage = list.length < limit ? page : page + 1
    return {
      list: list.map(item => toOldSongInfo(source, item)),
      allPage,
      total: (page - 1) * limit + list.length,
      limit,
      source,
    }
  },
  getMusicUrl(songInfo, type) {
    const quality: LX.Quality = type ?? '320k'
    const promise = (async() => {
      await preparePlaybackAuth(source)
      const url = await nativeGetMusicUrl(toNativeMusicInfo(songInfo), QUALITY_TO_NATIVE[quality] ?? 'hq')
      return { url, type: quality }
    })()
    return { promise }
  },
  getLyric(songInfo) {
    const promise = nativeGetLyric(toNativeMusicInfo(songInfo)).then(info => ({
      lyric: info.lyric,
      tlyric: info.tlyric ?? '',
      rlyric: info.rlyric ?? '',
      lxlyric: info.lxlyric ?? '',
    }))
    return { promise }
  },
  async getPic(songInfo) {
    const url = await nativeGetPic(toNativeMusicInfo(songInfo))
    if (!url) throw new Error('Get pic failed')
    return url
  },
})
