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
  const ha = t('Dans Home Assistant : Paramètres → Apps → RustNVR.', 'In Home Assistant: Settings → Apps → RustNVR.')
  switch (manager) {
    case 'systemd':
      return { restart: null, stop: null }
    case 'docker':
      return { restart: null, stop: t('Sous Docker, le conteneur repartirait aussitôt : docker stop rustnvr.', 'Under Docker, the container would start again at once: docker stop rustnvr.') }
    case 'home_assistant':
      return { restart: ha, stop: ha }
    default:
      return { restart: t('RustNVR a été lancé à la main : rien ne le relancerait.', 'RustNVR was started by hand: nothing would start it again.'), stop: null }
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

  if (demo) return <p className="text-sm text-muted">{t('Indisponible en mode démo.', 'Not available in demo mode.')}</p>
  if (!offered) return <p className="text-sm text-muted">{t('Ce serveur ne le permet pas encore.', 'This server does not offer it yet.')}</p>
  if (!info.data) return <p className="text-sm text-muted">{info.error ? describeError(info.error) : t('Chargement…', 'Loading…')}</p>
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

  if (done === 'restart') return <p className="text-sm text-warn">{t('Redémarrage… la page se recharge quand RustNVR répond (quelques secondes).', 'Restarting… the page reloads once RustNVR answers (a few seconds).')}</p>
  if (done === 'stop')
    return (
      <p className="text-sm text-warn">
        {t('RustNVR est arrêté : plus d’enregistrement ni d’interface. Pour le relancer, sur le serveur : ', 'RustNVR is stopped: no recording and no interface any more. To start it again, on the server: ')}
        <code className="font-mono">systemctl start rustnvr</code>
      </p>
    )

  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap gap-2">
        <Button size="sm" icon={<RotateCcw className="size-4" />} disabledReason={why.restart} onClick={() => setConfirm('restart')}>
          {t('Redémarrer RustNVR', 'Restart RustNVR')}
        </Button>
        <Button size="sm" variant="danger" icon={<Power className="size-4" />} disabledReason={why.stop} onClick={() => setConfirm('stop')}>
          {t('Arrêter RustNVR', 'Stop RustNVR')}
        </Button>
      </div>
      {error && <p className="text-xs text-err">{error}</p>}
      <ConfirmDialog
        open={confirm === 'restart'}
        title={t('Redémarrer RustNVR ?', 'Restart RustNVR?')}
        message={t('Les enregistrements s’interrompent une dizaine de secondes, le temps de reconnecter les caméras. Les segments en cours sont terminés proprement.', 'Recording pauses for about ten seconds, while the cameras reconnect. The segments being written are closed cleanly.')}
        confirmLabel={t('Redémarrer', 'Restart')}
        onConfirm={() => void go('restart')}
        onCancel={() => setConfirm(null)}
      />
      <ConfirmDialog
        open={confirm === 'stop'}
        title={t('Arrêter RustNVR ?', 'Stop RustNVR?')}
        message={t('Plus aucune caméra n’est enregistrée et l’interface ne répond plus, jusqu’à une relance sur le serveur (systemctl start rustnvr).', 'No camera is recorded any more and the interface stops answering, until it is started again on the server (systemctl start rustnvr).')}
        confirmLabel={t('Arrêter', 'Stop')}
        danger
        onConfirm={() => void go('stop')}
        onCancel={() => setConfirm(null)}
      />
    </div>
  )
}
