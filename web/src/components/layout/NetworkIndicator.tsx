import { useCallback, useEffect, useRef, useState } from 'react'
import { describeError } from '../../api/client'
import { getUsage } from '../../api/endpoints'
import { useCapability, useIsDemo, useLive } from '../../data/DataContext'
import { formatBitrate } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { UsageView } from '../../types/api'
import { UsageChart, type ChartSeries } from '../charts/UsageChart'
import { Segmented } from '../ui/Tabs'

type Period = UsageView['period']

const KEY = 'rustnvr.netPeriod'

const SERIES: ChartSeries[] = [
  { key: 'net_rx', label: t('network.received'), pick: (p) => p.net_rx, color: 'var(--color-info)' },
  { key: 'net_tx', label: t('network.sent'), pick: (p) => p.net_tx, color: 'var(--color-accent)' },
]

function savedPeriod(): Period {
  try {
    const v = window.localStorage.getItem(KEY)
    if (v === '1h' || v === '24h' || v === '7d') return v
  } catch {
    // Storage blocked: the default.
  }
  return '1h'
}

/**
 * Received and sent by the network interface of the default route, in the
 * top bar; hovering it (or giving it the focus) shows the curve of the last
 * hour, day or week.
 */
export function NetworkIndicator() {
  const network = useLive((s) => s.system?.network)
  const [open, setOpen] = useState(false)
  const closing = useRef<number | undefined>(undefined)
  const inside = useRef(false)
  const box = useRef<HTMLDivElement>(null)
  const show = () => {
    window.clearTimeout(closing.current)
    setOpen(true)
  }
  // A short delay: the pointer crosses the gap between the figures and the bubble.
  const hide = () => {
    window.clearTimeout(closing.current)
    closing.current = window.setTimeout(() => setOpen(false), 200)
  }
  useEffect(() => () => window.clearTimeout(closing.current), [])
  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false)
    // A tap beside it closes it (touch screens have no pointer leaving).
    const onDown = (e: PointerEvent) => box.current && !box.current.contains(e.target as Node) && setOpen(false)
    document.addEventListener('keydown', onKey)
    document.addEventListener('pointerdown', onDown)
    return () => {
      document.removeEventListener('keydown', onKey)
      document.removeEventListener('pointerdown', onDown)
    }
  }, [open])
  const value = network ? `↓ ${formatBitrate(network.rx_kbps)} ↑ ${formatBitrate(network.tx_kbps)}` : '—'
  return (
    <div
      ref={box}
      className="relative hidden xl:flex"
      onPointerEnter={(e) => {
        if (e.pointerType !== 'mouse') return
        inside.current = true
        show()
      }}
      onPointerLeave={(e) => {
        if (e.pointerType !== 'mouse') return
        inside.current = false
        hide()
      }}
      // Keyboard focus only: a click or a tap also gives the focus, and the
      // click then toggled the bubble shut at once.
      onFocus={(e) => e.target.matches(':focus-visible') && show()}
      // Focus leaving for the page (a click on the chart) while the mouse
      // is still over the bubble keeps it open.
      onBlur={(e) => !inside.current && !e.currentTarget.contains(e.relatedTarget as Node | null) && hide()}
    >
      <button
        type="button"
        aria-expanded={open}
        aria-label={t('network.label')}
        // The mouse already opened it by hovering: a click keeps it open.
        onClick={() => (open && !inside.current ? setOpen(false) : show())}
        className="flex items-baseline gap-1.5 rounded px-1 hover:bg-card"
      >
        <span className="text-xs text-muted">{t('network.label')}</span>
        <span className="font-mono text-[13px] whitespace-nowrap">{value}</span>
      </button>
      {open && <NetworkBubble />}
    </div>
  )
}

function NetworkBubble() {
  const network = useLive((s) => s.system?.network)
  const demo = useIsDemo()
  const kept = useCapability('usage')
  const [period, setPeriod] = useState<Period>(savedPeriod)
  const [view, setView] = useState<UsageView | null>(null)
  const [error, setError] = useState<string | null>(null)
  const latest = useRef(0)
  const history = kept === true && !demo
  const load = useCallback(() => {
    if (!history) return
    const ask = ++latest.current
    getUsage(period).then(
      (v) => {
        if (ask !== latest.current) return
        setError(null)
        setView(v)
      },
      (e: unknown) => ask === latest.current && setError(describeError(e)),
    )
  }, [history, period])
  useEffect(() => {
    load()
    const timer = window.setInterval(load, 60_000)
    return () => window.clearInterval(timer)
  }, [load])
  const pick = (p: Period) => {
    if (p === period) return
    setPeriod(p)
    setView(null)
    try {
      window.localStorage.setItem(KEY, p)
    } catch {
      // Not remembered: fine.
    }
  }
  const server = view?.series.find((s) => s.camera === null)?.points ?? []
  return (
    <div role="dialog" aria-label={t('network.label')} className="card absolute top-full right-0 z-50 mt-2 w-[28rem] max-w-[calc(100vw-1.5rem)] space-y-2 p-3 shadow-[var(--shadow-pop)]">
      <div className="flex flex-wrap items-baseline justify-between gap-2 text-xs">
        <span className="text-muted">{network ? t('network.interface', { name: network.interface }) : t('network.noInterface')}</span>
        {network && (
          <span className="font-mono text-[13px]">
            <span className="text-info">↓ {formatBitrate(network.rx_kbps)}</span> <span className="text-accent">↑ {formatBitrate(network.tx_kbps)}</span>
          </span>
        )}
      </div>
      {history ? (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <Segmented
              label={t('common.period')}
              options={[
                { value: '1h' as const, label: t('usageStats.t1Hour') },
                { value: '24h' as const, label: t('usageStats.t24Hours') },
                { value: '7d' as const, label: t('usageStats.t7Days') },
              ]}
              value={period}
              onChange={pick}
            />
            <span className="flex gap-3 text-xs">
              <span className="text-info">↓ {t('network.received')}</span>
              <span className="text-accent">↑ {t('network.sent')}</span>
            </span>
          </div>
          {error && <p className="text-xs text-err">{error}</p>}
          {!view && !error && <p className="text-xs text-muted">{t('network.loading')}</p>}
          {view && server.length > 0 && <UsageChart points={server} series={SERIES} view={view} unit={formatBitrate} label={t('network.label')} height={200} compact />}
          {view && server.length === 0 && <p className="text-xs text-muted">{t('usageStats.noMeasuresYetTheFirst')}</p>}
          <p className="text-[11px] text-muted">{t('network.help')}</p>
        </>
      ) : (
        <p className="text-xs text-muted">{demo ? t('network.noHistoryDemo') : t('network.noHistory')}</p>
      )}
    </div>
  )
}
