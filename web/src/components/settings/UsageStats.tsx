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
  { key: 'cpu', label: t('Processeur de RustNVR', 'RustNVR processor'), unit: (v) => `${formatPercent(v)}`, help: t('RustNVR et ses FFmpeg, en % d’un cœur (200 % : deux cœurs pleins).', 'RustNVR and its FFmpeg, in % of one core (200 %: two full cores).') },
  { key: 'host_cpu', label: t('Processeur de la machine', 'Machine processor'), unit: (v) => `${formatPercent(v)}`, help: t('Toute la machine (ou le conteneur), en % de tous ses cœurs.', 'The whole machine (or container), in % of all its cores.') },
  { key: 'mem', label: t('Mémoire de RustNVR', 'RustNVR memory'), unit: (v) => formatBytes(v), help: t('RustNVR et ses FFmpeg.', 'RustNVR and its FFmpeg.') },
  { key: 'host_mem', label: t('Mémoire de la machine', 'Machine memory'), unit: (v) => formatBytes(v), help: t('Mémoire utilisée par toute la machine.', 'Memory in use on the whole machine.') },
  { key: 'gpu', label: t('Puce graphique', 'Graphics chip'), unit: (v) => `${formatPercent(v)}`, help: t('Occupation de toute la carte, tous programmes confondus (Intel, AMD ; inconnue pour NVIDIA).', 'Busy share of the whole card, all programs together (Intel, AMD; unknown for NVIDIA).') },
  { key: 'kbps', label: t('Débit des caméras', 'Camera bit rate'), unit: (v) => formatBitrate(v), help: t('Ce que les caméras envoient, tous flux confondus : à peu près ce qui s’écrit sur le disque.', 'What the cameras send, all streams together: about what is written to disk.') },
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

  if (demo) return <p className="text-sm text-muted">{t('Pas de statistiques dans la démonstration.', 'No statistics in the demo.')}</p>
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <Segmented
          label={t('Période', 'Period')}
          options={[
            { value: '1h' as const, label: t('1 heure', '1 hour') },
            { value: '24h' as const, label: t('24 heures', '24 hours') },
            { value: '7d' as const, label: t('7 jours', '7 days') },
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
          {t('Actualiser', 'Refresh')}
        </Button>
        <span className="text-xs text-muted">{t('Une moyenne et un pic par minute, gardés 7 jours ; mis à jour chaque minute.', 'A mean and a peak per minute, kept 7 days; updated every minute.')}</span>
      </div>
      {error && <p className="text-sm text-err">{error}</p>}
      {!view && !error && <LoadingState />}
      {view && server.length === 0 && <p className="text-sm text-muted">{t('Pas encore de mesures : la première minute arrive bientôt.', 'No measures yet: the first minute is coming soon.')}</p>}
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
                    {s ? t(`pic ${m.unit(s.peak)} · ${when(s.at, view.period)}`, `peak ${m.unit(s.peak)} · ${when(s.at, view.period)}`) : t('non mesuré', 'not measured')}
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
  if (values.length === 0) return <p className="text-sm text-muted">{t('Pas de mesure pour ce choix sur la période.', 'No measure for this choice over the period.')}</p>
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
          {label} · <span className="text-fg">{t('moyenne', 'mean')}</span> {t('(trait) et', '(line) and')} <span className="text-accent">{t('pic', 'peak')}</span> {t('(zone) par', '(area) per')} {formatNumber(step / 60_000)} min
        </span>
        {hover && hovered && (
          <span className="text-fg">
            {when(hover.t, view.period)} · {t('moy.', 'mean')} {unit(hovered[0])} · {t('pic', 'peak')} {unit(hovered[1])}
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
          {t('pic', 'peak')} {unit(s.peak)} · {when(s.at, view.period)}
        </span>
      </>
    ) : (
      '—'
    )
  return (
    <div className="space-y-1">
      <h3 className="text-sm font-medium">{t('Par caméra', 'Per camera')}</h3>
      <div className="overflow-x-auto rounded-md border border-line">
        <table className="w-full text-left text-xs">
          <thead className="bg-bg-2 text-muted">
            <tr>
              <th className="p-2 font-normal">{t('Caméra', 'Camera')}</th>
              <th className="p-2 font-normal">{t('Processeur', 'Processor')}</th>
              <th className="p-2 font-normal">{t('Mémoire (FFmpeg)', 'Memory (FFmpeg)')}</th>
              <th className="p-2 font-normal">{t('Débit reçu', 'Bit rate received')}</th>
              <th className="p-2 font-normal">{t('Reconnaissance', 'Recognition')}</th>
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
                      <span className="text-fg">{t(`${formatNumber(r.ai.n)} analyses`, `${formatNumber(r.ai.n)} analyses`)}</span>
                      <span className="block text-muted">
                        {t(`${formatNumber(r.ai.ms / r.ai.n)} ms chacune · ${formatPercent((100 * r.ai.ms) / span)} d’un cœur`, `${formatNumber(r.ai.ms / r.ai.n)} ms each · ${formatPercent((100 * r.ai.ms) / span)} of a core`)}
                      </span>
                    </>
                  ) : (
                    <span className="text-muted">{t('aucune', 'none')}</span>
                  )}
                </td>
              </tr>
            ))}
            <tr className="border-t border-line align-top">
              <td className="p-2 text-sm text-fg" title={t('Réception des flux, serveur web, base, IA et le reste, que RustNVR ne peut pas attribuer à une caméra.', 'Stream reception, web server, database, AI and the rest, which RustNVR cannot charge to one camera.')}>
                {t('RustNVR (commun)', 'RustNVR (shared)')}
              </td>
              <td className="p-2 text-fg">{shared.cpu == null ? '—' : formatPercent(shared.cpu)}</td>
              <td className="p-2 text-fg">{shared.mem == null ? '—' : formatBytes(shared.mem)}</td>
              <td className="p-2 text-muted">—</td>
              <td className="p-2 text-muted">{t('comprise dans le processeur', 'included in the processor')}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <p className="text-xs text-muted">
        {t('Processeur en % d’un cœur : les FFmpeg de la caméra (détection, conversion du direct, webcam USB) et son fil d’enregistrement. La réception RTSP et l’IA tournent dans le fond commun de RustNVR ; le temps de l’IA est donné à part, par caméra.', 'Processor in % of one core: the camera’s FFmpeg (detection, live conversion, USB webcam) and its recording thread. RTSP reception and AI run in RustNVR’s shared pool; AI time is given apart, per camera.')}
      </p>
    </div>
  )
}
