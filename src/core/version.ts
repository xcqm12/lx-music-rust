import { compareVer } from '@/utils'
import { downloadNewVersion, getVersionInfo } from '@/utils/version'
import versionActions from '@/store/version/action'
import versionState, { type InitState } from '@/store/version/state'
import { getIgnoreVersion, getIgnoreVersionFailTipTime, saveIgnoreVersion, saveIgnoreVersionFailTipTime } from '@/utils/data'
import { showVersionModal } from '@/navigation'
import { Navigation } from 'react-native-navigation'
import { toast } from '@/utils/tools'
import { versionCode as localVersionCode } from '../../package.json'

// 导出给更新窗口兜底显示：检查尚未完成/失败时窗口也不空白
export const localVersionInfo = {
  version: '1.9.8',
  desc: '修复设置相关闪退/未处理拒绝 + 软件更新与错误日志体验（issue #19/#25/#26/#27/#31/#33/#34）。\n\n【修复】\n- 设置-软件更新：检查更新改 4 个镜像并行（单源 8s、总 20s 兜底），不再长时间卡在「正在检查更新」；更新窗口空白/打开无反应修复，检查未完成时用本地版本兜底显示\n- 设置-其他-错误日志：清空后弹窗不刷新（旧日志残留）修复；读取/清空异常兜底\n- 设置-数据同步：连接同步服务失败（Missing auth code / Connect service failed）不再作为未处理拒绝触发自动上报\n- 设置页左侧列表关闭 removeClippedSubviews，车机切换设置项不再触发列表原生崩溃\n- 本地歌曲匹配不到在线源（source not found）时封面/歌词缺失不再产生未处理拒绝\n- 无损音乐预检（HEAD 请求）不再按响应体大小误判（#26）；队列末尾复位不再报未处理拒绝（#25）\n- 良性退出（主动退出/升级安装）不再落盘为「原生崩溃」误报（#19/#31）\n- 已保存配置未执行版本迁移（音频卸载关闭等）修复',
  history: [
    {
      version: '1.9.7',
      desc: '修复无损音乐播放被响应上限误伤（issue #17）+ 上报标题可分诊。\n\n【修复】\n- 单响应上限按类型分流：文本/JSON 维持 8MB（防 OOM），二进制（音频/歌词）放宽到 64MB——FLAC/Hi-Res 单文件 20MB+ 属合法音频，不再被误判为异常响应，无损播放恢复\n- 补齐二进制路径读后校验（此前仅声明长度检查）\n- 手动上传仅含运行信息时，issue 标题改为「仅运行记录（无 ERROR/崩溃详情）」，便于分诊（替代含糊的「未知错误」）',
    },
    {
      version: '1.9.6',
      desc: '自动上报二次治理：网络类错误不再刷屏 issue。\n\n【修复】\n- 断网/弱网产生的未处理 Promise 拒绝（请求超时/无法连接到服务器等）记为警告，不再触发自动上报——一次断网不再产生十几条相同错误刷爆日志和 issue\n- 相同的未处理拒绝 30 秒内只记一条，重复以 +N 计数标注\n- 上报增加「无新错误」闸门：上次上报后没有新 ERROR 时，启动检查不再重复上报陈旧日志\n- 修复本地化时间戳被带进 issue 标题的问题',
    },
    {
      version: '1.9.5',
      desc: '车机搜索闪退彻底修复（歌单搜索与搜索联想词）+ 自动错误上报误报治理。\n\n【修复】\n- 搜索歌单闪退：歌单结果列表关闭 RN Android 原生裁剪（与歌曲搜索一致），快速替换列表不再触发原生崩溃\n- 搜索联想词列表关闭原生裁剪：修复搜索框打字阶段即闪退的问题\n- 自动上报误报治理：日志仅含运行信息（启动/内存调度面包屑）时不再自动上报“未知错误”，手动上传不受影响\n- memory.trim 面包屑仅在系统确认低内存时记录，1G 车机调度噪音不再写入日志\n\n【优化】\n- 歌单「全部音源」搜索在低内存车机改串行请求，降低内存峰值（与歌曲搜索一致）\n- 歌单搜索增加面包屑（来源/页数/结果数），崩溃后可定位最后操作',
    },
    {
      version: '1.9.4',
      desc: '车机（Android 6 及以上）适配与稳定性修复：修复 2G 内存车机搜索闪退、切换主题闪退，错误日志改走 443 HTTPS 中转。\n\n【优化】\n- 主题背景图降采样/转 JPEG，低内存车机自动关闭背景模糊\n- 搜索加固：关闭列表裁剪、限制单次响应 8MB、低内存串行多源搜索、封面按视图降采样并释放图片缓存\n- 新增错误/崩溃/ANR 日志收集：操作面包屑、主线程看门狗、退出原因、未处理 Promise\n\n【修复】\n- 2G 内存车机搜索音乐时闪退/崩溃\n- 切换主题闪退：主题数据校验回退 + 页面级错误边界 + 监听器泄漏修复\n- 中转反馈“上传失败”：新增 443 HTTPS 中转优先，SSH/直连兜底，限流友好提示，上报附带内存信息',
    },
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
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => { reject(new Error('check update timeout')) }, ms)
    promise.then(
      value => { clearTimeout(timer); resolve(value) },
      err => { clearTimeout(timer); reject(err) },
    )
  })
}

let checkingPromise: Promise<void> | null = null

// 并发去重：设置页/弹窗可能同时触发检查，避免多轮请求互相覆盖状态
export const checkUpdate = async() => {
  if (checkingPromise) return checkingPromise
  checkingPromise = doCheckUpdate().finally(() => { checkingPromise = null })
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
    // 以 versionCode 判定更新；远端未提供 versionCode 时回退到版本号比较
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
  const newVersion = versionState.versionInfo.newVersion
  if (!newVersion) return
  versionActions.setVersionInfo({ status: 'downloading' })
  versionActions.setProgress({ total: 0, current: 0 })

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
