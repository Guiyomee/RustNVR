import { Check, Square, Trash, Undo2, Pentagon } from 'lucide-react'
import { useRef, useState, type PointerEvent, type ReactNode } from 'react'
import type { DetectedObject, PrivacyMask } from '../../types/api'
import { Button } from '../ui/Button'
import { DetectionBoxes } from './DetectionBoxes'
import { t } from '../../lib/i18n'

const MAX_MASKS = 8
const MAX_POINTS = 32
/** Smallest mask kept (fraction of the picture side): avoids stray clicks. */
const MIN_SIDE = 0.02

type Shape = 'rect' | 'polygon'
type Point = [number, number]

/** The box around `points`. */
function boxOf(points: Point[]): [number, number, number, number] {
  const xs = points.map((p) => p[0])
  const ys = points.map((p) => p[1])
  return [Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)]
}

/** Corners of a rectangle, clockwise from the top left. */
function cornersOf(r: [number, number, number, number]): Point[] {
  return [
    [r[0], r[1]],
    [r[2], r[1]],
    [r[2], r[3]],
    [r[0], r[3]],
  ]
}

/** A point being dragged: of the polygon being drawn, or of a mask (a corner of its rectangle). */
type Drag = { mask: null; point: number } | { mask: number; point: number; /** Opposite corner of a rectangle, fixed while dragging. */ anchor?: Point }

/**
 * Privacy masks over a camera picture: drag to draw a rectangle, or click
 * the corners of a polygon; drag a point (or a corner of a rectangle) to
 * move it. Coordinates are fractions of the picture (0..1).
 */
export function MaskEditor({ background, masks, onChange, detections = [], disabled = false, aspect = 16 / 9 }: { background: ReactNode; masks: PrivacyMask[]; onChange: (masks: PrivacyMask[]) => void; /** Boxes the AI found on the current picture (optional). */ detections?: (DetectedObject & { kept?: boolean })[]; disabled?: boolean; /** Width / height of the camera picture. */ aspect?: number }) {
  const svgRef = useRef<SVGSVGElement>(null)
  const [shape, setShape] = useState<Shape>('rect')
  const [start, setStart] = useState<Point | null>(null)
  const [end, setEnd] = useState<Point | null>(null)
  /** Corners of the polygon being drawn. */
  const [draft, setDraft] = useState<Point[]>([])
  const [drag, setDrag] = useState<Drag | null>(null)
  const toNorm = (e: PointerEvent): Point => {
    const r = svgRef.current?.getBoundingClientRect()
    if (!r) return [0, 0]
    const clamp = (v: number) => Math.round(Math.max(0, Math.min(1, v)) * 1000) / 1000
    return [clamp((e.clientX - r.left) / r.width), clamp((e.clientY - r.top) / r.height)]
  }
  const rectOf = (a: Point, b: Point): [number, number, number, number] => [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.max(a[0], b[0]), Math.max(a[1], b[1])]
  const preview = start && end ? rectOf(start, end) : null
  const full = masks.length >= MAX_MASKS
  const W = 1000
  const H = W / aspect
  const name = () => t('maskEditor.maskMasks', { masks: masks.length + 1 })
  const draftBox = draft.length >= 3 ? boxOf(draft) : null
  const draftOk = draftBox !== null && draftBox[2] - draftBox[0] >= MIN_SIDE && draftBox[3] - draftBox[1] >= MIN_SIDE
  const closeDraft = () => {
    if (!draftOk || !draftBox) return
    onChange([...masks, { name: name(), rect: draftBox, points: draft }])
    setDraft([])
  }
  const pts = (points: Point[]) => points.map(([x, y]) => `${x * W},${y * H}`).join(' ')
  /** Moves the dragged point to `p`. */
  const moveTo = (d: Drag, p: Point) => {
    if (d.mask === null) {
      setDraft(draft.map((q, k) => (k === d.point ? p : q)))
      return
    }
    onChange(
      masks.map((m, i) => {
        if (i !== d.mask) return m
        if (m.points && m.points.length >= 3) {
          const points = m.points.map((q, k) => (k === d.point ? p : q))
          return { ...m, points, rect: boxOf(points) }
        }
        // A corner of the rectangle: the opposite corner stays.
        const opposite = d.anchor ?? cornersOf(m.rect)[(d.point + 2) % 4] ?? p
        return { ...m, rect: rectOf(opposite, p) }
      }),
    )
  }
  /** Handles of a point that can be dragged. */
  const handle = (d: Drag, [x, y]: Point, key: string) => (
    <circle
      key={key}
      cx={x * W}
      cy={y * H}
      r={8}
      fill="#f59e0b"
      stroke="#0b1220"
      strokeWidth={2}
      className={disabled ? '' : 'cursor-move'}
      onPointerDown={(e) => {
        if (disabled) return
        e.stopPropagation()
        svgRef.current?.setPointerCapture(e.pointerId)
        setDrag(d)
      }}
    />
  )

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
          aria-label={shape === 'rect' ? t('maskEditor.maskEditorDragToDraw') : t('maskEditor.maskEditorClickTheCorners')}
          onPointerDown={(e) => {
            if (disabled || full) return
            const p = toNorm(e)
            if (shape === 'polygon') {
              if (draft.length < MAX_POINTS) setDraft([...draft, p])
              return
            }
            e.currentTarget.setPointerCapture(e.pointerId)
            setStart(p)
            setEnd(p)
          }}
          onPointerMove={(e) => {
            if (drag) moveTo(drag, toNorm(e))
            else if (start) setEnd(toNorm(e))
          }}
          onPointerUp={(e) => {
            if (drag) {
              setDrag(null)
              return
            }
            if (!start) return
            const r = rectOf(start, toNorm(e))
            setStart(null)
            setEnd(null)
            if (r[2] - r[0] >= MIN_SIDE && r[3] - r[1] >= MIN_SIDE) onChange([...masks, { name: name(), rect: r }])
          }}
        >
          {masks.map((m, i) => (
            <g key={i}>
              {m.points && m.points.length >= 3 ? (
                <polygon points={pts(m.points)} fill="black" fillOpacity={0.85} stroke="#f59e0b" strokeWidth={2} />
              ) : (
                <rect x={m.rect[0] * W} y={m.rect[1] * H} width={(m.rect[2] - m.rect[0]) * W} height={(m.rect[3] - m.rect[1]) * H} fill="black" fillOpacity={0.85} stroke="#f59e0b" strokeWidth={2} />
              )}
              <text x={m.rect[0] * W + 6} y={m.rect[1] * H + 18} fill="#f9fafb" fontSize={14}>
                {m.name}
              </text>
            </g>
          ))}
          {preview && <rect x={preview[0] * W} y={preview[1] * H} width={(preview[2] - preview[0]) * W} height={(preview[3] - preview[1]) * H} fill="black" fillOpacity={0.5} stroke="#f59e0b" strokeWidth={2} strokeDasharray="6 4" />}
          {draft.length >= 3 && <polygon points={pts(draft)} fill="black" fillOpacity={0.5} stroke="#f59e0b" strokeWidth={2} strokeDasharray="6 4" />}
          {draft.length === 2 && <polyline points={pts(draft)} fill="none" stroke="#f59e0b" strokeWidth={2} strokeDasharray="6 4" />}
          {!disabled &&
            masks.map((m, i) =>
              m.points && m.points.length >= 3
                ? m.points.map((q, k) => handle({ mask: i, point: k }, q, `${i}-${k}`))
                : cornersOf(m.rect).map((q, k, c) => handle({ mask: i, point: k, anchor: c[(k + 2) % 4] }, q, `${i}-${k}`)),
            )}
          {draft.map((q, k) => handle({ mask: null, point: k }, q, `d-${k}`))}
        </svg>
      </div>
      <div className="space-y-2 text-sm">
        <div className="flex flex-wrap gap-2" role="group" aria-label={t('maskEditor.maskShape')}>
          <Button size="sm" variant={shape === 'rect' ? 'primary' : undefined} icon={<Square className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : null} onClick={() => { setShape('rect'); setDraft([]) }}>
            {t('maskEditor.rectangle')}
          </Button>
          <Button size="sm" variant={shape === 'polygon' ? 'primary' : undefined} icon={<Pentagon className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : null} onClick={() => setShape('polygon')}>
            {t('maskEditor.polygon')}
          </Button>
        </div>
        {shape === 'polygon' && (
          <div className="space-y-2 rounded-md border border-line p-2">
            <p className="text-xs text-muted">
              {t('maskEditor.clickTheCornersOfThe', { MAX_POINTS, draft: draft.length })}
            </p>
            <div className="flex flex-wrap gap-2">
              <Button size="sm" variant="primary" icon={<Check className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : full ? t('maskEditor.mAXMASKSMasksAtMost', { MAX_MASKS }) : draftOk ? null : t('maskEditor.atLeast3PointsNot')} onClick={closeDraft}>
                {t('maskEditor.finish')}
              </Button>
              <Button size="sm" icon={<Undo2 className="size-3.5" />} disabledReason={draft.length ? null : t('maskEditor.noPointToRemove')} onClick={() => setDraft(draft.slice(0, -1))}>
                {t('maskEditor.lastPoint')}
              </Button>
            </div>
          </div>
        )}
        {masks.length === 0 ? (
          <p className="text-xs text-muted">{t('maskEditor.noMaskDrawOnThe')}</p>
        ) : (
          masks.map((m, i) => (
            <div key={i} className="flex items-center gap-2">
              <input
                className="h-8 min-w-0 flex-1 rounded-md border border-line bg-bg-2 px-2 text-sm disabled:opacity-60"
                value={m.name}
                maxLength={64}
                disabled={disabled}
                aria-label={t('maskEditor.maskName')}
                onChange={(e) => onChange(masks.map((x, k) => (k === i ? { ...x, name: e.target.value } : x)))}
              />
              <Button size="sm" icon={<Trash className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : null} aria-label={t('maskEditor.deleteName', { name: m.name })} onClick={() => onChange(masks.filter((_, k) => k !== i))} />
            </div>
          ))
        )}
        <p className="text-xs text-muted">
          {t('maskEditor.dragAnOrangePointTo')}
        </p>
      </div>
    </div>
  )
}
