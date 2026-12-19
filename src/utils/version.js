import { httpGet } from '@/utils/request'
import { name } from '../../package.json'
import { downloadFile, stopDownload, temporaryDirectoryPath } from '@/utils/fs'
import { getSupportedAbis, installApk } from '@/utils/nativeModules/utils'
import { APP_PROVIDER_NAME } from '@/config/constant'

const abis = [
  'arm64-v8a',
  'armeabi-v7a',
  'x86_64',
  'x86',
  'universal',
]

// 更新检查与下载必须指向本 fork 仓库；package.json 的 author 仍是上游 lyswhut，不能用于构造地址，
// 也不可回退到上游的 npm/gitee 源——那会显示上游版本号并下载无 Rust 集成的上游 APK
const REPO = 'xcqm12/lx-music-rust'

// jsDelivr 必须带 @main：不带版本的 gh/<repo>/<path> 会被解析到仓库里最高的 tag（本 fork 保留着
// 较早的 v1.9.7 等 tag），返回的是旧清单。多源并行先成功先返回，而 raw.githubusercontent 在部分
// 车机网络被黑洞、常由 jsDelivr 先回，用户就会被提示去安装旧预览版（降级、安装失败）。
const address = [
  [`https://raw.githubusercontent.com/${REPO}/main/publish/version.json`, 'direct'],
  [`https://cdn.jsdelivr.net/gh/${REPO}@main/publish/version.json`, 'direct'],
  [`https://fastly.jsdelivr.net/gh/${REPO}@main/publish/version.json`, 'direct'],
  [`https://gcore.jsdelivr.net/gh/${REPO}@main/publish/version.json`, 'direct'],
]


// 单源超时 8s。此前顺序重试（每源 3 次 × 10s，raw.githubusercontent 在部分车机网络被黑洞时
// 单源就能拖满 30s），4 个源全部失败最长约 2 分钟——表现为「检查更新卡住」。
// 现改为多源并行、先成功先返回，整体失败时间收敛到约一个超时周期。
const SOURCE_TIMEOUT = 8000

const request = async(url) => {
  return new Promise((resolve, reject) => {
    httpGet(url, {
      timeout: SOURCE_TIMEOUT,
    }, (err, resp, body) => {
      if (err || !resp || resp.statusCode != 200) {
        reject(err || new Error((resp && (resp.statusMessage || resp.statusCode)) || 'request failed'))
      } else resolve(body)
    })
  })
}

const getDirectInfo = async(url) => {
  return request(url).then(info => {
    // 本仓库的清单自 versionCode 85 起都带 versionCode；缺少该字段只会是老 tag 的旧清单，不能采用
    if (info.version == null || info.versionCode == null) throw new Error('failed')
    return info
  })
}

const getNpmPkgInfo = async(url) => {
  return request(url).then(json => {
    if (!json.versionInfo) throw new Error('failed')
    const info = JSON.parse(json.versionInfo)
    if (info.version == null) throw new Error('failed')
    return info
  })
}

// 多源并行：任一源返回合法内容即用，全部失败才抛错（取第一个错误）
export const getVersionInfo = async() => {
  const tasks = address.map(([url, source]) => {
    return source == 'npm' ? getNpmPkgInfo(url) : getDirectInfo(url)
  })
  return new Promise((resolve, reject) => {
    let pending = tasks.length
    let firstErr = null
    tasks.forEach(task => {
      task.then(resolve).catch(err => {
        if (!firstErr) firstErr = err
        if (--pending === 0) reject(firstErr || new Error('failed'))
      })
    })
  })
}

const getTargetAbi = async() => {
  const supportedAbis = await getSupportedAbis()
  for (const abi of abis) {
    if (supportedAbis.includes(abi)) return abi
  }
  return abis[abis.length - 1]
}
let downloadJobId = null
const noop = (total, download) => {}
let apkSavePath

export const downloadNewVersion = async(version, onDownload = noop, tag = `v${version}`) => {
  const abi = await getTargetAbi()
  // 预览版发布在独立 tag（如 v1.9.4-preview.3）下，tag 由版本清单显式给出；
  // 未提供时回退到 v<version>，与历史行为一致
  const url = `https://github.com/${REPO}/releases/download/${tag}/${name}-v${version}-${abi}.apk`
  let savePath = temporaryDirectoryPath + '/lx-music-mobile.apk'

  if (downloadJobId) stopDownload(downloadJobId)

  const { jobId, promise } = downloadFile(url, savePath, {
    progressInterval: 500,
    connectionTimeout: 20000,
    readTimeout: 30000,
    begin({ statusCode, contentLength }) {
      onDownload(contentLength, 0)
      // switch (statusCode) {
      //   case 200:
      //   case 206:
      //     break
      //   default:
      //     onDownload(null, contentLength, 0)
      //     break
      // }
    },
    progress({ contentLength, bytesWritten }) {
      onDownload(contentLength, bytesWritten)
    },
  })
  downloadJobId = jobId
  return promise.then(() => {
    apkSavePath = savePath
    return updateApp()
  })
}

export const updateApp = async() => {
  if (!apkSavePath) throw new Error('apk Save Path is null')
  await installApk(apkSavePath, APP_PROVIDER_NAME)
}
