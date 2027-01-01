import { CircleCheck, CircleMinus } from 'lucide-react'
import { Logo } from '../components/layout/Logo'
import { Card, CardHeader, PageHeader } from '../components/ui/Card'
import { LoadingState } from '../components/ui/States'
import { UpdatesCard } from '../components/layout/UpdatesCard'
import { WhatsNewHistory } from '../components/whatsnew/WhatsNew'
import { useData, useLive } from '../data/DataContext'
import type { CapabilityKey } from '../types/api'
import { t } from '../lib/i18n'

const FEATURES: [CapabilityKey, string][] = [
  ['recordings', t('about.continuousRecordingAndPlayback')],
  ['live_video', t('about.liveVideoMSE')],
  ['live_webrtc', t('about.lowLatencyLiveViewWebRTC')],
  ['snapshots', t('about.snapshots')],
  ['events', t('common.events')],
  ['motion_detection', t('common.motionDetection')],
  ['camera_management', t('about.cameraManagementFromTheInterface')],
  ['camera_probe', t('about.connectionTestFromTheInterface')],
  ['retention', t('about.retentionAndQuotas')],
  ['settings_write', t('about.changingSettings')],
  ['mqtt', 'MQTT / Home Assistant'],
  ['users', t('about.userManagement')],
  ['ai', t('about.optionalAI')],
]

export function AboutPage() {
  const { capabilities, capabilitiesError, mode } = useData()
  const system = useLive((s) => s.system)
  return (
    <>
      <PageHeader title={t('about.about')} description={t('about.pageIntro')} />
      <div className="grid gap-4 lg:grid-cols-2">
        <Card className="space-y-4 p-5">
          <Logo />
          <p className="text-sm text-muted">
            {t('about.openSourceNetworkVideoRecorder')}
          </p>
          <dl className="grid grid-cols-2 gap-2 text-sm">
            <dt className="text-muted">{t('about.serverVersion')}</dt>
            <dd>{mode === 'demo' ? t('about.demoMode') : (system?.version ?? '—')}</dd>
            <dt className="text-muted">API</dt>
            <dd>v{capabilities?.api_version ?? '—'}</dd>
            <dt className="text-muted">{t('about.licence')}</dt>
            <dd>PolyForm Noncommercial 1.0.0</dd>
            <dt className="text-muted">{t('about.interface')}</dt>
            <dd>React, TypeScript, Tailwind CSS, Lucide</dd>
          </dl>
        </Card>
        <Card>
          <CardHeader title={t('about.serverFeatures')} subtitle={t('about.announcedByGETApiV1')} />
          {!capabilities ? (
            <LoadingState compact label={capabilitiesError ? t('about.serverUnreachableCapabilitiesError', { capabilitiesError }) : t('common.loading')} />
          ) : (
            <ul className="divide-y divide-line">
              {FEATURES.map(([key, label]) => (
                <li key={key} className="flex items-center justify-between gap-3 px-4 py-2 text-sm">
                  <span>{label}</span>
                  {capabilities[key] ? (
                    <span className="flex items-center gap-1 text-ok">
                      <CircleCheck className="size-4" aria-hidden />{t('about.available')}
                    </span>
                  ) : (
                    <span className="flex items-center gap-1 text-muted">
                      <CircleMinus className="size-4" aria-hidden />{t('about.notYet')}
                    </span>
                  )}
                </li>
              ))}
            </ul>
          )}
        </Card>
        <UpdatesCard />
        <WhatsNewHistory />
      </div>
    </>
  )
}
