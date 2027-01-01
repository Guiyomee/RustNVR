import { useState } from 'react'
import { formatDateTime, formatNumber, formatTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { MeanPeak, UsagePoint, UsageView } from '../../types/api'

/** One curve: the mean as a line, the peak as a shaded area above it. */
export interface ChartSeries {
  key: string
  label: string
  pick: (p: UsagePoint) => MeanPeak | undefined
  /** Colour of the peak area (and of the mean line, unless `meanColor`). */
  color: string
  meanColor?: string
}

/** Time of a point: the hour, the day too over 7 days. */
export function when(ms: number, period: UsageView['period']): string {
  return period === '7d' ? formatDateTime(ms) : formatTime(ms)
}

const W = 720
const PAD = { left: 64, right: 8, top: 10, bottom: 22 }

/** Mean (line) and peak (shaded) of one or more measures over the period of `view`. */
export function UsageChart({
  points,
  series,
  view,
  unit,
  ceiling,
  label,
  height = 180,
  compact = false,
}: {
  points: UsagePoint[]
  series: ChartSeries[]
  view: Pick<UsageView, 'from_ms' | 'to_ms' | 'step_ms' | 'period'>
  unit: (v: number) => string
  ceiling?: number
  label: string
  height?: number
  /** Smaller text, no caption line (the network bubble). */
  compact?: boolean
}) {
  const H = height
  const [hover, setHover] = useState<UsagePoint | null>(null)
  const step = view.step_ms
  const curves = series.map((s) => ({
    s,
    values: points.map((p) => ({ t: p.t, v: s.pick(p) })).filter((p): p is { t: number; v: MeanPeak } => p.v !== undefined),
  }))
  if (curves.every((c) => c.values.length === 0)) return <p className="text-sm text-muted">{t('usageStats.noMeasureForThisChoice')}</p>
  const top = Math.max(ceiling ?? 0, ...curves.flatMap((c) => c.values.map((p) => p.v[1]))) || 1
  const x = (ms: number) => PAD.left + ((ms - view.from_ms) / Math.max(1, view.to_ms - view.from_ms)) * (W - PAD.left - PAD.right)
  const y = (v: number) => PAD.top + (1 - v / top) * (H - PAD.top - PAD.bottom)
  // Breaks where measures are missing (RustNVR stopped), so no line jumps the gap.
  const runsOf = (values: { t: number; v: MeanPeak }[]) => {
    const runs: { t: number; v: MeanPeak }[][] = []
    for (const p of values) {
      const last = runs.at(-1)?.at(-1)
      if (last && p.t - last.t <= step * 1.5) runs.at(-1)?.push(p)
      else runs.push([p])
    }
    return runs
  }
  const line = (run: { t: number; v: MeanPeak }[], i: 0 | 1) => run.map((p, k) => `${k ? 'L' : 'M'}${x(p.t + step / 2).toFixed(1)},${y(p.v[i]).toFixed(1)}`).join('')
  const area = (run: { t: number; v: MeanPeak }[]) =>
    `${line(run, 1)}${[...run].reverse().map((p) => `L${x(p.t + step / 2).toFixed(1)},${y(p.v[0]).toFixed(1)}`).join('')}Z`
  const ticks = compact ? 2 : 4
  const times = Array.from({ length: ticks + 1 }, (_, i) => view.from_ms + ((view.to_ms - view.from_ms) * i) / ticks)
  const font = compact ? 14 : 11
  const hovered = hover ? series.map((s) => ({ s, v: s.pick(hover) })).filter((h) => h.v) : []
  const readout = hover && hovered.length > 0 && (
    <span className="text-fg">
      {when(hover.t, view.period)}
      {hovered.map(({ s, v }) => (
        <span key={s.key}>
          {' · '}
          {series.length > 1 && <span style={{ color: s.color }}>{s.label} </span>}
          {t('usageStats.mean2')} {unit(v?.[0] ?? 0)} · {t('usageStats.peak')} {unit(v?.[1] ?? 0)}
        </span>
      ))}
    </span>
  )
  return (
    <figure className={compact ? '' : 'rounded-md border border-line bg-bg-2 p-2'}>
      <figcaption className="mb-1 flex min-h-4 flex-wrap items-baseline justify-between gap-2 text-xs text-muted">
        {!compact && (
          <span>
            {label} · <span className="text-fg">{t('usageStats.mean')}</span> {t('usageStats.lineAnd')} <span className="text-accent">{t('usageStats.peak')}</span> {t('usageStats.areaPer')} {formatNumber(step / 60_000)} min
          </span>
        )}
        {readout}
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
          for (const p of points) if (series.some((s) => s.pick(p)) && (!best || Math.abs(p.t - at) < Math.abs(best.t - at))) best = p
          setHover(best)
        }}
      >
        {[0, 0.5, 1].map((f) => (
          <g key={f}>
            <line x1={PAD.left} x2={W - PAD.right} y1={y(top * f)} y2={y(top * f)} stroke="var(--color-line)" strokeWidth={1} />
            <text x={PAD.left - 6} y={y(top * f) + 4} textAnchor="end" fontSize={font} fill="var(--color-muted)">
              {unit(top * f)}
            </text>
          </g>
        ))}
        {times.map((ms) => (
          <text key={ms} x={x(ms)} y={H - 6} textAnchor="middle" fontSize={font} fill="var(--color-muted)">
            {view.period === '7d' ? new Date(ms).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric' }) : formatTime(ms)}
          </text>
        ))}
        {curves.map(({ s, values }) =>
          runsOf(values).map((run, i) => (
            <g key={`${s.key}-${run[0]?.t ?? i}`}>
              <path d={area(run)} fill={s.color} opacity={series.length > 1 ? 0.18 : 0.25} />
              <path d={line(run, 1)} fill="none" stroke={s.color} strokeWidth={1} opacity={0.7} />
              <path d={line(run, 0)} fill="none" stroke={s.meanColor ?? s.color} strokeWidth={1.5} />
            </g>
          )),
        )}
        {hover && <line x1={x(hover.t + step / 2)} x2={x(hover.t + step / 2)} y1={PAD.top} y2={H - PAD.bottom} stroke="var(--color-muted)" strokeDasharray="3 3" />}
      </svg>
    </figure>
  )
}
