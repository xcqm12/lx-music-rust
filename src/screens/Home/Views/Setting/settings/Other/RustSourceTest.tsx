import { memo, useCallback, useEffect, useState } from 'react'
import { StyleSheet, View } from 'react-native'

import SubTitle from '../../components/SubTitle'
import Button from '../../components/Button'
import Input from '@/components/common/Input'
import Text from '@/components/common/Text'
import { useTheme } from '@/store/theme/hook'
import { useI18n } from '@/lang'
import {
  isRustSourceAvailable,
  testAllSources,
  testSource,
  type NativeLyricInfo,
  type NativeSourceReport,
  type NativeStepReport,
} from '@/utils/nativeModules/rustSource'

const DEFAULT_KEYWORD = '周杰伦'
const RESULT_LIMIT = 3
const DANGER_COLOR = '#f56c6c'

const toErrorMessage = (error: unknown): string => error instanceof Error ? error.message : String(error)

export default memo(() => {
  const t = useI18n()
  const theme = useTheme()
  const [keyword, setKeyword] = useState(DEFAULT_KEYWORD)
  const [available, setAvailable] = useState<boolean | null>(null)
  const [loading, setLoading] = useState(false)
  const [retrying, setRetrying] = useState<Record<string, boolean>>({})
  const [reports, setReports] = useState<NativeSourceReport[]>([])
  const [error, setError] = useState('')

  useEffect(() => {
    void isRustSourceAvailable().then(setAvailable)
  }, [])

  const handleRunAll = useCallback(() => {
    const kw = keyword.trim()
    if (!kw || loading) return
    setLoading(true)
    setError('')
    void testAllSources(kw, RESULT_LIMIT)
      .then(setReports)
      .catch((err: unknown) => {
        setError(toErrorMessage(err))
      })
      .finally(() => {
        setLoading(false)
      })
  }, [keyword, loading])

  const handleRetry = useCallback((sourceId: string) => {
    const kw = keyword.trim()
    if (!kw || retrying[sourceId]) return
    setRetrying(prev => ({ ...prev, [sourceId]: true }))
    void testSource(sourceId, kw, RESULT_LIMIT)
      .then(report => {
        setReports(prev => prev.map(item => item.source === report.source ? report : item))
      })
      .catch((err: unknown) => {
        setError(toErrorMessage(err))
      })
      .finally(() => {
        setRetrying(prev => ({ ...prev, [sourceId]: false }))
      })
  }, [keyword, retrying])

  const renderStep = (label: string, step: NativeStepReport, okText?: string) => (
    <View style={styles.stepRow}>
      <Text size={12} color={theme['c-font-label']} style={styles.stepLabel}>{label}</Text>
      <Text
        size={12}
        color={step.ok ? theme['c-primary'] : DANGER_COLOR}
        style={styles.stepValue}
        numberOfLines={step.ok ? 1 : 2}
      >
        {step.ok ? (okText ?? t('setting__other_native_source_ok')) : (step.error ?? t('setting__other_native_source_fail'))}
      </Text>
    </View>
  )

  return (
    <SubTitle title={t('setting__other_native_source')}>
      <Text size={12} color={theme['c-font-label']} style={styles.desc}>{t('setting__other_native_source_desc')}</Text>
      <View style={styles.keywordRow}>
        <Text size={14} style={styles.keywordLabel}>{t('setting__other_native_source_keyword')}</Text>
        <Input
          value={keyword}
          onChangeText={setKeyword}
          clearBtn
          style={{ ...styles.input, backgroundColor: theme['c-primary-input-background'] }}
        />
      </View>
      <View style={styles.btnRow}>
        <Button disabled={loading || available === false || !keyword.trim()} onPress={handleRunAll}>
          {loading ? t('setting__other_native_source_running') : t('setting__other_native_source_run')}
        </Button>
      </View>
      {available === false
        ? <Text size={12} color={DANGER_COLOR} style={styles.tip}>{t('setting__other_native_source_unavailable')}</Text>
        : null}
      {available == null
        ? <Text size={12} color={theme['c-font-label']} style={styles.tip}>{t('setting__other_native_source_checking')}</Text>
        : null}
      {error
        ? <Text size={12} color={DANGER_COLOR} style={styles.tip}>{t('setting__other_native_source_error', { error })}</Text>
        : null}
      {reports.map(report => {
        const item = report.items[0]
        const itemText = item ? `${item.name} - ${item.singer.join('/')}` : ''
        const lyric = report.lyric.ok ? report.lyric.value as NativeLyricInfo : null
        const searchOkText = t('setting__other_native_source_search_ok', { count: Number(report.search.value ?? 0) })
        const lyricOkText = lyric ? t('setting__other_native_source_lyric_ok', { count: lyric.lyric.length }) : undefined
        const sourceRetrying = retrying[report.source]
        const statusText = report.ok ? t('setting__other_native_source_ok') : t('setting__other_native_source_fail')
        const elapsedText = t('setting__other_native_source_elapsed', { ms: report.totalMs })
        return (
          <View key={report.source} style={{ ...styles.card, backgroundColor: theme['c-content-background'] }}>
            <View style={styles.cardHeader}>
              <Text size={14}>{report.sourceName}</Text>
              <Text size={12} color={report.ok ? theme['c-primary'] : DANGER_COLOR}>
                {`${statusText}  ${elapsedText}`}
              </Text>
            </View>
            {itemText ? <Text size={12} color={theme['c-font-label']} numberOfLines={1}>{itemText}</Text> : null}
            {renderStep(t('setting__other_native_source_search'), report.search, searchOkText)}
            {renderStep(t('setting__other_native_source_url'), report.url, report.url.ok ? String(report.url.value ?? '') : undefined)}
            {renderStep(t('setting__other_native_source_lyric'), report.lyric, lyricOkText)}
            {renderStep(t('setting__other_native_source_pic'), report.pic, report.pic.ok ? String(report.pic.value ?? '') : undefined)}
            <View style={styles.retryRow}>
              <Button disabled={sourceRetrying} onPress={() => { handleRetry(report.source) }}>
                {sourceRetrying ? t('setting__other_native_source_running') : t('setting__other_native_source_retry')}
              </Button>
            </View>
          </View>
        )
      })}
      {reports.length === 0 && !loading
        ? <Text size={12} color={theme['c-font-label']} style={styles.tip}>{t('setting__other_native_source_empty')}</Text>
        : null}
      <Text size={12} color={theme['c-font-label']} style={styles.tip}>{t('setting__other_native_source_known_issues')}</Text>
    </SubTitle>
  )
})

const styles = StyleSheet.create({
  desc: {
    marginBottom: 10,
    paddingRight: 20,
  },
  keywordRow: {
    marginBottom: 10,
    paddingRight: 20,
  },
  keywordLabel: {
    marginBottom: 4,
  },
  input: {
    borderRadius: 4,
    maxWidth: 300,
  },
  btnRow: {
    flexDirection: 'row',
    marginBottom: 10,
  },
  tip: {
    marginTop: 6,
    marginBottom: 4,
    paddingRight: 20,
  },
  card: {
    borderRadius: 6,
    padding: 10,
    marginBottom: 10,
    marginRight: 20,
  },
  cardHeader: {
    flexDirection: 'row',
    justifyContent: 'space-between',
    alignItems: 'center',
    marginBottom: 4,
  },
  stepRow: {
    flexDirection: 'row',
    marginTop: 3,
  },
  stepLabel: {
    width: 64,
  },
  stepValue: {
    flex: 1,
  },
  retryRow: {
    flexDirection: 'row',
    marginTop: 8,
  },
})
