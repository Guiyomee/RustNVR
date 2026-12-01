import { Bike, Bird, Car, Cat, Dog, PawPrint, PersonStanding, Truck, type LucideIcon } from 'lucide-react'
import { useLive } from '../../data/DataContext'
import { objectLabel } from '../../lib/objects'
import { t } from '../../lib/i18n'

/** The pictogram of a recognized object, by its label. */
const ICONS: Record<string, LucideIcon> = {
  person: PersonStanding,
  car: Car,
  truck: Truck,
  bus: Truck,
  motorcycle: Bike,
  bicycle: Bike,
  dog: Dog,
  cat: Cat,
  bird: Bird,
  horse: PawPrint,
  sheep: PawPrint,
  cow: PawPrint,
}

/**
 * What the AI recognizes on `camera` during the motion in progress: a small
 * pictogram per kind of object (person, car, dog, cat…), next to « REC ».
 * From the live events; nothing once the motion has ended.
 */
export function SeenObjects({ camera, overlay = false }: { camera: string; overlay?: boolean }) {
  const ongoing = useLive((s) => s.recentEvents.find((e) => e.camera === camera && e.end_ms === null))
  const labels = [...new Set((ongoing?.objects ?? []).map((o) => o.label))].filter((l) => ICONS[l])
  if (labels.length === 0) return null
  const names = labels.map(objectLabel).join(', ')
  return (
    <span
      className={`inline-flex items-center gap-0.5 rounded px-1 py-0.5 ${overlay ? 'bg-black/60 text-white' : 'bg-accent/15 text-accent'}`}
      title={t(`Reconnu en ce moment : ${names}`, `Recognized right now: ${names}`)}
      aria-label={t(`Reconnu en ce moment : ${names}`, `Recognized right now: ${names}`)}
    >
      {labels.map((l) => {
        const Icon = ICONS[l]
        return Icon ? <Icon key={l} className="size-3.5" aria-hidden /> : null
      })}
    </span>
  )
}
