import { Download, ExternalLink, RefreshCw } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { describeError } from '../../api/client'
import { checkUpdates, getUpdates, installUpdate, setUpdates } from '../../api/endpoints'
import { useReadOnly } from '../../auth/AuthGate'
import { useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { formatDateTime } from '../../lib/format'
import type { UpdateStatus } from '../../types/api'
import { Button } from '../ui/Button'
import { Badge, Card, CardHeader } from '../ui/Card'
import { ConfirmDialog } from '../ui/Modal'
import { Switch } from '../ui/Switch'
import { ErrorState, LoadingState } from '../ui/States'
import { t } from '../../lib/i18n'

/** How to install the new version, depending on how RustNVR runs. */
const INSTALL: Record<UpdateStatus['install'], { title: string; steps: string }> = {
  docker: {
    title: t('updatesCard.rustNVRRunsInDocker'),
    steps:
      t('updatesCard.publishedImageGhcrIoGuiyomee'),
  },
  systemd: {
    title: t('updatesCard.rustNVRRunsAsASystemd'),
    steps:
      t('updatesCard.installedFromTheArchiveInstall'),
  },
  other: {
    title: t('updatesCard.manualInstallation'),
    steps: t('updatesCard.fetchTheNewCodeGit'),
  },
}

function Status({ u }: { u: UpdateStatus }) {
  if (!u.repository) return <Badge>{t('common.off')}</Badge>
  if (u.error) return <Badge tone="err">{t('updatesCard.checkFailed')}</Badge>
  if (u.checked_at_ms === null) return <Badge>{t('updatesCard.notCheckedYet')}</Badge>
  if (!u.latest) return <Badge>{t('updatesCard.noVersionPublished')}</Badge>
  if (u.available) return <Badge tone="warn">{t('updatesCard.newVersion')}{u.latest}</Badge>
  return <Badge tone="ok">{t('updatesCard.upToDate')}</Badge>
}

/** How often the state of an update is read while it runs. */
const WATCH_MS = 4000

/** An update asked from the interface: under way, done or failed. */
function InstallProgress({ u, finished }: { u: UpdateStatus; finished: boolean }) {
  const s = u.install_state
  if (finished) {
    return <p className="rounded-md border border-ok/40 bg-ok/10 p-3 text-ok">{t('updatesCard.updateToCurrentFinishedThe', { current: u.current })}</p>
  }
  if (!s) return null
  if (s.state === 'requested' || s.state === 'running') {
    return (
      <p className="flex items-center gap-2 rounded-md border border-accent/40 bg-accent/10 p-3">
        <RefreshCw className="size-4 animate-spin" aria-hidden />
        {t('updatesCard.updateToVersionUnderWay', { version: s.version ?? '?' })}
      </p>
    )
  }
  if (s.state === 'failed') {
    return (
      <div className="space-y-1 rounded-md border border-err/40 bg-err/10 p-3">
        <p className="text-err">
          {t('updatesCard.theLastUpdateFailed')}
          {s.version && ` (${s.version})`}
          {s.at_ms !== null && <span className="text-xs text-muted"> — {formatDateTime(s.at_ms)}</span>}
        </p>
        {s.message && <pre className="max-h-48 overflow-auto rounded bg-bg-2 p-2 font-mono text-xs whitespace-pre-wrap">{s.message}</pre>}
        <p className="text-xs text-muted">{t('updatesCard.rustNVRGoesOnWithIts')}</p>
      </div>
    )
  }
  if (s.state === 'done' && s.version && s.at_ms !== null) {
    return <p className="text-xs text-muted">{t('updatesCard.lastUpdateFromTheInterface', { version: s.version, at_ms: formatDateTime(s.at_ms) })}</p>
  }
  return null
}

/** À propos → Mises à jour: latest version published on the watched repository. */
export function UpdatesCard() {
  const demo = useIsDemo()
  const readOnly = useReadOnly()
  const loaded = useAsync(() => (demo ? Promise.resolve(null) : getUpdates()), [demo])
  const [u, setU] = useState<UpdateStatus | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [confirm, setConfirm] = useState(false)
  const [finished, setFinished] = useState(false)
  // The version running when the page opened: once it changes, the update
  // is done and the page reloads (its interface changed too).
  const startedOn = useRef<string | null>(null)
  useEffect(() => {
    if (loaded.data) {
      setU(loaded.data)
      startedOn.current ??= loaded.data.current
    }
  }, [loaded.data])
  const underWay = u?.install_state?.state === 'requested' || u?.install_state?.state === 'running'
  // While an update runs, read its state again; RustNVR restarting does not
  // answer for a while: that is expected.
  useEffect(() => {
    if (!underWay || finished) return
    const timer = window.setInterval(() => {
      getUpdates().then(
        (next) => {
          setU(next)
          if (startedOn.current && next.current !== startedOn.current) {
            setFinished(true)
            window.setTimeout(() => window.location.reload(), 3000)
          }
        },
        () => undefined,
      )
    }, WATCH_MS)
    return () => window.clearInterval(timer)
  }, [underWay, finished])

  if (demo) return null
  const run = async (action: () => Promise<UpdateStatus>) => {
    setBusy(true)
    setError(null)
    try {
      const next = await action()
      setU(next)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const install = u ? INSTALL[u.install] : null

  return (
    <Card className="lg:col-span-2">
      <CardHeader title={t('updatesCard.updates')} subtitle={t('updatesCard.latestVersionPublishedOnThe')} />
      {loaded.error && !u ? (
        <ErrorState compact error={loaded.error} onRetry={loaded.reload} />
      ) : !u ? (
        <LoadingState compact />
      ) : (
        <div className="space-y-4 px-5 py-4 text-sm">
          <div className="flex flex-wrap items-center gap-x-6 gap-y-2">
            <span>
              <span className="text-muted">{t('updatesCard.installed')}</span>
              {u.current}
            </span>
            <span>
              <span className="text-muted">{t('updatesCard.latestPublished')}</span>
              {u.latest ?? '—'}
              {u.published_at && <span className="text-muted"> ({formatDateTime(Date.parse(u.published_at))})</span>}
            </span>
            <Status u={u} />
            {u.checked_at_ms !== null && <span className="text-xs text-muted">{t('updatesCard.checkedOn')}{formatDateTime(u.checked_at_ms)}</span>}
          </div>
          {u.error && <p className="text-err">{u.error}</p>}

          {u.available && (
            <div className="space-y-3 rounded-md border border-warn/40 bg-warn/5 p-4">
              <p className="font-medium">
                {u.name ?? `RustNVR ${u.latest}`}
                {u.url && (
                  <a className="ml-2 inline-flex items-center gap-1 text-xs text-accent hover:underline" href={u.url} target="_blank" rel="noopener noreferrer">
                    {t('updatesCard.seeOnTheRepository')}<ExternalLink className="size-3" aria-hidden />
                  </a>
                )}
              </p>
              {u.notes && <pre className="max-h-64 overflow-auto rounded bg-bg-2 p-3 font-sans text-xs whitespace-pre-wrap">{u.notes}</pre>}
              {u.can_install && u.latest && (
                <Button
                  variant="primary"
                  icon={<Download className="size-4" />}
                  disabledReason={readOnly ?? (underWay ? t('updatesCard.updateAlreadyUnderWay') : busy ? t('common.inProgress') : null)}
                  onClick={() => setConfirm(true)}
                >
                  {t('updatesCard.updateToLatest', { latest: u.latest })}
                </Button>
              )}
              {install && u.install === 'systemd' && !u.can_install && (
                <p className="text-xs text-muted">
                  {t('updatesCard.oneClickUpdatesWillBe')}
                  <code className="font-mono">pct exec &lt;ctid&gt; -- /usr/local/bin/rustnvr-update --version v{u.current}</code>
                  {t('updatesCard.debian')}
                  <code className="font-mono">sudo rustnvr-update --version v{u.current}</code>).
                </p>
              )}
              {install && (
                <details open={!u.can_install}>
                  <summary className="cursor-pointer text-xs font-medium">{install.title}{u.can_install ? t('updatesCard.orByHand') : t('updatesCard.toInstall')}</summary>
                  <pre className="mt-1 overflow-auto rounded bg-bg-2 p-3 font-mono text-xs whitespace-pre-wrap">{install.steps}</pre>
                </details>
              )}
            </div>
          )}
          <InstallProgress u={u} finished={finished} />

          <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
            <label className="flex items-center gap-2">
              <Switch
                checked={u.repository !== null}
                onChange={(on) => void run(() => setUpdates(on))}
                label={t('updatesCard.checkForNewVersions')}
                busy={busy}
                disabledReason={readOnly}
              />
              <span>{t('updatesCard.checkForNewVersions')}</span>
            </label>
            {u.repository && (
              <a className="inline-flex items-center gap-1 text-xs text-muted hover:text-fg hover:underline" href={u.repository} target="_blank" rel="noopener noreferrer">
                {u.repository.replace(/^https?:\/\//, '')}
                <ExternalLink className="size-3" aria-hidden />
              </a>
            )}
            <Button icon={<RefreshCw className={`size-4 ${busy ? 'animate-spin' : ''}`} />} disabledReason={readOnly ?? (busy ? t('common.inProgress') : !u.repository ? t('updatesCard.checkTurnedOff') : null)} onClick={() => void run(checkUpdates)}>
              {t('updatesCard.checkNow')}
            </Button>
          </div>
          {error && <p className="text-err">{error}</p>}
          <ConfirmDialog
            open={confirm}
            title={t('updatesCard.updateToLatest2', { latest: u.latest ?? '' })}
            confirmLabel={t('updatesCard.update')}
            message={t(
              'updatesCard.rustNVRDownloadsTheNewVersion',
            )}
            onCancel={() => setConfirm(false)}
            onConfirm={() => {
              setConfirm(false)
              if (u.latest) {
                const version = u.latest
                void run(() => installUpdate(version))
              }
            }}
          />
          <p className="text-xs text-muted">
            {t('updatesCard.installedWithInstallShDebian')}<code className="font-mono">[updates] repository</code>{t('updatesCard.tokenOfAPrivateRepository')}<code className="font-mono">token_env</code>{t('updatesCard.text')}
          </p>
        </div>
      )}
    </Card>
  )
}
