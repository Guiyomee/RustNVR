import { BarChart3, Eye, LayoutGrid, List, SquareCheck, Trash2, UserPen } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { describeError, UnavailableError } from '../api/client'
import { ActivityStats } from '../components/events/ActivityStats'
import { EVENT_KIND_LABEL, EventCard, EventRow, JourneyCard, JourneyRow, groupJourneys, journeyPlaybackUrl, type EventItem } from '../components/events/EventCard'
import { Button } from '../components/ui/Button'
import { Card, PageHeader } from '../components/ui/Card'
import { EmptyState, ErrorState, LoadingState, Unavailable } from '../components/ui/States'
import { Segmented } from '../components/ui/Tabs'
import { useCapability, useIsDemo, useLive } from '../data/DataContext'
import { correctEventPerson, deleteEvent, deleteEvents, describeEvent, getAi, getMotion, getPeople } from '../api/endpoints'
import { useAuth, useIsViewer, useReadOnly } from '../auth/AuthGate'
import { ConfirmDialog, Modal } from '../components/ui/Modal'
import { DeleteEventsDialog, type DeletePeriod } from '../components/events/DeleteEventsDialog'
import { formatTime } from '../lib/format'
import { useAsync } from '../hooks/useAsync'
import { useEvents } from '../hooks/useEvents'
import { useNow, useStoredFlag, useStoredValue } from '../hooks/useUi'
import { navigate } from '../lib/router'
import type { EventKind, NvrEvent } from '../types/api'
import { t } from '../lib/i18n'

const PERIODS = [
  { value: 1, label: '1 h' },
  { value: 6, label: '6 h' },
  { value: 24, label: '24 h' },
  { value: 168, label: t('events.t7D') },
  { value: 720, label: t('events.t30D') },
] as const
type PeriodHours = (typeof PERIODS)[number]['value']
const PAGE = 60
/** Most events deleted at once from a selection (`ids` of `POST /events/delete`). */
const MAX_SELECTED = 1000

const KINDS: { kind: EventKind; needsAi: boolean }[] = [
  { kind: 'motion', needsAi: false },
  { kind: 'person', needsAi: true },
  { kind: 'vehicle', needsAi: true },
  { kind: 'animal', needsAi: true },
]

/** A plate as events keep it: letters and digits only, in capitals (`AB123CD`). */
function plateKey(plate: string): string {
  return plate.toUpperCase().replace(/[^A-Z0-9]/g, '')
}

export function EventsPage() {
  const cameras = useLive((s) => s.cameras)
  const ai = useCapability('ai')
  const now = useNow(60_000)
  // Camera, period and types are kept for the next visit.
  const [storedCamera, setCamera] = useStoredValue('rustnvr.events.camera', '', (v) => (typeof v === 'string' ? v : null))
  const [hours, setHours] = useStoredValue<PeriodHours>('rustnvr.events.hours', 24, (v) => PERIODS.find((p) => p.value === v)?.value ?? null)
  const [storedKinds, setStoredKinds] = useStoredValue<EventKind[]>('rustnvr.events.kinds', ['motion'], (v) =>
    Array.isArray(v) && v.length > 0 && v.every((k) => KINDS.some((x) => x.kind === k)) ? (v as EventKind[]) : null,
  )
  // A camera removed since the last visit: all cameras.
  const camera = storedCamera && cameras.length > 0 && !cameras.some((c) => c.id === storedCamera) ? '' : storedCamera
  // Without AI (turned off since), only the types that need none.
  const kinds = useMemo(() => {
    if (ai !== false) return storedKinds
    const plain = storedKinds.filter((k) => !KINDS.find((x) => x.kind === k)?.needsAi)
    return plain.length > 0 ? plain : (['motion'] as EventKind[])
  }, [ai, storedKinds])
  const [listView, setListView] = useStoredFlag('rustnvr.events.list', false)
  const [showStats, setShowStats] = useStoredFlag('rustnvr.events.stats', true)
  const demo = useIsDemo()
  const [limit, setLimit] = useState(PAGE)
  const [zone, setZone] = useState('')
  // Plate searched, sent once typing stops.
  const [plateInput, setPlateInput] = useState('')
  const [plate, setPlate] = useState('')
  useEffect(() => {
    const id = setTimeout(() => (setPlate(plateKey(plateInput)), setLimit(PAGE)), 400)
    return () => clearTimeout(id)
  }, [plateInput])
  // Plates known by their owner (`ai.known_plates`), to pick one by its
  // name instead of typing it: the search is the same, on the plate.
  // The vision model being ready offers « Décrire » on each event.
  // Both are for administrators, as the settings they come from.
  const viewer = useIsViewer()
  const aiView = useAsync(() => (ai && !demo && !viewer ? getAi().catch(() => null) : Promise.resolve(null)), [ai, demo, viewer])
  const knownList = useMemo(() => (aiView.data?.settings.plates ? (aiView.data.settings.known_plates ?? []) : []), [aiView.data])
  const visionReady = aiView.data?.vision_active === true
  const knownPlates = useMemo(() => {
    const list = knownList.map((k) => ({ name: k.name, plate: plateKey(k.plate), shown: k.plate }))
    return list.sort((a, b) => a.name.localeCompare(b.name) || a.plate.localeCompare(b.plate))
  }, [knownList])
  const knownPlate = knownPlates.some((k) => k.plate === plateKey(plateInput)) ? plateKey(plateInput) : ''
  // Zones of the chosen camera, to search its events by zone.
  const motion = useAsync(() => (camera && !demo ? getMotion(camera).catch(() => null) : Promise.resolve(null)), [camera, demo])
  const zoneNames = motion.data?.zones.map((z) => z.name) ?? []
  // Enrolled people, to filter events by « who » (live face recognition).
  const peopleView = useAsync(() => (demo ? Promise.resolve([]) : getPeople().catch(() => [])), [demo])
  const peopleNames = useMemo(() => Array.from(new Set((peopleView.data ?? []).map((p) => p.name))).sort((a, b) => a.localeCompare(b)), [peopleView.data])
  const [person, setPerson] = useState('')
  const query = useMemo(() => ({ camera: camera || null, fromMs: now - hours * 3_600_000, toMs: now, kinds, zones: zone ? [zone] : null, plate: plate || null, person: person || null }), [camera, hours, kinds, now, zone, plate, person])
  const events = useEvents(query)
  const { user } = useAuth()
  const readOnly = useReadOnly()
  const admin = !readOnly && !demo && (!user || user.role === 'admin')
  const [toDelete, setToDelete] = useState<NvrEvent | null>(null)
  const [deleteError, setDeleteError] = useState<string | null>(null)
  // The event the vision model is describing.
  const [describing, setDescribing] = useState<string | null>(null)
  // Correcting the recognized person of an event (administrators).
  const [toCorrect, setToCorrect] = useState<NvrEvent | null>(null)
  const [correctError, setCorrectError] = useState<string | null>(null)
  const correctPerson = async (e: NvrEvent, newPerson: string | null) => {
    setCorrectError(null)
    try {
      await correctEventPerson(e.id, newPerson)
      setToCorrect(null)
      events.reload()
    } catch (err) {
      setCorrectError(describeError(err))
    }
  }
  // Deleting many events at once, in a dialog opened with the page's filters.
  const [bulkOpen, setBulkOpen] = useState(false)
  const [bulkDone, setBulkDone] = useState<number | null>(null)
  const bulkInitial = useMemo(() => {
    const period: DeletePeriod = ({ 1: 'h1', 6: 'h6', 24: 'h24', 168: 'd7', 720: 'd30' } as const)[hours]
    const objects = kinds.includes('motion') ? [] : kinds.filter((k): k is 'person' | 'vehicle' | 'animal' => k === 'person' || k === 'vehicle' || k === 'animal')
    return { camera, period, objects, zone }
  }, [camera, hours, kinds, zone])
  // Events ticked one by one, then deleted together.
  const [selecting, setSelecting] = useState(false)
  const [selected, setSelected] = useState<Set<string>>(() => new Set())
  const [confirmSelected, setConfirmSelected] = useState(false)
  const [selectedBusy, setSelectedBusy] = useState(false)
  // Other filters: another list, another selection (not on the minute tick).
  useEffect(() => setSelected(new Set()), [camera, hours, kinds, zone, plate])
  /** Ticks `ids`, or unticks them when they all are. */
  const toggle = (ids: string[]) =>
    setSelected((s) => {
      const next = new Set(s)
      if (ids.every((id) => s.has(id))) for (const id of ids) next.delete(id)
      else for (const id of ids) next.add(id)
      return next
    })
  const stopSelecting = () => (setSelecting(false), setSelected(new Set()))
  const removeSelected = async () => {
    setConfirmSelected(false)
    setDeleteError(null)
    setSelectedBusy(true)
    try {
      const r = await deleteEvents({ camera: null, from_ms: null, to_ms: null, kind: null, objects: null, zones: null, keep_recognized: false, ids: [...selected] })
      setBulkDone(r.deleted)
      stopSelecting()
      events.reload()
    } catch (err) {
      setDeleteError(describeError(err))
    } finally {
      setSelectedBusy(false)
    }
  }
  const removeEvent = async (e: NvrEvent) => {
    setToDelete(null)
    setDeleteError(null)
    try {
      await deleteEvent(e.id, false)
      events.reload()
    } catch (err) {
      setDeleteError(describeError(err))
    }
  }
  const describe = async (e: NvrEvent) => {
    setDeleteError(null)
    setDescribing(e.id)
    try {
      await describeEvent(e.id)
      events.reload()
    } catch (err) {
      setDeleteError(describeError(err))
    } finally {
      setDescribing(null)
    }
  }
  /** « Décrire » with the vision model (administrators, model ready). */
  const describeButton = (e: NvrEvent, className: string) =>
    admin && visionReady && !selecting && (
      <button
        type="button"
        disabled={describing !== null}
        aria-label={t('events.describeTheEvent', { start_ms: formatTime(e.start_ms) })}
        title={describing === e.id ? t('events.describing') : e.description ? t('events.describeAgain') : t('events.describeWithTheVisionModel')}
        onClick={() => void describe(e)}
        className={`z-10 flex size-8 items-center justify-center rounded-md bg-black/60 text-white transition-opacity hover:bg-accent focus-visible:opacity-100 disabled:cursor-wait ${describing === e.id ? 'animate-pulse opacity-100' : 'opacity-0 group-hover:opacity-100'} ${className}`}
      >
        <Eye className="size-4" aria-hidden />
      </button>
    )
  /** « Corriger le visage » on an event with a recognized person (administrators). */
  const correctButton = (e: NvrEvent, className: string) =>
    admin && !selecting && e.person && (
      <button
        type="button"
        aria-label={t('events.correctThePerson', { name: e.person })}
        title={t('events.correctThePerson', { name: e.person })}
        onClick={() => (setCorrectError(null), setToCorrect(e))}
        className={`z-10 flex size-8 items-center justify-center rounded-md bg-black/60 text-white opacity-0 transition-opacity hover:bg-accent focus-visible:opacity-100 group-hover:opacity-100 ${className}`}
      >
        <UserPen className="size-4" aria-hidden />
      </button>
    )
  /** The trash of an event (administrators; not while it is going on). */
  const trash = (e: NvrEvent, className: string) =>
    admin && !selecting && (
      <button
        type="button"
        disabled={e.end_ms === null}
        aria-label={t('events.deleteTheEventOfStart', { start_ms: formatTime(e.start_ms) })}
        title={e.end_ms === null ? t('events.eventStillGoingOnWait') : t('events.deleteThisEventTheVideo')}
        onClick={() => setToDelete(e)}
        className={`z-10 flex size-8 items-center justify-center rounded-md bg-black/60 text-white opacity-0 transition-opacity group-hover:opacity-100 hover:bg-err focus-visible:opacity-100 disabled:cursor-not-allowed disabled:hover:bg-black/60 ${className}`}
      >
        <Trash2 className="size-4" aria-hidden />
      </button>
    )
  const names = useMemo(() => new Map(cameras.map((c) => [c.id, c.name])), [cameras])
  const open = (cam: string, t: number) => navigate(`/playback?camera=${encodeURIComponent(cam)}&t=${t}`)

  if (events.error instanceof UnavailableError) {
    return (
      <>
        <PageHeader title={t('common.events')} description={t('events.detectedMotionAIIsOptional')} />
        <Card>
          <Unavailable title={t('events.noEventAvailable')} route="GET /api/v1/events">
            {t('events.thisServerDoesNotRecord')}
          </Unavailable>
        </Card>
      </>
    )
  }

  const list = events.data ?? []
  // The events of a journey together, when every camera is shown.
  const items: EventItem[] = camera ? list.map((event) => ({ kind: 'event', event })) : groupJourneys(list)
  const name = (id: string) => names.get(id) ?? id
  const shown = items.slice(0, limit)
  /** The finished events of an item: those that can be ticked. */
  const finished = (i: EventItem) => (i.kind === 'journey' ? i.events : [i.event]).filter((e) => e.end_ms !== null).map((e) => e.id)
  const isTicked = (ids: string[]) => ids.length > 0 && ids.every((id) => selected.has(id))
  /** Click on an item: opens it, or ticks it while selecting. */
  const onItem = (i: EventItem, go: () => void) => () => {
    if (!selecting) return go()
    const ids = finished(i)
    if (ids.length > 0) toggle(ids)
  }
  /** The tick box of an item while selecting. */
  const tick = (i: EventItem, className: string) => {
    if (!selecting) return null
    const ids = finished(i)
    const start = i.kind === 'journey' ? (i.events[0]?.start_ms ?? 0) : i.event.start_ms
    return (
      <input
        type="checkbox"
        className={`absolute z-10 size-5 accent-accent ${className}`}
        checked={isTicked(ids)}
        disabled={ids.length === 0}
        title={ids.length === 0 ? t('events.eventStillGoingOnWait') : undefined}
        aria-label={t('events.selectTheEventOf', { start: formatTime(start) })}
        onChange={() => toggle(ids)}
      />
    )
  }
  const ring = (i: EventItem) => (selecting && isTicked(finished(i)) ? 'rounded-[var(--radius-card)] ring-2 ring-accent' : '')
  return (
    <>
      <PageHeader
        title={t('common.events')}
        description={t('events.detectedMotionAIIsOptional')}
        actions={
          <div className="flex flex-wrap items-center gap-2">
          {!demo && (
            <Button size="sm" variant={showStats ? 'primary' : 'secondary'} icon={<BarChart3 className="size-3.5" />} onClick={() => setShowStats(!showStats)} aria-pressed={showStats}>
              {t('events.activity')}
            </Button>
          )}
          <div className="flex rounded-md border border-line bg-bg-2 p-0.5">
            <Button size="sm" variant={listView ? 'ghost' : 'primary'} icon={<LayoutGrid className="size-3.5" />} onClick={() => setListView(false)} aria-pressed={!listView}>
              {t('events.grid')}
            </Button>
            <Button size="sm" variant={listView ? 'primary' : 'ghost'} icon={<List className="size-3.5" />} onClick={() => setListView(true)} aria-pressed={listView}>
              {t('events.list')}
            </Button>
          </div>
          </div>
        }
      />
      {showStats && !demo && <ActivityStats names={(id) => names.get(id) ?? id} />}
      <Card className="mb-4 flex flex-wrap items-center gap-4 p-3">
        <label className="flex items-center gap-2 text-sm">
          <span className="text-muted">{t('common.camera')}</span>
          <select className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm" value={camera} onChange={(e) => (setCamera(e.target.value), setZone(''), setLimit(PAGE))}>
            <option value="">{t('common.all')}</option>
            {cameras.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </label>
        {zoneNames.length > 0 && (
          <label className="flex items-center gap-2 text-sm">
            <span className="text-muted">{t('events.zone')}</span>
            <select className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm" value={zone} onChange={(e) => (setZone(e.target.value), setLimit(PAGE))}>
              <option value="">{t('common.all')}</option>
              {zoneNames.map((z) => (
                <option key={z} value={z}>
                  {z}
                </option>
              ))}
            </select>
          </label>
        )}
        {ai && (
          <label className="flex items-center gap-2 text-sm">
            <span className="text-muted">{t('events.plate')}</span>
            <input
              className="h-8 w-32 rounded-md border border-line bg-bg-2 px-2 text-sm uppercase"
              value={plateInput}
              placeholder="AB-123"
              maxLength={16}
              aria-label={t('events.searchAPlate')}
              onChange={(e) => setPlateInput(e.target.value)}
            />
          </label>
        )}
        {ai && knownPlates.length > 0 && (
          <label className="flex items-center gap-2 text-sm">
            <span className="text-muted">{t('events.knownPlate')}</span>
            <select className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm" value={knownPlate} onChange={(e) => setPlateInput(e.target.value)}>
              <option value="">{t('common.all')}</option>
              {knownPlates.map((k) => (
                <option key={k.plate} value={k.plate}>
                  {knownPlates.some((o) => o.name === k.name && o.plate !== k.plate) ? `${k.name} (${k.shown})` : k.name}
                </option>
              ))}
            </select>
          </label>
        )}
        {peopleNames.length > 0 && (
          <label className="flex items-center gap-2 text-sm">
            <span className="text-muted">{t('events.person')}</span>
            <select className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm" value={person} onChange={(e) => (setPerson(e.target.value), setLimit(PAGE))}>
              <option value="">{t('common.all')}</option>
              {peopleNames.map((name) => (
                <option key={name} value={name}>
                  {name}
                </option>
              ))}
            </select>
          </label>
        )}
        <div className="flex flex-wrap items-center gap-2 text-sm">
          <span className="text-muted">{t('common.period')}</span>
          <Segmented label={t('common.period')} options={[...PERIODS]} value={hours} onChange={(h) => (setHours(h), setLimit(PAGE))} />
        </div>
        <fieldset className="flex flex-wrap items-center gap-3 text-sm">
          <legend className="sr-only">{t('events.eventType')}</legend>
          <span className="text-muted">{t('common.type')}</span>
          {KINDS.map(({ kind, needsAi }) => {
            const disabled = needsAi && !ai
            return (
              <label key={kind} className={`flex items-center gap-1.5 ${disabled ? 'opacity-45' : ''}`} title={disabled ? t('events.needsAnAIProviderOff') : undefined}>
                <input
                  type="checkbox"
                  className="size-4 accent-accent"
                  disabled={disabled}
                  checked={kinds.includes(kind)}
                  onChange={(e) => setStoredKinds(e.target.checked ? [...kinds, kind] : kinds.filter((x) => x !== kind))}
                />
                {EVENT_KIND_LABEL[kind]}
              </label>
            )
          })}
        </fieldset>
        <span className="ml-auto text-xs text-muted tabular">{events.data ? t('events.listEventS', { list: list.length }) : ''}</span>
        {admin && (
          <Button size="sm" variant={selecting ? 'primary' : 'secondary'} icon={<SquareCheck className="size-3.5" />} aria-pressed={selecting} onClick={() => (selecting ? stopSelecting() : (setBulkDone(null), setSelecting(true)))}>
            {t('events.select')}
          </Button>
        )}
        {admin && (
          <Button size="sm" variant="danger" icon={<Trash2 className="size-3.5" />} onClick={() => (setBulkDone(null), setBulkOpen(true))}>
            {t('events.deleteEvents')}
          </Button>
        )}
      </Card>
      {selecting && (
        <Card className="mb-4 flex flex-wrap items-center gap-3 p-3 text-sm">
          <span className="tabular font-medium">{t('events.selectedCount', { count: selected.size })}</span>
          <span className="text-xs text-muted">{t('events.clickTheEventsToTick')}</span>
          <Button size="sm" onClick={() => setSelected(new Set([...selected, ...shown.flatMap(finished)]))}>
            {t('events.selectAllShown')}
          </Button>
          <Button size="sm" variant="ghost" disabledReason={selected.size === 0 ? t('events.nothingSelected') : null} onClick={() => setSelected(new Set())}>
            {t('events.clearSelection')}
          </Button>
          <span className="ml-auto" />
          <Button
            size="sm"
            variant="danger"
            icon={<Trash2 className="size-3.5" />}
            disabledReason={
              selectedBusy
                ? t('deleteEventsDialog.deleting')
                : selected.size === 0
                  ? t('events.tickTheEventsFirst')
                  : selected.size > MAX_SELECTED
                    ? t('events.atMostMaxAtOnce', { max: MAX_SELECTED })
                    : null
            }
            onClick={() => setConfirmSelected(true)}
          >
            {t('events.deleteTheSelection', { count: selected.size })}
          </Button>
          <Button size="sm" variant="ghost" onClick={stopSelecting}>
            {t('common.cancel')}
          </Button>
        </Card>
      )}

      {events.error ? (
        <Card>
          <ErrorState error={events.error} onRetry={events.reload} />
        </Card>
      ) : !events.data ? (
        <LoadingState />
      ) : list.length === 0 ? (
        <Card>
          <EmptyState title={t('events.noEventForTheseFilters')} />
        </Card>
      ) : listView ? (
        <Card>
          <ul className="divide-y divide-line">
            {shown.map((i) =>
              i.kind === 'journey' ? (
                <li key={`j${i.id}`} className={`relative list-none ${selecting ? 'pl-6' : ''}`}>
                  {tick(i, 'top-1/2 left-2 -translate-y-1/2')}
                  <JourneyRow id={i.id} events={i.events} name={name} onClick={onItem(i, () => navigate(journeyPlaybackUrl(i.events)))} />
                </li>
              ) : (
                <li key={i.event.id} className={`group relative list-none ${selecting ? 'pl-6' : ''}`}>
                  {tick(i, 'top-1/2 left-2 -translate-y-1/2')}
                  <EventRow event={i.event} cameraName={name(i.event.camera)} onClick={onItem(i, () => open(i.event.camera, i.event.start_ms))} />
                  {trash(i.event, 'absolute top-1/2 right-3 -translate-y-1/2')}
                  {describeButton(i.event, 'absolute top-1/2 right-12 -translate-y-1/2')}
                  {correctButton(i.event, 'absolute top-1/2 right-[5.25rem] -translate-y-1/2')}
                </li>
              ),
            )}
          </ul>
        </Card>
      ) : (
        <div className="grid grid-cols-1 gap-3 min-[420px]:grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 2xl:grid-cols-6">
          {shown.map((i) =>
            i.kind === 'journey' ? (
              <div key={`j${i.id}`} className={`relative min-w-0 sm:col-span-2 ${ring(i)}`}>
                {tick(i, 'top-2 left-2')}
                <JourneyCard id={i.id} events={i.events} name={name} onClick={onItem(i, () => navigate(journeyPlaybackUrl(i.events)))} />
              </div>
            ) : (
              <div key={i.event.id} className={`group relative min-w-0 ${ring(i)}`}>
                {tick(i, 'top-2 left-2')}
                <EventCard event={i.event} cameraName={name(i.event.camera)} onClick={onItem(i, () => open(i.event.camera, i.event.start_ms))} />
                {trash(i.event, 'absolute top-2 right-2')}
                {describeButton(i.event, 'absolute top-2 right-11')}
                {correctButton(i.event, 'absolute top-2 right-20')}
              </div>
            ),
          )}
        </div>
      )}
      {deleteError && <p className="mt-3 rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{deleteError}</p>}
      {bulkDone !== null && <p className="mt-3 rounded-md border border-line bg-bg-2 px-3 py-2 text-sm">{t('events.bulkDoneEventSDeleted', { bulkDone })}</p>}
      <ConfirmDialog
        open={confirmSelected}
        danger
        title={t('events.deleteTheSelectedEvents')}
        message={t('events.theCountSelectedEventsAndTheir', { count: selected.size })}
        confirmLabel={t('common.delete')}
        onConfirm={() => void removeSelected()}
        onCancel={() => setConfirmSelected(false)}
      />
      <ConfirmDialog
        open={toDelete !== null}
        danger
        title={t('events.deleteThisEvent')}
        message={toDelete ? t('events.theEventOfStartMs', { start_ms: formatTime(toDelete.start_ms) }) : ''}
        confirmLabel={t('common.delete')}
        onConfirm={() => toDelete && void removeEvent(toDelete)}
        onCancel={() => setToDelete(null)}
      />
      <Modal open={toCorrect !== null} title={t('events.correctThePersonTitle')} onClose={() => setToCorrect(null)}>
        {toCorrect && (
          <div className="flex flex-col gap-4 text-sm">
            <p className="text-muted">{t('events.recognizedAs', { name: toCorrect.person ?? '' })}</p>
            {correctError && <p className="text-danger">{correctError}</p>}
            <label className="flex flex-col gap-1">
              <span className="text-muted">{t('events.setToAnotherPerson')}</span>
              <select
                className="h-9 rounded-md border border-line bg-bg-2 px-2"
                defaultValue=""
                onChange={(e) => e.target.value && void correctPerson(toCorrect, e.target.value)}
              >
                <option value="" disabled>
                  {t('events.chooseAPerson')}
                </option>
                {peopleNames
                  .filter((n) => n !== toCorrect.person)
                  .map((n) => (
                    <option key={n} value={n}>
                      {n}
                    </option>
                  ))}
              </select>
            </label>
            <div className="flex flex-wrap items-center gap-2">
              <Button variant="secondary" onClick={() => void correctPerson(toCorrect, null)}>
                {t('events.clearThePerson')}
              </Button>
              <Button variant="ghost" onClick={() => setToCorrect(null)}>
                {t('common.cancel')}
              </Button>
            </div>
            <p className="text-xs text-muted">{t('events.toLearnThisFace')}</p>
          </div>
        )}
      </Modal>
      {admin && (
        <DeleteEventsDialog
          open={bulkOpen}
          initial={bulkInitial}
          cameras={cameras}
          ai={Boolean(ai)}
          onClose={() => setBulkOpen(false)}
          onDeleted={(r) => {
            setBulkOpen(false)
            setBulkDone(r.deleted)
            events.reload()
          }}
        />
      )}
      {items.length > limit && (
        <div className="mt-4 flex justify-center">
          <Button onClick={() => setLimit((l) => l + PAGE)}>{t('events.showMore')}{items.length - limit}{t('events.left')}</Button>
        </div>
      )}
    </>
  )
}
