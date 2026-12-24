import { connectServer } from '@/plugins/sync'
import { updateSetting } from '@/core/common'
import { getSyncHost } from '@/plugins/sync/data'
import { log } from '@/utils/log'


export default async(setting: LX.AppSetting) => {
  if (!setting['sync.enable']) return

  const host = await getSyncHost()
  // console.log(host)
  if (!host) {
    updateSetting({ 'sync.enable': false })
    return
  }
  // 启动自动连接：同步服务未开机/地址失效是常态，捕获后记警告即可（issue #19），
  // 不再产生未处理拒绝触发错误上报；连接状态提示仍由 connectServer 内部更新
  void connectServer(host).catch((err: Error) => {
    log.warn(`[sync] startup connect failed: ${err.message}`)
  })
}
