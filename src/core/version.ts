import { compareVer } from '@/utils'
import { downloadNewVersion, getVersionInfo } from '@/utils/version'
import versionActions from '@/store/version/action'
import versionState, { type InitState } from '@/store/version/state'
import { getIgnoreVersion, getIgnoreVersionFailTipTime, saveIgnoreVersion, saveIgnoreVersionFailTipTime } from '@/utils/data'
import { showVersionModal } from '@/navigation'
import { Navigation } from 'react-native-navigation'
import { toast } from '@/utils/tools'
import { versionCode as localVersionCode } from '../../package.json'

const localVersionInfo = {
  version: '1.9.4',
  desc: '同步上游 lx-music-mobile v1.9.4，正式版版本号自此与上游保持一致（fork 自身的修复以预览版发布）。\n\n【同步上游】\n- 修复某些歌词时间标签解析错误的问题\n- 默认禁用音频卸载，修复音频卸载开关在启动后被重置的问题\n- 修复 wy 歌单无法加载等网易源接口问题\n\n【包含此前预览版（1.9.4~1.9.7）全部修复】\n- 车机（Android 6+）深度适配：低内存渲染优化、2G 内存车机搜索加固、切换主题闪退修复、错误/崩溃/ANR 日志收集与自动上报治理\n- 无损音乐误伤修复：单响应上限按类型分流（文本 8MB / 二进制 64MB）\n\n【本预览版附加（#19）】\n- 修复启动时自动连接同步服务失败产生未处理拒绝，改记警告\n- 退出原因降噪：用户主动退出与升级安装导致的进程终止不再记为崩溃',
  history: [
    {
      version: '1.9.6',
      desc: '自动上报二次治理：网络类错误不再刷屏 issue。\n\n【修复】\n- 断网/弱网产生的未处理 Promise 拒绝（请求超时/无法连接到服务器等）记为警告，不再触发自动上报——一次断网不再产生十几条相同错误刷爆日志和 issue\n- 相同的未处理拒绝 30 秒内只记一条，重复以 +N 计数标注\n- 上报增加「无新错误」闸门：上次上报后没有新 ERROR 时，启动检查不再重复上报陈旧日志\n- 修复本地化时间戳被带进 issue 标题的问题',
    },
    {
      version: '1.9.5',
      desc: '车机搜索闪退彻底修复（歌单搜索与搜索联想词）+ 自动错误上报误报治理。\n\n【修复】\n- 搜索歌单闪退：歌单结果列表关闭 RN Android 原生裁剪（与歌曲搜索一致），快速替换列表不再触发原生崩溃\n- 搜索联想词列表关闭原生裁剪：修复搜索框打字阶段即闪退的问题\n- 自动上报误报治理：日志仅含运行信息（启动/内存调度面包屑）时不再自动上报“未知错误”，手动上传不受影响\n- memory.trim 面包屑仅在系统确认低内存时记录，1G 车机调度噪音不再写入日志\n\n【优化】\n- 歌单「全部音源」搜索在低内存车机改串行请求，降低内存峰值（与歌曲搜索一致）\n- 歌单搜索增加面包屑（来源/页数/结果数），崩溃后可定位最后操作',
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
}

export const hideModal = (componentId: string) => {
  if (!versionState.showModal) return
  versionActions.setVisibleModal(false)
  void Navigation.dismissOverlay(componentId)
}

export const checkUpdate = async() => {
  versionActions.setVersionInfo({ status: 'checking' })
  let versionInfo: InitState['versionInfo'] = { ...versionState.versionInfo }
  try {
    const { version: remoteVersion, versionCode: remoteVersionCode, desc, history } = await getVersionInfo()
    versionInfo.newVersion = {
      version: remoteVersion,
      desc,
      history,
    }
  } catch (err) {
    versionInfo.newVersion = {
      version: '0.0.0',
      desc: '',
      history: [],
    }
  }

  if (versionInfo.newVersion.version == '0.0.0') {
    versionInfo.isUnknown = true
    versionInfo.status = 'error'
    versionInfo.newVersion = { ...localVersionInfo }
  } else {
    versionInfo.status = 'idle'
    versionInfo.isUnknown = false
    // 正式版版本号与上游对齐后，字符串可能相对旧预览版回退（如 1.9.4 < 1.9.7），
    // 因此以 versionCode 判定更新；远端未提供 versionCode 时回退到版本号比较
    const isRemoteNewer = remoteVersionCode != null
      ? remoteVersionCode > localVersionCode
      : compareVer(versionInfo.version, versionInfo.newVersion.version) == -1
    if (!isRemoteNewer) {
      versionInfo.isLatest = true
      versionInfo.newVersion = { ...localVersionInfo }
    }
  }

  versionActions.setVersionInfo(versionInfo)

  if (!versionInfo.isLatest) {
    if (versionInfo.isUnknown) {
      const time = await getIgnoreVersionFailTipTime()
      if (Date.now() - time < 7 * 86400000) return
      saveIgnoreVersionFailTipTime(Date.now())
      toast(global.i18n.t('version_tip_unknown'))
    } else if (versionInfo.newVersion.version != await getIgnoreVersion()) {
      showModal()
    }
  }
}

export const downloadUpdate = () => {
  versionActions.setVersionInfo({ status: 'downloading' })
  versionActions.setProgress({ total: 0, current: 0 })

  downloadNewVersion(versionState.versionInfo.newVersion!.version, (total: number, current: number) => {
    versionActions.setProgress({ total, current })
  }).then(() => {
    versionActions.setVersionInfo({ status: 'downloaded' })
  }).catch(() => {
    versionActions.setVersionInfo({ status: 'error' })
  })
}

export const setIgnoreVersion = (version: InitState['ignoreVersion']) => {
  versionActions.setIgnoreVersion(version)
  saveIgnoreVersion(version)
}
