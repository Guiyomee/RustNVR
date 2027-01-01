import { Check, Download, ScanFace, SlidersHorizontal, Trash2, UserPlus } from 'lucide-react'
import { useMemo, useState } from 'react'
import { describeError } from '../api/client'
import { captureUrl, deleteFace, deletePerson, downloadAiModel, enrollFaces, faceThumbUrl, getAi, getPeople, getPersonFaces, renamePerson, scanFaces } from '../api/endpoints'
import { useIsViewer } from '../auth/AuthGate'
import { Button } from '../components/ui/Button'
import { Card, PageHeader } from '../components/ui/Card'
import { ConfirmDialog } from '../components/ui/Modal'
import { EmptyState, ErrorState, LoadingState } from '../components/ui/States'
import { useIsDemo, useLive } from '../data/DataContext'
import { useAsync } from '../hooks/useAsync'
import { formatBytes, formatDateTime } from '../lib/format'
import { t } from '../lib/i18n'
import { Link } from '../lib/router'
import type { AiModel, Person, PersonFace, ScannedFace } from '../types/api'

/** A face cut out of its kept picture: the box fills the tile. */
function FaceThumb({ face, size = 'h-full w-full' }: { face: ScannedFace; size?: string }) {
  const [x0, y0, x1, y1] = face.bbox
  // A little margin around the box so the whole face shows, not a tight crop.
  const margin = 0.25
  const bw = Math.max(x1 - x0, 0.02)
  const bh = Math.max(y1 - y0, 0.02)
  const cx0 = Math.max(x0 - bw * margin, 0)
  const cy0 = Math.max(y0 - bh * margin, 0)
  const cx1 = Math.min(x1 + bw * margin, 1)
  const cy1 = Math.min(y1 + bh * margin, 1)
  const w = Math.max(cx1 - cx0, 0.02)
  const h = Math.max(cy1 - cy0, 0.02)
  // The picture is scaled so the crop window fills the tile, then shifted so the
  // crop's top-left sits at the tile's top-left. Sizes and offsets are both
  // expressed as a percentage of the tile (the positioned parent), so left/top
  // and width/height share one reference — unlike a percentage `transform`,
  // which would be relative to the enlarged image instead.
  const scaleX = 1 / w
  const scaleY = 1 / h
  return (
    <div className={`relative overflow-hidden bg-bg-2 ${size}`}>
      <img
        src={captureUrl(face.camera, face.day, face.file)}
        alt=""
        loading="lazy"
        decoding="async"
        className="absolute max-w-none"
        style={{
          width: `${scaleX * 100}%`,
          height: `${scaleY * 100}%`,
          left: `${-cx0 * scaleX * 100}%`,
          top: `${-cy0 * scaleY * 100}%`,
        }}
      />
    </div>
  )
}

/** A found face, flattened out of its group, with the grid's own state. */
interface FaceItem {
  face: ScannedFace
  /** Stable key for selection, independent of sort order. */
  key: string
  /** Set once assigned: the person's name and the created reference-face id. */
  assigned?: { name: string; faceId: number | null }
}

/** One face tile in the flat grid: tickable, or marked once assigned. */
function FaceTile({ item, selected, onToggle, onUndo }: { item: FaceItem; selected: boolean; onToggle: () => void; onUndo: () => void }) {
  const a = item.assigned
  return (
    <li className="relative" title={formatDateTime(item.face.at_ms)}>
      <button
        type="button"
        className={`relative block aspect-square w-full overflow-hidden rounded ring-2 ${a ? 'ring-ok/60' : selected ? 'ring-accent' : 'ring-transparent hover:ring-line'}`}
        aria-pressed={selected}
        onClick={onToggle}
      >
        <FaceThumb face={item.face} />
        {selected && !a && <Check className="absolute top-0.5 right-0.5 size-4 rounded bg-accent text-white" />}
        {a && <span className="absolute inset-x-0 bottom-0 truncate bg-ok/80 px-1 py-0.5 text-center text-[10px] font-medium text-white">{a.name}</span>}
      </button>
      {a && (
        <button type="button" title={t('faces.undoAssignment')} className="absolute top-0.5 right-0.5 rounded bg-black/60 p-0.5 text-white hover:bg-err" onClick={onUndo}>
          <Trash2 className="size-3.5" />
        </button>
      )}
    </li>
  )
}

/** The bar fixed at the bottom while faces are selected: pick a person
 * (new or existing) and assign the selection. */
function AssignBar({ count, people, busy, onAssign, onClear }: { count: number; people: Person[]; busy: boolean; onAssign: (target: { name: string } | { person: number }) => void; onClear: () => void }) {
  const [mode, setMode] = useState<'new' | 'existing'>('new')
  const [name, setName] = useState('')
  const [person, setPerson] = useState<number | ''>('')
  const reason = busy ? t('faces.saving') : mode === 'new' ? (!name.trim() ? t('faces.nameFirst') : null) : person === '' ? t('faces.choosePerson') : null
  const assign = () => {
    if (reason) return
    onAssign(mode === 'new' ? { name: name.trim() } : { person: person as number })
    setName('')
    setPerson('')
  }
  return (
    <div className="sticky bottom-0 z-10 -mx-1 mt-2 flex flex-wrap items-center gap-2 rounded-t-lg border border-line bg-bg-1/95 px-3 py-2 shadow-lg backdrop-blur">
      <span className="text-sm font-medium">{t('faces.selectedCount', { count })}</span>
      <div className="flex gap-1 text-xs">
        <button type="button" className={`rounded-md border px-2 py-1 ${mode === 'new' ? 'border-accent text-accent' : 'border-line text-muted'}`} onClick={() => setMode('new')}>
          {t('faces.newPerson')}
        </button>
        <button type="button" className={`rounded-md border px-2 py-1 ${mode === 'existing' ? 'border-accent text-accent' : 'border-line text-muted'}`} disabled={people.length === 0} onClick={() => setMode('existing')}>
          {t('faces.existingPerson')}
        </button>
      </div>
      {mode === 'new' ? (
        <input className="h-8 min-w-40 flex-1 rounded-md border border-line bg-bg-2 px-2 text-sm" value={name} placeholder={t('faces.nameThisPerson')} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') assign() }} />
      ) : (
        <select className="h-8 min-w-40 flex-1 rounded-md border border-line bg-bg-2 px-2 text-sm" value={person} onChange={(e) => setPerson(e.target.value === '' ? '' : Number(e.target.value))}>
          <option value="">{t('faces.choosePerson')}</option>
          {people.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
        </select>
      )}
      <Button size="sm" variant="primary" icon={<UserPlus className="size-4" />} disabledReason={reason} onClick={assign}>
        {mode === 'existing' ? t('faces.addToPerson') : t('faces.savePerson')}
      </Button>
      <Button size="sm" variant="ghost" onClick={onClear}>{t('faces.clearSelection')}</Button>
    </div>
  )
}

/** The reference faces of one person: each can be looked at and removed. */
function PersonFaces({ person, nameOf, onChanged }: { person: Person; nameOf: (id: string) => string; onChanged: () => void }) {
  const [refresh, setRefresh] = useState(0)
  const faces = useAsync(() => getPersonFaces(person.id), [person.id, refresh])
  const [error, setError] = useState<string | null>(null)
  const [toDelete, setToDelete] = useState<PersonFace | null>(null)
  const remove = async (f: PersonFace) => {
    setToDelete(null)
    setError(null)
    try {
      const { thumbnails_left: left } = await deleteFace(f.id)
      if (left > 0) setError(t('faces.thumbnailsLeft', { count: left }))
      setRefresh((n) => n + 1)
      onChanged() // the person's count and thumbnail may change
    } catch (e) {
      setError(describeError(e))
    }
  }
  const list = faces.data ?? []
  return (
    <div className="card space-y-3 p-3">
      <p className="text-sm font-medium">{t('faces.facesOf', { name: person.name })}</p>
      {faces.error ? (
        <ErrorState error={faces.error} onRetry={faces.reload} compact />
      ) : list.length === 0 ? (
        <p className="text-sm text-muted">{t('faces.noFaceForPerson')}</p>
      ) : (
        <ul className="grid grid-cols-3 gap-2 sm:grid-cols-5 md:grid-cols-6 lg:grid-cols-8">
          {list.map((f) => (
            <li key={f.id} className="relative" title={`${nameOf(f.camera)} · ${formatDateTime(f.at_ms)}`}>
              <div className="aspect-square overflow-hidden rounded bg-bg-2">
                <img src={faceThumbUrl(f.thumbnail)} alt="" loading="lazy" className="h-full w-full object-cover" />
              </div>
              <button type="button" title={t('faces.removeFace')} className="absolute top-0.5 right-0.5 rounded bg-black/60 p-0.5 text-white hover:bg-err" onClick={() => setToDelete(f)}>
                <Trash2 className="size-3.5" />
              </button>
            </li>
          ))}
        </ul>
      )}
      {error && <p className="text-sm text-err">{error}</p>}
      <ConfirmDialog
        open={toDelete !== null}
        danger
        title={t('faces.removeFace')}
        message={t('faces.removeFaceHint')}
        confirmLabel={t('common.delete')}
        onConfirm={() => toDelete && void remove(toDelete)}
        onCancel={() => setToDelete(null)}
      />
    </div>
  )
}

/** The enrolled people: their thumbnail, rename, delete, and a panel of their
 * reference faces (each removable). */
function PeopleSection({ refresh, nameOf }: { refresh: number; nameOf: (id: string) => string }) {
  // Own counter too, so removing a face refreshes the counts and thumbnails.
  const [selfRefresh, setSelfRefresh] = useState(0)
  const people = useAsync(() => getPeople(), [refresh, selfRefresh])
  const [error, setError] = useState<string | null>(null)
  const [toDelete, setToDelete] = useState<Person | null>(null)
  const [forgetEvents, setForgetEvents] = useState(true)
  const [open, setOpen] = useState<number | null>(null)
  const rename = async (p: Person) => {
    const next = window.prompt(t('faces.newName'), p.name)?.trim()
    if (!next || next === p.name) return
    setError(null)
    try {
      await renamePerson(p.id, next)
      people.reload()
    } catch (e) {
      setError(describeError(e))
    }
  }
  const remove = async (p: Person) => {
    setToDelete(null)
    setError(null)
    try {
      const { thumbnails_left: left } = await deletePerson(p.id, forgetEvents)
      if (left > 0) setError(t('faces.thumbnailsLeft', { count: left }))
      people.reload()
    } catch (e) {
      setError(describeError(e))
    }
  }
  const list = people.data ?? []
  return (
    <section className="space-y-3">
      <h2 className="text-sm font-semibold text-muted">{t('faces.enrolledPeople')}</h2>
      {people.error ? (
        <ErrorState error={people.error} onRetry={people.reload} compact />
      ) : list.length === 0 ? (
        <p className="text-sm text-muted">{t('faces.noPersonYet')}</p>
      ) : (
        <ul className="grid grid-cols-2 gap-3 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-6">
          {list.map((p) => (
            <li key={p.id} className={`card flex flex-col overflow-hidden ${open === p.id ? 'ring-2 ring-accent' : ''}`}>
              <button type="button" className="aspect-square bg-bg-2" title={t('faces.seeFaces')} onClick={() => setOpen((o) => (o === p.id ? null : p.id))}>
                {p.thumbnail ? <img src={faceThumbUrl(p.thumbnail)} alt="" loading="lazy" className="h-full w-full object-cover" /> : <div className="flex h-full items-center justify-center text-muted"><ScanFace className="size-7" /></div>}
              </button>
              <div className="space-y-1 px-2 py-2">
                <p className="truncate text-sm font-medium" title={p.name}>
                  {p.name}
                </p>
                <p className="text-xs text-muted">{t('faces.countFaces', { count: p.faces })}</p>
                <div className="flex flex-wrap gap-1">
                  <Button size="sm" onClick={() => setOpen((o) => (o === p.id ? null : p.id))}>
                    {open === p.id ? t('faces.hideFaces') : t('faces.seeFaces')}
                  </Button>
                  <Button size="sm" onClick={() => void rename(p)}>
                    {t('faces.rename')}
                  </Button>
                  <Button size="sm" variant="danger" icon={<Trash2 className="size-4" />} onClick={() => { setForgetEvents(true); setToDelete(p) }}>
                    {t('common.delete')}
                  </Button>
                </div>
              </div>
            </li>
          ))}
        </ul>
      )}
      {open !== null && list.find((p) => p.id === open) && (
        <PersonFaces person={list.find((p) => p.id === open)!} nameOf={nameOf} onChanged={() => setSelfRefresh((n) => n + 1)} />
      )}
      {error && <p className="text-sm text-err">{error}</p>}
      <ConfirmDialog
        open={toDelete !== null}
        danger
        title={t('faces.deletePerson')}
        message={
          <div className="space-y-3">
            <p>{t('faces.deletePersonHint')}</p>
            <label className="flex items-start gap-2 text-fg">
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={forgetEvents} onChange={(e) => setForgetEvents(e.target.checked)} />
              {t('faces.forgetEvents')}
            </label>
            <p>{t('faces.backupsKeep')}</p>
          </div>
        }
        confirmLabel={t('common.delete')}
        onConfirm={() => toDelete && void remove(toDelete)}
        onCancel={() => setToDelete(null)}
      />
    </section>
  )
}

/** The models of the face recognition, with their licence, to download. */
function ModelsCard({ models, onReady }: { models: AiModel[]; onReady: () => void }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const missing = models.filter((m) => !m.downloaded)
  const download = async () => {
    setBusy(true)
    setError(null)
    try {
      for (const m of missing) await downloadAiModel(m.id)
      onReady()
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <EmptyState title={t('faces.modelsNeeded')} icon={<Download className="size-7" />}>
        <div className="max-w-xl space-y-3 text-sm text-muted">
          <p>{t('faces.modelsExplain')}</p>
          <ul className="space-y-1">
            {models.map((m) => (
              <li key={m.id} className={m.downloaded ? 'text-ok' : ''}>
                <span className="font-medium text-fg">{m.name}</span> · {formatBytes(m.bytes)} · {m.license}
                {m.downloaded && ` · ${t('faces.alreadyDownloaded')}`}
              </li>
            ))}
          </ul>
          <p className="text-xs">{t('faces.privacyNote')}</p>
          {error && <p className="text-err">{error}</p>}
          <Button variant="primary" icon={<Download className="size-4" />} disabledReason={busy ? t('faces.downloading') : null} onClick={() => void download()}>
            {t('faces.downloadModels')}
          </Button>
        </div>
      </EmptyState>
    </Card>
  )
}

/** The local part of a day for a datetime-local input (no seconds). */
function localInput(ms: number): string {
  const d = new Date(ms - new Date(ms).getTimezoneOffset() * 60_000)
  return d.toISOString().slice(0, 16)
}

/** « Visages »: scan the kept pictures of a period for faces and name the groups. */
export function FacesPage() {
  const demo = useIsDemo()
  const viewer = useIsViewer()
  const cameras = useLive((s) => s.cameras)
  const name = (id: string) => cameras.find((c) => c.id === id)?.name ?? id
  const ai = useAsync(() => (demo || viewer ? Promise.resolve(null) : getAi()), [demo, viewer])
  const faceModels = useMemo(() => ai.data?.face_models ?? [], [ai.data])
  const onnxOn = ai.data?.onnx_available ?? true
  const ready = faceModels.length >= 2 && faceModels.every((m) => m.downloaded)

  const [camera, setCamera] = useState<string>('')
  const now = Date.now()
  const [from, setFrom] = useState(() => localInput(now - 7 * 24 * 60 * 60_000))
  const [to, setTo] = useState(() => localInput(now))
  // Grouping and quality filters, adjustable to suit the cameras' image.
  const [similarity, setSimilarity] = useState(0.363)
  const [minScore, setMinScore] = useState(0.7)
  const [minFace, setMinFace] = useState(0.04)
  const [showTuning, setShowTuning] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  // All found faces flattened out of the groups (the grouping only sets the
  // order, so look-alike faces sit next to each other), plus a scan summary.
  const [items, setItems] = useState<FaceItem[]>([])
  const [summary, setSummary] = useState<{ pictures: number; faces: number; truncated: boolean } | null>(null)
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [assigning, setAssigning] = useState(false)
  const [enrollError, setEnrollError] = useState<string | null>(null)
  const [peopleRefresh, setPeopleRefresh] = useState(0)
  // Enrolled people, for the "add to an existing person" menu.
  const peopleList = useAsync(() => (demo || viewer ? Promise.resolve([] as Person[]) : getPeople()), [demo, viewer, peopleRefresh])

  const header = <PageHeader title={t('faces.title')} description={t('faces.description')} />

  if (demo) {
    return (
      <>
        {header}
        <Card>
          <EmptyState title={t('images.notAvailableInDemoMode')} icon={<ScanFace className="size-7" />} />
        </Card>
      </>
    )
  }
  if (ai.error) return <ErrorState error={ai.error} onRetry={ai.reload} />
  if (ai.loading && !ai.data) return <LoadingState />
  if (!onnxOn) {
    return (
      <>
        {header}
        <Card>
          <EmptyState title={t('faces.unavailable')} icon={<ScanFace className="size-7" />}>
            <p className="max-w-md text-sm text-muted">{t('faces.needsOnnx')}</p>
          </EmptyState>
        </Card>
      </>
    )
  }
  if (!ready) {
    return (
      <>
        {header}
        <ModelsCard models={faceModels} onReady={ai.reload} />
      </>
    )
  }

  const scan = async () => {
    setBusy(true)
    setError(null)
    setItems([])
    setSummary(null)
    setSelected(new Set())
    setEnrollError(null)
    try {
      const r = await scanFaces({
        camera: camera || null,
        from_ms: from ? new Date(from).getTime() : null,
        to_ms: to ? new Date(to).getTime() : null,
        similarity,
        min_score: minScore,
        min_face: minFace,
      })
      // Flatten the groups into one list, keeping their order: look-alike faces
      // stay adjacent, but there are no group boxes to be stuck inside.
      const flat: FaceItem[] = []
      r.groups.forEach((g, gi) => g.faces.forEach((face, fi) => flat.push({ face, key: `${gi}-${fi}-${face.camera}-${face.file}` })))
      setItems(flat)
      setSummary({ pictures: r.pictures, faces: r.faces, truncated: r.truncated })
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  const toggle = (key: string) => setSelected((s) => { const n = new Set(s); n.has(key) ? n.delete(key) : n.add(key); return n })

  // Assign the selected (not-yet-assigned) faces to a new or existing person.
  const assign = async (target: { name: string } | { person: number }) => {
    const chosen = items.filter((it) => selected.has(it.key) && !it.assigned)
    if (chosen.length === 0) return
    setAssigning(true)
    setEnrollError(null)
    try {
      const res = await enrollFaces({ ...target, faces: chosen.map((it) => it.face) })
      // The server returns the created face ids, in request order, but skips
      // faces it could not re-detect, so only `added` ids come back. Pair them
      // with the chosen faces in order; extras (skipped) get no id.
      const name = res.person.name
      const idByKey = new Map<string, number>()
      res.face_ids.forEach((id, i) => { const it = chosen[i]; if (it) idByKey.set(it.key, id) })
      setItems((list) => list.map((it) => (selected.has(it.key) && !it.assigned ? { ...it, assigned: { name, faceId: idByKey.get(it.key) ?? null } } : it)))
      setSelected(new Set())
      setPeopleRefresh((n) => n + 1)
    } catch (e) {
      setEnrollError(describeError(e))
    } finally {
      setAssigning(false)
    }
  }

  // Undo one face's assignment: delete the reference face on the server (when
  // it has an id) and mark the tile as unassigned again.
  const undo = async (key: string) => {
    const it = items.find((x) => x.key === key)
    if (!it?.assigned) return
    setEnrollError(null)
    try {
      if (it.assigned.faceId !== null) await deleteFace(it.assigned.faceId)
      setItems((list) => list.map((x) => (x.key === key ? { ...x, assigned: undefined } : x)))
      setPeopleRefresh((n) => n + 1)
    } catch (e) {
      setEnrollError(describeError(e))
    }
  }

  const selectedCount = items.filter((it) => selected.has(it.key) && !it.assigned).length

  return (
    <>
      {header}
      <div className="space-y-4">
        <Card>
          <div className="flex flex-wrap items-end gap-3">
            <label className="text-sm">
              {t('common.camera')}
              <select className="mt-1 block h-9 rounded-md border border-line bg-bg-2 px-2 text-sm" value={camera} onChange={(e) => setCamera(e.target.value)}>
                <option value="">{t('faces.allCameras')}</option>
                {cameras.map((c) => (
                  <option key={c.id} value={c.id}>
                    {name(c.id)}
                  </option>
                ))}
              </select>
            </label>
            <label className="text-sm">
              {t('faces.from')}
              <input type="datetime-local" className="mt-1 block h-9 rounded-md border border-line bg-bg-2 px-2 text-sm" value={from} onChange={(e) => setFrom(e.target.value)} />
            </label>
            <label className="text-sm">
              {t('faces.to')}
              <input type="datetime-local" className="mt-1 block h-9 rounded-md border border-line bg-bg-2 px-2 text-sm" value={to} onChange={(e) => setTo(e.target.value)} />
            </label>
            <Button variant="primary" icon={<ScanFace className="size-4" />} disabledReason={busy ? t('faces.scanning') : null} onClick={() => void scan()}>
              {t('faces.scan')}
            </Button>
          </div>
          <button type="button" className="mt-3 flex items-center gap-1 text-xs text-muted hover:text-fg" onClick={() => setShowTuning((v) => !v)}>
            <SlidersHorizontal className="size-3.5" />
            {t('faces.tuning')}
          </button>
          {showTuning && (
            <div className="mt-2 grid gap-4 rounded-md border border-line bg-bg-2 p-3 sm:grid-cols-3">
              <label className="text-sm">
                <span className="flex items-baseline justify-between">
                  {t('faces.similarity')} <span className="text-xs text-muted">{similarity.toFixed(2)}</span>
                </span>
                <input type="range" min={0.2} max={0.6} step={0.005} className="mt-1 w-full" value={similarity} onChange={(e) => setSimilarity(Number(e.target.value))} />
                <span className="text-xs text-muted">{t('faces.similarityHint')}</span>
              </label>
              <label className="text-sm">
                <span className="flex items-baseline justify-between">
                  {t('faces.minScore')} <span className="text-xs text-muted">{minScore.toFixed(2)}</span>
                </span>
                <input type="range" min={0.5} max={0.95} step={0.01} className="mt-1 w-full" value={minScore} onChange={(e) => setMinScore(Number(e.target.value))} />
                <span className="text-xs text-muted">{t('faces.minScoreHint')}</span>
              </label>
              <label className="text-sm">
                <span className="flex items-baseline justify-between">
                  {t('faces.minFace')} <span className="text-xs text-muted">{Math.round(minFace * 100)} %</span>
                </span>
                <input type="range" min={0} max={0.2} step={0.005} className="mt-1 w-full" value={minFace} onChange={(e) => setMinFace(Number(e.target.value))} />
                <span className="text-xs text-muted">{t('faces.minFaceHint')}</span>
              </label>
            </div>
          )}
          <p className="mt-2 text-xs text-muted">{t('faces.scanHint')}</p>
        </Card>

        {error && <ErrorState error={error} />}
        {busy && <LoadingState label={t('faces.scanning')} />}

        {summary && !busy && (
          <>
            <p className="text-sm text-muted">
              {t('faces.scannedFlat', { pictures: summary.pictures, faces: summary.faces })}
              {summary.truncated && ` · ${t('faces.truncated')}`}
            </p>
            {items.length === 0 ? (
              <Card>
                <EmptyState title={t('faces.noFace')} icon={<ScanFace className="size-7" />}>
                  <p className="max-w-md text-sm text-muted">{t('faces.noFaceHint')}</p>
                </EmptyState>
              </Card>
            ) : (
              <>
                {enrollError && <p className="text-sm text-err">{enrollError}</p>}
                <p className="text-xs text-muted">{t('faces.flatHint')}</p>
                <ul className="grid grid-cols-3 gap-2 sm:grid-cols-5 md:grid-cols-6 lg:grid-cols-8 xl:grid-cols-10">
                  {items.map((it) => (
                    <FaceTile
                      key={it.key}
                      item={it}
                      selected={selected.has(it.key)}
                      onToggle={() => toggle(it.key)}
                      onUndo={() => void undo(it.key)}
                    />
                  ))}
                </ul>
                {selectedCount > 0 && (
                  <AssignBar
                    count={selectedCount}
                    people={peopleList.data ?? []}
                    busy={assigning}
                    onAssign={(target) => void assign(target)}
                    onClear={() => setSelected(new Set())}
                  />
                )}
              </>
            )}
          </>
        )}

        {!summary && !busy && (
          <Card>
            <EmptyState title={t('faces.readyTitle')} icon={<ScanFace className="size-7" />}>
              <p className="max-w-md text-sm text-muted">
                {t('faces.readyHint')}{' '}
                <Link to="/images" className="text-accent hover:underline">
                  {t('common.pictures')}
                </Link>
                .
              </p>
            </EmptyState>
          </Card>
        )}

        <PeopleSection refresh={peopleRefresh} nameOf={name} />
      </div>
    </>
  )
}
