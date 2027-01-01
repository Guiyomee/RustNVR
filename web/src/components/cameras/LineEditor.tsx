import { Trash } from 'lucide-react'
import { useRef, useState, type PointerEvent, type ReactNode } from 'react'
import type { CrossingLine, DetectedObject } from '../../types/api'
import { objectLabel } from '../../lib/objects'
import { Button } from '../ui/Button'
import { DetectionBoxes } from './DetectionBoxes'
import { t } from '../../lib/i18n'

const MAX_LINES = 4
const W = 1000

const DIRECTIONS: { value: CrossingLine['direction']; label: string }[] = [
  { value: 'both', label: t('lineEditor.bothWays') },
  { value: 'forward', label: t('lineEditor.arrowDirection') },
  { value: 'backward', label: t('lineEditor.oppositeDirection') },
]

/** Objects offered first for a line (when the AI recognizes them). */
const LINE_OBJECTS = ['person', 'car', 'bicycle', 'motorcycle', 'truck', 'dog', 'cat']

/** Arrow showing the « forward » side: from the left of a → b to its right. */
function Arrow({ l, H }: { l: CrossingLine; H: number }) {
  const [ax, ay, bx, by] = [l.a[0] * W, l.a[1] * H, l.b[0] * W, l.b[1] * H]
  const [mx, my] = [(ax + bx) / 2, (ay + by) / 2]
  const len = Math.hypot(bx - ax, by - ay) || 1
  // Right of a → b with y downwards: (-dy, dx).
  const [nx, ny] = [-(by - ay) / len, (bx - ax) / len]
  const tip: [number, number] = [mx + nx * 40, my + ny * 40]
  const head = (s: number): [number, number] => [tip[0] - nx * 12 + s * ny * 8, tip[1] - ny * 12 - s * nx * 8]
  const [h1, h2] = [head(1), head(-1)]
  const show = l.direction !== 'backward'
  const back = l.direction !== 'forward'
  return (
    <g stroke="#f9fafb" strokeWidth={3} fill="none">
      {show && <path d={`M ${mx} ${my} L ${tip[0]} ${tip[1]} M ${h1[0]} ${h1[1]} L ${tip[0]} ${tip[1]} L ${h2[0]} ${h2[1]}`} />}
      {back && <path d={`M ${mx} ${my} L ${mx - nx * 40} ${my - ny * 40}`} strokeDasharray={l.direction === 'both' ? '0' : '6 4'} />}
    </g>
  )
}

/**
 * Crossing lines over a camera picture: click two points to draw a line, then
 * choose which crossings count. Coordinates are fractions of the picture.
 */
/**
 * `objects`: labels the object recognition (optional AI) offers; empty when it
 * is off — the object choice of a line is then not offered.
 */
export function LineEditor({ background, lines, onChange, objects = [], detections = [], disabled = false, aspect = 16 / 9 }: { background: ReactNode; lines: CrossingLine[]; onChange: (lines: CrossingLine[]) => void; objects?: string[]; /** Boxes the AI found on the current picture (optional). */ detections?: (DetectedObject & { kept?: boolean })[]; disabled?: boolean; /** Width / height of the camera picture. */ aspect?: number }) {
  const H = W / aspect
  const offered = LINE_OBJECTS.filter((l) => objects.includes(l))
  const svgRef = useRef<SVGSVGElement>(null)
  const [first, setFirst] = useState<[number, number] | null>(null)
  const [hover, setHover] = useState<[number, number] | null>(null)
  const toNorm = (e: PointerEvent): [number, number] => {
    const r = svgRef.current?.getBoundingClientRect()
    if (!r) return [0, 0]
    const clamp = (v: number) => Math.round(Math.max(0, Math.min(1, v)) * 1000) / 1000
    return [clamp((e.clientX - r.left) / r.width), clamp((e.clientY - r.top) / r.height)]
  }
  const full = lines.length >= MAX_LINES
  const set = (i: number, patch: Partial<CrossingLine>) => onChange(lines.map((l, k) => (k === i ? { ...l, ...patch } : l)))

  return (
    <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_280px]">
      <div className="relative overflow-hidden rounded-md border border-line bg-bg-2" style={{ aspectRatio: aspect }}>
        <div className="absolute inset-0">{background}</div>
        <DetectionBoxes objects={detections} />
        <svg
          ref={svgRef}
          viewBox={`0 0 ${W} ${H}`}
          preserveAspectRatio="none"
          className={`absolute inset-0 h-full w-full touch-none ${!disabled && !full ? 'cursor-crosshair' : ''}`}
          role="application"
          aria-label={t('lineEditor.crossingLineEditorClickTwo')}
          onPointerDown={(e) => {
            if (disabled || full) return
            const p = toNorm(e)
            if (!first) {
              setFirst(p)
              return
            }
            setFirst(null)
            if (Math.hypot(p[0] - first[0], p[1] - first[1]) >= 0.02) onChange([...lines, { name: t('lineEditor.lineLines', { lines: lines.length + 1 }), a: first, b: p, direction: 'both' }])
          }}
          onPointerMove={(e) => first && setHover(toNorm(e))}
        >
          {lines.map((l, i) => (
            <g key={i}>
              <line x1={l.a[0] * W} y1={l.a[1] * H} x2={l.b[0] * W} y2={l.b[1] * H} stroke="#22c55e" strokeWidth={4} strokeLinecap="round" />
              <Arrow l={l} H={H} />
              <text x={l.a[0] * W + 6} y={l.a[1] * H - 8} fill="#f9fafb" fontSize={16} stroke="#000" strokeWidth={0.6}>
                {l.name}
              </text>
            </g>
          ))}
          {first && <circle cx={first[0] * W} cy={first[1] * H} r={6} fill="#22c55e" />}
          {first && hover && <line x1={first[0] * W} y1={first[1] * H} x2={hover[0] * W} y2={hover[1] * H} stroke="#22c55e" strokeWidth={3} strokeDasharray="8 6" />}
        </svg>
      </div>
      <div className="space-y-3 text-sm">
        {lines.length === 0 ? (
          <p className="text-xs text-muted">{t('lineEditor.noLineClickTwoPoints')}</p>
        ) : (
          lines.map((l, i) => (
            <div key={i} className="space-y-1.5">
              <div className="flex items-center gap-2">
                <input
                  className="h-8 min-w-0 flex-1 rounded-md border border-line bg-bg-2 px-2 text-sm disabled:opacity-60"
                  value={l.name}
                  maxLength={64}
                  disabled={disabled}
                  aria-label={t('lineEditor.lineName')}
                  onChange={(e) => set(i, { name: e.target.value })}
                />
                <Button size="sm" icon={<Trash className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : null} aria-label={t('lineEditor.deleteName', { name: l.name })} onClick={() => onChange(lines.filter((_, k) => k !== i))} />
              </div>
              <select
                className="h-8 w-full rounded-md border border-line bg-bg-2 px-2 text-sm"
                value={l.direction}
                disabled={disabled}
                aria-label={t('lineEditor.crossingsCounted')}
                // Counting who is inside needs both directions.
                onChange={(e) => {
                  const direction = e.target.value as CrossingLine['direction']
                  set(i, { direction, presence: direction === 'both' ? l.presence : false })
                }}
              >
                {DIRECTIONS.map((d) => (
                  <option key={d.value} value={d.value}>
                    {d.label}
                  </option>
                ))}
              </select>
              <label className="flex items-start gap-2 text-xs">
                <input
                  type="checkbox"
                  className="mt-0.5 size-4 accent-accent"
                  checked={l.presence ?? false}
                  disabled={disabled}
                  onChange={(e) => set(i, { presence: e.target.checked, direction: e.target.checked ? 'both' : l.direction })}
                />
                <span>
                  {t('lineEditor.countWhoIsInside')}
                  <span className="block text-muted">
                    {t('lineEditor.theArrowShowsTheWay')}
                  </span>
                </span>
              </label>
              {(offered.length > 0 || (l.objects ?? []).length > 0) && (
                <div className="space-y-1">
                  <span className="block text-xs text-muted">{t('lineEditor.countOnlyCheckedByThe')}</span>
                  <div className="flex flex-wrap gap-1">
                    {[...new Set([...offered, ...(l.objects ?? [])])].map((label) => {
                      const on = (l.objects ?? []).includes(label)
                      return (
                        <button
                          key={label}
                          type="button"
                          aria-pressed={on}
                          disabled={disabled}
                          onClick={() => {
                            const list = l.objects ?? []
                            set(i, { objects: on ? list.filter((x) => x !== label) : [...list, label] })
                          }}
                          className={`rounded-full border px-2 py-0.5 text-[11px] disabled:opacity-60 ${on ? 'border-accent bg-accent/15 text-fg' : 'border-line text-muted hover:text-fg'}`}
                        >
                          {objectLabel(label)}
                        </button>
                      )
                    })}
                  </div>
                  <span className={`block text-xs ${(l.objects ?? []).length > 0 && objects.length === 0 ? 'text-warn' : 'text-muted'}`}>
                    {(l.objects ?? []).length === 0
                      ? t('lineEditor.noneTickedAnythingMovingCounts')
                      : objects.length === 0
                        ? t('lineEditor.objectRecognitionOffAnythingMoving')
                        : t('lineEditor.aPictureIsAnalysedAt')}
                  </span>
                </div>
              )}
            </div>
          ))
        )}
        <p className="text-xs text-muted">
          {t('lineEditor.countsWhenTheCentreOf')}
        </p>
      </div>
    </div>
  )
}
