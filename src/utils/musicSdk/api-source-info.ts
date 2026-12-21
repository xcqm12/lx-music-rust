// Support qualitys: 128k 320k flac wav

const nativeQualitys: LX.Quality[] = ['128k', '192k', '320k', 'flac', 'flac24bit']

const sources: Array<{
  id: string
  name: string
  disabled: boolean
  supportQualitys: Partial<Record<LX.OnlineSource, LX.Quality[]>>
}> = [
  {
    id: 'native',
    name: 'Rust 原生源',
    disabled: false,
    supportQualitys: {
      kw: nativeQualitys,
      kg: nativeQualitys,
      tx: nativeQualitys,
      wy: nativeQualitys,
      mg: nativeQualitys,
    },
  },
]

export default sources
