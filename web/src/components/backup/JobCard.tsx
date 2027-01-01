import { AlertTriangle, CheckCircle2, CircleDashed, CirclePause, Loader2, MoreHorizontal, Pencil, Play, RotateCcw, ScanSearch, Trash2, Wifi } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import { describeError } from '../../api/client'
import { confirmBackupDeletes, deleteBackupJob, runBackupJob, testBackupJob, verifyBackupJob } from '../../api/endpoints'
import { jobState, videoDelay, type JobState } from '../../lib/backup'
import { formatBytes, formatDateTime, formatDuration } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { BackupJobView, BackupsView } from '../../types/api'
import { Button } from '../ui/Button'
import { ConfirmDialog } from '../ui/Modal'
import { agoText, atText, whatText } from './words'

const STATES: Record<JobState, { label: string; tone: string; icon: ReactNode }> = {
  ok: { label: t('backupPage.stateOk'), tone: 'border-ok/40 bg-ok/10 text-ok', icon: <CheckCircle2 className="size-3.5" aria-hidden /> },
  running: { label: t('backupPage.stateRunning'), tone: 'border-accent/40 bg-accent/10 text-accent', icon: <Loader2 className="size-3.5 animate-spin" aria-hidden /> },
  waiting: { label: t('backupPage.stateWaiting'), tone: 'border-line bg-bg-2 text-muted', icon: <CircleDashed className="size-3.5" aria-hidden /> },
  warn: { label: t('backupPage.stateWarn'), tone: 'border-warn/40 bg-warn/10 text-warn', icon: <AlertTriangle className="size-3.5" aria-hidden /> },
  alert: { label: t('backupPage.stateAlert'), tone: 'border-err/40 bg-err/10 text-err', icon: <AlertTriangle className="size-3.5" aria-hidden /> },
  off: { label: t('backupPage.stateOff'), tone: 'border-line bg-bg-2 text-muted', icon: <CirclePause className="size-3.5" aria-hidden /> },
}

/** One backup job: its state at a glance, then its actions; the figures under « More ». */
export function JobCard({ job, now, onView, onEdit, onRestore }: { job: BackupJobView; now: number; onView: (v: BackupsView) => void; onEdit: () => void; onRestore: (() => void) | null }) {
  const [busy, setBusy] = useState<string | null>(null)
  const [more, setMore] = useState(false)
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null)
  const s = job.status
  const state = STATES[jobState(job)]
  const act = async (what: string, f: () => Promise<BackupsView | string>, done: string) => {
    setBusy(what)
    setMessage(null)
    try {
      const r = await f()
      if (typeof r === 'string') setMessage({ ok: true, text: t('backupJobs.testOk', { target: r }) })
      else {
        onView(r)
        setMessage({ ok: true, text: done })
      }
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    } finally {
      setBusy(null)
    }
  }
  const [asking, setAsking] = useState(false)
  const remove = () => {
    setAsking(false)
    void act('delete', () => deleteBackupJob(job.id), t('backupJobs.deleted'))
  }
  const wait = busy ? t('backupSettings.pleaseWait') : null
  const off = !job.enabled ? t('backupJobs.jobOff') : wait
  const next = !job.enabled ? null : s?.next_pass_ms ? atText(s.next_pass_ms, now) : job.mode === 'instant' ? t('backupPage.continuous') : null
  // Progress of a pass: what is on the backup against what still waits.
  const total = s ? s.sent_bytes + s.pending_bytes : 0
  const progress = s?.running && total > 0 ? Math.round((s.sent_bytes / total) * 100) : null
  const delay = videoDelay(job, now)

  return (
    <li className={`space-y-3 rounded-lg border bg-card p-4 ${job.alert ? 'border-err/50' : 'border-line'}`}>
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0 space-y-1">
          <p className="flex flex-wrap items-center gap-2">
            <span className="font-medium">{job.name}</span>
            <span className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-xs ${state.tone}`}>
              {state.icon}
              {state.label}
            </span>
          </p>
          <p className="break-words text-sm">
            {whatText(job.contents, job.cameras, job.contents.videos && job.only_events)} <span className="text-muted">→</span> {job.target_label}
          </p>
          <p className="text-xs text-muted">
            {t('backupPage.last', { ago: agoText(s?.last_success_ms, now) })}
            {next && ` · ${t('backupJobs.next', { at: next })}`}
          </p>
          {delay !== null && (
            <p className={`text-xs ${delay > 0 ? 'text-warn' : 'text-muted'}`}>
              {delay > 0 ? t('backupJobs.videosLate', { duration: formatDuration(delay) }) : t('backupJobs.videosUpToDate')}
            </p>
          )}
        </div>
      </div>

      {progress !== null && s && (
        <div className="space-y-1">
          <div className="h-1.5 overflow-hidden rounded-full bg-bg-2">
            <div className="h-full rounded-full bg-accent" style={{ width: `${progress}%` }} />
          </div>
          <p className="text-xs text-muted">{t('backupJobs.pending', { files: s.pending_files, size: formatBytes(s.pending_bytes) })}</p>
        </div>
      )}

      {job.alert && <p className="text-sm text-err">{job.alert}</p>}
      {s?.last_error && !job.alert && <p className="text-sm text-err">{s.last_error}</p>}
      {s?.verify_problem && (
        <p className="text-sm text-warn">
          {t('backupJobs.lastVerify')} {s.verify_problem}
        </p>
      )}
      {s && s.unbackable.length > 0 && <p className="text-xs text-warn">{t('backupJobs.unbackable', { cameras: s.unbackable.join(', ') })}</p>}
      {s?.deletes_blocked && (
        <div className="flex flex-wrap items-center gap-2 rounded-md border border-warn/50 bg-warn/10 p-2 text-xs text-warn">
          <span className="flex-1">{s.deletes_blocked}</span>
          <Button size="sm" disabledReason={wait} onClick={() => void act('confirm', () => confirmBackupDeletes(job.id), t('backupJobs.confirmed'))}>
            {t('backupJobs.confirmDeletes')}
          </Button>
        </div>
      )}

      <div className="flex flex-wrap gap-1.5">
        <Button size="sm" variant="primary" icon={<Play className="size-3.5" />} disabledReason={off ?? (s?.running ? t('backupPage.alreadyRunning') : null)} onClick={() => void act('run', () => runBackupJob(job.id), t('backupJobs.started'))}>
          {t('backupJobs.runNow')}
        </Button>
        {onRestore && (
          <Button size="sm" icon={<RotateCcw className="size-3.5" />} disabledReason={wait} onClick={onRestore}>
            {t('backupJobs.restore')}
          </Button>
        )}
        <Button size="sm" icon={<Pencil className="size-3.5" />} disabledReason={wait} onClick={onEdit}>
          {t('common.edit')}
        </Button>
        <Button size="sm" variant="ghost" icon={<MoreHorizontal className="size-3.5" />} aria-expanded={more} onClick={() => setMore(!more)}>
          {more ? t('backupPage.less') : t('backupPage.more')}
        </Button>
      </div>

      {more && (
        <div className="space-y-3 rounded-md border border-dashed border-line p-3">
          {s && (
            <dl className="grid gap-x-4 gap-y-0.5 text-xs text-muted sm:grid-cols-2">
              <div>
                {t('backupJobs.lastSuccess')} {s.last_success_ms ? formatDateTime(s.last_success_ms) : t('backupJobs.never')}
              </div>
              <div>{t('backupJobs.onTarget', { files: s.sent_files, size: formatBytes(s.sent_bytes) })}</div>
              {s.pending_files > 0 && <div>{t('backupJobs.pending', { files: s.pending_files, size: formatBytes(s.pending_bytes) })}</div>}
              {s.rate_bps > 0 && <div>{t('backupJobs.rate', { rate: formatBytes(s.rate_bps) })}</div>}
              {s.free_bytes !== null && <div>{t('backupJobs.free', { size: formatBytes(s.free_bytes) })}</div>}
              <div>
                {t('backupJobs.lastVerify')} {s.last_verify_ms ? formatDateTime(s.last_verify_ms) : t('backupJobs.never')}
                {s.last_verify_ms && !s.verify_problem ? ` · ${t('backupJobs.verifyOk')}` : ''}
              </div>
            </dl>
          )}
          <div className="flex flex-wrap gap-1.5">
            <Button size="sm" icon={<ScanSearch className="size-3.5" />} disabledReason={off ?? (s?.running ? t('backupJobs.running') : null)} onClick={() => void act('verify', () => verifyBackupJob(job.id), t('backupJobs.verifyStarted'))}>
              {t('backupJobs.verifyNow')}
            </Button>
            <Button size="sm" icon={<Wifi className="size-3.5" />} disabledReason={wait} onClick={() => void act('test', () => testBackupJob(job.id).then((r) => r.target), '')}>
              {t('backupJobs.test')}
            </Button>
            <Button size="sm" variant="danger" icon={<Trash2 className="size-3.5" />} disabledReason={wait} onClick={() => setAsking(true)}>
              {t('common.delete')}
            </Button>
          </div>
          <p className="text-xs text-muted">{t('backupPage.moreHelp')}</p>
        </div>
      )}
      {message && message.text && <p className={`text-xs ${message.ok ? 'text-ok' : 'text-err'}`}>{message.text}</p>}
      <ConfirmDialog
        open={asking}
        danger
        title={t('backupJobs.deleteTitle')}
        message={t('backupJobs.deleteConfirm', { name: job.name })}
        confirmLabel={t('common.delete')}
        onConfirm={remove}
        onCancel={() => setAsking(false)}
      />
    </li>
  )
}
