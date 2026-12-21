import qrcode from 'qrcode-generator'
import { deflate } from 'pako'

const CRC_TABLE = (() => {
  const table = new Int32Array(256)
  for (let i = 0; i < 256; i++) {
    let c = i
    for (let k = 0; k < 8; k++) c = (c & 1) != 0 ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1)
    table[i] = c
  }
  return table
})()

const B64_CHARS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'

function crc32(bytes: Uint8Array): number {
  let c = -1
  for (let i = 0; i < bytes.length; i++) {
    c = (CRC_TABLE[(c ^ (bytes[i] ?? 0)) & 0xff] ?? 0) ^ (c >>> 8)
  }
  return (c ^ -1) >>> 0
}

function ascii(str: string): Uint8Array {
  const out = new Uint8Array(str.length)
  for (let i = 0; i < str.length; i++) out[i] = str.charCodeAt(i)
  return out
}

function chunk(type: string, data: Uint8Array): Uint8Array {
  const typeBytes = ascii(type)
  const out = new Uint8Array(8 + data.length + 4)
  const view = new DataView(out.buffer)
  view.setUint32(0, data.length)
  out.set(typeBytes, 4)
  out.set(data, 8)
  view.setUint32(out.length - 4, crc32(out.subarray(4, 8 + data.length)))
  return out
}

function base64(bytes: Uint8Array): string {
  let result = ''
  let i = 0
  for (; i + 2 < bytes.length; i += 3) {
    const n = ((bytes[i] ?? 0) << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0)
    result += B64_CHARS[(n >> 18) & 63] + B64_CHARS[(n >> 12) & 63] + B64_CHARS[(n >> 6) & 63] + B64_CHARS[n & 63]
  }
  const rest = bytes.length - i
  if (rest === 1) {
    const n = (bytes[i] ?? 0) << 16
    result += B64_CHARS[(n >> 18) & 63] + B64_CHARS[(n >> 12) & 63] + '=='
  } else if (rest === 2) {
    const n = ((bytes[i] ?? 0) << 16) | ((bytes[i + 1] ?? 0) << 8)
    result += B64_CHARS[(n >> 18) & 63] + B64_CHARS[(n >> 12) & 63] + B64_CHARS[(n >> 6) & 63] + '='
  }
  return result
}

/** 把登录链接渲染成 PNG 二维码 data URL（无原生依赖，供 Image 直接显示） */
export const createQrDataUrl = (text: string, moduleSize = 8, quietZone = 4): string => {
  if (!text.trim()) throw new Error('二维码内容为空')
  const qr = qrcode(0, 'M')
  qr.addData(text)
  qr.make()
  const count = qr.getModuleCount()
  const side = (count + quietZone * 2) * moduleSize
  const rowBytes = 1 + side
  const raw = new Uint8Array(rowBytes * side)
  for (let y = 0; y < side; y++) {
    const row = Math.floor(y / moduleSize) - quietZone
    const offset = y * rowBytes
    raw[offset] = 0
    for (let x = 0; x < side; x++) {
      const col = Math.floor(x / moduleSize) - quietZone
      const dark = row >= 0 && row < count && col >= 0 && col < count && qr.isDark(row, col)
      raw[offset + 1 + x] = dark ? 0 : 255
    }
  }
  const compressed = deflate(raw, { level: 9 })
  const ihdr = new Uint8Array(13)
  const ihdrView = new DataView(ihdr.buffer)
  ihdrView.setUint32(0, side)
  ihdrView.setUint32(4, side)
  ihdr[8] = 8 // bit depth
  ihdr[9] = 0 // grayscale
  const png = [
    ascii('\x89PNG\r\n\x1a\n'),
    chunk('IHDR', ihdr),
    chunk('IDAT', compressed),
    chunk('IEND', new Uint8Array(0)),
  ]
  const total = png.reduce((sum, part) => sum + part.length, 0)
  const out = new Uint8Array(total)
  let cursor = 0
  for (const part of png) {
    out.set(part, cursor)
    cursor += part.length
  }
  return `data:image/png;base64,${base64(out)}`
}
