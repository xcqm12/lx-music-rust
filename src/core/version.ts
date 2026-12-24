import { compareVer } from '@/utils'
import { downloadNewVersion, getVersionInfo } from '@/utils/version'
import versionActions from '@/store/version/action'
import versionState, { type InitState } from '@/store/version/state'
import { getIgnoreVersion, getIgnoreVersionFailTipTime, saveIgnoreVersion, saveIgnoreVersionFailTipTime } from '@/utils/data'
import { showVersionModal } from '@/navigation'
import { Navigation } from 'react-native-navigation'
import { toast } from '@/utils/tools'
import { log } from '@/utils/log'
import { versionCode as localVersionCode } from '../../package.json'

// 导出给更新窗口兜底显示：检查尚未完成/失败时窗口也不空白
export const localVersionInfo = {
  version: '1.9.4',
  desc: 'Rust 原生音源正式接入并适配 Android 5+ 车机，修复多项 issue（版本号仍与上游一致，versionCode 90）。\n\n【新增/优化】\n- Rust 原生音源：rust-core 五源（酷我/酷狗/QQ/网易云/咪咕）编译为 liblx_music_android.so 并随 APK 发布，默认启用 Rust 原生搜索/播放地址/歌词/封面与账号登录（扫码/Cookie），JS 层自动回退\n- Android 5.x 适配：凭据加密存储在 API 21/22 上使用设备派生 AES-GCM 回退，不再因 Keystore 要求 Android 6+ 而无法保存登录态\n\n【修复】\n- 本地歌曲匹配不到在线源时封面/歌词失败不再产生 source not found 未处理拒绝（issue #33）\n- 进程被系统/用户强杀（SIGNALED）不再误报为原生崩溃（issue #32）；升级安装/系统冻结等良性退出不再落盘为崩溃\n- 息屏休眠期间不再把 SurfaceControl.nativeCreate 阻塞误报为疑似 ANR（issue #24/#28）\n- 检查更新/错误上报标题与良性退出归类的 #20/#21 跟进修复；设置项列表关闭 removeClippedSubviews',
  history: [
    {
      version: '1.9.3',
      desc: '车机（Android 5.x/6.x 低内存设备）闪退加固：崩溃日志可导出，修复潜在闪退点。\n\n【优化】\n- 崩溃日志落盘：原生未捕获异常同步写入本地，下次启动自动并入「设置-错误日志」，含机型/系统/内存信息，便于车机等无法抓 logcat 的场景反馈\n- 启用 largeHeap，缓解低内存设备图片/列表导致的内存不足\n- 播放器初始化失败自动去掉可选参数降级重试\n\n【修复】\n- Rust 库缺失不再闪退：加载失败仅停用 Rust 功能并记录日志，调用层捕获所有 Throwable\n- Rust JNI panic 防护：全部导出函数加 catch_unwind，不再导致进程崩溃\n\n【构建】\n- CI Rust 四架构库改用与 app JNI 符号匹配的 src/rust 编译，release 库 strip 减小体积\n- CI 增加 APK 签名校验，防止 secrets 缺失时静默回退 debug 签名导致无法覆盖安装',
    },
    {
      version: '1.9.2',
      desc: '同步上游 v1.9.2，修复 kg 歌单打开与歌曲丢失问题。\n\n【修复】\n- 修复无法打开 kg 歌单的问题\n- 修复打开某些 kg 歌单时歌曲丢失的问题\n\n【变更】\n- 默认禁用音频卸载（升级用户自动关闭）\n\n【构建】\n- react-native-track-player 依赖升级（上游 1.9.2）',
    },
    {
      version: '1.9.1',
      desc: '同步上游 v1.9.1，新增歌曲缓存清理入口，修复多个音源问题与设置页崩溃。\n\n【新增】\n- 歌曲菜单新增「清理缓存」按钮，可用于清理错误的歌曲 URL 缓存\n\n【修复】\n- 修复打开「设置-其他-资源缓存」时应用崩溃的问题\n- 修复歌词获取失败的问题（kw/tx 歌词解压、mg 歌单解密）\n- 修复打开某些 kg 歌单时歌曲丢失的问题\n\n【优化】\n- 优化自动换源歌曲匹配机制与 tx 推荐歌单列表\n- CI 全自动构建发布：Rust 四架构库编译、APK 打包与 Release 发布\n\n【构建】\n- 恢复 SevenZeroMeowTeam 正式签名',
    },
    {
      version: '1.8.6',
      desc: 'React Native 文本渲染稳定性优化，修复多个潜在崩溃问题。\n\n【修复】\n- Text 组件崩溃：修复 "Text strings must be rendered within a <Text> component" 崩溃问题\n- 设置页面显示异常：修复设置页面显示 [object Object] 的问题\n- 移除自定义音源管理：从设置页面移除自定义音源管理模块\n\n【优化】\n- ESLint 规则：配置 react-native/no-raw-text 规则\n- Button 组件：优化通用 Button 组件，自动用 Text 包裹字符串类型的 children\n\n【构建】\n- 完善 ADB 端口转发配置，支持 MuMu 模拟器调试\n- 完成正式版签名打包配置，支持四架构',
    },
    {
      version: '1.8.5',
      desc: 'Rust 核心模块重大更新，修复多个编译错误并完成多架构支持。\n\n【修复】\n- AES 加密模块：重写 crypto.rs\n- JNI 生命周期：为所有 JNI FFI 函数添加生命周期注解\n- 音频缓冲区：修复 Consumer trait 相关编译错误\n\n【新增】\n- SafeText 组件：新增安全文本组件',
    },
  ],
}

export const showModal = () => {
  if (versionState.showModal) return
  versionActions.setVisibleModal(true)
  showVersionModal()
  // 首次检查尚未完成（newVersion 为空）或上次检查失败时，打开窗口自动重查：
  // 否则窗口只有标题没有内容（用户看到的是“空白”）
  const info = versionState.versionInfo
  if (!info.newVersion || info.isUnknown) void checkUpdate()
}

export const hideModal = (componentId: string) => {
  if (!versionState.showModal) return
  versionActions.setVisibleModal(false)
  void Navigation.dismissOverlay(componentId)
}

// overlay 被返回键/系统手势关闭时不会走 hideModal，若不重置标志，
// 后续 showModal() 会直接 return，表现为「点打开更新窗口没反应」
export const resetModalVisible = () => {
  versionActions.setVisibleModal(false)
}

const CHECK_TIMEOUT = 20000

const withTimeout = async<T>(promise: Promise<T>, ms: number): Promise<T> => {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => { reject(new Error('check update timeout')) }, ms)
    promise.then(
      value => { clearTimeout(timer); resolve(value) },
      err => { clearTimeout(timer); reject(err) },
    )
  })
}

let checkingPromise: Promise<void> | null = null

// 并发去重：设置页/弹窗可能同时触发检查，避免多轮请求互相覆盖状态。
// 调用方都以 `void checkUpdate()` 使用，检查过程中的异常若冒泡会成为未处理拒绝并触发自动上报
// （issue #21）；这里统一兜底，并保证离开 checking 状态，不让界面停在“正在检查更新”
export const checkUpdate = async() => {
  if (checkingPromise) return checkingPromise
  checkingPromise = doCheckUpdate()
    .catch(err => {
      log.warn('check update failed:', err)
      // 状态已更新说明异常发生在收尾（忽略版本/提示），不覆盖已有的检查结果
      if (versionState.versionInfo.status == 'checking') {
        versionActions.setVersionInfo({ status: 'error', isUnknown: true, isLatest: false, newVersion: { ...localVersionInfo } })
      }
    })
    .finally(() => { checkingPromise = null })
  return checkingPromise
}

const doCheckUpdate = async() => {
  versionActions.setVersionInfo({ status: 'checking' })
  let versionInfo: InitState['versionInfo'] = { ...versionState.versionInfo }
  let remoteVersionCode: number | undefined
  let fetched = false
  try {
    // 兜底超时：即使底层请求异常挂起，也必须离开 checking 状态，不能卡住界面
    const info = await withTimeout(getVersionInfo(), CHECK_TIMEOUT)
    remoteVersionCode = info.versionCode
    versionInfo.newVersion = {
      version: info.version,
      tag: info.tag,
      desc: info.desc,
      history: info.history ?? [],
    }
    fetched = true
  } catch (err) {
    console.log('check update failed:', err)
  }

  if (!fetched) {
    versionInfo.isLatest = false
    versionInfo.isUnknown = true
    versionInfo.status = 'error'
    // 失败时也用本地信息填充，保证窗口有内容可看，而不是空白
    versionInfo.newVersion = { ...localVersionInfo }
  } else {
    versionInfo.status = 'idle'
    versionInfo.isUnknown = false
    // 正式版版本号与上游对齐后，字符串可能相对旧预览版回退（如 1.9.4 < 1.9.7），
    // 因此以 versionCode 判定更新；远端未提供 versionCode 时回退到版本号比较
    const isRemoteNewer = remoteVersionCode != null
      ? remoteVersionCode > localVersionCode
      : compareVer(versionInfo.version, versionInfo.newVersion!.version) == -1
    // 每次检查都必须显式设置，否则此前“已是最新”的状态会一直保留（有更新也不提示）
    versionInfo.isLatest = !isRemoteNewer
    if (!isRemoteNewer) versionInfo.newVersion = { ...localVersionInfo }
  }

  versionActions.setVersionInfo(versionInfo)

  const newVersionKey = versionInfo.newVersion?.tag ?? versionInfo.newVersion?.version ?? ''
  if (!versionInfo.isLatest) {
    if (versionInfo.isUnknown) {
      const time = await getIgnoreVersionFailTipTime()
      if (Date.now() - time < 7 * 86400000) return
      saveIgnoreVersionFailTipTime(Date.now())
      toast(global.i18n.t('version_tip_unknown'))
    } else if (newVersionKey != await getIgnoreVersion()) {
      showModal()
    }
  }
}

export const downloadUpdate = () => {
  versionActions.setVersionInfo({ status: 'downloading' })
  versionActions.setProgress({ total: 0, current: 0 })

  const newVersion = versionState.versionInfo.newVersion!
  downloadNewVersion(newVersion.version, (total: number, current: number) => {
    versionActions.setProgress({ total, current })
  }, newVersion.tag).then(() => {
    versionActions.setVersionInfo({ status: 'downloaded' })
  }).catch(() => {
    versionActions.setVersionInfo({ status: 'error' })
  })
}

export const setIgnoreVersion = (version: InitState['ignoreVersion']) => {
  versionActions.setIgnoreVersion(version)
  saveIgnoreVersion(version)
}
