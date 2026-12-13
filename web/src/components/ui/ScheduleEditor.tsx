import { Plus, Trash2 } from 'lucide-react'
import type { TimeRange } from '../../types/api'
import { Button, IconButton } from './Button'
import { locale, t } from '../../lib/i18n'

/** Most ranges in one schedule (as the server). */
const MAX_RANGES = 16

// Monday (1) to Sunday (7), named by the browser in the language in use.
const DAYS = [1, 2, 3, 4, 5, 6, 7].map((day) => {
  const date = new Date(2024, 0, day) // 1 January 2024 was a Monday.
  return {
    day,
    short: new Intl.DateTimeFormat(locale(), { weekday: 'narrow' }).format(date),
    name: new Intl.DateTimeFormat(locale(), { weekday: 'long' }).format(date),
  }
})

/**
 * Weekly time ranges (local time of the server). Without any range, the
 * thing is active all the time; `what` says what the ranges allow.
 */
export function ScheduleEditor({ value, onChange, disabled, what }: { value: TimeRange[]; onChange: (v: TimeRange[]) => void; disabled?: boolean; what: string }) {
  const set = (i: number, patch: Partial<TimeRange>) => onChange(value.map((r, j) => (j === i ? { ...r, ...patch } : r)))
  const toggleDay = (i: number, day: number) => {
    const r = value[i]
    if (!r) return
    const days = r.days.length === 0 ? DAYS.map((d) => d.day) : r.days
    const next = days.includes(day) ? days.filter((d) => d !== day) : [...days, day].sort((a, b) => a - b)
    set(i, { days: next.length === 7 ? [] : next })
  }
  const input = 'h-8 rounded-md border border-line bg-bg-2 px-2 text-sm tabular disabled:opacity-60'
  return (
    <div className="space-y-2 text-sm">
      {value.length === 0 ? (
        <p className="text-xs text-muted">{t('scheduleEditor.noRangeWhatAllThe', { what })}</p>
      ) : (
        <ul className="space-y-2">
          {value.map((r, i) => (
            <li key={i} className="flex flex-wrap items-center gap-2 rounded-md border border-line p-2">
              <div className="flex gap-1" role="group" aria-label={t('scheduleEditor.days')}>
                {DAYS.map((d) => {
                  const on = r.days.length === 0 || r.days.includes(d.day)
                  return (
                    <button
                      key={d.day}
                      type="button"
                      disabled={disabled}
                      aria-pressed={on}
                      title={d.name}
                      onClick={() => toggleDay(i, d.day)}
                      className={`size-7 rounded-full border text-xs font-medium disabled:opacity-60 ${on ? 'border-accent bg-accent/15 text-fg' : 'border-line text-muted hover:text-fg'}`}
                    >
                      {d.short}
                    </button>
                  )
                })}
              </div>
              <label className="flex items-center gap-1">
                <span className="text-xs text-muted">{t('scheduleEditor.from')}</span>
                <input type="time" className={input} value={r.from} disabled={disabled} onChange={(e) => set(i, { from: e.target.value })} aria-label={t('common.start')} />
              </label>
              <label className="flex items-center gap-1">
                <span className="text-xs text-muted">{t('common.to')}</span>
                <input type="time" className={input} value={r.to} disabled={disabled} onChange={(e) => set(i, { to: e.target.value })} aria-label={t('common.end')} />
              </label>
              <span className="text-xs text-muted">{r.from === r.to ? t('scheduleEditor.allDay') : r.to < r.from ? t('scheduleEditor.untilTheNextDay') : ''}</span>
              <IconButton className="ml-auto" label={t('scheduleEditor.removeTheRange')} icon={<Trash2 className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : null} onClick={() => onChange(value.filter((_, j) => j !== i))} />
            </li>
          ))}
        </ul>
      )}
      <Button
        size="sm"
        icon={<Plus className="size-3.5" />}
        disabledReason={disabled ? t('common.readOnly') : value.length >= MAX_RANGES ? t('scheduleEditor.mAXRANGESRangesAtMost', { MAX_RANGES }) : null}
        onClick={() => onChange([...value, { days: [], from: '22:00', to: '06:00' }])}
      >
        {t('scheduleEditor.addARange')}
      </Button>
    </div>
  )
}
