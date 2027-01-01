import { useData } from '../data/DataContext'
import { useLiveState } from '../state/liveStore'
import type { EventQuery } from '../data/source'
import type { NvrEvent } from '../types/api'
import { useAsync, type AsyncState } from './useAsync'

/** Events matching `query`; `error` is an UnavailableError while the backend has none. */
export function useEvents(query: EventQuery): AsyncState<NvrEvent[]> {
  const { source } = useData()
  // Refetch when the server announces an event change.
  const version = useLiveState(source.store, (s) => s.eventsVersion)
  return useAsync(() => source.events(query), [source, query.camera, query.fromMs, query.toMs, query.kinds?.join(','), query.zones?.join(','), query.plate, query.person, version])
}

