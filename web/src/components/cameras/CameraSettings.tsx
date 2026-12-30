import { Save } from 'lucide-react'
import type { ReactNode } from 'react'
import { t } from '../../lib/i18n'
import type { Camera } from '../../types/api'
import { Button } from '../ui/Button'
import { Card, CardHeader } from '../ui/Card'
import { GroupedNav, type NavGroup } from '../ui/GroupedNav'
import { ErrorState, LoadingState } from '../ui/States'
import { MotionAlerts, MotionBasics, MotionLines, MotionMasks, MotionObjects, MotionSchedule, MotionZones, useMotionEditor, type MotionEditor } from './MotionPanel'
import { OnvifPanel } from './OnvifPanel'
import { SaveBar } from '../ui/Unsaved'

/** A category of the settings of one camera. */
export type CamCategory = 'connection' | 'motion' | 'onvif' | 'zones' | 'lines' | 'masks' | 'schedule' | 'objects' | 'alerts'

function groups(): NavGroup<CamCategory>[] {
  return [
    {
      id: 'camera',
      title: t('cameraSettings.groupCamera'),
      items: [{ key: 'connection', label: t('cameraSettings.connection'), words: t('cameraSettings.wordsConnection') }],
    },
    {
      id: 'detection',
      title: t('cameraSettings.groupDetection'),
      items: [
        { key: 'motion', label: t('cameraSettings.motion'), words: t('cameraSettings.wordsMotion') },
        { key: 'onvif', label: t('cameraSettings.onvif'), words: t('cameraSettings.wordsOnvif') },
        { key: 'zones', label: t('motionPanel.detectionZones'), words: t('cameraSettings.wordsZones') },
        { key: 'lines', label: t('motionPanel.crossingLines'), words: t('cameraSettings.wordsLines') },
        { key: 'masks', label: t('motionPanel.privacyMasks'), words: t('cameraSettings.wordsMasks') },
        { key: 'schedule', label: t('motionPanel.schedule'), words: t('cameraSettings.wordsSchedule') },
      ],
    },
    {
      id: 'recognition',
      title: t('cameraSettings.groupRecognition'),
      items: [{ key: 'objects', label: t('motionPanel.objectsToRecognizeAI'), words: t('cameraSettings.wordsObjects') }],
    },
    {
      id: 'alerts',
      title: t('cameraSettings.groupAlerts'),
      items: [{ key: 'alerts', label: t('cameraSettings.alerts'), words: t('cameraSettings.wordsAlerts') }],
    },
  ]
}

/** One line under the title of each category. */
function description(category: CamCategory): string {
  switch (category) {
    case 'connection':
      return t('cameraDetail.readFromConfigTomlAt')
    case 'motion':
      return t('cameraSettings.motionHelp')
    case 'onvif':
      return t('onvifPanel.itsOwnONVIFEvents')
    case 'zones':
      return t('cameraSettings.zonesHelp')
    case 'lines':
      return t('cameraSettings.linesHelp')
    case 'masks':
      return t('cameraSettings.masksHelp')
    case 'schedule':
      return t('cameraSettings.scheduleHelp')
    case 'objects':
      return t('cameraSettings.objectsHelp')
    case 'alerts':
      return t('cameraSettings.alertsHelp')
  }
}

function DetectionBody({ category, camera, m }: { category: CamCategory; camera: Camera; m: MotionEditor }) {
  switch (category) {
    case 'motion':
      return <MotionBasics camera={camera} m={m} />
    case 'onvif':
      return <OnvifPanel camera={camera} m={m} />
    case 'zones':
      return <MotionZones camera={camera} m={m} />
    case 'lines':
      return <MotionLines camera={camera} m={m} />
    case 'masks':
      return <MotionMasks camera={camera} m={m} />
    case 'schedule':
      return (
        <div className="space-y-3">
          <p className="text-xs text-muted">{t('motionPanel.daysAndHoursWhenMotion')}</p>
          <MotionSchedule m={m} />
        </div>
      )
    case 'objects':
      return <MotionObjects camera={camera} m={m} />
    case 'alerts':
      return <MotionAlerts camera={camera} m={m} />
    case 'connection':
      return null
  }
}

/**
 * The « Réglages » tab of a camera: its categories on the left, grouped like
 * the settings page, the chosen one on the right. Every category but the
 * connection edits one draft of the detection settings, saved at once.
 */
export function CameraSettings({
  camera,
  category,
  onCategory,
  connection,
}: {
  camera: Camera
  category: CamCategory
  onCategory: (c: CamCategory) => void
  /** The connection category: its header buttons and its content. */
  connection: { actions: ReactNode; body: ReactNode }
}) {
  const m = useMotionEditor(camera)
  const all = groups()
  const group = all.find((g) => g.items.some((i) => i.key === category))
  const label = group?.items.find((i) => i.key === category)?.label ?? ''
  const detection = category !== 'connection'
  const actions = detection ? (
    <>
      <Button size="sm" disabledReason={m.dirty ? null : t('common.noChange')} onClick={m.discard}>
        {t('common.cancel')}
      </Button>
      <Button size="sm" variant="primary" icon={<Save className="size-3.5" />} disabledReason={m.saveReason} onClick={() => void m.save()}>
        {t('common.save')}
      </Button>
    </>
  ) : (
    connection.actions
  )
  return (
    <div className="grid gap-4 lg:grid-cols-[240px_minmax(0,1fr)]">
      <GroupedNav groups={all} current={category} onPick={onCategory} label={t('cameraSettings.categories')} storageKey="rustnvr.cameraSettingsClosedGroups" />
      <div className="min-w-0 space-y-2">
        {group && (
          <p className="hidden text-xs text-muted lg:block">
            {group.title} › {label}
          </p>
        )}
        <Card>
          <CardHeader title={label} subtitle={description(category)} actions={actions} />
          {!detection ? (
            connection.body
          ) : m.loaded.error ? (
            <ErrorState error={m.loaded.error} onRetry={m.loaded.reload} />
          ) : !m.loaded.data ? (
            <LoadingState />
          ) : category === 'onvif' ? (
            <div className="pt-3">
              <DetectionBody category={category} camera={camera} m={m} />
            </div>
          ) : (
            <div className="p-4">
              <DetectionBody category={category} camera={camera} m={m} />
            </div>
          )}
          {detection && m.error && <p className="border-t border-line px-4 py-3 text-sm text-err">{m.error}</p>}
        </Card>
        {/* The detection settings of every category are saved together: the bar
            stays in view, whatever the category shown. */}
        {m.dirty && (
          <SaveBar dirty>
            <Button size="sm" onClick={m.discard}>
              {t('common.cancel')}
            </Button>
            <Button size="sm" variant="primary" icon={<Save className="size-3.5" />} disabledReason={m.saveReason} onClick={() => void m.save()}>
              {t('common.save')}
            </Button>
          </SaveBar>
        )}
      </div>
    </div>
  )
}
