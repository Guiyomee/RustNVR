import { Plus, Trash2 } from 'lucide-react'
import { formatBytes } from '../../lib/format'
import { t } from '../../lib/i18n'
import { PERIODS, STYLES, estimate, fromClock, newRuleId, toClock } from '../../lib/timelapse'
import type { TimelapseRule } from '../../types/api'
import { Button } from '../ui/Button'

/** Most rules per camera (as the server). */
const MAX_RULES = 4
const HEIGHTS: { value: number; label: string }[] = [
  { value: 360, label: '360p' },
  { value: 480, label: '480p' },
  { value: 720, label: '720p' },
  { value: 1080, label: '1080p' },
  { value: 0, label: t('timelapseRulesEditor.theCameras') },
]
const UNITS: { s: number; label: string }[] = [
  { s: 1, label: t('timelapseRulesEditor.secondS') },
  { s: 60, label: t('timelapseRulesEditor.minuteS') },
  { s: 3600, label: t('timelapseRulesEditor.hourS') },
]

/** The largest unit `every_s` is a whole number of. */
function unitOf(every: number): number {
  return [3600, 60, 1].find((u) => every % u === 0) ?? 1
}

function formatLength(seconds: number): string {
  if (seconds < 90) return `${Math.max(1, Math.round(seconds))} s`
  if (seconds < 5400) return `${Math.round(seconds / 60)} min`
  return `${(seconds / 3600).toFixed(1)} h`
}

/** Settings of a new time-lapse. */
export const NEW_RULE: TimelapseRule = { id: '', name: '', style: 'interval', from_min: 8 * 60, to_min: 20 * 60, every_s: 120, at_min: 12 * 60, period: 'day', keep_days: 30, height: 720, fps: 30 }

const input = 'h-8 rounded-md border border-line bg-bg-2 px-2 text-sm disabled:opacity-60'

/** The settings of one time-lapse; `compact`: without its name, deletion and keeping time (a time-lapse made once). */
export function RuleCard({ rule, onChange, onRemove, reason, compact = false, motionOnly = false }: { rule: TimelapseRule; onChange: (r: TimelapseRule) => void; onRemove?: () => void; reason: string | null; compact?: boolean; motionOnly?: boolean }) {
  const disabled = reason !== null
  const set = (patch: Partial<TimelapseRule>) => onChange({ ...rule, ...patch })
  const unit = unitOf(rule.every_s)
  const e = estimate(rule)
  const periods = rule.style === 'same_time' ? PERIODS.filter((p) => p.value !== 'day') : PERIODS
  const periodLabel = PERIODS.find((p) => p.value === rule.period)?.label.toLowerCase() ?? ''
  return (
    <div className="space-y-2 rounded-md border border-line p-3">
      {!compact && (
        <div className="flex items-center gap-2">
          <input
            className={`${input} min-w-0 flex-1`}
            aria-label={t('timelapseRulesEditor.nameOfTheTimeLapse')}
            maxLength={64}
            value={rule.name}
            disabled={disabled}
            onChange={(ev) => set({ name: ev.target.value })}
          />
          <Button
            size="sm"
            variant="ghost"
            icon={<Trash2 className="size-3.5" />}
            aria-label={t('timelapseRulesEditor.deleteTheTimeLapseName', { name: rule.name })}
            disabledReason={reason}
            onClick={onRemove}
          />
        </div>
      )}
      <div className="flex flex-wrap gap-1.5" role="radiogroup" aria-label={t('timelapseRulesEditor.style')}>
        {STYLES.map((s) => (
          <label key={s.value} title={s.help} className={`inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs ${rule.style === s.value ? 'border-accent bg-accent/15 text-fg' : 'border-line text-muted'} ${disabled ? 'pointer-events-none opacity-60' : ''}`}>
            <input
              type="radio"
              className="size-3.5 accent-accent"
              checked={rule.style === s.value}
              disabled={disabled}
              onChange={() => set({ style: s.value, period: s.value === 'same_time' && rule.period === 'day' ? 'month' : rule.period })}
            />
            {s.label}
          </label>
        ))}
      </div>
      <p className="text-xs text-muted">{STYLES.find((s) => s.value === rule.style)?.help}</p>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        {rule.style === 'same_time' ? (
          <label className="flex items-center gap-1.5">
            {t('timelapseRulesEditor.at')}
            <input type="time" className={input} value={toClock(rule.at_min)} disabled={disabled} onChange={(ev) => { const m = fromClock(ev.target.value); if (m !== null) set({ at_min: m }) }} />
          </label>
        ) : (
          <>
            {rule.style !== 'full_day' && (
              <>
                <label className="flex items-center gap-1.5">
                  {t('common.from')}
                  <input type="time" className={input} value={toClock(rule.from_min)} disabled={disabled} onChange={(ev) => { const m = fromClock(ev.target.value); if (m !== null) set({ from_min: m }) }} />
                </label>
                <label className="flex items-center gap-1.5">
                  {t('common.to')}
                  <input type="time" className={input} value={toClock(rule.to_min)} disabled={disabled} onChange={(ev) => { const m = fromClock(ev.target.value); if (m !== null) set({ to_min: m }) }} />
                </label>
              </>
            )}
            <label className="flex items-center gap-1.5">
              {t('timelapseRulesEditor.onePictureEvery')}
              <input
                type="number"
                min={1}
                max={86400 / unit}
                className={`${input} w-20`}
                value={rule.every_s / unit}
                disabled={disabled}
                onChange={(ev) => { const n = Math.round(Number(ev.target.value)); if (n >= 1) set({ every_s: Math.min(86400, n * unit) }) }}
              />
              <select className={input} aria-label={t('timelapseRulesEditor.unit')} value={unit} disabled={disabled} onChange={(ev) => set({ every_s: Math.min(86400, (rule.every_s / unit) * Number(ev.target.value)) })}>
                {UNITS.map((u) => <option key={u.s} value={u.s}>{u.label}</option>)}
              </select>
            </label>
          </>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <label className="flex items-center gap-1.5">
          {t('timelapseRulesEditor.oneVideoPer')}
          <select className={input} value={rule.period} disabled={disabled} onChange={(ev) => set({ period: ev.target.value as TimelapseRule['period'] })}>
            {periods.map((p) => <option key={p.value} value={p.value}>{p.label.toLowerCase()}</option>)}
          </select>
        </label>
        <label className="flex items-center gap-1.5">
          {t('timelapseRulesEditor.at2')}
          <input type="number" min={1} max={60} className={`${input} w-16`} value={rule.fps} disabled={disabled} onChange={(ev) => { const n = Math.round(Number(ev.target.value)); if (n >= 1 && n <= 60) set({ fps: n }) }} />
          {t('timelapseRulesEditor.picturesS')}
        </label>
        <label className="flex items-center gap-1.5">
          {t('timelapseRulesEditor.definition')}
          <select className={input} value={rule.height} disabled={disabled} onChange={(ev) => set({ height: Number(ev.target.value) })}>
            {HEIGHTS.map((h) => <option key={h.value} value={h.value}>{h.label}</option>)}
          </select>
        </label>
        {!compact && (
          <label className="flex items-center gap-1.5">
            {t('timelapseRulesEditor.kept')}
            <input type="number" min={1} max={3650} className={`${input} w-20`} value={rule.keep_days} disabled={disabled} onChange={(ev) => { const n = Math.round(Number(ev.target.value)); if (n >= 1 && n <= 3650) set({ keep_days: n }) }} />
            {t('timelapseRulesEditor.days')}
          </label>
        )}
      </div>
      <p className="text-xs text-muted">
        {rule.style === 'action'
          ? t('timelapseRulesEditor.atMostPerDayPicturesA', { perDay: e.perDay })
          : t('timelapseRulesEditor.aboutPerDayPicturePluralA', { perDay: e.perDay, plural: e.perDay > 1 ? 's' : '' })}{' '}
        {compact
          ? t('timelapseRulesEditor.videoPerPeriodLabelPerVideoPictures', { periodLabel, perVideo: e.perVideo, seconds: formatLength(e.seconds), videoBytes: formatBytes(e.videoBytes) })
          : t('timelapseRulesEditor.videoPerPeriodLabelPerVideoPictures2', { periodLabel, perVideo: e.perVideo, seconds: formatLength(e.seconds), videoBytes: formatBytes(e.videoBytes), picturesBytes: formatBytes(e.picturesBytes) })}
      </p>
      {motionOnly && rule.style !== 'action' && (
        <p className="text-xs text-warn">
          {t('timelapseRulesEditor.thisCameraRecordsOnlyOn')}
        </p>
      )}
    </div>
  )
}

/** The time-lapse rules of a camera (Detection tab). */
export function TimelapseRulesEditor({ value, onChange, reason, motionOnly = false }: { value: TimelapseRule[]; onChange: (v: TimelapseRule[]) => void; reason: string | null; motionOnly?: boolean }) {
  const add = () =>
    onChange([
      ...value,
      { ...NEW_RULE, id: newRuleId(value), name: t('timelapseRulesEditor.timeLapseN', { n: value.length + 1 }) },
    ])
  return (
    <div className="space-y-2 text-sm">
      <div>
        {t('timelapseRulesEditor.customTimeLapses')}
        <span className="block text-xs text-muted">
          {t('timelapseRulesEditor.madeAtNightFromThe')}
        </span>
      </div>
      {value.map((r, i) => (
        <RuleCard
          key={r.id}
          rule={r}
          reason={reason}
          motionOnly={motionOnly}
          onChange={(n) => onChange(value.map((x, j) => (j === i ? n : x)))}
          onRemove={() => onChange(value.filter((_, j) => j !== i))}
        />
      ))}
      <Button
        size="sm"
        icon={<Plus className="size-3.5" />}
        disabledReason={reason ?? (value.length >= MAX_RULES ? t('timelapseRulesEditor.mAXRULESTimeLapsesAt', { MAX_RULES }) : null)}
        onClick={add}
      >
        {t('timelapseRulesEditor.addATimeLapse')}
      </Button>
    </div>
  )
}
