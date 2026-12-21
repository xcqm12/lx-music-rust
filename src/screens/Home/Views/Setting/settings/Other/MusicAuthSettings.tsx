import { memo, useCallback, useEffect, useState, useSyncExternalStore } from 'react'
import { Image, StyleSheet, View } from 'react-native'

import SubTitle from '../../components/SubTitle'
import Button from '../../components/Button'
import Input from '@/components/common/Input'
import Text from '@/components/common/Text'
import { useTheme } from '@/store/theme/hook'
import { useI18n } from '@/lang'
import {
  checkKgQrLogin,
  checkQqQrLogin,
  checkQsQrLogin,
  checkWyQrLogin,
  createKgQrLogin,
  createQqQrLogin,
  createQsQrLogin,
  createWyQrLogin,
  getMusicAuthSnapshot,
  loginKwWithCookie,
  loginQqWithCookie,
  loginQsWithCookie,
  loginWyWithCookie,
  subscribeMusicAuth,
  type AuthQrSession,
} from '@/core/musicAuth'

const DANGER_COLOR = '#f56c6c'
const QR_POLL_INTERVAL_MS = 2000
const QR_POLL_ERROR_INTERVAL_MS = 3000
const QR_FIRST_POLL_DELAY_MS = 1200

type ThemeType = ReturnType<typeof useTheme>

interface QrLabels {
  create: string
  refresh: string
  creating: string
  cancel: string
  wait: string
}

const toErrorMessage = (error: unknown): string => error instanceof Error ? error.message : String(error)

const QrBlock = memo(({ theme, labels, create, check, onLogged, onCancel }: {
  theme: ThemeType
  labels: QrLabels
  create: () => Promise<AuthQrSession>
  check: (key: string) => Promise<{ status: string, message: string }>
  onLogged: () => void
  onCancel: () => void
}) => {
  const [session, setSession] = useState<AuthQrSession | null>(null)
  const [loading, setLoading] = useState(false)
  const [message, setMessage] = useState('')
  const [expired, setExpired] = useState(false)
  const [error, setError] = useState('')
  const qrKey = session?.key ?? ''

  const start = useCallback(() => {
    setLoading(true)
    setError('')
    setMessage('')
    setExpired(false)
    void create().then(next => {
      setSession(next)
    }).catch((err: unknown) => {
      setError(toErrorMessage(err))
      setSession(null)
    }).finally(() => {
      setLoading(false)
    })
  }, [create])

  useEffect(() => {
    start()
  }, [start])

  useEffect(() => {
    if (!qrKey) return
    let cancelled = false
    let timer: ReturnType<typeof setTimeout> | null = null
    const poll = () => {
      void check(qrKey).then(res => {
        if (cancelled) return
        if (res.status === 'success') {
          onLogged()
          return
        }
        if (res.status === 'expired') {
          setMessage(res.message)
          setExpired(true)
          setSession(null)
          return
        }
        setMessage(res.message)
        timer = setTimeout(poll, QR_POLL_INTERVAL_MS)
      }).catch((err: unknown) => {
        if (cancelled) return
        setMessage(toErrorMessage(err))
        timer = setTimeout(poll, QR_POLL_ERROR_INTERVAL_MS)
      })
    }
    timer = setTimeout(poll, QR_FIRST_POLL_DELAY_MS)
    return () => {
      cancelled = true
      if (timer) clearTimeout(timer)
    }
  }, [qrKey, check, onLogged])

  return (
    <View style={styles.qrBox}>
      {session
        ? <Image source={{ uri: session.imageDataUrl }} style={styles.qrImage} resizeMode="contain" />
        : null}
      <Text size={12} color={expired ? DANGER_COLOR : theme['c-font-label']} style={styles.qrMsg}>
        {loading
          ? labels.creating
          : (message || (expired ? '' : labels.wait))}
      </Text>
      {error ? <Text size={12} color={DANGER_COLOR} style={styles.error}>{error}</Text> : null}
      <View style={styles.btnRow}>
        <Button disabled={loading} onPress={start}>{expired || !session ? labels.create : labels.refresh}</Button>
        <Button onPress={onCancel}>{labels.cancel}</Button>
      </View>
    </View>
  )
})

export default memo(() => {
  const t = useI18n()
  const theme = useTheme()
  const auth = useSyncExternalStore(subscribeMusicAuth, getMusicAuthSnapshot)
  const [qqCookie, setQqCookie] = useState('')
  const [kwCookie, setKwCookie] = useState('')
  const [wyCookie, setWyCookie] = useState('')
  const [qsCookie, setQsCookie] = useState('')
  const [qqQr, setQqQr] = useState(false)
  const [kgQr, setKgQr] = useState(false)
  const [wyQr, setWyQr] = useState(false)
  const [qsQr, setQsQr] = useState(false)

  const qrLabels: QrLabels = {
    create: t('setting__other_account_qr'),
    refresh: t('setting__other_account_qr_refresh'),
    creating: t('setting__other_account_qr_creating'),
    cancel: t('setting__other_account_qr_cancel'),
    wait: t('setting__other_account_kg_scan_hint'),
  }

  const handleQqLogin = useCallback(() => {
    if (!qqCookie.trim()) return
    void loginQqWithCookie(qqCookie).then(() => {
      setQqCookie('')
      setQqQr(false)
    }).catch(() => {})
  }, [qqCookie])

  const handleKwLogin = useCallback(() => {
    if (!kwCookie.trim()) return
    void loginKwWithCookie(kwCookie).then(() => {
      setKwCookie('')
    }).catch(() => {})
  }, [kwCookie])

  const handleWyLogin = useCallback(() => {
    if (!wyCookie.trim()) return
    void loginWyWithCookie(wyCookie).then(() => {
      setWyCookie('')
      setWyQr(false)
    }).catch(() => {})
  }, [wyCookie])

  const handleQsLogin = useCallback(() => {
    if (!qsCookie.trim()) return
    void loginQsWithCookie(qsCookie).then(() => {
      setQsCookie('')
      setQsQr(false)
    }).catch(() => {})
  }, [qsCookie])

  const checkKg = useCallback(async(key: string) => checkKgQrLogin(key), [])
  const checkQq = useCallback(async(key: string) => checkQqQrLogin(key), [])
  const checkWy = useCallback(async(key: string) => checkWyQrLogin(key), [])
  const checkQs = useCallback(async(key: string) => checkQsQrLogin(key), [])
  const kgLoggedIn = useCallback(() => { setKgQr(false) }, [])
  const qqLoggedIn = useCallback(() => { setQqQr(false) }, [])
  const wyLoggedIn = useCallback(() => { setWyQr(false) }, [])
  const qsLoggedIn = useCallback(() => { setQsQr(false) }, [])

  const showQq = auth.qq.loaded && !auth.qq.loggedIn
  const showKg = auth.kg.loaded && !auth.kg.loggedIn
  const showKw = auth.kw.loaded && !auth.kw.loggedIn
  const showWy = auth.wy.loaded && !auth.wy.loggedIn
  const showQs = auth.qishui.loaded && !auth.qishui.loggedIn
  if (!showQq && !showKg && !showKw && !showWy && !showQs) return null

  const cardStyle = { ...styles.card, backgroundColor: theme['c-content-background'] }
  const inputStyle = {
    ...styles.cookieInput,
    backgroundColor: theme['c-primary-input-background'],
    color: theme['c-font'],
  }

  return (
    <SubTitle title={t('setting__other_account')}>
      <Text size={12} color={theme['c-font-label']} style={styles.desc}>{t('setting__other_account_desc')}</Text>

      {showQq
        ? (
            <View style={cardStyle}>
              <Text size={14} style={styles.cardTitle}>{t('setting__other_account_qq')}</Text>
              {qqQr
                ? (
                    <QrBlock
                      theme={theme}
                      labels={qrLabels}
                      create={createQqQrLogin}
                      check={checkQq}
                      onLogged={qqLoggedIn}
                      onCancel={qqLoggedIn}
                    />
                  )
                : (
                    <View style={styles.btnRow}>
                      <Button onPress={() => { setQqQr(true) }}>{t('setting__other_account_qr')}</Button>
                    </View>
                  )}
              <View style={styles.inputWrap}>
                <Input
                  value={qqCookie}
                  onChangeText={setQqCookie}
                  multiline
                  placeholder={t('setting__other_account_cookie_placeholder')}
                  style={inputStyle}
                />
              </View>
              <View style={styles.btnRow}>
                <Button disabled={auth.qq.busy || !qqCookie.trim()} onPress={handleQqLogin}>
                  {t('setting__other_account_qq_import')}
                </Button>
              </View>
              {auth.qq.error ? <Text size={12} color={DANGER_COLOR} style={styles.error}>{auth.qq.error}</Text> : null}
              <Text size={12} color={theme['c-font-label']} style={styles.hint}>{t('setting__other_account_qq_hint')}</Text>
            </View>
          )
        : null}

      {showKg
        ? (
            <View style={cardStyle}>
              <Text size={14} style={styles.cardTitle}>{t('setting__other_account_kg')}</Text>
              {kgQr
                ? (
                    <QrBlock
                      theme={theme}
                      labels={{
                        ...qrLabels,
                        create: t('setting__other_account_kg_qr'),
                        refresh: t('setting__other_account_kg_qr_refresh'),
                        creating: t('setting__other_account_kg_qr_creating'),
                        cancel: t('setting__other_account_kg_cancel'),
                      }}
                      create={createKgQrLogin}
                      check={checkKg}
                      onLogged={kgLoggedIn}
                      onCancel={kgLoggedIn}
                    />
                  )
                : (
                    <View style={styles.btnRow}>
                      <Button onPress={() => { setKgQr(true) }}>{t('setting__other_account_kg_qr')}</Button>
                    </View>
                  )}
              {auth.kg.error ? <Text size={12} color={DANGER_COLOR} style={styles.error}>{auth.kg.error}</Text> : null}
              {auth.kg.notice ? <Text size={12} color={theme['c-font-label']} style={styles.error}>{auth.kg.notice}</Text> : null}
              <Text size={12} color={theme['c-font-label']} style={styles.hint}>{t('setting__other_account_kg_hint')}</Text>
            </View>
          )
        : null}

      {showKw
        ? (
            <View style={cardStyle}>
              <Text size={14} style={styles.cardTitle}>{t('setting__other_account_kw')}</Text>
              <View style={styles.inputWrap}>
                <Input
                  value={kwCookie}
                  onChangeText={setKwCookie}
                  multiline
                  placeholder={t('setting__other_account_cookie_placeholder')}
                  style={inputStyle}
                />
              </View>
              <View style={styles.btnRow}>
                <Button disabled={auth.kw.busy || !kwCookie.trim()} onPress={handleKwLogin}>
                  {t('setting__other_account_kw_import')}
                </Button>
              </View>
              {auth.kw.error ? <Text size={12} color={DANGER_COLOR} style={styles.error}>{auth.kw.error}</Text> : null}
              <Text size={12} color={theme['c-font-label']} style={styles.hint}>{t('setting__other_account_kw_qr_unavailable')}</Text>
              <Text size={12} color={theme['c-font-label']} style={styles.hint}>{t('setting__other_account_kw_hint')}</Text>
            </View>
          )
        : null}

      {showWy
        ? (
            <View style={cardStyle}>
              <Text size={14} style={styles.cardTitle}>{t('setting__other_account_wy')}</Text>
              {wyQr
                ? (
                    <QrBlock
                      theme={theme}
                      labels={{ ...qrLabels, wait: t('setting__other_account_wy_scan_hint') }}
                      create={createWyQrLogin}
                      check={checkWy}
                      onLogged={wyLoggedIn}
                      onCancel={wyLoggedIn}
                    />
                  )
                : (
                    <View style={styles.btnRow}>
                      <Button onPress={() => { setWyQr(true) }}>{t('setting__other_account_qr')}</Button>
                    </View>
                  )}
              <View style={styles.inputWrap}>
                <Input
                  value={wyCookie}
                  onChangeText={setWyCookie}
                  multiline
                  placeholder={t('setting__other_account_cookie_placeholder')}
                  style={inputStyle}
                />
              </View>
              <View style={styles.btnRow}>
                <Button disabled={auth.wy.busy || !wyCookie.trim()} onPress={handleWyLogin}>
                  {t('setting__other_account_wy_import')}
                </Button>
              </View>
              {auth.wy.error ? <Text size={12} color={DANGER_COLOR} style={styles.error}>{auth.wy.error}</Text> : null}
              <Text size={12} style={styles.hint} color={theme['c-font-label']}>{t('setting__other_account_wy_hint')}</Text>
            </View>
          )
        : null}

      {showQs
        ? (
            <View style={cardStyle}>
              <Text size={14} style={styles.cardTitle}>{t('setting__other_account_qishui')}</Text>
              {qsQr
                ? (
                    <QrBlock
                      theme={theme}
                      labels={{ ...qrLabels, wait: t('setting__other_account_qishui_scan_hint') }}
                      create={createQsQrLogin}
                      check={checkQs}
                      onLogged={qsLoggedIn}
                      onCancel={qsLoggedIn}
                    />
                  )
                : (
                    <View style={styles.btnRow}>
                      <Button onPress={() => { setQsQr(true) }}>{t('setting__other_account_qr')}</Button>
                    </View>
                  )}
              <View style={styles.inputWrap}>
                <Input
                  value={qsCookie}
                  onChangeText={setQsCookie}
                  multiline
                  placeholder={t('setting__other_account_cookie_placeholder')}
                  style={inputStyle}
                />
              </View>
              <View style={styles.btnRow}>
                <Button disabled={auth.qishui.busy || !qsCookie.trim()} onPress={handleQsLogin}>
                  {t('setting__other_account_qishui_import')}
                </Button>
              </View>
              {auth.qishui.error ? <Text size={12} color={DANGER_COLOR} style={styles.error}>{auth.qishui.error}</Text> : null}
              <Text size={12} style={styles.hint} color={theme['c-font-label']}>{t('setting__other_account_qishui_hint')}</Text>
            </View>
          )
        : null}
    </SubTitle>
  )
})

const styles = StyleSheet.create({
  desc: {
    marginBottom: 10,
    paddingRight: 20,
  },
  card: {
    borderRadius: 6,
    padding: 10,
    marginBottom: 10,
    marginRight: 20,
  },
  cardTitle: {
    marginBottom: 6,
  },
  inputWrap: {
    marginBottom: 8,
  },
  cookieInput: {
    borderRadius: 4,
    height: 64,
    paddingTop: 6,
    paddingBottom: 6,
    textAlignVertical: 'top',
  },
  btnRow: {
    flexDirection: 'row',
    marginBottom: 4,
    flexWrap: 'wrap',
  },
  qrBox: {
    alignItems: 'flex-start',
    marginBottom: 4,
  },
  qrImage: {
    width: 180,
    height: 180,
    marginTop: 4,
    marginBottom: 6,
    borderRadius: 4,
    backgroundColor: '#ffffff',
  },
  qrMsg: {
    marginBottom: 6,
  },
  error: {
    marginTop: 4,
    marginBottom: 2,
  },
  hint: {
    marginTop: 4,
  },
})
