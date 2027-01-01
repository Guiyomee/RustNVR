// The interface's only entry point to data. Two implementations exist and are
// never mixed: `liveSource` (the real RustNVR API) and `demo/demoSource`
// (clearly labeled fictitious data). Switching mode re-creates the source and
// remounts the application.

import type { Camera, Capabilities, NvrEvent, Recording, Storage, EventKind } from '../types/api'
import type { LiveStore } from '../state/liveStore'

export type DataMode = 'live' | 'demo'

export interface EventQuery {
  camera: string | null
  fromMs: number
  toMs: number
  kinds: EventKind[] | null
  /** Only events in one of these zones (motion zones, or the zone of a recognized object); null: all. */
  zones?: string[] | null
  /** Only events with a plate read containing this text (letters and digits); null: all. */
  plate?: string | null
  /** Only events labelled with this recognized person (exact name); null: all. */
  person?: string | null
}

/** Sum of the bit rates known; null without any. */
export function totalKbps(cameras: Camera[]): number | null {
  const rates = cameras.map((c) => c.bitrate_kbps).filter((v) => v !== null)
  return rates.length > 0 ? rates.reduce((a, b) => a + b, 0) : null
}

export interface DataSource {
  readonly mode: DataMode
  readonly store: LiveStore
  /** Starts live updates; returns a function stopping them. */
  start(): () => void
  capabilities(): Promise<Capabilities>
  /** Bit rate received from the cameras now, main streams together (kbit/s); null while none is known. */
  receivedKbps(): Promise<number | null>
  recordings(camera: string, fromMs: number, toMs: number, signal?: AbortSignal): Promise<Recording[]>
  storage(): Promise<Storage>
  /** Rejects with UnavailableError while the backend has no events. */
  events(query: EventQuery): Promise<NvrEvent[]>
}
