// The sentences of the backup page: what a job saves, when, how long.
import { agoParts, contentParts, sentence } from '../../lib/backup'
import { formatDateTime, formatTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { BackupContents, BackupRetention, BackupSchedule } from '../../types/api'

/** « Vidéos, images et configuration ». */
export function whatText(contents: BackupContents, cameras: string[] | null | undefined, onlyEvents: boolean | undefined): string {
  const words = contentParts({ contents }).map((p) => {
    if (p === 'images') return t('backupPage.partImages')
    if (p === 'events') return t('backupPage.partEvents')
    if (p === 'config') return t('backupPage.partConfig')
    const videos = onlyEvents ? t('backupPage.partVideosEvents') : t('backupPage.partVideos')
    return cameras ? `${videos} ${t('backupPage.partCameras', { count: cameras.length })}` : videos
  })
  return sentence(words, t('backupPage.and'))
}

/** « Dès qu'un enregistrement est terminé », « Tous les jours, de 1 h à 6 h ». */
export function whenText(mode: 'instant' | 'scheduled', schedule: BackupSchedule | null | undefined): string {
  if (mode === 'instant' || !schedule) return t('backupPage.whenInstant')
  const names = [t('backupJobs.mon'), t('backupJobs.tue'), t('backupJobs.wed'), t('backupJobs.thu'), t('backupJobs.fri'), t('backupJobs.sat'), t('backupJobs.sun')]
  const days = schedule.days.length === 7 ? t('backupPage.everyDay') : schedule.days.map((d) => names[d - 1]).join(', ')
  return t('backupPage.whenScheduled', { days, start: schedule.start_hour, end: schedule.end_hour })
}

/** « Comme le serveur », « 90 jours, 500 Go au plus ». */
export function keepText(retention: BackupRetention, maxSizeGb: number | null | undefined): string {
  const base = retention.kind === 'follow' ? t('backupPage.keepFollow') : retention.kind === 'days' ? t('backupPage.keepDays', { days: retention.days }) : t('backupPage.keepForever')
  return maxSizeGb ? `${base}, ${t('backupPage.keepMax', { size: maxSizeGb })}` : base
}

/** « il y a 12 min », or « jamais ». */
export function agoText(ms: number | null | undefined, now: number): string {
  if (!ms) return t('backupJobs.never')
  const a = agoParts(ms, now)
  return a.unit === 'now' ? t('backupPage.agoNow') : a.unit === 'minutes' ? t('backupPage.agoMinutes', { n: a.n }) : a.unit === 'hours' ? t('backupPage.agoHours', { n: a.n }) : t('backupPage.agoDays', { n: a.n })
}

/** « 03:00 » today, the date and time otherwise. */
export function atText(ms: number, now: number): string {
  return new Date(ms).toDateString() === new Date(now).toDateString() ? formatTime(ms) : formatDateTime(ms)
}
