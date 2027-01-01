import { RefreshCw } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { describeError } from '../../api/client'
import { getUsage } from '../../api/endpoints'
import { useIsDemo, useLive } from '../../data/DataContext'
import { formatBitrate, formatBytes, formatNumber, formatPercent } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { MeanPeak, UsagePoint, UsageView } from '../../types/api'
import { UsageChart, when, type ChartSeries } from '../charts/UsageChart'
import { Button } from '../ui/Button'
import { Segmented } from '../ui/Tabs'
import { LoadingState } from '../ui/States'

type Period = UsageView['period']
type Measure = 'cpu' | 'host_cpu' | 'mem' | 'host_mem' | 'gpu' | 'kbps' | 'net'
type Single = Exclude<Measure, 'net'>

/** How each measure of the server is named and written. */
const MEASURES: { key: Single; label: string; unit: (v: number) => string; help: string }[] = [
  { key: 'cpu', label: t('usageStats.rustNVRProcessor'), unit: (v) => `${formatPercent(v)}`, help: t('usageStats.rustNVRAndItsFFmpegAllCores') },
  { key: 'host_cpu', label: t('usageStats.machineProcessor'), unit: (v) => `${formatPercent(v)}`, help: t('usageStats.theWholeMachineOrContainer') },
  { key: 'mem', label: t('usageStats.rustNVRMemory'), unit: (v) => formatBytes(v), help: t('usageStats.rustNVRAndItsFFmpeg') },
  { key: 'host_mem', label: t('usageStats.machineMemory'), unit: (v) => formatBytes(v), help: t('usageStats.memoryInUseOnThe') },
  { key: 'gpu', label: t('usageStats.graphicsChip'), unit: (v) => `${formatPercent(v)}`, help: t('usageStats.busyShareOfTheWhole') },
  { key: 'kbps', label: t('usageStats.cameraBitRate'), unit: (v) => formatBitrate(v), help: t('usageStats.whatTheCamerasSendAll') },
]

/** The two ways of the network interface, drawn in the same chart. */
const NET: (ChartSeries & { key: 'net_rx' | 'net_tx'; arrow: string })[] = [
  { key: 'net_rx', label: t('usageStats.networkReceived'), arrow: '↓', pick: (p) => p.net_rx, color: 'var(--color-info)' },
  { key: 'net_tx', label: t('usageStats.networkSent'), arrow: '↑', pick: (p) => p.net_tx, color: 'var(--color-accent)' },
]

/** The processor of RustNVR and of the cameras, measured in % of one core, as a share of all the cores. */
function ofAllCores(view: UsageView): UsageView {
  const cores = Math.max(1, view.cores || 1)
  const scale = (v: MeanPeak | undefined): MeanPeak | undefined => (v ? [v[0] / cores, v[1] / cores] : v)
  return { ...view, series: view.series.map((s) => ({ ...s, points: s.points.map((p) => ({ ...p, cpu: scale(p.cpu) })) })) }
}

/** Mean over the period and highest peak, with its time. */
function summarize(points: UsagePoint[], key: Single | 'net_rx' | 'net_tx'): { mean: number; peak: number; at: number } | null {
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
  const [netShown, setNetShown] = useState({ net_rx: true, net_tx: true })
  // Only the answer for the period shown counts: one asked for before a
  // change of period may come back after it.
  const latest = useRef(0)
  const load = useCallback(() => {
    if (demo) return
    setError(null)
    const ask = ++latest.current
    getUsage(period)
      .then((v) => {
        if (ask === latest.current) setView(ofAllCores(v))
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
  const name = useCallback((id: string) => cameras.find((c) => c.id === id)?.name ?? id, [cameras])
  const cameraSeries = useMemo(() => (view?.series ?? []).filter((s) => s.camera !== null), [view])
  const [flowOff, setFlowOff] = useState<Set<string>>(() => new Set())
  // The total, then one curve per camera; a camera's points are found by
  // their time, the server having one wherever a camera has one.
  const flows = useMemo<ChartSeries[]>(() => {
    const total: ChartSeries = { key: ' total', label: t('usageStats.allCameras'), pick: (p) => p.kbps, color: 'var(--color-accent)', meanColor: 'var(--color-fg)' }
    const each = cameraSeries
      .map((s) => ({ id: s.camera ?? '', byT: new Map(s.points.flatMap((p) => (p.kbps ? [[p.t, p.kbps] as const] : []))) }))
      .filter((c) => c.byT.size > 0)
      .map((c, i): ChartSeries => ({ key: c.id, label: name(c.id), pick: (p) => c.byT.get(p.t), color: PALETTE[i % PALETTE.length] ?? 'var(--color-info)' }))
    return [total, ...each]
  }, [cameraSeries, name])
  // Curves hidden that are no longer there (camera gone, period without
  // its measures) do not count; with none left, the total shows.
  const flowShown = useMemo(() => {
    const on = flows.filter((f) => !flowOff.has(f.key))
    return on.length ? on : flows.slice(0, 1)
  }, [flows, flowOff])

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
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-4 lg:grid-cols-7">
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
            <NetTile points={server} on={measure === 'net'} onPick={() => setMeasure('net')} />
          </div>
          {measure === 'net' ? (
            <div className="space-y-2">
              <Toggles
                items={NET.map((n) => ({ key: n.key, label: `${n.arrow} ${n.label}`, color: n.color }))}
                shown={(k) => netShown[k as 'net_rx' | 'net_tx']}
                onToggle={(k) => setNetShown((v) => ({ ...v, [k]: !v[k as 'net_rx' | 'net_tx'] }))}
                label={t('usageStats.networkCard')}
                help={t('usageStats.networkCardHelp')}
              />
              <UsageChart points={server} series={NET.filter((n) => netShown[n.key])} view={view} unit={formatBitrate} label={t('usageStats.networkCard')} />
            </div>
          ) : measure === 'kbps' ? (
            <div className="space-y-2">
              <Toggles
                items={flows}
                shown={(k) => flowShown.some((f) => f.key === k)}
                onToggle={(k) =>
                  setFlowOff(() => {
                    // From what is shown now, so a fallback total stays coherent.
                    const n = new Set(flows.filter((f) => !flowShown.includes(f)).map((f) => f.key))
                    if (!n.delete(k)) n.add(k)
                    return n
                  })
                }
                label={t('usageStats.cameraBitRate')}
                help={t('usageStats.clickACameraToShow')}
              />
              <UsageChart points={server} series={flowShown} view={view} unit={formatBitrate} label={t('usageStats.cameraBitRate')} />
            </div>
          ) : (
            <UsageChart
              points={server}
              series={[{ key: measure, label: MEASURES.find((m) => m.key === measure)?.label ?? '', pick: (p) => p[measure], color: 'var(--color-accent)', meanColor: 'var(--color-fg)' }]}
              view={view}
              unit={MEASURES.find((m) => m.key === measure)?.unit ?? String}
              ceiling={measure === 'host_mem' ? (view.memory_total_bytes ?? undefined) : measure === 'host_cpu' || measure === 'gpu' || measure === 'cpu' ? 100 : undefined}
              label={MEASURES.find((m) => m.key === measure)?.label ?? ''}
            />
          )}
          <CameraTable view={view} server={server} series={cameraSeries} name={name} />
        </>
      )}
    </div>
  )
}

/** Colours of the cameras' curves, in order (the total is in the accent colour). */
const PALETTE = ['var(--color-info)', 'var(--color-ok)', 'var(--color-warn)', 'var(--color-motion)', 'var(--color-err)', 'var(--color-muted)']

/** Buttons that show or hide each curve of a chart; the last one shown stays. */
function Toggles({ items, shown, onToggle, label, help }: { items: { key: string; label: string; color: string }[]; shown: (key: string) => boolean; onToggle: (key: string) => void; label: string; help: string }) {
  const count = items.filter((i) => shown(i.key)).length
  return (
    <div className="flex flex-wrap items-center gap-2" role="group" aria-label={label}>
      {items.map((n) => {
        const on = shown(n.key)
        const last = on && count === 1
        return (
          <button
            key={n.key}
            type="button"
            aria-pressed={on}
            disabled={last}
            title={last ? t('usageStats.oneCurveStays') : undefined}
            onClick={() => onToggle(n.key)}
            className={`inline-flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs disabled:cursor-not-allowed ${on ? 'border-line bg-bg-2 text-fg' : 'border-line text-muted line-through'}`}
          >
            <span className="size-2.5 rounded-full" style={{ background: on ? n.color : 'var(--color-line)' }} aria-hidden />
            {n.label}
          </button>
        )
      })}
      <span className="text-xs text-muted">{help}</span>
    </div>
  )
}

/** Received and sent by the network interface: means, and the peaks. */
function NetTile({ points, on, onPick }: { points: UsagePoint[]; on: boolean; onPick: () => void }) {
  const [rx, tx] = NET.map((n) => summarize(points, n.key))
  const measured = Boolean(rx || tx)
  const pair = (a: string, b: string) => `↓ ${a} ↑ ${b}`
  return (
    <button
      type="button"
      aria-pressed={on}
      title={t('usageStats.networkCardHelp')}
      disabled={!measured}
      onClick={onPick}
      className={`rounded-md border p-2 text-left text-xs disabled:opacity-50 ${on ? 'border-accent bg-accent/10' : 'border-line bg-bg-2 hover:border-muted'}`}
    >
      <span className="block text-muted">{t('usageStats.networkCard')}</span>
      <span className="block text-base font-medium text-fg">{measured ? pair(rx ? formatBitrate(rx.mean) : '—', tx ? formatBitrate(tx.mean) : '—') : '—'}</span>
      <span className="block text-muted">
        {measured
          ? t('usageStats.peakM', { m: pair(rx ? formatBitrate(rx.peak) : '—', tx ? formatBitrate(tx.peak) : '—') })
          : t('usageStats.notMeasured')}
      </span>
    </button>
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
        {t('usageStats.processorOfAllCores')}
      </p>
    </div>
  )
}
