#!/usr/bin/env node
// 生成防重打包挑战-响应的 HMAC 密钥（32 字节随机 → hex 64）。
//
// 用法：
//   node scripts/gen-integrity-key.mjs
// 输出：
//   - 密钥 hex（写入服务器 /etc/report-relay/integrity_key）
//   - 构建时传给 Rust 的环境变量示例（cargo ndk 构建前 export）
//
// 注意：密钥同时保存在 APK 的 .so 内（XOR 混淆）与服务器配置中，
// 每个发布版本应轮换；轮换时旧版客户端的签名将失效（fail-open 放行）。
import { randomBytes } from 'node:crypto'

const key = randomBytes(32).toString('hex')
console.log('integrity_key (服务器 /etc/report-relay/integrity_key)：')
console.log(key)
console.log('')
console.log('构建该版本时传给 Rust（与 LX_INTEGRITY_CERT_SHA256 一起 export）：')
console.log(`export LX_INTEGRITY_HMAC_KEY=${key}`)
