import { Bell, CalendarDays, Gauge, HardDrive, Video } from 'lucide-react'
import { useMemo, useState, type ReactNode } from 'react'
import { GeneralSettingsForm } from '../components/settings/GeneralSettingsForm'
import { StorageSettings } from '../components/settings/StorageSettings'
import { DestinationDisks } from '../components/storage/StorageCard'
import { Card, CardHeader, PageHeader } from '../components/ui/Card'
import { EmptyState, ErrorState, LoadingState } from '../components/ui/States'
import { useLive } from '../data/DataContext'
import { useStorage } from '../hooks/useStorage'
import { formatBytes, formatDate, formatDateTime, formatNumber } from '../lib/format'
import type { DayStorage } from '../types/api'
import { t } from '../lib/i18n'

/** Bytes written per day: one series, one bar per day, value on hover. */
function DailyChart({ days }: { days: DayStorage[] }) {
  const [hover, setHover] = useState<number | null>(null)
  const shown = days.slice(-31)
  const max = Math.max(1, ...shown.map((d) => d.bytes))
  if (shown.length === 0) return <EmptyState title={t('storage.noRecording')} />
  return (
    <div>
      <div className="relative flex h-44 items-end gap-0.5 border-b border-line" role="img" aria-label={t('storage.spaceUsedPerDay')}>
        {shown.map((d, i) => (
          <div
            key={d.day}
            className="group relative flex h-full max-w-12 flex-1 items-end"
            onMouseEnter={() => setHover(i)}
            onMouseLeave={() => setHover(null)}
          >
            <div className={`w-full rounded-t-[4px] ${hover === i ? 'bg-accent' : 'bg-accent/75'}`} style={{ height: `${Math.max(1, (d.bytes / max) * 100)}%` }} />
            {hover === i && (
              <div className={`pointer-events-none absolute bottom-full z-10 mb-1 rounded border border-line bg-bg px-2 py-1 text-xs whitespace-nowrap shadow ${i > shown.length / 2 ? 'right-0' : 'left-0'}`}>
                <div className="font-medium">{d.day}</div>
                <div className="tabular text-muted">{formatBytes(d.bytes)}</div>
              </div>
            )}
          </div>
        ))}
      </div>
      <div className="mt-1 flex justify-between text-[11px] text-muted tabular">
        <span>{shown[0]?.day}</span>
        <span>{t('storage.max')}{formatBytes(max)}{t('storage.day')}</span>
        <span>{shown[shown.length - 1]?.day}</span>
      </div>
      <details className="mt-3 text-xs">
        <summary className="cursor-pointer text-muted hover:text-fg">{t('storage.showTheTable')}</summary>
        <table className="mt-2 w-full">
          <tbody className="divide-y divide-line">
            {[...shown].reverse().map((d) => (
              <tr key={d.day}>
                <td className="py-1">{d.day}</td>
                <td className="py-1 text-right tabular">{formatBytes(d.bytes)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </details>
    </div>
  )
}

/** A card of the page: its title, one line saying what it is for, its content. */
function Section({ title, icon, help, subtitle, children }: { title: string; icon: ReactNode; help: string; subtitle?: string; children: ReactNode }) {
  return (
    <Card>
      <CardHeader title={title} icon={icon} subtitle={subtitle} />
      <p className="px-5 pt-3 text-sm text-muted">{help}</p>
      {children}
    </Card>
  )
}

/** Storage: the state at a glance, then the storage locations and their settings, then the history. */
export function StoragePage() {
  const storage = useStorage()
  const cameras = useLive((s) => s.cameras)
  const names = useMemo(() => new Map(cameras.map((c) => [c.id, c.name])), [cameras])
  const s = storage.data

  return (
    <>
      <PageHeader title={t('common.storage')} description={t('storage.pageIntro')} />
      <div className="space-y-4">
        <Section
          title={t('storage.stateTitle')}
          icon={<Gauge className="size-4" />}
          help={t('storage.stateHelp')}
          subtitle={s ? t('storage.computedOnComputedAtMs', { computed_at_ms: formatDateTime(s.computed_at_ms) }) : undefined}
        >
          <div className="p-4">
            {s ? <DestinationDisks storage={s} /> : storage.error ? <ErrorState error={storage.error} onRetry={storage.reload} compact /> : <LoadingState compact />}
          </div>
        </Section>

        <Section title={t('settings.storagePoints')} icon={<HardDrive className="size-4" />} help={t('storage.pointsHelp')}>
          <StorageSettings />
        </Section>

        <Section title={t('storage.alertTitle')} icon={<Bell className="size-4" />} help={t('storage.alertHelp')}>
          <GeneralSettingsForm section="storage" />
        </Section>

        {s && (
          <div className="grid gap-4 xl:grid-cols-2">
            <Section title={t('storage.spaceUsedPerDay')} icon={<CalendarDays className="size-4" />} help={t('storage.allCamerasUTCDays')}>
              <div className="p-4">
                <DailyChart days={s.days} />
              </div>
            </Section>

            <Card>
            <CardHeader title={t('storage.recordingsPerCamera')} icon={<Video className="size-4" />} />
            <div className="overflow-x-auto">
              <table className="w-full text-sm">
                <thead className="border-b border-line text-left text-xs text-muted">
                  <tr>
                    <th className="px-4 py-2.5 font-medium">{t('common.camera')}</th>
                    <th className="px-4 py-2.5 text-right font-medium">{t('storage.size')}</th>
                    <th className="px-4 py-2.5 text-right font-medium">{t('storage.segments')}</th>
                    <th className="px-4 py-2.5 font-medium">{t('storage.oldest')}</th>
                    <th className="px-4 py-2.5 font-medium">{t('storage.share')}</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {s.cameras.map((c) => {
                    const share = s.recordings_bytes ? (100 * c.bytes) / s.recordings_bytes : 0
                    return (
                      <tr key={c.camera}>
                        <td className="px-4 py-2.5">{names.get(c.camera) ?? c.camera}</td>
                        <td className="tabular px-4 py-2.5 text-right">{formatBytes(c.bytes)}</td>
                        <td className="tabular px-4 py-2.5 text-right">{formatNumber(c.segments)}</td>
                        <td className="tabular px-4 py-2.5 text-xs text-muted">{c.oldest_ms ? formatDate(c.oldest_ms) : '—'}</td>
                        <td className="px-4 py-2.5">
                          <div className="flex items-center gap-2">
                            <div className="h-2 w-24 overflow-hidden rounded-full bg-accent/20">
                              <div className="h-full rounded-full bg-accent" style={{ width: `${share}%` }} />
                            </div>
                            <span className="tabular text-xs text-muted">{formatNumber(share)} %</span>
                          </div>
                        </td>
                      </tr>
                    )
                  })}
                </tbody>
              </table>
            </div>
            </Card>
          </div>
        )}
      </div>
    </>
  )
}
