import { NativeModules } from 'react-native'

export type CredentialKey = 'tx' | 'kg' | 'kw' | 'wy' | 'qs'

interface CredentialStoreNativeModule {
  load: (key: string) => Promise<string | null>
  save: (key: string, value: string) => Promise<boolean>
  clear: (key: string) => Promise<boolean>
}

const nativeModule = NativeModules.CredentialStore as CredentialStoreNativeModule | undefined

export const isCredentialStoreAvailable = (): boolean => !!nativeModule

/** 读取并解密凭据 JSON；不存在/密钥失效/模块缺失均返回 null */
export const loadStoredCredential = async(key: CredentialKey): Promise<string | null> => {
  if (!nativeModule) return null
  try {
    const raw = await nativeModule.load(key)
    return typeof raw === 'string' && raw.length > 0 ? raw : null
  } catch (err) {
    console.log(`credential store load [${key}] failed:`, err)
    return null
  }
}

export const saveStoredCredential = async(key: CredentialKey, value: string): Promise<boolean> => {
  if (!nativeModule) return false
  try {
    return await nativeModule.save(key, value)
  } catch (err) {
    console.log(`credential store save [${key}] failed:`, err)
    return false
  }
}

export const clearStoredCredential = async(key: CredentialKey): Promise<void> => {
  if (!nativeModule) return
  try {
    await nativeModule.clear(key)
  } catch (err) {
    console.log(`credential store clear [${key}] failed:`, err)
  }
}
