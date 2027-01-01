import { Download, RefreshCw } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { describeError } from '../../api/client'
import { installRclone } from '../../api/endpoints'
import { t } from '../../lib/i18n'
import type { RcloneView } from '../../types/api'
import { Button } from '../ui/Button'

/** How often the state is read again while rclone is being installed. */
const WATCH_MS = 3000
/** An installation done this long ago is not the reason rclone is missing now. */
const RECENT_MS = 30 * 60_000

/**
 * rclone absent: the button that has it installed (installation made by
 * install.sh, `POST /rclone/install`), else the command to type. `onChanged`
 * reads `GET /rclone` again, which finds rclone once installed.
 */
export function RcloneInstall({ view, onChanged, compact = false }: { view: RcloneView; onChanged: () => void; compact?: boolean }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const s = view.install.state
  const underWay = s?.state === 'requested' || s?.state === 'running'
  // The parent gives a new function at each render: the timer keeps the last.
  const changed = useRef(onChanged)
  useEffect(() => {
    changed.current = onChanged
  }, [onChanged])
  useEffect(() => {
    if (!underWay) return
    const timer = window.setInterval(() => changed.current(), WATCH_MS)
    return () => window.clearInterval(timer)
  }, [underWay])

  const install = async () => {
    setBusy(true)
    setError(null)
    try {
      await installRclone()
      onChanged()
    } catch (e) {
      setError(describeError(e))
      // Already installed, or under way: show what is.
      onChanged()
    } finally {
      setBusy(false)
    }
  }
  const wait = busy ? t('backupSettings.pleaseWait') : null
  const check = (
    <Button size="sm" icon={<RefreshCw className="size-3.5" />} disabledReason={wait} onClick={onChanged}>
      {t('rclone.checkAgain')}
    </Button>
  )

  return (
    <div className="space-y-2 rounded-md border border-line bg-bg-2 p-3 text-sm">
      {!compact && <p className="text-muted">{view.problem ?? t('rclone.absent')}</p>}
      {underWay ? (
        <p className="flex items-center gap-2 text-accent">
          <RefreshCw className="size-4 animate-spin" aria-hidden />
          {s?.state === 'requested' ? t('rclone.installRequested') : t('rclone.installRunning')}
        </p>
      ) : (
        <>
          {s?.state === 'failed' && (
            <div className="space-y-1">
              <p className="text-err">{t('rclone.installFailed')}</p>
              {s.message && <pre className="max-h-40 overflow-auto rounded bg-bg p-2 font-mono text-xs whitespace-pre-wrap">{s.message}</pre>}
            </div>
          )}
          {s?.state === 'done' && s.at_ms !== null && Date.now() - s.at_ms < RECENT_MS && <p className="text-warn">{t('rclone.installDoneNotFound')}</p>}
          {view.install.can_install ? (
            <>
              <p className="text-xs text-muted">{t('rclone.installHelp')}</p>
              <div className="flex flex-wrap gap-2">
                <Button size="sm" variant="primary" icon={<Download className="size-3.5" />} disabledReason={wait} onClick={() => void install()}>
                  {s?.state === 'failed' ? t('rclone.installRetry') : t('rclone.install')}
                </Button>
                {check}
              </div>
            </>
          ) : (
            <>
              <p className="text-xs text-muted">
                {t('rclone.installByHand')} <code className="text-fg">apt install rclone</code>
              </p>
              <div className="flex flex-wrap gap-2">{check}</div>
            </>
          )}
        </>
      )}
      {error && <p className="text-xs text-err">{error}</p>}
    </div>
  )
}
