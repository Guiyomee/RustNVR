import { RefreshCw } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { describeError } from '../../api/client'
import { getUsage } from '../../api/endpoints'
import { useIsDemo, useLive } from '../../data/DataContext'
import { formatBitrate, formatBytes, formatDateTime, formatNumber, formatPercent, formatTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { MeanPeak, UsagePoint, UsageView } from '../../types/api'
import { Button } from '../ui/Button'
import { Segmented } from '../ui/Tabs'
import { LoadingState } from '../ui/States'

type Period = UsageView['period']
type Measure = 'cpu' | 'host_cpu' | 'mem' | 'host_mem' | 'gpu' | 'kbps'

/** How each measure of the server is named and written. */
const MEASURES: { key: Measure; label: string; unit: (v: number) => string; help: string }[] = [
  { key: 'cpu', label: t('usageStats.rustNVRProcessor'), unit: (v) => `${formatPercent(v)}`, help: t('usageStats.rustNVRAndItsFFmpegIn') },
  { key: 'host_cpu', label: t('usageStats.machineProcessor'), unit: (v) => `${formatPercent(v)}`, help: t('usageStats.theWholeMachineOrContainer') },
  { key: 'mem', label: t('usageStats.rustNVRMemory'), unit: (v) => formatBytes(v), help: t('usageStats.rustNVRAndItsFFmpeg') },
  { key: 'host_mem', label: t('usageStats.machineMemory'), unit: (v) => formatBytes(v), help: t('usageStats.memoryInUseOnThe') },
  { key: 'gpu', label: t('usageStats.graphicsChip'), unit: (v) => `${formatPercent(v)}`, help: t('usageStats.busyShareOfTheWhole') },
  { key: 'kbps', label: t('usageStats.cameraBitRate'), unit: (v) => formatBitrate(v), help: t('usageStats.whatTheCamerasSendAll') },
]

/** Mean over the period and highest peak, with its time. */
function summarize(points: UsagePoint[], key: Measure): { mean: number; peak: number; at: number } | null {
  let sum = 0
  let n = 0
  let peak = -Infinity
  let at = 0
  for (const p of points) {
    const v = p[key]
    if (!v) continue
    sum += v[0]
    n++
    if (v[1] > peak) {
      peak = v[1]
      at = p.t
    }
  }
  return n ? { mean: sum / n, peak, at } : null
}

/** Resource use of the server and of each camera over 1 h, 24 h or 7 days. */
export function UsageStats() {
  const demo = useIsDemo()
  const cameras = useLive((s) => s.cameras)
  const [period, setPeriod] = useState<Period>('24h')
  const [view, setView] = useState<UsageView | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [measure, setMeasure] = useState<Measure>('cpu')
  // Only the answer for the period shown counts: one asked for before a
  // change of period may come back after it.
  const latest = useRef(0)
  const load = useCallback(() => {
    if (demo) return
    setError(null)
    const ask = ++latest.current
    getUsage(period)
      .then((v) => {
        if (ask === latest.current) setView(v)
      })
      .catch((e: unknown) => {
        if (ask === latest.current) setError(describeError(e))
      })
  }, [demo, period])
  useEffect(() => {
    load()
    const timer = window.setInterval(load, 60_000)
    return () => window.clearInterval(timer)
  }, [load])

  const server = view?.series.find((s) => s.camera === null)?.points ?? []
  const name = (id: string) => cameras.find((c) => c.id === id)?.name ?? id
  const cameraSeries = useMemo(() => (view?.series ?? []).filter((s) => s.camera !== null), [view])

  if (demo) return <p className="text-sm text-muted">{t('usageStats.noStatisticsInTheDemo')}</p>
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <Segmented
          label={t('common.period')}
          options={[
            { value: '1h' as const, label: t('usageStats.t1Hour') },
            { value: '24h' as const, label: t('usageStats.t24Hours') },
            { value: '7d' as const, label: t('usageStats.t7Days') },
          ]}
          value={period}
          onChange={(p) => {
            // The period shown chosen again: nothing changes (clearing the
            // chart then waited a minute for the next refresh).
            if (p === period) return
            setPeriod(p)
            setView(null)
          }}
        />
        <Button size="sm" variant="ghost" icon={<RefreshCw className="size-3.5" />} onClick={load}>
          {t('usageStats.refresh')}
        </Button>
        <span className="text-xs text-muted">{t('usageStats.aMeanAndAPeak')}</span>
      </div>
      {error && <p className="text-sm text-err">{error}</p>}
      {!view && !error && <LoadingState />}
      {view && server.length === 0 && <p className="text-sm text-muted">{t('usageStats.noMeasuresYetTheFirst')}</p>}
      {view && server.length > 0 && (
        <>
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-6">
            {MEASURES.map((m) => {
              const s = summarize(server, m.key)
              const on = measure === m.key
              return (
                <button
                  key={m.key}
                  type="button"
                  aria-pressed={on}
                  title={m.help}
                  disabled={!s}
                  onClick={() => setMeasure(m.key)}
                  className={`rounded-md border p-2 text-left text-xs disabled:opacity-50 ${on ? 'border-accent bg-accent/10' : 'border-line bg-bg-2 hover:border-muted'}`}
                >
                  <span className="block text-muted">{m.label}</span>
                  <span className="block text-base font-medium text-fg">{s ? m.unit(s.mean) : '—'}</span>
                  <span className="block text-muted">
                    {s ? t('usageStats.peakMAt', { m: m.unit(s.peak), at: when(s.at, view.period) }) : t('usageStats.notMeasured')}
                  </span>
                </button>
              )
            })}
          </div>
          <Chart
            points={server}
            pick={(p) => p[measure]}
            view={view}
            unit={MEASURES.find((m) => m.key === measure)?.unit ?? String}
            ceiling={measure === 'host_mem' ? (view.memory_total_bytes ?? undefined) : measure === 'host_cpu' || measure === 'gpu' ? 100 : undefined}
            label={MEASURES.find((m) => m.key === measure)?.label ?? ''}
          />
          <CameraTable view={view} server={server} series={cameraSeries} name={name} />
        </>
      )}
    </div>
  )
}

/** Time of a peak: the hour today, the day too over 7 days. */
function when(ms: number, period: Period): string {
  return period === '7d' ? formatDateTime(ms) : formatTime(ms)
}

const W = 720
const H = 180
const PAD = { left: 56, right: 8, top: 10, bottom: 22 }

/** Mean (line) and peak (shaded) of one measure over the period. */
function Chart({ points, pick, view, unit, ceiling, label }: { points: UsagePoint[]; pick: (p: UsagePoint) => MeanPeak | undefined; view: UsageView; unit: (v: number) => string; ceiling?: number; label: string }) {
  const [hover, setHover] = useState<UsagePoint | null>(null)
  const values = points.map((p) => ({ t: p.t, v: pick(p) })).filter((p): p is { t: number; v: MeanPeak } => p.v !== undefined)
  if (values.length === 0) return <p className="text-sm text-muted">{t('usageStats.noMeasureForThisChoice')}</p>
  const top = Math.max(ceiling ?? 0, ...values.map((p) => p.v[1])) || 1
  const x = (ms: number) => PAD.left + ((ms - view.from_ms) / Math.max(1, view.to_ms - view.from_ms)) * (W - PAD.left - PAD.right)
  const y = (v: number) => PAD.top + (1 - v / top) * (H - PAD.top - PAD.bottom)
  const step = view.step_ms
  // Breaks where measures are missing (RustNVR stopped), so no line jumps the gap.
  const runs: { t: number; v: MeanPeak }[][] = []
  for (const p of values) {
    const last = runs.at(-1)?.at(-1)
    if (last && p.t - last.t <= step * 1.5) runs.at(-1)?.push(p)
    else runs.push([p])
  }
  const line = (run: { t: number; v: MeanPeak }[], i: 0 | 1) => run.map((p, k) => `${k ? 'L' : 'M'}${x(p.t + step / 2).toFixed(1)},${y(p.v[i]).toFixed(1)}`).join('')
  const area = (run: { t: number; v: MeanPeak }[]) =>
    `${line(run, 1)}${[...run].reverse().map((p) => `L${x(p.t + step / 2).toFixed(1)},${y(p.v[0]).toFixed(1)}`).join('')}Z`
  const ticks = 4
  const times = Array.from({ length: ticks + 1 }, (_, i) => view.from_ms + ((view.to_ms - view.from_ms) * i) / ticks)
  const hovered = hover ? pick(hover) : undefined
  return (
    <figure className="rounded-md border border-line bg-bg-2 p-2">
      <figcaption className="mb-1 flex flex-wrap items-baseline justify-between gap-2 text-xs text-muted">
        <span>
          {label} · <span className="text-fg">{t('usageStats.mean')}</span> {t('usageStats.lineAnd')} <span className="text-accent">{t('usageStats.peak')}</span> {t('usageStats.areaPer')} {formatNumber(step / 60_000)} min
        </span>
        {hover && hovered && (
          <span className="text-fg">
            {when(hover.t, view.period)} · {t('usageStats.mean2')} {unit(hovered[0])} · {t('usageStats.peak')} {unit(hovered[1])}
          </span>
        )}
      </figcaption>
      <svg
        viewBox={`0 0 ${W} ${H}`}
        className="h-auto w-full"
        role="img"
        aria-label={label}
        onMouseLeave={() => setHover(null)}
        onMouseMove={(e) => {
          const box = e.currentTarget.getBoundingClientRect()
          const at = view.from_ms + ((((e.clientX - box.left) / box.width) * W - PAD.left) / (W - PAD.left - PAD.right)) * (view.to_ms - view.from_ms)
          let best: UsagePoint | null = null
          for (const p of points) if (pick(p) && (!best || Math.abs(p.t - at) < Math.abs(best.t - at))) best = p
          setHover(best)
        }}
      >
        {[0, 0.5, 1].map((f) => (
          <g key={f}>
            <line x1={PAD.left} x2={W - PAD.right} y1={y(top * f)} y2={y(top * f)} stroke="var(--color-line)" strokeWidth={1} />
            <text x={PAD.left - 6} y={y(top * f) + 4} textAnchor="end" fontSize={11} fill="var(--color-muted)">
              {unit(top * f)}
            </text>
          </g>
        ))}
        {times.map((ms) => (
          <text key={ms} x={x(ms)} y={H - 6} textAnchor="middle" fontSize={11} fill="var(--color-muted)">
            {view.period === '7d' ? new Date(ms).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric' }) : formatTime(ms)}
          </text>
        ))}
        {runs.map((run, i) => (
          <g key={run[0]?.t ?? i}>
            <path d={area(run)} fill="var(--color-accent)" opacity={0.25} />
            <path d={line(run, 1)} fill="none" stroke="var(--color-accent)" strokeWidth={1} opacity={0.7} />
            <path d={line(run, 0)} fill="none" stroke="var(--color-fg)" strokeWidth={1.5} />
          </g>
        ))}
        {hover && <line x1={x(hover.t + step / 2)} x2={x(hover.t + step / 2)} y1={PAD.top} y2={H - PAD.bottom} stroke="var(--color-muted)" strokeDasharray="3 3" />}
      </svg>
    </figure>
  )
}

/** A small line of the means of one measure. */
function Spark({ points, pick, top }: { points: UsagePoint[]; pick: (p: UsagePoint) => MeanPeak | undefined; top: number }) {
  const v = points.map((p) => pick(p)?.[0]).filter((x): x is number => x !== undefined)
  if (v.length < 2) return null
  const d = v.map((n, i) => `${i ? 'L' : 'M'}${((i / (v.length - 1)) * 96 + 2).toFixed(1)},${(22 - (n / (top || 1)) * 20).toFixed(1)}`).join('')
  return (
    <svg viewBox="0 0 100 24" className="h-6 w-24" aria-hidden>
      <path d={d} fill="none" stroke="var(--color-accent)" strokeWidth={1.5} />
    </svg>
  )
}

/** Each camera, then what is left for RustNVR itself. */
function CameraTable({ view, server, series, name }: { view: UsageView; server: UsagePoint[]; series: UsageView['series']; name: (id: string) => string }) {
  const rows = series
    .map((s) => ({ id: s.camera ?? '', points: s.points, cpu: summarize(s.points, 'cpu'), mem: summarize(s.points, 'mem'), kbps: summarize(s.points, 'kbps'), ai: s.points.reduce((a, p) => ({ n: a.n + p.ai_count, ms: a.ms + p.ai_ms }), { n: 0, ms: 0 }) }))
    .sort((a, b) => (b.cpu?.mean ?? 0) - (a.cpu?.mean ?? 0))
  const topCpu = Math.max(1, ...rows.map((r) => r.cpu?.peak ?? 0))
  const span = view.to_ms - view.from_ms
  const total = { cpu: summarize(server, 'cpu'), mem: summarize(server, 'mem') }
  const shared = {
    cpu: total.cpu ? Math.max(0, total.cpu.mean - rows.reduce((a, r) => a + (r.cpu?.mean ?? 0), 0)) : null,
    mem: total.mem ? Math.max(0, total.mem.mean - rows.reduce((a, r) => a + (r.mem?.mean ?? 0), 0)) : null,
  }
  const cell = (s: { mean: number; peak: number; at: number } | null, unit: (v: number) => string) =>
    s ? (
      <>
        <span className="text-fg">{unit(s.mean)}</span>
        <span className="block text-muted">
          {t('usageStats.peak')} {unit(s.peak)} · {when(s.at, view.period)}
        </span>
      </>
    ) : (
      '—'
    )
  return (
    <div className="space-y-1">
      <h3 className="text-sm font-medium">{t('usageStats.perCamera')}</h3>
      <div className="overflow-x-auto rounded-md border border-line">
        <table className="w-full text-left text-xs">
          <thead className="bg-bg-2 text-muted">
            <tr>
              <th className="p-2 font-normal">{t('common.camera')}</th>
              <th className="p-2 font-normal">{t('usageStats.processor')}</th>
              <th className="p-2 font-normal">{t('usageStats.memoryFFmpeg')}</th>
              <th className="p-2 font-normal">{t('usageStats.bitRateReceived')}</th>
              <th className="p-2 font-normal">{t('usageStats.recognition')}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.id} className="border-t border-line align-top">
                <td className="p-2 text-sm text-fg">{name(r.id)}</td>
                <td className="p-2">
                  <div className="flex items-start gap-2">
                    <div>{cell(r.cpu, (v) => formatPercent(v))}</div>
                    <Spark points={r.points} pick={(p) => p.cpu} top={topCpu} />
                  </div>
                </td>
                <td className="p-2">{cell(r.mem, formatBytes)}</td>
                <td className="p-2">{cell(r.kbps, formatBitrate)}</td>
                <td className="p-2">
                  {r.ai.n ? (
                    <>
                      <span className="text-fg">{t('usageStats.nAnalyses', { n: formatNumber(r.ai.n) })}</span>
                      <span className="block text-muted">
                        {t('usageStats.msMsEachShareOf', { ms: formatNumber(r.ai.ms / r.ai.n), share: formatPercent((100 * r.ai.ms) / span) })}
                      </span>
                    </>
                  ) : (
                    <span className="text-muted">{t('usageStats.none')}</span>
                  )}
                </td>
              </tr>
            ))}
            <tr className="border-t border-line align-top">
              <td className="p-2 text-sm text-fg" title={t('usageStats.streamReceptionWebServerDatabase')}>
                {t('usageStats.rustNVRShared')}
              </td>
              <td className="p-2 text-fg">{shared.cpu == null ? '—' : formatPercent(shared.cpu)}</td>
              <td className="p-2 text-fg">{shared.mem == null ? '—' : formatBytes(shared.mem)}</td>
              <td className="p-2 text-muted">—</td>
              <td className="p-2 text-muted">{t('usageStats.includedInTheProcessor')}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <p className="text-xs text-muted">
        {t('usageStats.processorInOfOneCore')}
      </p>
    </div>
  )
}
