import { useLive } from '../data/DataContext'
import type { Tone } from '../components/ui/StatusIndicator'
import { t } from '../lib/i18n'

export interface GlobalStatus {
  tone: Tone
  label: string
  detail: string
  /** Cameras on and not paused by hand, and how many of them are online. */
  counts?: { online: number; expected: number; paused: number }
}

/** Overall NVR state shown in the top bar, derived from real live data only. */
export function useGlobalStatus(): GlobalStatus {
  const connection = useLive((s) => s.connection)
  const error = useLive((s) => s.error)
  const authRequired = useLive((s) => s.authRequired)
  const cameras = useLive((s) => s.cameras)
  const loaded = useLive((s) => s.loaded)

  if (authRequired) return { tone: 'warn', label: t('Authentification requise', 'Sign-in required'), detail: t('Rechargez la page pour vous identifier.', 'Reload the page to sign in.') }
  if (error && connection !== 'open') return { tone: 'err', label: t('Connexion perdue', 'Connection lost'), detail: error }
  if (!loaded) return { tone: 'neutral', label: t('Connexion…', 'Connecting…'), detail: t('Connexion au serveur RustNVR', 'Connecting to the RustNVR server') }
  const on = cameras.filter((c) => c.enabled)
  // A camera paused by hand is not a fault: neither offline nor expected.
  const enabled = on.filter((c) => c.status !== 'paused')
  const online = enabled.filter((c) => c.status === 'online').length
  const counts = { online, expected: enabled.length, paused: on.length - enabled.length }
  const pausedNote = counts.paused > 0 ? t(` ${counts.paused} caméra(s) en pause.`, ` ${counts.paused} camera(s) paused.`) : ''
  const writeErrors = enabled.some((c) => (c.recorder?.write_errors ?? 0) > 0)
  if (on.length === 0) return { tone: 'neutral', label: t('Aucune caméra', 'No camera'), detail: t('Aucune caméra activée dans la configuration.', 'No camera on in the configuration.') }
  if (enabled.length === 0) return { tone: 'neutral', label: t('Caméras en pause', 'Cameras paused'), detail: t('Toutes les caméras activées sont en pause.', 'Every camera that is on is paused.'), counts }
  if (online === 0) return { tone: 'err', label: t('Aucune caméra en ligne', 'No camera online'), detail: t(`${enabled.length} caméra(s) hors ligne.`, `${enabled.length} camera(s) offline.`) + pausedNote, counts }
  if (online < enabled.length) return { tone: 'warn', label: t('Dégradé', 'Degraded'), detail: t(`${enabled.length - online} caméra(s) hors ligne.`, `${enabled.length - online} camera(s) offline.`) + pausedNote, counts }
  if (writeErrors) return { tone: 'warn', label: t('Dégradé', 'Degraded'), detail: t("Des erreurs d'écriture ont eu lieu depuis le démarrage.", "Write errors happened since startup."), counts }
  if (enabled.some((c) => c.motion.paused)) return { tone: 'warn', label: t('Détection en pause', 'Detection paused'), detail: t('La détection de mouvement est en pause sur toutes les caméras.', 'Motion detection is paused on every camera.'), counts }
  if (connection === 'polling') return { tone: 'warn', label: t('Opérationnel', 'Operational'), detail: t('Temps réel interrompu : actualisation toutes les 10 s.', 'Real time interrupted: refreshed every 10 s.') + pausedNote, counts }
  return { tone: 'ok', label: t('Opérationnel', 'Operational'), detail: t('Toutes les caméras activées sont en ligne.', 'All cameras that are on are online.') + pausedNote, counts }
}
