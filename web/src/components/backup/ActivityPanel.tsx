import { useEffect, useRef, useState } from 'react'
import { describeError } from '../../api/client'
import { getBackupActivity } from '../../api/endpoints'
import { useLive } from '../../data/DataContext'
import { emptyLog, feed, latest, merge, percent, query, type ActivityItem, type ActivityLog, type FeedLine } from '../../lib/activity'
import { LATE_SHOWN_MS } from '../../lib/backup'
import { formatBytes, formatDuration, formatTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import { Link } from '../../lib/router'
import type { BackupJobActivity } from '../../types/api'

/** The activity is read again this often while the tab is shown. */
const REFRESH_MS = 1_500

/** The kind of a file, in words. */
function whatLabel(what: string): string {
  switch (what) {
    case 'video':
      return t('backupActivity.what.video')
    case 'image':
      return t('backupActivity.what.image')
    case 'events':
      return t('backupActivity.what.events')
    case 'database':
      return t('backupActivity.what.database')
    case 'config':
      return t('backupActivity.what.config')
    default:
      return what
  }
}

function useCameraName(): (id: string | null) => string | null {
  const cameras = useLive((s) => s.cameras)
  return (id) => (id ? (cameras.find((c) => c.id === id)?.name ?? id) : null)
}

/** « Jardin – 2027-01-01/20270101T140500.000Z.mp4 (vidéo) ». */
function itemLabel(item: ActivityItem, camera: (id: string | null) => string | null): string {
  const what = whatLabel(item.what)
  const who = camera(item.camera)
  return `${who ? `${who} – ` : ''}${item.name} (${what})`
}

function Line({ line, camera }: { line: FeedLine; camera: (id: string | null) => string | null }) {
  const e = line.entry
  let mark = '•'
  let tone = 'text-muted'
  let text = ''
  if (line.rclone) {
    const l = line.rclone
    mark = 'r'
    tone = l.level === 'ERROR' ? 'text-err' : l.level === 'NOTICE' ? 'text-warn' : 'text-muted'
    text = `rclone${l.level ? ` ${l.level}` : ''} : ${l.text}`
  } else if (e) {
    const name = e.item ? itemLabel(e.item, camera) : ''
    if (e.kind === 'sent') {
      mark = '✓'
      tone = 'text-ok'
      text = t('backupActivity.sent', { name, size: formatBytes(e.bytes), rate: formatBytes(e.rate_bps), duration: formatDuration(e.ms) })
    } else if (e.kind === 'failed') {
      mark = '✗'
      tone = 'text-err'
      text = t('backupActivity.failed', { name, message: e.message ?? '' })
    } else if (e.kind === 'pass_start') {
      text = t('backupActivity.passStart')
    } else if (e.message) {
      mark = '⚠'
      tone = 'text-warn'
      text = t('backupActivity.passFailed', { message: e.message })
    } else {
      text = t('backupActivity.passEnd', { size: formatBytes(e.bytes), duration: formatDuration(e.ms) })
    }
  }
  return (
    <li className="flex gap-2 py-1.5 text-xs">
      <span className="shrink-0 tabular-nums text-muted">{formatTime(line.at, true)}</span>
      <span className={`w-3 shrink-0 text-center ${tone}`} aria-hidden>
        {mark}
      </span>
      <span className="min-w-0 break-words">
        {line.job && <span className="text-muted">{line.job} · </span>}
        {text}
      </span>
    </li>
  )
}

function JobNow({ job, camera }: { job: BackupJobActivity; camera: (id: string | null) => string | null }) {
  const c = job.current
  return (
    <div className="space-y-2 rounded-lg border border-line bg-card p-4">
      <div className="flex items-center justify-between gap-2">
        <span className="text-sm font-medium">{job.name}</span>
        <span className={`text-xs ${job.running ? 'text-accent' : 'text-muted'}`}>{job.running ? t('backupActivity.running') : t('backupActivity.idle')}</span>
      </div>
      {c ? (
        <div className="space-y-1">
          <p className="break-words text-sm">{t('backupActivity.sending', { name: itemLabel(c.item, camera) })}</p>
          <div className="h-2 overflow-hidden rounded bg-line" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent(c.done_bytes, c.total_bytes)}>
            <div className="h-full bg-accent transition-[width]" style={{ width: `${percent(c.done_bytes, c.total_bytes)}%` }} />
          </div>
          <p className="text-xs tabular-nums text-muted">
            {formatBytes(c.done_bytes)} / {formatBytes(c.total_bytes)} · {t('backupJobs.rate', { rate: formatBytes(c.rate_bps) })}
          </p>
        </div>
      ) : (
        <p className="text-xs text-muted">{t('backupActivity.nothingNow')}</p>
      )}
      {job.pending_files > 0 && <p className="text-xs text-muted">{t('backupJobs.pending', { files: job.pending_files, size: formatBytes(job.pending_bytes) })}</p>}
      {job.videos_late_since_ms != null && Date.now() - job.videos_late_since_ms >= LATE_SHOWN_MS && (
        <p className="text-xs text-warn">{t('backupJobs.videosLate', { duration: formatDuration(Date.now() - job.videos_late_since_ms) })}</p>
      )}
    </div>
  )
}

/** Reads the activity every {@link REFRESH_MS} while the page is visible. */
function useActivity(every: number | null): { log: ActivityLog; jobs: BackupJobActivity[]; error: string | null } {
  const [state, setState] = useState<{ log: ActivityLog; jobs: BackupJobActivity[]; error: string | null }>({ log: emptyLog(), jobs: [], error: null })
  const log = useRef(emptyLog())
  useEffect(() => {
    let alive = true
    let busy = false
    const read = () => {
      if (busy || document.visibilityState !== 'visible') return
      busy = true
      const q = query(log.current)
      getBackupActivity(q.since, q.rclone).then(
        (v) => {
          if (!alive) return
          log.current = merge(log.current, v.jobs, v.rclone, v.rclone_last)
          setState({ log: log.current, jobs: v.jobs, error: null })
        },
        (e) => alive && setState((s) => ({ ...s, error: describeError(e) })),
      ).finally(() => (busy = false))
    }
    read()
    if (every === null) return () => void (alive = false)
    const timer = window.setInterval(read, every)
    document.addEventListener('visibilitychange', read)
    return () => {
      alive = false
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', read)
    }
  }, [every])
  return state
}

/** « Activité » tab: the file being sent per job, then every line, newest first. */
export function ActivityPanel() {
  const { log, jobs, error } = useActivity(REFRESH_MS)
  const camera = useCameraName()
  const lines = feed(log)
  return (
    <div className="space-y-3">
      {error && <p className="text-sm text-err">{error}</p>}
      {jobs.map((j) => (
        <JobNow key={j.id} job={j} camera={camera} />
      ))}
      <section className="rounded-lg border border-line bg-card p-4">
        <h3 className="mb-1 text-sm font-medium">{t('backupActivity.journal')}</h3>
        {lines.length === 0 ? (
          <p className="text-xs text-muted">{t('backupActivity.empty')}</p>
        ) : (
          <ul className="divide-y divide-line">
            {lines.map((l) => (
              <Line key={l.id} line={l} camera={camera} />
            ))}
          </ul>
        )}
      </section>
    </div>
  )
}

/** The 3 last lines, in the bell: read once when it opens. */
export function BackupLatest() {
  const { log, jobs } = useActivity(null)
  const camera = useCameraName()
  const lines = latest(log)
  const current = jobs.find((j) => j.current)?.current
  if (lines.length === 0 && !current) return null
  return (
    <div className="border-t border-line px-4 py-2">
      <div className="flex items-center justify-between">
        <span className="text-xs font-semibold">{t('topbar.backupSection')}</span>
        <Link to="/backup?tab=activity" className="text-xs text-accent hover:underline">
          {t('backupActivity.seeAll')}
        </Link>
      </div>
      {current && (
        <p className="break-words py-1 text-xs">
          {t('backupActivity.sending', { name: itemLabel(current.item, camera) })} · {percent(current.done_bytes, current.total_bytes)} % · {t('backupJobs.rate', { rate: formatBytes(current.rate_bps) })}
        </p>
      )}
      <ul>
        {lines.map((l) => (
          <Line key={l.id} line={l} camera={camera} />
        ))}
      </ul>
    </div>
  )
}
