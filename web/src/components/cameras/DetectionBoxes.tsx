import { objectLabel } from '../../lib/objects'
import type { DetectedObject } from '../../types/api'
import { t } from '../../lib/i18n'

/**
 * Boxes the AI found on the current picture, drawn as an overlay over a
 * detection editor (zones, lines, masks). Coordinates are fractions of the
 * picture (0..1), like the editors. The layer never takes pointer events, so
 * editing underneath is not blocked. An object the filters would drop (`kept`
 * false) is drawn faintly, so one can see why nothing is reported.
 */
export function DetectionBoxes({ objects }: { objects: (DetectedObject & { kept?: boolean })[] }) {
  const boxes = objects.filter((o) => o.bbox)
  if (boxes.length === 0) return null
  return (
    <div className="pointer-events-none absolute inset-0" aria-hidden>
      {boxes.map((o, i) => {
        const [x0, y0, x1, y1] = o.bbox as [number, number, number, number]
        const dropped = o.kept === false
        return (
          <div
            key={i}
            className={`absolute rounded-sm border ${dropped ? 'border-dashed border-muted/70' : 'border-accent'}`}
            style={{ left: `${x0 * 100}%`, top: `${y0 * 100}%`, width: `${(x1 - x0) * 100}%`, height: `${(y1 - y0) * 100}%` }}
          >
            <span
              className={`absolute left-0 top-0 max-w-full -translate-y-full truncate rounded-t px-1 text-[10px] leading-tight ${dropped ? 'bg-muted/80 text-bg' : 'bg-accent text-on-accent'}`}
            >
              {objectLabel(o.label)} {Math.round(o.score * 100)}%
            </span>
          </div>
        )
      })}
      <span className="absolute bottom-1 right-1 rounded bg-bg/80 px-1.5 py-0.5 text-[10px] text-muted">{t('detectionBoxes.aiView')}</span>
    </div>
  )
}
