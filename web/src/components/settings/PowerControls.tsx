import { Power, RotateCcw } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { getPower, restartServer, stopServer } from '../../api/endpoints'
import { useCapability, useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { t } from '../../lib/i18n'
import type { PowerInfo } from '../../types/api'
import { Button } from '../ui/Button'
import { ConfirmDialog } from '../ui/Modal'

type Asked = 'restart' | 'stop'

/** Why a button cannot be used here, in the interface's language (null: it can). */
function reasons(manager: PowerInfo['manager']): Record<Asked, string | null> {
  const ha = t('powerControls.inHomeAssistantSettingsApps')
  switch (manager) {
    case 'systemd':
      return { restart: null, stop: null }
    case 'docker':
      return { restart: null, stop: t('powerControls.underDockerTheContainerWould') }
    case 'home_assistant':
      return { restart: ha, stop: ha }
    default:
      return { restart: t('powerControls.rustNVRWasStartedByHand'), stop: null }
  }
}

/** Waits for the server to answer again, then reloads the page. */
async function reloadWhenBack(): Promise<void> {
  await new Promise((r) => window.setTimeout(r, 4000))
  for (let i = 0; i < 90; i++) {
    try {
      await getPower()
      window.location.reload()
      return
    } catch {
      await new Promise((r) => window.setTimeout(r, 2000))
    }
  }
}

/** « Redémarrer » and « Arrêter » buttons (Paramètres → Système, administrators). */
export function PowerControls() {
  const demo = useIsDemo()
  const offered = useCapability('power') === true
  const info = useAsync(() => (demo || !offered ? Promise.resolve(null) : getPower()), [demo, offered])
  const [confirm, setConfirm] = useState<Asked | null>(null)
  const [done, setDone] = useState<Asked | null>(null)
  const [error, setError] = useState<string | null>(null)

  if (demo) return <p className="text-sm text-muted">{t('common.notAvailableInDemoMode')}</p>
  if (!offered) return <p className="text-sm text-muted">{t('powerControls.thisServerDoesNotOffer')}</p>
  if (!info.data) return <p className="text-sm text-muted">{info.error ? describeError(info.error) : t('common.loading')}</p>
  const why = reasons(info.data.manager)

  const go = async (asked: Asked) => {
    setConfirm(null)
    setError(null)
    try {
      await (asked === 'restart' ? restartServer() : stopServer())
      setDone(asked)
      if (asked === 'restart') void reloadWhenBack()
    } catch (e) {
      setError(describeError(e))
    }
  }

  if (done === 'restart') return <p className="text-sm text-warn">{t('powerControls.restartingThePageReloadsOnce')}</p>
  if (done === 'stop')
    return (
      <p className="text-sm text-warn">
        {t('powerControls.rustNVRIsStoppedNoRecording')}
        <code className="font-mono">systemctl start rustnvr</code>
      </p>
    )

  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap gap-2">
        <Button size="sm" icon={<RotateCcw className="size-4" />} disabledReason={why.restart} onClick={() => setConfirm('restart')}>
          {t('powerControls.restartRustNVR')}
        </Button>
        <Button size="sm" variant="danger" icon={<Power className="size-4" />} disabledReason={why.stop} onClick={() => setConfirm('stop')}>
          {t('powerControls.stopRustNVR')}
        </Button>
      </div>
      {error && <p className="text-xs text-err">{error}</p>}
      <ConfirmDialog
        open={confirm === 'restart'}
        title={t('powerControls.restartRustNVR2')}
        message={t('powerControls.recordingPausesForAboutTen')}
        confirmLabel={t('powerControls.restart')}
        onConfirm={() => void go('restart')}
        onCancel={() => setConfirm(null)}
      />
      <ConfirmDialog
        open={confirm === 'stop'}
        title={t('powerControls.stopRustNVR2')}
        message={t('powerControls.noCameraIsRecordedAny')}
        confirmLabel={t('powerControls.stop')}
        danger
        onConfirm={() => void go('stop')}
        onCancel={() => setConfirm(null)}
      />
    </div>
  )
}
