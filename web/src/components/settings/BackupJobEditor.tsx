import { Check, ChevronLeft, ChevronRight, Plus, Save, Wifi, X } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { createBackupJob, testBackupJob, updateBackupJob } from '../../api/endpoints'
import { WIZARD_STEPS, firstBlockedStep, type WizardStep } from '../../lib/backup'
import { t } from '../../lib/i18n'
import type { BackupCompression, BackupJob, BackupJobView, BackupRetention, BackupsView, BackupTarget, RcloneView } from '../../types/api'
import { keepText, whatText, whenText } from '../backup/words'
import { AdvancedFold } from '../ui/AdvancedFold'
import { Button } from '../ui/Button'
import { RcloneInstall } from './RcloneInstall'
import { AddService } from './RcloneServices'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'
const checkCls = 'size-4 accent-accent'
/** Same limits as the server (`BackupJobsConfig::problems`). */
const NAME_MAX = 60
const DAYS = [1, 2, 3, 4, 5, 6, 7]

/** Where a backup is (the job editor, opening a backup to restore). */
export interface TargetDraft {
  kind: 'folder' | 's3' | 'rustnvr' | 'rclone'
  destination: string
  /** rclone service and folder in it. */
  rcloneRemote: string
  rclonePath: string
  url: string
  code: string
  endpoint: string
  region: string
  bucket: string
  prefix: string
  accessKey: string
  secret: string
  hasSecret: boolean
  legacy: boolean
}

/** The rclone services the editor can choose (`available`: rclone works). */
export interface RcloneChoice {
  available: boolean
  names: string[]
  /** `GET /rclone` and how to read it again: rclone absent, it can be installed from the editor. */
  view?: RcloneView | null
  refresh?: () => void
}

/** Same rule as the server (`valid_rclone_path`): relative, plain. */
const RCLONE_PATH_RE = /^([^/\\:\0]+(\/[^/\\:\0]+)*)?$/

/** An empty target. */
export const emptyTarget: TargetDraft = { kind: 'folder', destination: '', rcloneRemote: '', rclonePath: '', url: '', code: '', endpoint: '', region: 'us-east-1', bucket: '', prefix: '', accessKey: '', secret: '', hasSecret: false, legacy: false }

interface Draft extends TargetDraft {
  id: string
  name: string
  enabled: boolean
  config: boolean
  database: boolean
  videos: boolean
  images: boolean
  allCameras: boolean
  cameras: string[]
  onlyEvents: boolean
  mode: 'instant' | 'scheduled'
  days: number[]
  start: number
  end: number
  retention: BackupRetention['kind']
  keepDays: number
  maxSize: string
  compression: BackupCompression
  encrypt: boolean
  maxKbps: string
  keepConfigs: number
  configEvery: string
  keepDatabases: number
  databaseHours: number
  alertHours: number
  verifyDays: number
}

function toDraft(j: BackupJobView | null): Draft {
  const s3 = j?.target.type === 's3' ? j.target : null
  const remote = j?.target.type === 'rustnvr' ? j.target : null
  const rclone = j?.target.type === 'rclone' ? j.target : null
  return {
    id: j?.id ?? '',
    name: j?.name ?? '',
    enabled: j?.enabled ?? true,
    kind: s3 ? 's3' : remote ? 'rustnvr' : rclone ? 'rclone' : 'folder',
    destination: j?.target.type === 'folder' ? j.target.destination : '',
    rcloneRemote: rclone?.remote ?? '',
    rclonePath: rclone?.path ?? '',
    url: remote?.url ?? '',
    code: '',
    endpoint: s3?.endpoint ?? '',
    region: s3?.region ?? 'us-east-1',
    bucket: s3?.bucket ?? '',
    prefix: s3?.prefix ?? '',
    accessKey: s3?.access_key_id ?? '',
    secret: '',
    hasSecret: j?.has_secret ?? false,
    config: j?.contents.config ?? true,
    database: j?.contents.database ?? true,
    videos: j?.contents.videos ?? true,
    images: j?.contents.images ?? true,
    allCameras: !j?.cameras,
    cameras: j?.cameras ?? [],
    onlyEvents: j?.only_events ?? false,
    mode: j?.mode ?? 'instant',
    days: j?.schedule?.days ?? DAYS,
    start: j?.schedule?.start_hour ?? 1,
    end: j?.schedule?.end_hour ?? 6,
    retention: j?.retention.kind ?? 'follow',
    keepDays: j?.retention.kind === 'days' ? j.retention.days : 90,
    maxSize: j?.max_size_gb ? String(j.max_size_gb) : '',
    compression: j?.compression ?? 'auto',
    encrypt: j?.encrypt ?? true,
    maxKbps: j?.max_kbps ? String(j.max_kbps) : '',
    keepConfigs: j?.keep_configs ?? 30,
    configEvery: j?.config_every_days ? String(j.config_every_days) : '',
    keepDatabases: j?.keep_databases ?? 14,
    databaseHours: j?.database_every_hours ?? 24,
    alertHours: j?.alert_after_hours ?? 24,
    verifyDays: j?.verify_every_days ?? 7,
    legacy: j?.legacy ?? false,
  }
}

/** An identifier made from the name, as the server wants it (`[a-z0-9_-]`). */
function idFrom(name: string, taken: string[]): string {
  const base =
    name
      .normalize('NFD')
      .replace(/[\u0300-\u036f]/g, '')
      .toLowerCase()
      .replace(/[^a-z0-9_-]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 40) || 'sauvegarde'
  let id = base
  for (let n = 2; taken.includes(id); n++) id = `${base}-${n}`
  return id
}

const optionalNumber = (s: string) => (s.trim() === '' ? null : Number(s))

/** The target described by `d`. */
export function targetOf(d: TargetDraft): BackupTarget {
  if (d.kind === 'rclone') return { type: 'rclone', remote: d.rcloneRemote, path: d.rclonePath.trim().replace(/^\/+|\/+$/g, '') }
  return d.kind === 'folder'
    ? { type: 'folder', destination: d.destination }
    : d.kind === 'rustnvr'
      ? { type: 'rustnvr', url: d.url.trim().replace(/\/+$/, ''), ...(d.code.trim() ? { token: d.code.trim() } : {}) }
      : {
        type: 's3',
        endpoint: d.endpoint.trim() || null,
        region: d.region.trim() || 'us-east-1',
        bucket: d.bucket.trim(),
        prefix: d.prefix.trim().replace(/^\/+|\/+$/g, ''),
        access_key_id: d.accessKey.trim(),
        ...(d.secret ? { secret_access_key: d.secret } : {}),
      }
}

/** Why the target `d` is incomplete. */
export function targetProblem(d: TargetDraft): string | null {
  if (d.kind === 'folder' && !d.destination) return t('backupJobs.chooseStorage')
  if (d.kind === 'rclone' && !d.rcloneRemote) return t('backupJobs.rcloneChoose')
  if (d.kind === 'rclone' && (/(^|\/)\.\.?(\/|$)/.test(d.rclonePath.trim()) || !RCLONE_PATH_RE.test(d.rclonePath.trim().replace(/^\/+|\/+$/g, '')))) return t('backupJobs.rclonePathRule')
  if (d.kind === 's3' && (!d.bucket.trim() || !d.accessKey.trim())) return t('backupJobs.s3Incomplete')
  if (d.kind === 's3' && !d.hasSecret && !d.secret) return t('backupJobs.s3Secret')
  if (d.kind === 's3' && d.endpoint.trim() && !/^https?:\/\//.test(d.endpoint.trim())) return t('backupJobs.s3Endpoint')
  if (d.kind === 'rustnvr' && !/^https?:\/\/[^/\s]+/.test(d.url.trim())) return t('backupJobs.rustnvrUrl')
  if (d.kind === 'rustnvr' && !d.hasSecret && !/^rnvr1\.[a-z0-9-]+\.\S{40,}$/.test(d.code.trim())) return t('backupJobs.rustnvrCode')
  return null
}

function toJob(d: Draft, taken: string[]): BackupJob {
  return {
    id: d.id || idFrom(d.name, taken),
    name: d.name.trim(),
    enabled: d.enabled,
    target: targetOf(d),
    contents: { config: d.config, database: d.database, videos: d.videos, images: d.images },
    cameras: d.allCameras ? null : d.cameras,
    only_events: d.onlyEvents,
    mode: d.mode,
    schedule: d.mode === 'scheduled' ? { days: d.days, start_hour: d.start, end_hour: d.end } : null,
    retention: d.retention === 'days' ? { kind: 'days', days: d.keepDays } : { kind: d.retention },
    max_size_gb: optionalNumber(d.maxSize),
    compression: d.compression,
    encrypt: d.kind === 'folder' ? d.encrypt : true,
    max_kbps: optionalNumber(d.maxKbps),
    keep_configs: d.keepConfigs,
    config_every_days: optionalNumber(d.configEvery),
    keep_databases: d.keepDatabases,
    database_every_hours: d.databaseHours,
    alert_after_hours: d.alertHours,
    verify_every_days: d.verifyDays,
    legacy: d.legacy,
  }
}

/** Why each step of the assistant is not complete (the server checks again). */
function stepProblems(d: Draft): Record<WizardStep, string | null> {
  const name = d.name.trim().length
  return {
    what:
      !d.config && !d.database && !d.videos && !d.images
        ? t('backupJobs.chooseContents')
        : d.videos && !d.allCameras && d.cameras.length === 0
          ? t('backupJobs.chooseCameras')
          : null,
    where: targetProblem(d),
    when: d.mode === 'scheduled' && d.days.length === 0 ? t('backupJobs.chooseDays') : null,
    keep: d.retention === 'days' && !(d.keepDays >= 1 && d.keepDays <= 3650) ? t('backupJobs.keepDaysRange') : null,
    summary: name === 0 || name > NAME_MAX ? t('backupJobs.nameLength', { max: NAME_MAX }) : null,
  }
}

/** A choice (radio or checkbox) as a box: its name and one line saying what it does. */
export function Choice({ type, checked, disabled = false, title, help, onChange }: { type: 'radio' | 'checkbox'; checked: boolean; disabled?: boolean; title: string; help?: string; onChange: () => void }) {
  return (
    <label className={`flex items-start gap-2 rounded-md border p-3 text-sm ${checked ? 'border-accent bg-accent/10' : 'border-line'} ${disabled ? 'opacity-60' : 'cursor-pointer hover:border-accent/60'}`}>
      <input type={type} className={`${checkCls} mt-0.5 shrink-0`} checked={checked} disabled={disabled} onChange={onChange} />
      <span className="min-w-0">
        <span className="block font-medium">{title}</span>
        {help && <span className="mt-0.5 block text-xs text-muted">{help}</span>}
      </span>
    </label>
  )
}

/** The fields of a target. */
export function TargetFields({
  d,
  set,
  destinations,
  remotes,
}: {
  d: TargetDraft
  set: <K extends keyof TargetDraft>(k: K, v: TargetDraft[K]) => void
  destinations: string[]
  remotes: RcloneChoice
}) {
  // rclone absent: the choice stays visible, off, with why.
  const rcloneOff = !remotes.available ? t('backupJobs.rcloneAbsent') : null
  // A service added from here, without leaving the editor for Destinations.
  const [adding, setAdding] = useState(false)
  const kinds: [TargetDraft['kind'], string, string][] = [
    ['folder', t('backupJobs.kindFolder'), t('backupWizard.kindFolderHelp')],
    ['rclone', t('backupJobs.kindRclone'), rcloneOff ?? t('backupWizard.kindRcloneHelp')],
    ['s3', t('backupJobs.kindS3'), t('backupWizard.kindS3Help')],
    ['rustnvr', t('backupJobs.kindRustnvr'), t('backupWizard.kindRustnvrHelp')],
  ]
  return (
    <>
        <div className="grid gap-2 sm:grid-cols-2">
          {kinds.map(([kind, title, help]) => (
            <Choice
              key={kind}
              type="radio"
              checked={d.kind === kind}
              disabled={d.legacy || (kind === 'rclone' && !!rcloneOff && d.kind !== 'rclone')}
              title={title}
              help={help}
              onChange={() => set('kind', kind)}
            />
          ))}
        </div>
        {d.legacy && <p className="text-xs text-muted">{t('backupWizard.legacy')}</p>}
        {rcloneOff && remotes.view && remotes.refresh && <RcloneInstall view={remotes.view} onChanged={remotes.refresh} compact />}
        {d.kind === 'rclone' ? (
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="text-sm">
              {t('backupJobs.rcloneService')}
              <select className={inputCls} value={d.rcloneRemote} onChange={(e) => set('rcloneRemote', e.target.value)}>
                <option value="">{t('backupSettings.choose')}</option>
                {[...new Set([...remotes.names, ...(d.rcloneRemote ? [d.rcloneRemote] : [])])].map((name) => (
                  <option key={name} value={name}>
                    {name}
                  </option>
                ))}
              </select>
            </label>
            <label className="text-sm">
              {t('backupJobs.rclonePath')}
              <input className={inputCls} value={d.rclonePath} placeholder="RustNVR" onChange={(e) => set('rclonePath', e.target.value)} />
            </label>
            <div className="sm:col-span-2">
              {adding ? (
                <AddService
                  taken={remotes.names}
                  onCancel={() => {
                    setAdding(false)
                    remotes.refresh?.()
                  }}
                  onDone={(name) => {
                    setAdding(false)
                    set('rcloneRemote', name)
                    remotes.refresh?.()
                  }}
                />
              ) : (
                <div className="space-y-2">
                  <p className="text-xs text-muted">{remotes.names.length === 0 ? t('backupJobs.rcloneNone') : t('backupJobs.rcloneHelp')}</p>
                  {remotes.refresh && (
                    <Button size="sm" variant={remotes.names.length === 0 ? 'primary' : 'secondary'} icon={<Plus className="size-3.5" />} onClick={() => setAdding(true)}>
                      {t('backupJobs.rcloneAdd')}
                    </Button>
                  )}
                </div>
              )}
            </div>
          </div>
        ) : d.kind === 'rustnvr' ? (
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="text-sm sm:col-span-2">
              {t('backupJobs.rustnvrAddress')}
              <input className={inputCls} value={d.url} placeholder="https://192.168.1.20:8080" onChange={(e) => set('url', e.target.value)} />
              {d.url.trim().startsWith('http://') && <span className="mt-1 block text-xs text-warn">{t('backupJobs.rustnvrHttpWarning')}</span>}
            </label>
            <label className="text-sm sm:col-span-2">
              {d.hasSecret ? t('backupJobs.rustnvrCodeKeep') : t('backupJobs.rustnvrCodeLabel')}
              <input type="password" autoComplete="off" className={inputCls} value={d.code} placeholder="rnvr1.…" onChange={(e) => set('code', e.target.value)} />
              <span className="mt-1 block text-xs text-muted">{t('backupJobs.rustnvrHelp')}</span>
            </label>
          </div>
        ) : d.kind === 'folder' ? (
          <label className="block text-sm">
            {t('backupJobs.storage')}
            <select className={inputCls} value={d.destination} onChange={(e) => set('destination', e.target.value)}>
              <option value="">{t('backupSettings.choose')}</option>
              {destinations.map((id) => (
                <option key={id} value={id}>
                  {id}
                </option>
              ))}
            </select>
            <span className="mt-1 block text-xs text-muted">{t('backupJobs.folderHelp')}</span>
          </label>
        ) : (
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="text-sm sm:col-span-2">
              {t('backupJobs.endpoint')}
              <input className={inputCls} value={d.endpoint} placeholder="https://s3.eu-central-003.backblazeb2.com" onChange={(e) => set('endpoint', e.target.value)} />
              <span className="mt-1 block text-xs text-muted">{t('backupJobs.endpointHelp')}</span>
            </label>
            <label className="text-sm">
              {t('backupJobs.bucket')}
              <input className={inputCls} value={d.bucket} onChange={(e) => set('bucket', e.target.value)} />
            </label>
            <label className="text-sm">
              {t('backupJobs.region')}
              <input className={inputCls} value={d.region} onChange={(e) => set('region', e.target.value)} />
            </label>
            <label className="text-sm">
              {t('backupJobs.prefix')}
              <input className={inputCls} value={d.prefix} onChange={(e) => set('prefix', e.target.value)} />
            </label>
            <label className="text-sm">
              {t('backupJobs.accessKey')}
              <input className={inputCls} value={d.accessKey} autoComplete="off" onChange={(e) => set('accessKey', e.target.value)} />
            </label>
            <label className="text-sm sm:col-span-2">
              {d.hasSecret ? t('backupJobs.secretKeep') : t('backupJobs.secret')}
              <input type="password" autoComplete="new-password" className={inputCls} value={d.secret} onChange={(e) => set('secret', e.target.value)} />
            </label>
          </div>
        )}
    </>
  )
}

/** Name of each step of the assistant. */
const STEP_LABELS: Record<WizardStep, string> = {
  what: t('backupJobs.what'),
  where: t('backupJobs.where'),
  when: t('backupJobs.when'),
  keep: t('backupWizard.stepKeep'),
  summary: t('backupWizard.stepSummary'),
}

/** The question each step asks. */
const STEP_TITLES: Record<WizardStep, string> = {
  what: t('backupWizard.whatTitle'),
  where: t('backupWizard.whereTitle'),
  when: t('backupWizard.whenTitle'),
  keep: t('backupWizard.keepTitle'),
  summary: t('backupWizard.summaryTitle'),
}

/** Where `d` writes, in a few words (a new or changed destination has no label from the server yet). */
function whereText(d: TargetDraft): string {
  const kind = { folder: t('backupJobs.kindFolder'), s3: t('backupJobs.kindS3'), rustnvr: t('backupJobs.kindRustnvr'), rclone: t('backupJobs.kindRclone') }[d.kind]
  const value = d.kind === 'folder' ? d.destination : d.kind === 's3' ? d.bucket : d.kind === 'rustnvr' ? d.url : `${d.rcloneRemote}:${d.rclonePath}`
  return value.trim() ? `${kind} · ${value.trim()}` : kind
}

/** Adds or changes a backup job, in five steps: what, where, when, how long, summary. */
export function BackupJobEditor({
  initial,
  view,
  cameras,
  remotes,
  onCancel,
  onSaved,
}: {
  initial: BackupJobView | null
  view: BackupsView
  cameras: { id: string; name: string }[]
  remotes: RcloneChoice
  onCancel: () => void
  onSaved: (v: BackupsView) => void
}) {
  const [d, setD] = useState<Draft>(() => toDraft(initial))
  const [step, setStep] = useState<WizardStep>('what')
  const [busy, setBusy] = useState<'save' | 'test' | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [tested, setTested] = useState<{ ok: boolean; text: string } | null>(null)
  const set = <K extends keyof Draft>(k: K, v: Draft[K]) => setD((p) => ({ ...p, [k]: v }))
  const toggle = (list: number[] | string[], v: number | string) => (list as (number | string)[]).includes(v) ? (list as (number | string)[]).filter((x) => x !== v) : [...list, v]

  const problems = stepProblems(d)
  const blocked = firstBlockedStep(problems)
  const index = WIZARD_STEPS.indexOf(step)
  const last = index === WIZARD_STEPS.length - 1
  // A new job goes step by step; a saved one may jump to any step.
  const reachable = (i: number) => initial !== null || WIZARD_STEPS.slice(0, i).every((s) => problems[s] === null)
  const targetChanged = initial !== null && JSON.stringify(targetOf(d)) !== JSON.stringify(targetOf(toDraft(initial)))
  const wait = busy ? t('backupSettings.pleaseWait') : null

  const save = async () => {
    setBusy('save')
    setError(null)
    try {
      const job = toJob(
        d,
        view.jobs.map((j) => j.id),
      )
      onSaved(initial ? await updateBackupJob(initial.id, job) : await createBackupJob(job))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(null)
    }
  }
  const test = async () => {
    if (!initial) return
    setBusy('test')
    setTested(null)
    try {
      setTested({ ok: true, text: t('backupJobs.testOk', { target: (await testBackupJob(initial.id)).target }) })
    } catch (e) {
      setTested({ ok: false, text: describeError(e) })
    } finally {
      setBusy(null)
    }
  }
  const saveReason = (blocked ? t('backupWizard.stepProblem', { step: STEP_LABELS[blocked], problem: problems[blocked] ?? '' }) : null) ?? wait
  const testReason = !initial ? t('backupWizard.testAfterSave') : targetChanged ? t('backupWizard.testChanged') : wait
  const dayNames = [t('backupJobs.mon'), t('backupJobs.tue'), t('backupJobs.wed'), t('backupJobs.thu'), t('backupJobs.fri'), t('backupJobs.sat'), t('backupJobs.sun')]
  const hours = Array.from({ length: 24 }, (_, h) => (
    <option key={h} value={h}>
      {t('backupJobs.hour', { h })}
    </option>
  ))
  const contents = { config: d.config, database: d.database, videos: d.videos, images: d.images }
  const retention: BackupRetention = d.retention === 'days' ? { kind: 'days', days: d.keepDays } : { kind: d.retention }

  return (
    <div className="space-y-4 rounded-lg border border-line bg-card p-4">
      <div className="flex items-start justify-between gap-2">
        <h3 className="text-base font-medium">{initial ? t('backupJobs.editTitle', { name: initial.name }) : t('backupJobs.newTitle')}</h3>
        <Button size="sm" variant="ghost" icon={<X className="size-4" />} onClick={onCancel}>
          {t('common.cancel')}
        </Button>
      </div>

      <ol className="flex gap-1 overflow-x-auto pb-1" aria-label={t('backupWizard.steps')}>
        {WIZARD_STEPS.map((s, i) => {
          const current = s === step
          const done = problems[s] === null && (initial !== null || i < index)
          const open = reachable(i)
          return (
            <li key={s} className="shrink-0">
              <button
                type="button"
                aria-current={current ? 'step' : undefined}
                disabled={!open}
                title={open ? undefined : t('backupWizard.stepLocked')}
                onClick={() => setStep(s)}
                className={`flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs ${current ? 'border-accent bg-accent/15 text-fg' : 'border-line text-muted'} ${open ? 'hover:text-fg' : 'opacity-50'}`}
              >
                <span className={`flex size-4 items-center justify-center rounded-full text-[10px] ${done ? 'bg-ok text-bg' : 'bg-bg-2'}`}>{done ? <Check className="size-3" aria-hidden /> : i + 1}</span>
                {STEP_LABELS[s]}
              </button>
            </li>
          )
        })}
      </ol>

      <h4 className="text-sm font-medium">{STEP_TITLES[step]}</h4>

      {step === 'what' && (
        <div className="space-y-3">
          <div className="grid gap-2 sm:grid-cols-2">
            {(
              [
                ['videos', t('backupJobs.contentVideos'), t('backupWizard.videosHelp')],
                ['images', t('backupJobs.contentImages'), t('backupWizard.imagesHelp')],
                ['database', t('backupJobs.contentDatabase'), t('backupWizard.databaseHelp')],
                ['config', t('backupJobs.contentConfig'), t('backupWizard.configHelp')],
              ] as const
            ).map(([k, title, help]) => (
              <Choice key={k} type="checkbox" checked={d[k]} disabled={d.legacy} title={title} help={help} onChange={() => set(k, !d[k])} />
            ))}
          </div>
          {d.videos && (
            <div className="space-y-2 rounded-md border border-line p-3 text-sm">
              <p className="text-xs text-muted">{t('backupWizard.camerasHelp')}</p>
              <label className="flex items-center gap-2">
                <input type="checkbox" className={checkCls} checked={d.allCameras} onChange={(e) => set('allCameras', e.target.checked)} />
                {t('backupJobs.allCameras')}
              </label>
              {!d.allCameras && (
                <div className="flex flex-wrap gap-3">
                  {cameras.map((c) => (
                    <label key={c.id} className="flex items-center gap-1.5">
                      <input type="checkbox" className={checkCls} checked={d.cameras.includes(c.id)} onChange={() => set('cameras', toggle(d.cameras, c.id) as string[])} />
                      {c.name}
                    </label>
                  ))}
                </div>
              )}
              <label className="flex items-center gap-2">
                <input type="checkbox" className={checkCls} checked={d.onlyEvents} onChange={(e) => set('onlyEvents', e.target.checked)} />
                {t('backupJobs.onlyEvents')}
              </label>
              <p className="text-xs text-muted">{t('backupWizard.onlyEventsHelp')}</p>
            </div>
          )}
        </div>
      )}

      {step === 'where' && (
        <div className="space-y-3">
          <TargetFields d={d} set={(k, v) => setD((p) => ({ ...p, [k]: v }))} destinations={view.destinations} remotes={remotes} />
          <div className="flex flex-wrap items-center gap-2 border-t border-line pt-3">
            <Button size="sm" icon={<Wifi className="size-3.5" />} disabledReason={testReason} onClick={() => void test()}>
              {t('backupWizard.test')}
            </Button>
            <span className={`text-xs ${tested ? (tested.ok ? 'text-ok' : 'text-err') : 'text-muted'}`}>{tested ? tested.text : t('backupWizard.testHelp')}</span>
          </div>
        </div>
      )}

      {step === 'when' && (
        <div className="space-y-3">
          <div className="grid gap-2 sm:grid-cols-2">
            <Choice type="radio" checked={d.mode === 'instant'} title={t('backupJobs.instant')} help={t('backupJobs.instantHelp')} onChange={() => set('mode', 'instant')} />
            <Choice type="radio" checked={d.mode === 'scheduled'} title={t('backupJobs.scheduled')} help={t('backupJobs.scheduledHelp')} onChange={() => set('mode', 'scheduled')} />
          </div>
          {d.mode === 'scheduled' && (
            <div className="space-y-3 rounded-md border border-line p-3 text-sm">
              <div className="flex flex-wrap gap-3">
                {DAYS.map((n) => (
                  <label key={n} className="flex items-center gap-1">
                    <input type="checkbox" className={checkCls} checked={d.days.includes(n)} onChange={() => set('days', (toggle(d.days, n) as number[]).sort())} />
                    {dayNames[n - 1]}
                  </label>
                ))}
              </div>
              <div className="grid grid-cols-2 gap-3 sm:max-w-sm">
                <label>
                  {t('backupJobs.from')}
                  <select className={inputCls} value={d.start} onChange={(e) => set('start', Number(e.target.value))}>
                    {hours}
                  </select>
                </label>
                <label>
                  {t('backupJobs.to')}
                  <select className={inputCls} value={d.end} onChange={(e) => set('end', Number(e.target.value))}>
                    {hours}
                  </select>
                </label>
              </div>
              <p className="text-xs text-muted">{t('backupWizard.windowHelp')}</p>
            </div>
          )}
        </div>
      )}

      {step === 'keep' && (
        <div className="space-y-3">
          <div className="grid gap-2">
            <Choice type="radio" checked={d.retention === 'follow'} title={t('backupWizard.keepFollow')} help={t('backupJobs.keepFollowHelp')} onChange={() => set('retention', 'follow')} />
            <Choice type="radio" checked={d.retention === 'days'} title={t('backupJobs.keepDays')} help={t('backupWizard.keepDaysHelp')} onChange={() => set('retention', 'days')} />
            <Choice type="radio" checked={d.retention === 'forever'} title={t('backupJobs.keepForever')} help={t('backupWizard.keepForeverHelp')} onChange={() => set('retention', 'forever')} />
          </div>
          <div className="grid gap-3 sm:grid-cols-2">
            {d.retention === 'days' && (
              <label className="text-sm">
                {t('backupJobs.keepDaysCount')}
                <input type="number" min={1} max={3650} className={inputCls} value={d.keepDays} onChange={(e) => set('keepDays', Number(e.target.value))} />
              </label>
            )}
            <label className="text-sm">
              {t('backupJobs.maxSize')}
              <input type="number" min={1} className={inputCls} value={d.maxSize} placeholder={t('backupJobs.noLimit')} onChange={(e) => set('maxSize', e.target.value)} />
              <span className="mt-1 block text-xs text-muted">{t('backupWizard.maxSizeHelp')}</span>
            </label>
          </div>
        </div>
      )}

      {step === 'summary' && (
        <div className="space-y-4">
          <dl className="grid gap-x-4 gap-y-1 rounded-md border border-line bg-bg-2 p-3 text-sm sm:grid-cols-[auto_1fr]">
            {(
              [
                ['what', whatText(contents, d.allCameras ? null : d.cameras, d.videos && d.onlyEvents)],
                ['where', initial && !targetChanged ? initial.target_label : whereText(d)],
                ['when', whenText(d.mode, { days: d.days, start_hour: d.start, end_hour: d.end })],
                ['keep', keepText(retention, optionalNumber(d.maxSize))],
              ] as const
            ).map(([s, text]) => (
              <div key={s} className="contents">
                <dt className="text-muted">{STEP_LABELS[s]}</dt>
                <dd className="min-w-0 break-words">
                  {text || '—'}{' '}
                  <button type="button" className="text-xs text-accent hover:underline" onClick={() => setStep(s)}>
                    {t('common.edit')}
                  </button>
                </dd>
              </div>
            ))}
          </dl>
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="text-sm">
              {t('backupJobs.name')}
              <input className={inputCls} value={d.name} maxLength={NAME_MAX} placeholder={t('backupJobs.namePlaceholder')} onChange={(e) => set('name', e.target.value)} />
              <span className="mt-1 block text-xs text-muted">{t('backupWizard.nameHelp')}</span>
            </label>
            <label className="text-sm">
              {t('backupJobs.compression')}
              <select className={inputCls} value={d.compression} onChange={(e) => set('compression', e.target.value as BackupCompression)}>
                <option value="off">{t('backupJobs.compressionOff')}</option>
                <option value="auto">{t('backupJobs.compressionAuto')}</option>
                <option value="strong">{t('backupJobs.compressionStrong')}</option>
              </select>
              <span className="mt-1 block text-xs text-muted">{d.compression === 'strong' ? t('backupJobs.compressionStrongHelp') : t('backupJobs.compressionAutoHelp')}</span>
            </label>
          </div>
          <div className="space-y-1">
            <label className="flex items-center gap-2 text-sm">
              <input type="checkbox" className={checkCls} checked={d.kind !== 'folder' || d.encrypt} disabled={d.kind !== 'folder'} onChange={(e) => set('encrypt', e.target.checked)} />
              {t('backupJobs.encrypt')}
            </label>
            <p className="text-xs text-muted">{d.kind === 's3' ? t('backupJobs.encryptAlways') : d.kind === 'rclone' ? t('backupJobs.encryptRclone') : d.kind === 'rustnvr' ? t('backupJobs.encryptRustnvr') : t('backupJobs.encryptHelp')}</p>
          </div>
          <div className="space-y-1">
            <label className="flex items-center gap-2 text-sm">
              <input type="checkbox" className={checkCls} checked={d.enabled} onChange={(e) => set('enabled', e.target.checked)} />
              {t('backupJobs.enabled')}
            </label>
            <p className="text-xs text-muted">{t('backupWizard.enabledHelp')}</p>
          </div>
          <AdvancedFold count={7}>
            <div className="grid gap-3 sm:grid-cols-2">
              <label className="text-sm">
                {t('backupJobs.maxRate')}
                <input type="number" min={1} className={inputCls} value={d.maxKbps} placeholder={t('backupJobs.noLimit')} onChange={(e) => set('maxKbps', e.target.value)} />
                <span className="mt-1 block text-xs text-muted">{t('backupWizard.maxRateHelp')}</span>
              </label>
              <label className="text-sm">
                {t('backupJobs.alertHours')}
                <input type="number" min={1} max={720} className={inputCls} value={d.alertHours} onChange={(e) => set('alertHours', Number(e.target.value))} />
              </label>
              <label className="text-sm">
                {t('backupJobs.verifyDays')}
                <input type="number" min={1} max={30} className={inputCls} value={d.verifyDays} onChange={(e) => set('verifyDays', Number(e.target.value))} />
              </label>
              <label className="text-sm">
                {t('backupJobs.keepConfigs')}
                <input type="number" min={1} max={365} className={inputCls} value={d.keepConfigs} onChange={(e) => set('keepConfigs', Number(e.target.value))} />
              </label>
              <label className="text-sm">
                {t('backupJobs.configEvery')}
                <input type="number" min={1} max={30} className={inputCls} value={d.configEvery} placeholder={t('backupJobs.atEachChange')} onChange={(e) => set('configEvery', e.target.value)} />
              </label>
              <label className="text-sm">
                {t('backupJobs.keepDatabases')}
                <input type="number" min={1} max={365} className={inputCls} value={d.keepDatabases} onChange={(e) => set('keepDatabases', Number(e.target.value))} />
              </label>
              <label className="text-sm">
                {t('backupJobs.databaseHours')}
                <input type="number" min={1} max={168} className={inputCls} value={d.databaseHours} onChange={(e) => set('databaseHours', Number(e.target.value))} />
              </label>
            </div>
          </AdvancedFold>
        </div>
      )}

      {problems[step] && <p className="text-xs text-warn">{problems[step]}</p>}
      <div className="flex flex-wrap items-center gap-2 border-t border-line pt-3">
        <Button icon={<ChevronLeft className="size-4" />} disabledReason={index === 0 ? t('backupWizard.firstStep') : null} onClick={() => setStep(WIZARD_STEPS[index - 1] ?? 'what')}>
          {t('backupWizard.back')}
        </Button>
        {!last && (
          <Button variant={initial ? 'secondary' : 'primary'} disabledReason={problems[step]} onClick={() => setStep(WIZARD_STEPS[index + 1] ?? 'summary')}>
            {t('backupWizard.next')}
            <ChevronRight className="size-4" aria-hidden />
          </Button>
        )}
        {(last || initial) && (
          <Button variant="primary" icon={<Save className="size-4" />} disabledReason={saveReason} onClick={() => void save()}>
            {initial ? t('common.save') : t('backupWizard.create')}
          </Button>
        )}
        {error && <span className="text-sm text-err">{error}</span>}
      </div>
    </div>
  )
}
