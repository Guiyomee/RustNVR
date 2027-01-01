import { FileSearch, FolderOpen, RotateCcw, Square, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { applyRestoreConfig, cancelRestore, closeRestore, getRestoreState, inspectRestoreConfig, openRestore, runRestore } from '../../api/endpoints'
import { formatBytes, formatDateTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { BackupPreview, RestoreCatalog, RestoreProgress } from '../../types/api'
import { Button } from '../ui/Button'
import { TargetFields, emptyTarget, targetOf, targetProblem, type RcloneChoice, type TargetDraft } from './BackupJobEditor'
import { ConfigPreview } from './BackupSettings'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'
const checkCls = 'size-4 accent-accent'
/** The progress is read again this often while a restore runs. */
const POLL_MS = 2_000

/** Where a backup is, and what opens it (a backup that is not a job of this installation). */
function OpenForm({ destinations, remotes, onOpened }: { destinations: string[]; remotes: RcloneChoice; onOpened: (c: RestoreCatalog) => void }) {
  const [d, setD] = useState<TargetDraft>(emptyTarget)
  const [origin, setOrigin] = useState('')
  const [access, setAccess] = useState<'passphrase' | 'code'>('passphrase')
  const [secret, setSecret] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const set = <K extends keyof TargetDraft>(k: K, v: TargetDraft[K]) => setD((p) => ({ ...p, [k]: v }))
  const open = async () => {
    setBusy(true)
    setError(null)
    try {
      onOpened(
        await openRestore({
          target: targetOf(d),
          ...(origin.trim() ? { origin: origin.trim() } : {}),
          ...(access === 'passphrase' ? { passphrase: secret } : { recovery_code: secret }),
        }),
      )
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const reason =
    targetProblem(d) ??
    (origin.trim() && !/^[a-z0-9_-]+$/.test(origin.trim())
      ? t('backupJobs.originRule')
      : !secret.trim()
        ? access === 'passphrase'
          ? t('restore.passphraseMissing')
          : t('restore.codeMissing')
        : busy
          ? t('restore.opening')
          : null)
  return (
    <div className="space-y-3">
      <TargetFields d={d} set={set} destinations={destinations} remotes={remotes} />
      <label className="block text-sm">
        {t('restore.origin')}
        <input className={inputCls} value={origin} placeholder={t('restore.originPlaceholder')} onChange={(e) => setOrigin(e.target.value.toLowerCase())} />
      </label>
      <div className="flex flex-wrap gap-4 text-sm">
        <label className="flex items-center gap-2">
          <input type="radio" className={checkCls} checked={access === 'passphrase'} onChange={() => setAccess('passphrase')} />
          {t('restore.withPassphrase')}
        </label>
        <label className="flex items-center gap-2">
          <input type="radio" className={checkCls} checked={access === 'code'} onChange={() => setAccess('code')} />
          {t('restore.withCode')}
        </label>
      </div>
      <label className="block text-sm">
        {access === 'passphrase' ? t('backupSettings.passphrase') : t('restore.code')}
        <input type="password" autoComplete="off" className={inputCls} value={secret} onChange={(e) => setSecret(e.target.value)} />
      </label>
      <Button variant="primary" icon={<FolderOpen className="size-4" />} disabledReason={reason} onClick={() => void open()}>
        {t('restore.open')}
      </Button>
      {error && <p className="text-sm text-err">{error}</p>}
    </div>
  )
}

/** One configuration of the backup: its files, then its restore. */
function ConfigSection({ catalog }: { catalog: RestoreCatalog }) {
  const [path, setPath] = useState(catalog.configs[0]?.path ?? '')
  const [preview, setPreview] = useState<BackupPreview | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const inspect = async () => {
    setBusy(true)
    setError(null)
    setPreview(null)
    try {
      setPreview(await inspectRestoreConfig(path))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  if (catalog.configs.length === 0) return <p className="text-xs text-muted">{t('restore.noConfig')}</p>
  const reason = !catalog.has_passphrase ? t('restore.configNeedsPassphrase') : busy ? t('backupSettings.reading') : null
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-end gap-2">
        <label className="min-w-0 flex-1 text-sm">
          {t('restore.configVersion')}
          <select
            className={inputCls}
            value={path}
            onChange={(e) => {
              setPath(e.target.value)
              setPreview(null)
            }}
          >
            {catalog.configs.map((c) => (
              <option key={c.path} value={c.path}>
                {c.at_ms ? formatDateTime(c.at_ms) : c.path}
              </option>
            ))}
          </select>
        </label>
        <Button icon={<FileSearch className="size-4" />} disabledReason={reason} onClick={() => void inspect()}>
          {t('backupSettings.analyse')}
        </Button>
      </div>
      {preview && <ConfigPreview key={path} preview={preview} blocked={null} restore={(files, motion) => applyRestoreConfig(path, files, motion)} />}
      {error && <p className="text-sm text-err">{error}</p>}
    </div>
  )
}

interface VideoChoice {
  on: boolean
  from: string
  to: string
  as: string
}

function Progress({ p, onCancel }: { p: RestoreProgress; onCancel: () => void }) {
  const pct = p.bytes_total > 0 ? Math.round((100 * p.bytes_done) / p.bytes_total) : p.files_total > 0 ? Math.round((100 * p.files_done) / p.files_total) : 100
  return (
    <div className="space-y-2 rounded-md border border-line p-3">
      <div className="h-2 overflow-hidden rounded bg-bg-2">
        <div className="h-full bg-accent" style={{ width: `${pct}%` }} />
      </div>
      <p className="text-xs text-muted">
        {t('restore.progress', { done: p.files_done, total: p.files_total, bytes: formatBytes(p.bytes_done), totalBytes: formatBytes(p.bytes_total) })}
        {p.skipped > 0 ? ` · ${t('restore.skipped', { n: p.skipped })}` : ''}
      </p>
      {p.current && p.running && <p className="truncate font-mono text-xs text-muted">{p.current}</p>}
      {!p.running && <p className={`text-sm ${p.errors.length > 0 ? 'text-warn' : 'text-ok'}`}>{p.cancelled ? t('restore.cancelled') : t('restore.finished')}</p>}
      {p.database_ready && <p className="text-sm text-warn">{t('restore.databaseReady')}</p>}
      {p.errors.length > 0 && (
        <ul className="max-h-40 space-y-0.5 overflow-auto text-xs text-err">
          {p.errors.map((e) => (
            <li key={e}>{e}</li>
          ))}
          {p.more_errors > 0 && <li>{t('restore.moreErrors', { n: p.more_errors })}</li>}
        </ul>
      )}
      {p.running && (
        <Button size="sm" variant="danger" icon={<Square className="size-3.5" />} onClick={onCancel}>
          {t('restore.cancel')}
        </Button>
      )}
    </div>
  )
}

/** What the open backup holds, and what to restore of it. */
function CatalogView({ catalog }: { catalog: RestoreCatalog }) {
  const [database, setDatabase] = useState('')
  const [videos, setVideos] = useState<Record<string, VideoChoice>>(() =>
    Object.fromEntries(catalog.cameras.map((c) => [c.id, { on: false, from: c.days[0]?.day ?? '', to: c.days[c.days.length - 1]?.day ?? '', as: c.id }])),
  )
  const [images, setImages] = useState(false)
  const [protect, setProtect] = useState(true)
  const [progress, setProgress] = useState<RestoreProgress | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const running = progress?.running ?? false
  useEffect(() => {
    if (!running) return
    const timer = window.setInterval(() => {
      getRestoreState().then((s) => setProgress(s.progress), () => undefined)
    }, POLL_MS)
    return () => window.clearInterval(timer)
  }, [running])
  const setVideo = (id: string, patch: Partial<VideoChoice>) =>
    setVideos((all) => {
      const cur = all[id]
      return cur ? { ...all, [id]: { ...cur, ...patch } } : all
    })
  const chosen = Object.entries(videos).filter(([, v]) => v.on)
  const badVideo = chosen.find(([, v]) => !/^[a-z0-9_-]+$/.test(v.as) || v.from > v.to)
  const reason =
    !database && chosen.length === 0 && !images
      ? t('backupSettings.nothingTicked')
      : badVideo
        ? t('restore.badVideo', { camera: badVideo[0] })
        : running
          ? t('restore.running')
          : busy
            ? t('backupSettings.pleaseWait')
            : null
  const start = async () => {
    if (database && !window.confirm(t('restore.databaseConfirm'))) return
    setBusy(true)
    setError(null)
    try {
      const s = await runRestore({
        database: database || null,
        videos: chosen.map(([camera, v]) => ({ camera, from_day: v.from, to_day: v.to, ...(v.as !== camera ? { to: v.as } : {}) })),
        images,
        protect,
      })
      setProgress(s.progress)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const cancel = () => {
    cancelRestore().then((s) => setProgress(s.progress), (e) => setError(describeError(e)))
  }
  const section = 'space-y-2 rounded-md border border-line p-3'
  return (
    <div className="space-y-3">
      <p className="text-xs text-muted">
        {t('restore.of', { origin: catalog.origin })}
        {catalog.rustnvr ? ` · RustNVR ${catalog.rustnvr}` : ''}
        {catalog.created_ms ? ` · ${t('restore.since', { at: formatDateTime(catalog.created_ms) })}` : ''}
      </p>

      <div className={section}>
        <h5 className="text-sm font-medium">{t('backupJobs.contentConfig')}</h5>
        <ConfigSection catalog={catalog} />
      </div>

      <div className={section}>
        <h5 className="text-sm font-medium">{t('backupJobs.contentDatabase')}</h5>
        {catalog.databases.length === 0 ? (
          <p className="text-xs text-muted">{t('restore.noDatabase')}</p>
        ) : (
          <>
            <select className={inputCls} value={database} disabled={running} onChange={(e) => setDatabase(e.target.value)}>
              <option value="">{t('restore.databaseKeep')}</option>
              {catalog.databases.map((d) => (
                <option key={d.path} value={d.path}>
                  {(d.at_ms ? formatDateTime(d.at_ms) : d.path) + ` · ${formatBytes(d.bytes)}`}
                </option>
              ))}
            </select>
            <p className="text-xs text-warn">{t('restore.databaseWarning')}</p>
          </>
        )}
      </div>

      <div className={section}>
        <h5 className="text-sm font-medium">{t('backupJobs.contentVideos')}</h5>
        {catalog.cameras.length === 0 ? (
          <p className="text-xs text-muted">{t('restore.noVideos')}</p>
        ) : (
          <ul className="space-y-2">
            {catalog.cameras.map((c) => {
              const v = videos[c.id] ?? { on: false, from: '', to: '', as: c.id }
              const files = c.days.filter((d) => d.day >= v.from && d.day <= v.to)
              return (
                <li key={c.id} className="space-y-1">
                  <label className="flex items-center gap-2 text-sm">
                    <input type="checkbox" className={checkCls} checked={v.on} disabled={running} onChange={(e) => setVideo(c.id, { on: e.target.checked })} />
                    {c.name}
                    <span className="text-xs text-muted">
                      {t('restore.cameraDays', { days: c.days.length, size: formatBytes(c.days.reduce((n, d) => n + d.bytes, 0)) })}
                      {c.here ? '' : ` · ${t('restore.notHere')}`}
                    </span>
                  </label>
                  {v.on && (
                    <div className="ml-6 grid gap-2 sm:grid-cols-3">
                      <label className="text-xs">
                        {t('restore.fromDay')}
                        <select className={inputCls} value={v.from} onChange={(e) => setVideo(c.id, { from: e.target.value })}>
                          {c.days.map((d) => (
                            <option key={d.day} value={d.day}>
                              {d.day}
                            </option>
                          ))}
                        </select>
                      </label>
                      <label className="text-xs">
                        {t('restore.toDay')}
                        <select className={inputCls} value={v.to} onChange={(e) => setVideo(c.id, { to: e.target.value })}>
                          {c.days.map((d) => (
                            <option key={d.day} value={d.day}>
                              {d.day}
                            </option>
                          ))}
                        </select>
                      </label>
                      <label className="text-xs">
                        {t('restore.asCamera')}
                        <input className={inputCls} value={v.as} onChange={(e) => setVideo(c.id, { as: e.target.value.toLowerCase() })} />
                      </label>
                      <p className="text-xs text-muted sm:col-span-3">
                        {t('restore.chosenFiles', { files: files.reduce((n, d) => n + d.files, 0), size: formatBytes(files.reduce((n, d) => n + d.bytes, 0)) })}
                      </p>
                    </div>
                  )}
                </li>
              )
            })}
          </ul>
        )}
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" className={checkCls} checked={protect} disabled={running} onChange={(e) => setProtect(e.target.checked)} />
          {t('restore.protect')}
        </label>
      </div>

      <div className={section}>
        <h5 className="text-sm font-medium">{t('backupJobs.contentImages')}</h5>
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" className={checkCls} checked={images} disabled={running || catalog.images.thumbnails + catalog.images.timelapses === 0} onChange={(e) => setImages(e.target.checked)} />
          {t('restore.images', { thumbnails: catalog.images.thumbnails, timelapses: catalog.images.timelapses })}
        </label>
      </div>

      <Button variant="primary" icon={<RotateCcw className="size-4" />} disabledReason={reason} onClick={() => void start()}>
        {t('restore.start')}
      </Button>
      {progress && <Progress p={progress} onCancel={cancel} />}
      {error && <p className="text-sm text-err">{error}</p>}
    </div>
  )
}

/** Restoring from a backup: a job of this installation (`job`), or a backup described by hand. */
export function RestorePanel({ job, destinations, remotes, onClose }: { job: { id: string; name: string } | null; destinations: string[]; remotes: RcloneChoice; onClose: () => void }) {
  const [catalog, setCatalog] = useState<RestoreCatalog | null>(null)
  const [error, setError] = useState<string | null>(null)
  const jobId = job?.id ?? null
  const [opening, setOpening] = useState(jobId !== null)
  useEffect(() => {
    if (!jobId) return
    let live = true
    openRestore({ job: jobId }).then(
      (c) => live && setCatalog(c),
      (e) => live && setError(describeError(e)),
    ).finally(() => live && setOpening(false))
    return () => {
      live = false
    }
  }, [jobId])
  const close = () => {
    closeRestore().then(onClose, onClose)
  }
  return (
    <div className="space-y-3 rounded-lg border border-line bg-card p-4">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h4 className="text-sm font-medium">{job ? t('restore.titleJob', { name: job.name }) : t('restore.titleOpen')}</h4>
          <p className="text-xs text-muted">{t('restore.intro')}</p>
        </div>
        <Button size="sm" icon={<X className="size-3.5" />} onClick={close}>
          {t('restore.close')}
        </Button>
      </div>
      {catalog ? <CatalogView catalog={catalog} /> : opening ? <p className="text-sm text-muted">{t('restore.opening')}</p> : !job && <OpenForm destinations={destinations} remotes={remotes} onOpened={setCatalog} />}
      {error && <p className="text-sm text-err">{error}</p>}
    </div>
  )
}
