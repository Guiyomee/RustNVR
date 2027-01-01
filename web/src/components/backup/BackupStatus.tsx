import { AlertTriangle, CheckCircle2, CirclePause, DatabaseBackup, Loader2, Plus, ShieldCheck, ShieldAlert } from 'lucide-react'
import { globalState } from '../../lib/backup'
import { t } from '../../lib/i18n'
import type { BackupsView } from '../../types/api'
import { Button } from '../ui/Button'
import { agoText } from './words'

const TONES = {
  ok: 'border-ok/40 bg-ok/10 text-ok',
  running: 'border-accent/40 bg-accent/10 text-accent',
  warn: 'border-warn/40 bg-warn/10 text-warn',
  err: 'border-err/40 bg-err/10 text-err',
  off: 'border-line bg-bg-2 text-muted',
} as const

/** Top of the page: are the backups fine, when was the last one, the 3-2-1 rule, and « + New backup ». */
export function BackupStatus({ view, now, addReason, onAdd }: { view: BackupsView; now: number; addReason: string | null; onAdd: () => void }) {
  const g = globalState(view.jobs)
  const add = (
    <Button variant="primary" icon={<Plus className="size-4" />} disabledReason={addReason} onClick={onAdd}>
      {t('backupPage.newJob')}
    </Button>
  )
  if (g.tone === 'empty')
    return (
      <div className="flex flex-col items-start gap-3 rounded-lg border border-line bg-card p-5 sm:flex-row sm:items-center">
        <DatabaseBackup className="size-10 shrink-0 text-accent" strokeWidth={1.5} aria-hidden />
        <div className="min-w-0 flex-1 space-y-1">
          <p className="font-medium">{t('backupPage.emptyTitle')}</p>
          <p className="text-sm text-muted">{t('backupPage.emptyText')}</p>
        </div>
        {add}
      </div>
    )
  const r = view.rule_321
  const headline =
    g.tone === 'ok'
      ? t('backupPage.allGood')
      : g.tone === 'running'
        ? t('backupPage.running', { count: g.running })
        : g.tone === 'off'
          ? t('backupPage.allOff')
          : t('backupPage.problems', { count: g.problems })
  const icon =
    g.tone === 'ok' ? (
      <CheckCircle2 className="size-8" aria-hidden />
    ) : g.tone === 'running' ? (
      <Loader2 className="size-8 animate-spin" aria-hidden />
    ) : g.tone === 'off' ? (
      <CirclePause className="size-8" aria-hidden />
    ) : (
      <AlertTriangle className="size-8" aria-hidden />
    )
  return (
    <div className="space-y-3 rounded-lg border border-line bg-card p-4">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center">
        <div className={`flex size-12 shrink-0 items-center justify-center rounded-full border ${TONES[g.tone]}`}>{icon}</div>
        <div className="min-w-0 flex-1">
          <p className="text-base font-medium">{headline}</p>
          <p className="text-sm text-muted">{g.lastSuccessMs ? t('backupPage.lastSuccess', { ago: agoText(g.lastSuccessMs, now) }) : t('backupPage.noSuccess')}</p>
        </div>
        {add}
      </div>
      <div className={`flex items-start gap-2 text-xs ${r.ok ? 'text-ok' : 'text-muted'}`}>
        {r.ok ? <ShieldCheck className="size-4 shrink-0" aria-hidden /> : <ShieldAlert className="size-4 shrink-0 text-warn" aria-hidden />}
        <p>
          {r.ok
            ? t('backupPage.ruleOk')
            : `${t('backupPage.rule', { copies: r.copies, media: r.media, offsite: r.offsite ? t('backupJobs.offsiteYes') : t('backupJobs.offsiteNo') })} ${r.copies < 3 ? t('backupJobs.adviceCopies') : r.media < 2 ? t('backupJobs.adviceMedia') : t('backupJobs.adviceOffsite')}`}
        </p>
      </div>
    </div>
  )
}
