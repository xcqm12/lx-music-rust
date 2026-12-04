package cn.toside.music.mobile

import android.app.ActivityManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Process
import android.util.Log
import java.security.MessageDigest
import kotlin.random.Random

/**
 * 防重打包自毁（Rust 原生校验 + Kotlin 兜底 + 服务器挑战-响应）：
 *
 * 1. **Rust 原生校验（首选）**：[RustBridge.runtimeCheck] 在 .so 内部直接解析 base.apk 的
 *    APK Signing Block 提取证书指纹，与构建期注入（cargo 环境变量 LX_INTEGRITY_CERT_SHA256）
 *    的预期值比对，全程不经过 PackageManager，smali 层没有可摘除的判定点。Rust 层另在
 *    引擎初始化 / 播放 / 搜索等热路径自驱动多点巡检（判定篡改后随机延迟自毁），
 *    patch 掉本类的调用也无法完全绕过。
 * 2. **Kotlin 兜底校验**：原生层未注入预期值（如 CI 未配置 secrets）、原生库不可用或
 *    缺少新符号（旧 .so）时，回退到构建期（build.gradle signingCertSha256）写入
 *    BuildConfig.SIGNING_CERT_SHA256 的运行时比对——即历史行为。
 * 3. **服务器端二次校验（挑战-响应）**：见 src/utils/integrityCheck.ts 与 UtilsModule 的
 *    getRuntimeSnapshot / signIntegrityPayload；服务器明确否认时经 [selfDestruct] 自毁。
 *
 * 误伤规避（fail-open 原则）：
 * - debug 构建直接跳过（开发调试需要任意签名与调试器）；
 * - 构建期未取得指纹（如 CI 缺签名配置）或运行时读不到签名信息时放行；
 * - 服务器不可达/配置异常一律放行，仅明确 DENY 才触发；
 * - 不做调试器/root 检测：车机普遍 root 且常开 ro.debuggable，会大面积误伤。
 */
object AppIntegrity {

  private const val TAG = "AppIntegrity"

  // RustBridge.runtimeCheck() 结果码（与 Rust 侧 crate::integrity 的 CODE_* 一致；0 = 通过）
  private const val CODE_TAMPERED = 1
  private const val CODE_UNCONFIGURED = 2

  fun check(context: Context) {
    try {
      if (BuildConfig.DEBUG) return
      when (RustBridge.runtimeCheck()) {
        CODE_TAMPERED -> {
          Log.e(TAG, "native integrity check failed (repackaged build), scheduling destruction")
          scheduleDestruct(context)
        }
        // 原生层未配置：退回 Kotlin 校验，保证未注入指纹的构建仍有兜底防护
        CODE_UNCONFIGURED -> legacyCheck(context)
      }
    } catch (t: Throwable) {
      // 原生库不可用 / 旧 .so 缺少新符号（UnsatisfiedLinkError）→ 回退旧校验
      try {
        legacyCheck(context)
      } catch (t: Throwable) {
        // 校验异常不阻塞启动
      }
    }
  }

  /** Kotlin 兜底校验：比对 BuildConfig.SIGNING_CERT_SHA256（构建期注入） */
  private fun legacyCheck(context: Context) {
    val expected = BuildConfig.SIGNING_CERT_SHA256
    if (expected.isBlank()) return
    val actual = currentFingerprint(context) ?: return
    if (!actual.equals(expected, ignoreCase = true)) {
      Log.e(TAG, "signature mismatch (legacy check), self-destructing")
      selfDestruct(context)
    }
  }

  /**
   * 延迟自毁：随机延迟后二次确认仍为篡改才执行，避免瞬时状态误杀。
   * 二次确认仍走原生入口；即使该入口被 patch 成恒通过，Rust 热路径的巡检
   * 仍会独立自毁。
   */
  private fun scheduleDestruct(context: Context) {
    val appContext = context.applicationContext ?: return
    val delayMs = 30_000L + Random.nextLong(60_000L)
    Thread {
      try {
        Thread.sleep(delayMs)
      } catch (e: InterruptedException) {
        return@Thread
      }
      try {
        if (RustBridge.runtimeCheck() == CODE_TAMPERED) selfDestruct(appContext)
      } catch (t: Throwable) {
        // 二次确认通道失效则放弃本路径（Rust 热路径巡检兜底）
      }
    }.start()
  }

  /**
   * 自毁：清空应用数据（含本地缓存、用户数据与错误日志）并退出。
   * 本地签名校验与服务器端二次校验（DENY）共用此入口；debug 构建拒绝执行。
   */
  fun selfDestruct(context: Context) {
    if (BuildConfig.DEBUG) return
    try {
      // 清理由 system_server 执行，完成后系统会自行终止进程
      val am = context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
      val cleared = am?.clearApplicationUserData() ?: false
      if (!cleared) {
        Process.killProcess(Process.myPid())
        Runtime.getRuntime().exit(0)
      }
    } catch (t: Throwable) {
      // 某些系统可能拒绝清理，兜底退出
      Process.killProcess(Process.myPid())
      Runtime.getRuntime().exit(0)
    }
  }

  /** 当前 APK 签名证书的 SHA-256（冒号分隔小写十六进制），与构建期写入格式一致 */
  fun currentFingerprint(context: Context): String? {
    return try {
      val pm = context.packageManager
      val signatures = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        pm.getPackageInfo(context.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
          .signingInfo?.apkContentsSigners
      } else {
        @Suppress("DEPRECATION")
        pm.getPackageInfo(context.packageName, PackageManager.GET_SIGNATURES).signatures
      }
      val signature = signatures?.firstOrNull() ?: return null
      val digest = MessageDigest.getInstance("SHA-256").digest(signature.toByteArray())
      digest.joinToString(":") { String.format("%02x", it) }
    } catch (t: Throwable) {
      null
    }
  }
}
