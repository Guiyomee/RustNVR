import { Save } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import { describeError } from '../../api/client'
import { useReadOnly } from '../../auth/AuthGate'
import { getSettings, setSettings } from '../../api/endpoints'
import { useCapability, useIsDemo, useLive } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import type { GeneralSettings, HwAccel } from '../../types/api'
import { AdvancedFold } from '../ui/AdvancedFold'
import { Button } from '../ui/Button'
import { ErrorState, LoadingState } from '../ui/States'
import { ConfigKey } from './SettingsSection'
import { t } from '../../lib/i18n'
import { SaveBar } from '../ui/Unsaved'

export type GeneralSection = 'recording' | 'motion' | 'live' | 'storage'

interface FieldDef {
  /** Path in GeneralSettings: `recording.segment_seconds`, `live_max_bitrate_kbps`… */
  key: string
  label: string
  help: string
  min: number
  max: number
  unit: string
  /** Rarely useful: folded under « Réglages avancés ». */
  advanced?: boolean
}

const FIELDS: Record<GeneralSection, FieldDef[]> = {
  recording: [
    { key: 'recording.pre_roll_seconds', label: t('generalSettingsForm.beforeMotion'), help: t('generalSettingsForm.onMotionRecordingVideoKept'), min: 0, max: 60, unit: 's' },
    { key: 'recording.post_roll_seconds', label: t('generalSettingsForm.afterMotion'), help: t('generalSettingsForm.onMotionRecordingVideoKept2'), min: 0, max: 600, unit: 's' },
    { key: 'recording.segment_seconds', label: t('generalSettingsForm.segmentLength'), help: t('generalSettingsForm.fileSizeCutOnA'), min: 5, max: 3600, unit: 's' },
    { key: 'recording.fragment_millis', label: t('generalSettingsForm.fragmentLength'), help: t('generalSettingsForm.atMost2ThisLength'), min: 100, max: 10000, unit: 'ms', advanced: true },
    { key: 'recording.queue_frames', label: t('generalSettingsForm.frameQueue'), help: t('generalSettingsForm.framesWaitingBeforeTheRecorder'), min: 8, max: 8192, unit: 'images', advanced: true },
    { key: 'recording.max_timestamp_jump_seconds', label: t('generalSettingsForm.maxTimestampJump'), help: t('generalSettingsForm.beyondItANewSegment'), min: 1, max: 300, unit: 's', advanced: true },
    { key: 'recording.retry_after_error_seconds', label: t('generalSettingsForm.retryAfterError'), help: t('generalSettingsForm.delayAfterAWriteError'), min: 1, max: 600, unit: 's', advanced: true },
  ],
  motion: [
    { key: 'motion.fps', label: t('generalSettingsForm.analysedPictures'), help: t('generalSettingsForm.perSecondMoreMoreResponsive'), min: 1, max: 15, unit: 'i/s' },
    { key: 'motion.width', label: t('generalSettingsForm.analysisWidth'), help: t('generalSettingsForm.moreSmallObjectsBetterSeen'), min: 160, max: 640, unit: 'px' },
    { key: 'motion.post_seconds', label: t('generalSettingsForm.endOfAnEvent'), help: t('generalSettingsForm.afterThisLongWithoutMotion'), min: 1, max: 300, unit: 's' },
    { key: 'motion.max_event_seconds', label: t('generalSettingsForm.maxEventLength'), help: t('generalSettingsForm.longerEventsAreSplit'), min: 30, max: 3600, unit: 's' },
    { key: 'motion.events_retention_days', label: t('generalSettingsForm.eventRetention'), help: t('generalSettingsForm.thumbnailsIncluded'), min: 1, max: 3650, unit: 'jours' },
  ],
  live: [{ key: 'live_max_bitrate_kbps', label: t('generalSettingsForm.h264ConversionBitrate'), help: t('generalSettingsForm.forBrowsersWithoutH265'), min: 100, max: 20000, unit: 'kbit/s' }],
  storage: [{ key: 'low_space_percent', label: t('generalSettingsForm.diskSpaceWarningThreshold'), help: t('generalSettingsForm.beyondItTheInterfaceAnd'), min: 50, max: 99, unit: '%' }],
}

const NOTE: Record<GeneralSection, string> = {
  recording: t('generalSettingsForm.savingRestartsTheCamerasA'),
  motion: t('generalSettingsForm.savingRestartsDetectionOnThe'),
  live: t('generalSettingsForm.appliesToTheNextConversions'),
  storage: t('generalSettingsForm.checkedEveryMinute'),
}

function read(s: GeneralSettings, key: string): number {
  const [a = '', b] = key.split('.')
  const v = b ? (s as unknown as Record<string, Record<string, number>>)[a]?.[b] : (s as unknown as Record<string, number>)[a]
  return v ?? 0
}

function write(s: GeneralSettings, key: string, v: number): GeneralSettings {
  const [a = '', b] = key.split('.')
  if (!b) return { ...s, [a]: v }
  return { ...s, [a]: { ...(s as unknown as Record<string, object>)[a], [b]: v } }
}

/** Where the H.264 conversions run now. */
function HwStatus({ hw }: { hw: HwAccel }) {
  const how =
    hw.api === 'nvenc'
      ? 'NVENC'
      : ['VAAPI', hw.device, hw.driver, hw.constant_qp && t('generalSettingsForm.constantQualityNoBitRate')].filter(Boolean).join(', ')
  const [tone, text] = ((): [string, string] => {
    switch (hw.state) {
      case 'active':
        return ['text-ok', t('generalSettingsForm.conversionsOnTheGraphicsCard', { card: hw.card ?? '', how })]
      case 'testing':
        return ['text-muted', t('generalSettingsForm.testConversionOnTheGraphics')]
      case 'no_card':
        return ['text-muted', t('generalSettingsForm.noGraphicsCardUsableBy')]
      case 'failed':
        return ['text-warn', t('generalSettingsForm.theTestOnTheGraphics')]
      default:
        return ['text-muted', t('generalSettingsForm.conversionsOnTheProcessor')]
    }
  })()
  return (
    <p className={`pl-6 text-xs ${tone}`}>
      {text}
      {hw.detail && <span className="block text-muted">{hw.detail}</span>}
    </p>
  )
}

/**
 * Editable general settings of one section (saved in settings.ui.toml).
 * Rare fields, and `advancedExtra` (shown with them), are folded under
 * « Réglages avancés ».
 */
export function GeneralSettingsForm({ section, advancedExtra }: { section: GeneralSection; advancedExtra?: { count: number; node: ReactNode } }) {
  const demo = useIsDemo()
  const writable = useCapability('settings_write') === true
  const viewerReason = useReadOnly()
  const loaded = useAsync(() => (demo || !writable ? Promise.resolve(null) : getSettings()), [demo, writable])
  const [draft, setDraft] = useState<Record<string, string>>({})
  const [transcode, setTranscode] = useState<boolean | null>(null)
  const [hwaccel, setHwaccel] = useState<'auto' | 'off' | null>(null)
  const hwState = useLive((st) => st.system?.hwaccel)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [saved, setSaved] = useState<GeneralSettings | null>(null)

  if (demo) return <p className="px-5 py-4 text-sm text-muted">{t('generalSettingsForm.cannotBeChangedInDemo')}</p>
  if (!writable) return <p className="px-5 py-4 text-sm text-muted">{t('common.thisServerDoesNotAllow')}</p>
  if (loaded.error) return <ErrorState error={loaded.error} onRetry={loaded.reload} compact />
  const s = saved ?? loaded.data
  if (!s) return <LoadingState compact />

  const fields = FIELDS[section]
  const value = (f: FieldDef) => draft[f.key] ?? String(read(s, f.key))
  const invalid = fields.find((f) => {
    const n = Number(value(f))
    return !Number.isInteger(n) || n < f.min || n > f.max
  })
  const currentHw = s.live_hwaccel ?? 'auto'
  const changed =
    fields.some((f) => value(f) !== String(read(s, f.key))) || (transcode !== null && transcode !== s.live_transcode) || (hwaccel !== null && hwaccel !== currentHw)

  const common = fields.filter((f) => !f.advanced)
  const rare = fields.filter((f) => f.advanced)
  const field = (f: FieldDef) => (
    <label key={f.key} className="text-xs font-medium text-muted">
      {f.label} ({f.unit})
      <input
        className="mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent"
        inputMode="numeric"
        value={value(f)}
        onChange={(e) => {
          setDraft((d) => ({ ...d, [f.key]: e.target.value }))
          setError(null)
        }}
      />
      <span className="mt-1 block font-normal">
        {f.help} {f.min}–{f.max}. <ConfigKey name={f.key.includes('.') ? f.key : f.key === 'low_space_percent' ? 'storage.low_space_percent' : 'live.max_bitrate_kbps'} />
      </span>
    </label>
  )

  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      let next = s
      for (const f of fields) next = write(next, f.key, Number(value(f)))
      const result = await setSettings({
        recording: next.recording,
        motion: next.motion,
        live_transcode: transcode ?? s.live_transcode,
        live_max_bitrate_kbps: next.live_max_bitrate_kbps,
        // Absent: an older server keeps its own (it would refuse the field).
        ...(s.live_hwaccel !== undefined ? { live_hwaccel: hwaccel ?? currentHw } : {}),
        low_space_percent: next.low_space_percent,
      })
      setSaved(result)
      setDraft({})
      setTranscode(null)
      setHwaccel(null)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3 px-5 py-4">
      {section === 'live' && (
        <label className="flex items-start gap-2 text-sm">
          <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={transcode ?? s.live_transcode} onChange={(e) => setTranscode(e.target.checked)} />
          <span>
            {t('generalSettingsForm.convertTheLiveViewTo')}
            <span className="block text-xs text-muted">
              {t('generalSettingsForm.byFFmpeg')}<code>{s.ffmpeg}</code>{t('generalSettingsForm.onlyWhileSomeoneWatches')}
            </span>
          </span>
        </label>
      )}
      {section === 'live' && s.live_hwaccel !== undefined && (
        <div className="space-y-1.5 text-sm">
          <label className="flex items-start gap-2">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={(hwaccel ?? currentHw) === 'auto'} onChange={(e) => setHwaccel(e.target.checked ? 'auto' : 'off')} />
            <span>
              {t('generalSettingsForm.convertOnTheGraphicsCard')}
              <span className="block text-xs text-muted">
                {t('generalSettingsForm.liveViewPlaybackAndExports')}{' '}
                <ConfigKey name="live.hwaccel" />
              </span>
            </span>
          </label>
          {hwState && <HwStatus hw={hwState} />}
        </div>
      )}
      <div className="grid gap-3 sm:grid-cols-2">{common.map(field)}</div>
      {(rare.length > 0 || advancedExtra) && (
        // A wrong value in a folded field opens the fold: the save button names it.
        <AdvancedFold count={rare.length + (advancedExtra?.count ?? 0)} forceOpen={invalid?.advanced === true}>
          {rare.length > 0 && <div className="grid gap-3 sm:grid-cols-2">{rare.map(field)}</div>}
          {advancedExtra?.node}
        </AdvancedFold>
      )}
      {error && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{error}</p>}
      <SaveBar dirty={changed}>
        <Button
          variant="primary"
          icon={<Save className="size-4" />}
          disabledReason={viewerReason ? viewerReason : invalid ? t('generalSettingsForm.labelBetweenMinAndMax', { label: invalid.label, min: invalid.min, max: invalid.max }) : !changed ? t('common.noChange') : busy ? t('common.applying') : null}
          onClick={() => void save()}
        >
          {t('common.save')}
        </Button>
        <span className="text-xs text-muted">{NOTE[section]}</span>
      </SaveBar>
      {s.managed && <p className="text-xs text-muted">{t('generalSettingsForm.theseSettingsComeFromThe')}</p>}
    </div>
  )
}
