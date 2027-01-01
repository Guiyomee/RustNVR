import { FolderOpen, KeyRound, RotateCcw } from 'lucide-react'
import { useEffect, useState, type ReactNode } from 'react'
import { describeError } from '../api/client'
import { getBackups, getRclone } from '../api/endpoints'
import { useAuth, useReadOnly } from '../auth/AuthGate'
import { ActivityPanel } from '../components/backup/ActivityPanel'
import { BackupStatus } from '../components/backup/BackupStatus'
import { JobCard } from '../components/backup/JobCard'
import { PassphraseForm } from '../components/backup/PassphraseForm'
import { BackupJobEditor } from '../components/settings/BackupJobEditor'
import { ConfigFile } from '../components/settings/BackupSettings'
import { RcloneServices } from '../components/settings/RcloneServices'
import { RecoverySheet } from '../components/settings/RecoverySheet'
import { RestorePanel } from '../components/settings/RestorePanel'
import { VaultSettings } from '../components/settings/VaultSettings'
import { Button } from '../components/ui/Button'
import { Card, PageHeader } from '../components/ui/Card'
import { ErrorState, LoadingState, Unavailable } from '../components/ui/States'
import { Tabs } from '../components/ui/Tabs'
import { useCapability, useData, useIsDemo, useLive } from '../data/DataContext'
import { t } from '../lib/i18n'
import { Link, navigate, useLocation } from '../lib/router'
import type { BackupJobView, BackupsView, RcloneView } from '../types/api'

/** The state of the jobs is read again this often while the page is open. */
const REFRESH_MS = 15_000

const TABS = ['jobs', 'activity', 'restore', 'targets', 'receive', 'rescue'] as const
type Tab = (typeof TABS)[number]

function Section({ title, help, children }: { title: string; help?: string; children: ReactNode }) {
  return (
    <section className="space-y-3 rounded-lg border border-line bg-card p-4">
      <div className="space-y-1">
        <h3 className="text-sm font-medium">{title}</h3>
        {help && <p className="text-xs text-muted">{help}</p>}
      </div>
      {children}
    </section>
  )
}

/**
 * « Sauvegarde » (administrators), out of the settings after 2027.01.01:
 * the state of the backups at a glance, the jobs, restoring, the online
 * services, receiving from another RustNVR, the recovery sheet. The old
 * address `/settings?section=backup` shows this page too.
 */
export function BackupPage() {
  const { query } = useLocation()
  const demo = useIsDemo()
  const { user } = useAuth()
  const readOnly = useReadOnly()
  const { capabilities } = useData()
  const vault = useCapability('vault') === true
  const blocked = demo ? t('common.notAvailableInDemoMode2') : readOnly || (user && user.role !== 'admin') ? t('common.administratorsOnly') : null
  const jobsOn = Boolean(capabilities?.backup_jobs) && !blocked
  const restoreOn = Boolean(capabilities?.restore)
  // `capabilities.rclone` says whether rclone worked at the start; asked here
  // while absent, `GET /rclone` finds it once installed (and can install it).
  const rcloneOn = Boolean(capabilities?.backup_jobs)
  const requested = query.get('tab')
  const tab: Tab = (TABS as readonly string[]).includes(requested ?? '') ? (requested as Tab) : 'jobs'
  const choose = (next: Tab) => navigate(next === 'jobs' ? '/backup' : `/backup?tab=${next}`, { replace: true })

  const [view, setView] = useState<BackupsView | null>(null)
  const [error, setError] = useState<unknown>(null)
  const [services, setServices] = useState<RcloneView | null>(null)
  const [editing, setEditing] = useState<BackupJobView | 'new' | null>(null)
  const [restoring, setRestoring] = useState<{ id: string; name: string } | 'open' | null>(null)
  const [sheet, setSheet] = useState(false)
  const [now, setNow] = useState(() => Date.now())
  // Cameras received from another RustNVR are not backed up from here.
  const cameras = useLive((s) => s.cameras)
    .filter((c) => !c.received_from)
    .map((c) => ({ id: c.id, name: c.name ?? c.id }))

  const readServices = () => {
    if (rcloneOn && !blocked) getRclone().then(setServices, (e) => setServices({ available: true, problem: describeError(e), remotes: [], install: { can_install: false, state: null } }))
  }
  useEffect(() => readServices(), [rcloneOn, blocked])
  // The state of the jobs moves: read again while the page is open.
  useEffect(() => {
    if (!jobsOn) return
    const read = () =>
      getBackups().then(
        (v) => {
          setView(v)
          setError(null)
          setNow(Date.now())
        },
        (e) => setError(e),
      )
    void read()
    const timer = window.setInterval(() => void read(), REFRESH_MS)
    return () => window.clearInterval(timer)
  }, [jobsOn])
  const remotes = rcloneOn ? { available: services?.available ?? false, names: services?.remotes.map((r) => r.name) ?? [], view: services, refresh: readServices } : { available: false, names: [] }

  const header = <PageHeader title={t('settings.backup')} description={t('backupPage.description')} />
  if (capabilities && !capabilities.backup)
    return (
      <>
        {header}
        <Card>
          <Unavailable title={t('backupPage.unavailable')} route="/api/v1/backups" />
        </Card>
      </>
    )
  if (blocked)
    return (
      <>
        {header}
        <Card>
          <p className="p-5 text-sm text-muted">{blocked}</p>
        </Card>
      </>
    )

  const addReason = !view ? t('common.loading') : !view.has_passphrase ? t('backupPage.passphraseFirst') : editing ? t('backupJobs.editing') : null
  const startRestore = (job: { id: string; name: string } | 'open') => {
    setRestoring(job)
    choose('restore')
  }

  const jobsTab = !capabilities?.backup_jobs ? (
    <Card>
      <Unavailable title={t('backupPage.unavailable')} route="/api/v1/backups" compact />
    </Card>
  ) : error && !view ? (
    <ErrorState error={error} />
  ) : !view ? (
    <LoadingState />
  ) : view.jobs.length === 0 ? null : (
    <ul className="space-y-3">
      {view.jobs.map((j) => (
        <JobCard key={j.id} job={j} now={now} onView={setView} onEdit={() => setEditing(j)} onRestore={restoreOn ? () => startRestore({ id: j.id, name: j.name }) : null} />
      ))}
    </ul>
  )

  const restoreTab = (
    <div className="space-y-4">
      <Section title={t('backupPage.restoreTitle')} help={t('backupPage.restoreHelp')}>
        {!restoreOn ? (
          <Unavailable title={t('backupPage.restoreUnavailable')} route="/api/v1/restore/open" compact />
        ) : restoring ? (
          <RestorePanel key={restoring === 'open' ? 'open' : restoring.id} job={restoring === 'open' ? null : restoring} destinations={view?.destinations ?? []} remotes={remotes} onClose={() => setRestoring(null)} />
        ) : (
          <div className="flex flex-wrap gap-2">
            {(view?.jobs ?? []).map((j) => (
              <Button key={j.id} icon={<RotateCcw className="size-4" />} onClick={() => setRestoring({ id: j.id, name: j.name })}>
                {t('restore.titleJob', { name: j.name })}
              </Button>
            ))}
            <Button icon={<FolderOpen className="size-4" />} onClick={() => setRestoring('open')}>
              {t('backupJobs.openBackup')}
            </Button>
            <p className="w-full text-xs text-muted">{t('backupPage.openHelp')}</p>
          </div>
        )}
      </Section>
      <Section title={t('backupPage.configFile')} help={t('settings.beforeReinstallingOrMovingTo')}>
        <ConfigFile blocked={null} />
      </Section>
    </div>
  )

  const targetsTab = (
    <div className="space-y-4">
      <Section title={t('backupPage.storageTitle')} help={t('backupPage.storageHelp')}>
        <Link to="/storage" className="text-sm text-accent hover:underline">
          {t('backupPage.openStorage')}
        </Link>
      </Section>
      <section className="rounded-lg border border-line bg-card p-4">
        {!rcloneOn ? <p className="text-sm text-muted">{t('backupJobs.rcloneAbsent')}</p> : services ? <RcloneServices view={services} onChanged={readServices} /> : <LoadingState compact />}
      </section>
    </div>
  )

  const receiveTab = <section className="rounded-lg border border-line bg-card p-4">{vault ? <VaultSettings /> : <p className="text-sm text-muted">{t('backupPage.receiveUnavailable')}</p>}</section>

  const rescueTab = (
    <div className="space-y-4">
      <p className="text-sm text-muted">{t('backupPage.rescueIntro')}</p>
      {view && (
        <Section title={t('backupPage.passphraseTitle')}>
          <PassphraseForm view={view} onSaved={setView} />
        </Section>
      )}
      <Section title={t('backupJobs.recoverySheet')} help={t('backupPage.sheetHelp')}>
        {sheet ? (
          <RecoverySheet onClose={() => setSheet(false)} />
        ) : (
          <Button icon={<KeyRound className="size-4" />} disabledReason={!view ? t('common.loading') : !view.has_key ? t('backupJobs.saveFirst') : null} onClick={() => setSheet(true)}>
            {t('backupPage.showSheet')}
          </Button>
        )}
      </Section>
    </div>
  )

  return (
    <>
      {header}
      <div className="space-y-4">
        {view && !view.has_passphrase && (
          <Section title={t('backupPage.firstStep')} help={t('backupPage.firstStepHelp')}>
            <PassphraseForm view={view} onSaved={setView} />
          </Section>
        )}
        {view && <BackupStatus view={view} now={now} addReason={addReason} onAdd={() => setEditing('new')} />}
        {editing && view ? (
          <BackupJobEditor
            key={editing === 'new' ? 'new' : editing.id}
            initial={editing === 'new' ? null : editing}
            view={view}
            cameras={cameras}
            remotes={remotes}
            onCancel={() => setEditing(null)}
            onSaved={(v) => {
              setView(v)
              setEditing(null)
              choose('jobs')
            }}
          />
        ) : (
          <>
            <Tabs
              tabs={[
                { key: 'jobs' as const, label: t('backupPage.tabJobs') },
                { key: 'activity' as const, label: t('backupPage.tabActivity') },
                { key: 'restore' as const, label: t('backupPage.tabRestore') },
                { key: 'targets' as const, label: t('backupPage.tabTargets') },
                { key: 'receive' as const, label: t('backupPage.tabReceive') },
                { key: 'rescue' as const, label: t('backupPage.tabRescue') },
              ]}
              active={tab}
              onChange={choose}
            />
            {tab === 'jobs' ? jobsTab : tab === 'activity' ? (jobsOn ? <ActivityPanel /> : jobsTab) : tab === 'restore' ? restoreTab : tab === 'targets' ? targetsTab : tab === 'receive' ? receiveTab : rescueTab}
          </>
        )}
      </div>
    </>
  )
}
