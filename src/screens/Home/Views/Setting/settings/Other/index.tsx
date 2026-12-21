import { memo } from 'react'

import Section from '../../components/Section'
import ResourceCache from './ResourceCache'
import MetaCache from './MetaCache'
import DislikeList from './DislikeList'
import Log from './Log'
import RustSourceTest from './RustSourceTest'
import MusicAuthSettings from './MusicAuthSettings'
// import MaxCache from './MaxCache'
import { useI18n } from '@/lang'

export default memo(() => {
  const t = useI18n()

  return (
    <Section title={t('setting_other')}>
      <ResourceCache />
      <MetaCache />
      <DislikeList />
      <Log />
      <MusicAuthSettings />
      <RustSourceTest />
      {/* <MaxCache /> */}
    </Section>
  )
})
