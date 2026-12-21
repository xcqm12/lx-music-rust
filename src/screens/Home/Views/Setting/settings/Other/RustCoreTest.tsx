import { memo, useCallback, useState } from 'react'
import { StyleSheet, View } from 'react-native'

import SubTitle from '../../components/SubTitle'
import Button from '../../components/Button'
import Text from '@/components/common/Text'
import { useTheme } from '@/store/theme/hook'
import { useI18n } from '@/lang'
import { runRustCoreSelfTest, type RustCoreSelfTestReport } from '@/utils/nativeModules/rustCore'

const DANGER_COLOR = '#f56c6c'

const toErrorMessage = (error: unknown): string => error instanceof Error ? error.message : String(error)

export default memo(() => {
  const t = useI18n()
  const theme = useTheme()
  const [running, setRunning] = useState(false)
  const [report, setReport] = useState<RustCoreSelfTestReport | null>(null)
  const [error, setError] = useState('')

  const handleRun = useCallback(() => {
    if (running) return
    setRunning(true)
    setError('')
    void runRustCoreSelfTest()
      .then((result: RustCoreSelfTestReport) => {
        console.log(`[rustcore-selftest] ${JSON.stringify(result)}`)
        setReport(result)
      })
      .catch((err: unknown) => {
        setError(toErrorMessage(err))
      })
      .finally(() => {
        setRunning(false)
      })
  }, [running])

  const passed = report?.steps.filter(step => step.ok).length ?? 0

  return (
    <SubTitle title={t('setting__other_rust_core')}>
      <Text size={12} color={theme['c-font-label']} style={styles.desc}>{t('setting__other_rust_core_desc')}</Text>
      <View style={styles.btnRow}>
        <Button disabled={running} onPress={handleRun}>
          {running ? t('setting__other_rust_core_running') : t('setting__other_rust_core_run')}
        </Button>
      </View>
      {error
        ? <Text size={12} color={DANGER_COLOR} style={styles.tip}>{t('setting__other_rust_core_error', { error })}</Text>
        : null}
      {report
        ? (
            <Text size={12} color={report.ok ? theme['c-primary'] : DANGER_COLOR} style={styles.tip}>
              {t('setting__other_rust_core_summary', { passed, total: report.steps.length, ms: report.elapsedMs })}
            </Text>
          )
        : null}
      {report?.steps.map(step => (
        <View key={step.name} style={styles.stepRow}>
          <Text size={12} color={step.ok ? theme['c-primary'] : DANGER_COLOR} style={styles.stepMark}>
            {step.ok ? '✓' : '✗'}
          </Text>
          <View style={styles.stepBody}>
            <Text size={12} style={styles.stepName}>{step.name}</Text>
            <Text size={12} color={step.ok ? theme['c-font-label'] : DANGER_COLOR} numberOfLines={2}>
              {(step.ok ? step.detail : step.error) ?? t(step.ok ? 'setting__other_rust_core_ok' : 'setting__other_rust_core_fail')}
              {`  ${step.elapsedMs} ms`}
            </Text>
          </View>
        </View>
      ))}
      <Text size={12} color={theme['c-font-label']} style={styles.tip}>{t('setting__other_rust_core_hint')}</Text>
    </SubTitle>
  )
})

const styles = StyleSheet.create({
  desc: {
    marginBottom: 10,
    paddingRight: 20,
  },
  btnRow: {
    flexDirection: 'row',
    marginBottom: 6,
  },
  tip: {
    marginTop: 6,
    marginBottom: 4,
    paddingRight: 20,
  },
  stepRow: {
    flexDirection: 'row',
    marginTop: 6,
    paddingRight: 20,
  },
  stepMark: {
    width: 18,
  },
  stepBody: {
    flex: 1,
  },
  stepName: {
    marginBottom: 1,
  },
})
