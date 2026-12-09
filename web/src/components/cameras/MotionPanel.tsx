import { Camera as CameraIcon, RefreshCw, Save } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { useReadOnly } from '../../auth/AuthGate'
import { getAi, getCameraPhoto, getMotion, setMotion, snapshotUrl } from '../../api/endpoints'
import { formatBytes } from '../../lib/format'
import { useCapability, useData, useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { OBJECT_GROUPS, objectLabel } from '../../lib/objects'
import type { AiView, Camera, MotionSettings } from '../../types/api'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
import { ErrorState, LoadingState } from '../ui/States'
import { CameraPlayer } from './CameraPlayer'
import { LineEditor } from './LineEditor'
import { MaskEditor } from './MaskEditor'
import { ZoneEditor } from './ZoneEditor'
import { ScheduleEditor } from '../ui/ScheduleEditor'
import { t } from '../../lib/i18n'

const DEFAULTS: MotionSettings = { enabled: false, sensitivity: 50, zones: [] }

function sensitivityHelp(s: number): string {
  if (s >= 80) return t('Très sensible : le moindre changement compte (feuillage, pluie, insectes la nuit).', 'Very sensitive: the slightest change counts (leaves, rain, insects at night).')
  if (s >= 40) return t('Équilibrée : une personne ou un véhicule à quelques mètres.', 'Balanced: a person or a vehicle a few metres away.')
  return t('Peu sensible : seuls les grands changements contrastés comptent.', 'Not very sensitive: only large contrasted changes count.')
}

/** Live state of the detection of a camera. */
export function MotionStatus({ camera }: { camera: Camera }) {
  const m = camera.motion
  if (!m.enabled) return <Badge>{t('Détection désactivée', 'Detection off')}</Badge>
  if (m.off_schedule) return <Badge>{t('Hors programmation', 'Outside its schedule')}</Badge>
  if (m.error) return <Badge tone="err">{t('Détection en erreur', 'Detection error')}</Badge>
  if (!m.running) return <Badge tone="warn">{t('Détection en attente du flux', 'Detection waiting for the stream')}</Badge>
  if (m.picture === 'frozen') return <Badge tone="err">{t('Image figée', 'Picture frozen')}</Badge>
  if (m.picture === 'covered') return <Badge tone="err">{t('Image masquée ou noire', 'Picture covered or black')}</Badge>
  return m.active ? <Badge tone="warn">{t('Mouvement en cours', 'Motion now')}</Badge> : <Badge tone="ok">{t('Détection active', 'Detection on')}</Badge>
}

/** Snapshot of the camera, refreshed on demand (the zone editor background). */
function Snapshot({ camera, stamp }: { camera: Camera; stamp: number }) {
  const [failed, setFailed] = useState<number | null>(null)
  if (failed === stamp || camera.status !== 'online') {
    return (
      <div className="flex h-full w-full items-center justify-center bg-[linear-gradient(var(--color-line)_1px,transparent_1px),linear-gradient(90deg,var(--color-line)_1px,transparent_1px)] bg-[size:10%_10%] text-xs text-muted">
        {camera.status === 'online' ? t('Capture indisponible', 'Snapshot unavailable') : t('Caméra hors ligne', 'Camera offline')}
      </div>
    )
  }
  return <img src={snapshotUrl(camera.id, stamp)} alt={t(`Image actuelle de ${camera.name}`, `Current picture of ${camera.name}`)} className="h-full w-full object-fill" onError={() => setFailed(stamp)} />
}


/** Objects recognized for this camera, among those of the AI settings. */
/** Objects the AI settings let cameras choose from (empty when the AI is off). */
function offeredObjects(ai: AiView | null): string[] {
  if (!ai?.active) return []
  return ai.settings.labels.length > 0 ? ai.settings.labels : OBJECT_GROUPS.flatMap((g) => g.labels)
}

function CameraObjects({ offered, value, onChange, disabled }: { offered: string[]; value: string[]; onChange: (v: string[]) => void; disabled: boolean }) {
  if (offered.length === 0) {
    return <p className="text-xs text-muted">{t("Reconnaissance d'objets désactivée (Paramètres → Intelligence artificielle).", "Object recognition off (Settings → Artificial intelligence).")}</p>
  }
  const toggle = (label: string) => onChange(value.includes(label) ? value.filter((l) => l !== label) : [...value, label])
  return (
    <div>
      <div className="flex flex-wrap gap-1.5">
        {offered.map((label) => (
          <label key={label} className={`inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs ${value.includes(label) ? 'border-accent bg-accent/15 text-fg' : 'border-line text-muted'} ${disabled ? 'pointer-events-none opacity-60' : ''}`}>
            <input type="checkbox" className="size-3.5 accent-accent" checked={value.includes(label)} disabled={disabled} onChange={() => toggle(label)} />
            {objectLabel(label)}
          </label>
        ))}
      </div>
      <p className="mt-1 text-xs text-muted">{value.length === 0 ? t('Aucun coché : tous les objets des réglages de l’IA.', 'None ticked: all the objects of the AI settings.') : t('Seuls ces objets comptent pour cette caméra (événements, capteur « Personne »).', 'Only these objects count for this camera (events, « Person » sensor).')}</p>
    </div>
  )
}

/** « Photo pleine résolution de la caméra » and its « Essayer » button. */
function CameraPhotoOption({ camera, checked, width, reason, onChange, onWidth }: { camera: Camera; checked: boolean; width: number; reason: string | null; onChange: (on: boolean) => void; onWidth: (width: number) => void }) {
  const [trying, setTrying] = useState(false)
  const [tried, setTried] = useState<{ url: string; bytes: number; ms: number; size: string } | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  useEffect(() => () => { if (tried) URL.revokeObjectURL(tried.url) }, [tried])
  const noOnvif = camera.ptz !== true
    ? t('Réglez d’abord le port ONVIF de la caméra (Modifier la caméra → ONVIF).', 'Set the camera’s ONVIF port first (Edit the camera → ONVIF).')
    : null
  const tryIt = async () => {
    setTrying(true)
    setFailed(null)
    const started = performance.now()
    try {
      const blob = await getCameraPhoto(camera.id, width)
      setTried({ url: URL.createObjectURL(blob), bytes: blob.size, ms: Math.round(performance.now() - started), size: '' })
    } catch (e) {
      setTried(null)
      setFailed(describeError(e))
    } finally {
      setTrying(false)
    }
  }
  return (
    <div className="space-y-2">
      <label className="flex items-start gap-2 text-sm">
        <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={checked} disabled={reason !== null || (noOnvif !== null && !checked)} onChange={(e) => onChange(e.target.checked)} />
        <span>
          {t('Photo pleine résolution de la caméra (ONVIF)', 'Full-resolution photo from the camera (ONVIF)')}
          <span className="block text-xs text-muted">
            {t('L’image des événements (vignette, IA, notifications, images gardées) est demandée à la caméra elle-même, en pleine définition (à la taille choisie ci-dessous), au lieu d’une image du flux de détection. Si la caméra ne la donne pas en 3 s, l’image habituelle est prise et le journal dit pourquoi. Coût : une requête à la caméra par image.', 'Event pictures (thumbnail, AI, notifications, kept pictures) are asked from the camera itself, in full definition (at the size chosen below), instead of a picture of the detection stream. If the camera does not give it within 3 s, the usual picture is taken and the log says why. Cost: one request to the camera per picture.')}
            {noOnvif && <span className="block">{noOnvif}</span>}
          </span>
        </span>
      </label>
      <div className="ml-6 flex flex-wrap items-center gap-2">
        <label className="flex items-center gap-1.5 text-xs text-muted">
          {t('Taille', 'Size')}
          <select
            className="h-8 rounded border border-line bg-card px-2 text-xs text-fg"
            value={width}
            disabled={reason !== null}
            title={reason ?? t('Plus grand : plus de détails (utile pour un visage ou une plaque), mais des images plus lourdes. L’IA n’y gagne rien : elle analyse en 640 px.', 'Larger: more detail (useful for a face or a plate), but heavier pictures. AI gains nothing: it analyses at 640 px.')}
            onChange={(e) => onWidth(Number(e.target.value))}
          >
            <option value={1280}>{t('1280 px (léger)', '1280 px (light)')}</option>
            <option value={1920}>{t('1920 px (conseillé)', '1920 px (advised)')}</option>
            <option value={0}>{t('Taille d’origine de la caméra', 'The camera’s own size')}</option>
          </select>
        </label>
        <Button size="sm" icon={<CameraIcon className="size-4" />} disabledReason={reason ?? noOnvif ?? (trying ? t('Demande en cours…', 'Asking…') : null)} onClick={() => void tryIt()}>
          {t('Essayer', 'Try')}
        </Button>
        {tried && <span className="text-xs text-muted">{[tried.size, formatBytes(tried.bytes), `${tried.ms} ms`].filter(Boolean).join(' · ')}</span>}
        {failed && <span className="text-xs text-err">{failed}</span>}
      </div>
      {tried && (
        <img
          src={tried.url}
          alt={t(`Photo de ${camera.name}`, `Photo of ${camera.name}`)}
          className="ml-6 max-h-64 rounded border border-line"
          onLoad={(e) => {
            const img = e.currentTarget
            const size = `${img.naturalWidth}×${img.naturalHeight}`
            setTried((old) => (old && old.size !== size ? { ...old, size } : old))
          }}
        />
      )}
    </div>
  )
}

/** Camera page, Détection tab: enable detection, sensitivity, zones. */
export function MotionPanel({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const { source } = useData()
  const available = useCapability('motion_detection') === true
  const viewerReason = useReadOnly()
  const snapshots = useCapability('snapshots') === true
  const ai = useCapability('ai') === true
  const aiView = useAsync(() => (ai && !demo ? getAi() : Promise.resolve(null)), [ai, demo])
  const offered = offeredObjects(aiView.data ?? null)
  // The editors show the whole picture, whatever its shape (5120×1552 dual
  // lens, 4:3 doorbell): zones are fractions of the full picture.
  const aspect = camera.width && camera.height ? camera.width / camera.height : 16 / 9
  const loaded = useAsync(() => (demo || !available ? Promise.resolve(DEFAULTS) : getMotion(camera.id)), [camera.id, demo, available])
  const [draft, setDraft] = useState<MotionSettings | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [shot, setShot] = useState(() => Date.now())

  if (loaded.error) return <ErrorState error={loaded.error} onRetry={loaded.reload} compact />
  if (!loaded.data) return <LoadingState compact />
  const saved = loaded.data
  const s = draft ?? saved
  const dirty = draft !== null && JSON.stringify(draft) !== JSON.stringify(saved)
  const edit = (patch: Partial<MotionSettings>) => {
    setDraft({ ...s, ...patch })
    setError(null)
  }
  const incomplete = s.zones.find((z) => z.points.length < 3)
  const reason = demo
    ? t('Indisponible en mode démo.', 'Not available in demo mode.')
    : viewerReason
      ? viewerReason
    : !available
      ? t("La détection n'est pas disponible sur ce serveur (FFmpeg ou base de données manquant).", "Detection is not available on this server (FFmpeg or database missing).")
      : null

  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      const result = await setMotion(camera.id, s)
      loaded.reload()
      setDraft(null)
      source.store.notify('info', t(`${camera.name} : réglages de détection enregistrés`, `${camera.name}: detection settings saved`), camera.id)
      return result
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-2">
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={s.enabled} disabled={reason !== null} onChange={(e) => edit({ enabled: e.target.checked })} />
            <span>
              {t('Détecter les mouvements sur cette caméra', 'Detect motion on this camera')}
              <span className="block text-xs text-muted">
                {t('Analyse ', 'Analyses ')}{camera.has_sub_stream ? t('du sous-flux', 'the sub stream') : t('du flux principal', 'the main stream')}{t(' quelques fois par seconde, sans IA. Coût : un petit décodage FFmpeg par caméra.', ' a few times per second, without AI. Cost: a small FFmpeg decoding per camera.')}
              </span>
            </span>
          </label>
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={!s.mute_notifications} disabled={reason !== null} onChange={(e) => edit({ mute_notifications: !e.target.checked })} />
            <span>
              {t('Envoyer les notifications de cette caméra', 'Send the notifications of this camera')}
              <span className="block text-xs text-muted">
                {t('Décoché : plus de notification de ses mouvements, objets et passages (Paramètres → Webhooks), mais elle enregistre et garde ses événements. Les pannes sont toujours signalées. Dans Home Assistant : interrupteur « Notifications » de la caméra.', 'Unticked: no more notifications of its motion, objects and crossings (Settings → Webhooks), but it still records and keeps its events. Failures are still reported. In Home Assistant: the camera\'s « Notifications » switch.')}
              </span>
            </span>
          </label>
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={s.timelapse === true} disabled={reason !== null} onChange={(e) => edit({ timelapse: e.target.checked })} />
            <span>
              {t('Time-lapse quotidien', 'Daily time-lapse')}
              <span className="block text-xs text-muted">
                {t('Chaque nuit, une vidéo d\'environ 48 s de la veille (une image par minute d\'enregistrement, masques appliqués, 720p), gardée 30 jours à côté des enregistrements. Coût : une conversion FFmpeg à basse priorité, une caméra à la fois. Ne dépend pas de la détection de mouvement.', 'Every night, a video of about 48 s of the day before (one picture per minute of recording, masks applied, 720p), kept 30 days next to the recordings. Cost: one FFmpeg conversion at low priority, one camera at a time. Does not depend on motion detection.')}
              </span>
            </span>
          </label>
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={!s.no_picture_check} disabled={reason !== null} onChange={(e) => edit({ no_picture_check: !e.target.checked })} />
            <span>
              {t('Signaler une image figée ou masquée', 'Report a frozen or covered picture')}
              <span className="block text-xs text-muted">
                {t('Pendant la détection : la même image pendant 5 min (caméra bloquée qui envoie encore son flux), ou une image devenue d’un coup uniforme pendant 1 min (objectif couvert, caméra masquée, lumière éteinte). Notifié comme « Caméra hors ligne » (Paramètres → Webhooks). À décocher pour une pièce sombre où l’on éteint la lumière.', 'While detecting: the same picture for 5 min (a stuck camera still sending its stream), or a picture turned uniform at once for 1 min (lens covered, camera masked, light switched off). Notified like « Camera offline » (Settings → Webhooks). Untick it for a dark room where the light is switched off.')}
              </span>
            </span>
          </label>
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={s.ignore_specks === true} disabled={reason !== null} onChange={(e) => edit({ ignore_specks: e.target.checked })} />
            <span>
              {t('Ignorer les petites taches (pluie, neige, insectes, feuilles)', 'Ignore small specks (rain, snow, insects, leaves)')}
              <span className="block text-xs text-muted">
                {t('Seuls comptent les changements d’un seul tenant assez grands (environ 0,1 % de l’image) : les gouttes, flocons, insectes éclairés par l’infrarouge ou feuilles éparpillées ne font plus d’événement. Une personne ou une voiture, même loin, reste détectée. Un fil d’araignée devant l’objectif, lui, forme un long trait : voir la case suivante.', 'Only changes in one piece and large enough count (about 0.1 % of the picture): drops, flakes, insects lit by the infrared or scattered leaves no longer make events. A person or a car, even far away, is still detected. A spider thread in front of the lens makes a long streak: see the next box.')}
              </span>
            </span>
          </label>
          {ai && !demo && (
            <label className="flex items-start gap-2 text-sm">
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={s.objects_required === true} disabled={reason !== null} onChange={(e) => edit({ objects_required: e.target.checked })} />
              <span>
                {t('Seulement si l’IA reconnaît un objet', 'Only when the AI recognizes an object')}
                <span className="block text-xs text-muted">
                  {t('Un mouvement où l’IA ne reconnaît rien (araignée, insecte, feuillage, ombre) ne fait pas d’événement : pas de notification, rien dans Événements ni dans Home Assistant. L’enregistrement démarre quand même tout de suite. Sans IA en marche, tous les mouvements comptent comme d’habitude.', 'Motion in which the AI recognizes nothing (spider, insect, leaves, shadow) makes no event: no notification, nothing in Events or Home Assistant. Recording still starts at once. Without the AI running, every motion counts as usual.')}
                </span>
              </span>
            </label>
          )}
          <CameraPhotoOption camera={camera} checked={s.camera_photo === true} width={s.camera_photo_width ?? 1920} reason={reason} onChange={(camera_photo) => edit({ camera_photo })} onWidth={(camera_photo_width) => edit({ camera_photo_width })} />
          <div className="flex flex-wrap items-center gap-2">
            <MotionStatus camera={camera} />
            {camera.motion.error && <span className="text-xs text-err">{camera.motion.error}</span>}
          </div>
        </div>
        <Button
          variant="primary"
          icon={<Save className="size-4" />}
          disabledReason={reason ?? (incomplete ? t(`La zone « ${incomplete.name} » a moins de 3 points.`, `Zone « ${incomplete.name} » has fewer than 3 points.`) : !dirty ? t('Aucun changement.', 'No change.') : busy ? t('Enregistrement…', 'Saving…') : null)}
          onClick={() => void save()}
        >
          {t('Enregistrer', 'Save')}
        </Button>
      </div>
      {camera.motion.paused && (
        <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">
          {t('La détection est en pause sur toutes les caméras (Home Assistant ou le bandeau en haut de la page) : ces réglages s’appliqueront à la reprise.', 'Detection is paused on every camera (Home Assistant or the banner at the top of the page): these settings apply once it resumes.')}
        </p>
      )}
      {camera.recording_enabled && camera.record_mode === 'motion' && !s.enabled && (
        <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">
          {t("Cette caméra enregistre « seulement sur mouvement » : sans détection, rien n'est enregistré.", "This camera records « only on motion »: without detection, nothing is recorded.")}
        </p>
      )}
      {error && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{error}</p>}

      <label className="block max-w-md text-xs text-muted">
        {t('Sensibilité ', 'Sensitivity ')}{s.zones.length > 0 ? t('(sans zone)', '(no zone)') : ''} : <span className="tabular text-fg">{s.sensitivity}</span>
        <input type="range" min={1} max={100} className="mt-1 w-full accent-accent" value={s.sensitivity} disabled={reason !== null || s.zones.length > 0} onChange={(e) => edit({ sensitivity: Number(e.target.value) })} />
        <span className="mt-1 block">{s.zones.length > 0 ? t('Avec des zones, chaque zone a sa propre sensibilité.', 'With zones, each zone has its own sensitivity.') : sensitivityHelp(s.sensitivity)}</span>
      </label>

      {ai && !demo && (
        <div>
          <h3 className="mb-2 text-sm font-medium">{t('Objets à reconnaître (IA)', 'Objects to recognize (AI)')}</h3>
          <CameraObjects offered={offered} value={s.objects ?? []} onChange={(objects) => edit({ objects })} disabled={reason !== null} />
        </div>
      )}

      <div>
        <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-medium">{t('Zones de détection', 'Detection zones')}</h3>
          {!demo && (
            <Button size="sm" icon={<RefreshCw className="size-3.5" />} disabledReason={snapshots ? null : t('Captures indisponibles (FFmpeg manquant).', 'Snapshots unavailable (FFmpeg missing).')} onClick={() => setShot(Date.now())}>
              {t("Rafraîchir l'image", "Refresh the picture")}
            </Button>
          )}
        </div>
        <ZoneEditor
          zones={s.zones}
          onChange={(zones) => edit({ zones })}
          objects={s.objects && s.objects.length > 0 ? s.objects : offered}
          disabled={reason !== null}
          aspect={aspect}
          background={demo ? <CameraPlayer camera={camera} active={false} /> : snapshots ? <Snapshot camera={camera} stamp={shot} /> : null}
        />
        {s.zones.length > 0 && (
          <p className="mt-2 text-xs text-muted">
            {t("Avec des zones, rien n'est détecté en dehors : ni mouvement, ni objet reconnu (pieds hors des zones). Les lignes de passage restent actives partout.", "With zones, nothing is detected outside them: neither motion nor recognized objects (feet outside the zones). Crossing lines stay active everywhere.")}
          </p>
        )}
      </div>

      <div>
        <h3 className="mb-1 text-sm font-medium">{t('Programmation', 'Schedule')}</h3>
        <p className="mb-2 text-xs text-muted">
          {t(
            'Jours et heures où les mouvements et les passages comptent (heure du serveur). En dehors : pas d’événement, pas de notification, et une caméra « sur mouvement » n’enregistre pas. L’enregistrement continu et les événements manuels ne changent pas.',
            'Days and hours when motion and crossings count (server time). Outside: no event, no notification, and an « on motion » camera does not record. Continuous recording and manual events do not change.',
          )}
        </p>
        <ScheduleEditor value={s.schedule ?? []} onChange={(schedule) => edit({ schedule })} disabled={reason !== null} what={t('la détection compte', 'detection counts')} />
      </div>

      <div>
        <h3 className="mb-2 text-sm font-medium">{t('Lignes de passage', 'Crossing lines')}</h3>
        <LineEditor
          lines={s.lines ?? []}
          onChange={(lines) => edit({ lines })}
          objects={offered}
          disabled={reason !== null}
          aspect={aspect}
          background={demo ? <CameraPlayer camera={camera} active={false} /> : snapshots ? <Snapshot camera={camera} stamp={shot} /> : null}
        />
      </div>

      <div>
        <h3 className="mb-2 text-sm font-medium">{t('Masques de confidentialité', 'Privacy masks')}</h3>
        <MaskEditor
          masks={s.masks ?? []}
          onChange={(masks) => edit({ masks })}
          disabled={reason !== null}
          aspect={aspect}
          background={demo ? <CameraPlayer camera={camera} active={false} /> : snapshots ? <Snapshot camera={camera} stamp={shot} /> : null}
        />
      </div>
    </div>
  )
}
